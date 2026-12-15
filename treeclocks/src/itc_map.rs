use crate::{EventTree, IdTree};
use std::collections::{HashMap, HashSet};
use std::fmt;

mod tree;

pub use tree::ItcMapTree;

#[derive(Debug, Clone)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct ItcMap<T> {
    timestamp: EventTree,
    data: Vec<Option<(IdTree, T)>>,
    index: ItcIndex,
}

impl<T> ItcMap<T> {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn from_patch(patch: Patch<T>) -> Self {
        let mut new = Self::new();
        new.apply(patch);
        new
    }

    pub fn timestamp(&self) -> &EventTree {
        &self.timestamp
    }

    pub fn set_timestamp(&mut self, timestamp: EventTree) {
        self.timestamp = timestamp;
    }

    pub fn get_with_max_timestamp(&mut self, id: &IdTree) -> Option<(u64, &T)> {
        self.index
            .get(id)
            .and_then(|idx| self.data[idx].as_ref())
            .map(|(sid, d)| {
                assert_eq!(id, sid);
                let ts = self.timestamp().get_max(&id).unwrap();
                (ts, d)
            })
    }

    pub fn get(&self, id: &IdTree) -> Option<&T> {
        self.index
            .get(id)
            .and_then(|idx| self.data[idx].as_ref())
            .map(|(sid, d)| {
                if id == sid {
                    d
                } else {
                    // TODO: Are there cases where this isn't a panic?
                    panic!("ItcIndex out of sync with ItcMap")
                }
            })
    }

    pub fn get_many(&self, id: &IdTree) -> Vec<(&IdTree, &T)> {
        let idxs = self.index.get_many(id);
        idxs.iter()
            .filter_map(|idx| self.data[*idx].as_ref())
            .map(|(i, d)| (i, d))
            .collect()
    }

    pub fn len(&self) -> usize {
        self.data.iter().filter_map(|x| x.as_ref()).count()
    }

    pub fn is_empty(&self) -> bool {
        self.data.iter().all(Option::is_none)
    }

    pub fn iter(&self) -> impl Iterator<Item = (&IdTree, &T)> {
        self.data
            .iter()
            .flat_map(|x| x.as_ref())
            .map(|(i, d)| (i, d))
    }

    pub fn iter_mut(&mut self) -> impl Iterator<Item = (&mut IdTree, &mut T)> {
        self.data
            .iter_mut()
            .filter_map(|x| x.as_mut())
            .map(|(i, d)| (i, d))
    }

    pub fn insert(&mut self, id: IdTree, value: T) -> Vec<(IdTree, T)> {
        self.update_timestamp(&id);
        self.insert_without_event(id, value)
    }

    pub fn event(&mut self, id: &IdTree) -> bool {
        if self.index.get(id).is_some() {
            self.update_timestamp(id);
            true
        } else {
            false
        }
    }

    pub fn insert_without_event(&mut self, id: IdTree, mut value: T) -> Vec<(IdTree, T)> {
        let idx = if let Some(idx) = self.index.get(&id) {
            if let Some(v) = &mut self.data[idx] {
                if v.0 == id {
                    std::mem::swap(&mut v.1, &mut value);
                    return vec![(id, value)];
                }
                self.allocate(id.clone(), value)
            } else {
                panic!("Index does not match data store. Fundamental logic bug in treeclocks.");
            }
        } else {
            self.allocate(id.clone(), value)
        };

        let index = std::mem::take(&mut self.index);
        let (mut index, idxs_to_remove) = index.insert(&id, idx);

        let mut removed = vec![];
        for idx in idxs_to_remove {
            if let Some(d) = self.data[idx].take() {
                index = index.purge(&d.0, idx);
                removed.push((d.0, d.1));
            }
        }

        self.index = index;

        removed
    }

    pub fn is_complete(&self) -> bool {
        self.index.is_complete()
    }

    /// Returns (&Added, Removed)
    pub fn apply<'a>(&'a mut self, mut patch: Patch<T>) -> (IdAdditions<'a, T>, IdRemovals<T>) {
        let mut removed = vec![];
        let mut added_ids = vec![];

        let peer_time = patch.timestamp.clone();
        let time_diff = patch.timestamp.diff(&self.timestamp);

        for (id, val) in patch
            .inner
            .drain(..)
            .filter(|(id, _)| time_diff.contains(id))
        {
            let mut rem = self.insert_without_event(id.clone(), val);
            removed.append(&mut rem);
            added_ids.push(id);
        }

        let ts = std::mem::take(&mut self.timestamp);
        self.timestamp = ts.join(peer_time);

        let added = added_ids
            .drain(..)
            .filter_map(|id| {
                let val = self.get(&id)?;
                Some((id, val))
            })
            .collect();

        (added, removed)
    }

    fn allocate(&mut self, id: IdTree, value: T) -> usize {
        if let Some(idx) = self.data.iter().position(Option::is_none) {
            self.data[idx] = Some((id, value));
            idx
        } else {
            self.data.push(Some((id, value)));
            self.data.len() - 1
        }
    }

    fn update_timestamp(&mut self, id: &IdTree) {
        let ts = std::mem::take(&mut self.timestamp);
        let ts = ts.event(id);
        self.timestamp = ts;
    }

    pub fn fold_recursive<U, L, C>(&self, leaf_fn: &L, combine_fn: &C) -> U
    where
        U: Default,
        L: Fn(&T) -> U,
        C: Fn(U, U) -> U,
    {
        self.index.fold_recursive(
            &|idx: usize| {
                let value = self.data[idx].as_ref().map(|(_, v)| v);
                if let Some(value) = value {
                    leaf_fn(value)
                } else {
                    U::default()
                }
            },
            combine_fn,
        )
    }

    pub fn to_itc_map_tree<'a>(&'a self) -> ItcMapTree<'a, T> {
        self.to_tree_inner(&self.index)
    }

    fn to_tree_inner<'a>(&'a self, index: &ItcIndex) -> ItcMapTree<'a, T> {
        match &index {
            ItcIndex::Unknown => ItcMapTree::Unknown,
            ItcIndex::Leaf(idx) => {
                let val = self.data[*idx].as_ref().expect("Corrupted index");
                ItcMapTree::Leaf {
                    timestamp: self.timestamp.clone().get(&val.0).max(),
                    id_tree: &val.0,
                    value: &val.1,
                }
            }
            ItcIndex::SubTree(l, r) => ItcMapTree::SubTree(
                Box::new(self.to_tree_inner(l)),
                Box::new(self.to_tree_inner(r)),
            ),
        }
    }
}

type IdAdditions<'a, T> = Vec<(IdTree, &'a T)>;
type IdRemovals<T> = Vec<(IdTree, T)>;

impl<T: Clone> ItcMap<T> {
    pub fn diff(&self, timestamp: &EventTree) -> Option<Patch<T>> {
        let time_diff = self.timestamp.clone().diff(timestamp);
        if time_diff == EventTree::Leaf(0) {
            return None;
        }

        let idxs = self.index.query(&time_diff);

        let inner = idxs
            .filter_map(|idx| self.data[idx].as_ref())
            .map(|(id, d)| (id.clone(), d.clone()))
            .collect();
        let mask = self.timestamp.mask(&time_diff);
        assert_ne!(mask, EventTree::Leaf(0));
        Some(Patch {
            timestamp: mask,
            inner,
        })
    }
}

impl<T: PartialEq> PartialEq for ItcMap<T> {
    fn eq(&self, other: &Self) -> bool {
        if self.timestamp != other.timestamp {
            return false;
        }

        let map_a = self
            .data
            .iter()
            .filter_map(|x| x.as_ref())
            .map(|(id, d)| (id, d))
            .collect::<HashMap<_, _>>();

        let map_b = other
            .data
            .iter()
            .filter_map(|x| x.as_ref())
            .map(|(id, d)| (id, d))
            .collect::<HashMap<_, _>>();

        map_a == map_b
    }
}

impl<T> Default for ItcMap<T> {
    fn default() -> Self {
        Self {
            timestamp: EventTree::new(),
            data: vec![],
            index: ItcIndex::Unknown,
        }
    }
}

impl<T: fmt::Display> fmt::Display for ItcMap<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> Result<(), fmt::Error> {
        let data = self
            .iter()
            .map(|(id, d)| format!("{id}: {d}"))
            .collect::<Vec<_>>()
            .join(", ");
        write!(
            f,
            "TS:{} INDEX:{} DATA:{{ {} }}",
            self.timestamp, self.index, data
        )
    }
}

/// An ItcIndex provides lookup of all associated timestamp IDs for a given EventTree, as well as
/// various merging capabilities with partial-trees.
#[derive(Debug, Clone, Default)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
enum ItcIndex {
    #[default]
    Unknown,
    Leaf(usize),
    SubTree(Box<ItcIndex>, Box<ItcIndex>),
}

impl ItcIndex {
    #[allow(unused)]
    fn subtree(left: ItcIndex, right: ItcIndex) -> Self {
        Self::SubTree(Box::new(left), Box::new(right))
    }

    // TODO: Rename to "get one" or something
    fn get(&self, id: &IdTree) -> Option<usize> {
        match (self, id) {
            (ItcIndex::Unknown, _) => None,
            (_, IdTree::Zero) => None,
            (ItcIndex::Leaf(idx), IdTree::One) => Some(*idx),
            (ItcIndex::SubTree(l0, r0), IdTree::SubTree(l1, r1)) => {
                if let Some(idx) = l0.get(l1) {
                    Some(idx)
                } else {
                    r0.get(r1)
                }
            }
            // TODO: Should we handle partial-match cases? Are there any situations where our
            // IdTree we're looking up is _almost_ valid?
            _ => None,
        }
    }

    fn get_many(&self, id: &IdTree) -> Vec<usize> {
        match (self, id) {
            (ItcIndex::Unknown, _) => vec![],
            (_, IdTree::Zero) => vec![],
            (ItcIndex::Leaf(idx), IdTree::One) => vec![*idx],
            (ItcIndex::SubTree(l0, r0), IdTree::SubTree(l1, r1)) => {
                let mut left = l0.get_many(l1);
                let mut right = r0.get_many(r1);
                left.append(&mut right);
                left
            }
            (ItcIndex::SubTree(l0, r0), IdTree::One) => {
                let mut left = l0.get_many(&IdTree::One);
                let mut right = r0.get_many(&IdTree::One);
                left.append(&mut right);
                left
            }
            (ItcIndex::Leaf(idx), IdTree::SubTree(..)) => {
                vec![*idx]
            }
        }
    }

    // Returns increments and Decrements
    fn insert(self, id: &IdTree, idx: usize) -> (ItcIndex, HashSet<usize>) {
        match (self, id) {
            (s, IdTree::Zero) => (s, HashSet::new()),
            (ItcIndex::Unknown, IdTree::One) => (ItcIndex::Leaf(idx), HashSet::new()),
            (ItcIndex::Unknown, IdTree::SubTree(l, r)) => {
                let (l, _) = ItcIndex::Unknown.insert(l, idx);
                let (r, _) = ItcIndex::Unknown.insert(r, idx);
                (
                    ItcIndex::SubTree(Box::new(l.norm()), Box::new(r.norm())),
                    HashSet::new(),
                )
            }
            (ItcIndex::Leaf(old), IdTree::One) => {
                let mut d = HashSet::new();
                d.insert(old);
                (ItcIndex::Leaf(idx), d)
            }
            (ItcIndex::Leaf(old), IdTree::SubTree(l, r)) => {
                let (l, _) = ItcIndex::Unknown.insert(l, idx);
                let (r, _) = ItcIndex::Unknown.insert(r, idx);
                let mut d = HashSet::new();
                d.insert(old);
                (ItcIndex::SubTree(Box::new(l.norm()), Box::new(r.norm())), d)
            }
            (ItcIndex::SubTree(l0, r0), IdTree::One) => {
                let (_, mut lr) = l0.insert(&IdTree::One, idx);
                let (_, rr) = r0.insert(&IdTree::One, idx);
                lr.extend(rr);
                (ItcIndex::Leaf(idx), lr)
            }
            (ItcIndex::SubTree(l0, r0), IdTree::SubTree(l1, r1)) => {
                let (l, mut lr) = l0.insert(l1, idx);
                let (r, rr) = r0.insert(r1, idx);
                lr.extend(rr);
                (
                    ItcIndex::SubTree(Box::new(l.norm()), Box::new(r.norm())),
                    lr,
                )
            }
        }
    }

    fn is_complete(&self) -> bool {
        use ItcIndex::*;
        match self {
            SubTree(l, r) => l.is_complete() && r.is_complete(),
            Leaf(_) => true,
            Unknown => false,
        }
    }

    fn norm(self) -> Self {
        use ItcIndex::*;
        match self {
            SubTree(l, r) => {
                let l = l.norm();
                let r = r.norm();

                match (&l, &r) {
                    (Unknown, Unknown) => return Unknown,
                    (Leaf(il), Leaf(ir)) if il == ir => return Leaf(*il),
                    _ => {}
                }
                SubTree(Box::new(l), Box::new(r))
            }
            _ => self,
        }
    }

    fn purge(self, id: &IdTree, idx: usize) -> ItcIndex {
        match (self, id) {
            (s @ ItcIndex::Unknown, _) | (s, IdTree::Zero) => s,
            (ItcIndex::Leaf(old), IdTree::One | IdTree::SubTree(..)) if old == idx => {
                ItcIndex::Unknown
            }
            (ItcIndex::SubTree(l0, r0), IdTree::SubTree(l1, r1)) => {
                let l = l0.purge(l1, idx);
                let r = r0.purge(r1, idx);
                ItcIndex::SubTree(Box::new(l), Box::new(r)).norm()
            }
            (s, _) => s,
        }
    }

    pub fn query(&self, timestamp: &EventTree) -> impl Iterator<Item = usize> {
        // Enforce deterministic sorting order for simulator purposes.
        // TODO: This is performance overhead for non-simulation; maybe put behind a flag?
        let mut entries = self.query_recurse(timestamp).drain().collect::<Vec<_>>();
        entries.sort();
        entries.into_iter()
    }

    fn query_recurse(&self, timestamp: &EventTree) -> HashSet<usize> {
        let mut idxs = HashSet::new();

        match (self, timestamp) {
            (ItcIndex::Unknown, _) => {}
            (_, EventTree::Leaf(v)) if *v == 0 => {}
            (ItcIndex::Leaf(idx), EventTree::Leaf(_)) => {
                idxs.insert(*idx);
            }
            (ItcIndex::SubTree(l, r), e @ EventTree::Leaf(_)) => {
                idxs.extend(l.query_recurse(e));
                idxs.extend(r.query_recurse(e));
            }
            (ItcIndex::Leaf(idx), EventTree::SubTree(v, _, _)) if *v > 0 => {
                idxs.insert(*idx);
            }
            (i @ ItcIndex::Leaf(_), EventTree::SubTree(_, l, r)) => {
                idxs.extend(i.query_recurse(l));
                idxs.extend(i.query_recurse(r));
            }
            (ItcIndex::SubTree(l, r), EventTree::SubTree(v, _, _)) if *v > 0 => {
                idxs.extend(l.query_recurse(&EventTree::Leaf(1)));
                idxs.extend(r.query_recurse(&EventTree::Leaf(1)));
            }
            (ItcIndex::SubTree(l0, r0), EventTree::SubTree(_, l1, r1)) => {
                idxs.extend(l0.query_recurse(l1));
                idxs.extend(r0.query_recurse(r1));
            }
        }

        idxs
    }

    fn fold_recursive<U, L, C>(&self, leaf_fn: &L, combine_fn: &C) -> U
    where
        U: Default,
        L: Fn(usize) -> U,
        C: Fn(U, U) -> U,
    {
        match &self {
            ItcIndex::Unknown => U::default(),
            ItcIndex::Leaf(idx) => leaf_fn(*idx),
            ItcIndex::SubTree(l, r) => combine_fn(
                l.fold_recursive(leaf_fn, combine_fn),
                r.fold_recursive(leaf_fn, combine_fn),
            ),
        }
    }
}

// NOTE: Only safe for Ideal ItcMaps (with Ideal Id Trees)
// NOTE: I thought this would be useful, and I think it still might be at somet point.
#[allow(unused)]
fn compare<F>(
    (a_ix, a_ts): (&ItcIndex, &EventTree),
    (b_ix, b_ts): (&ItcIndex, &EventTree),
    compare_func: &F,
) where
    F: Fn(Option<(usize, u64)>, Option<(usize, u64)>),
{
    let (a, b) = match ((a_ix, a_ts), (b_ix, b_ts)) {
        ((ItcIndex::Unknown, EventTree::Leaf(0)), (ItcIndex::Unknown, EventTree::Leaf(0))) => {
            (None, None)
        }
        (
            (ItcIndex::Leaf(a_ix), EventTree::Leaf(a_ts)),
            (ItcIndex::Unknown, EventTree::Leaf(0)),
        ) => (Some((*a_ix, *a_ts)), None),
        (
            (ItcIndex::Unknown, EventTree::Leaf(0)),
            (ItcIndex::Leaf(b_ix), EventTree::Leaf(b_ts)),
        ) => (None, Some((*b_ix, *b_ts))),
        (
            (ItcIndex::Leaf(a_ix), EventTree::Leaf(a_ts)),
            (ItcIndex::Leaf(b_ix), EventTree::Leaf(b_ts)),
        ) => (Some((*a_ix, *a_ts)), Some((*b_ix, *b_ts))),
        (
            (ItcIndex::SubTree(a_ix_l, a_ix_r), EventTree::SubTree(a_ts_lift, a_ts_l, a_ts_r)),
            (ItcIndex::SubTree(b_ix_l, b_ix_r), EventTree::SubTree(b_ts_lift, b_ts_l, b_ts_r)),
        ) => {
            compare(
                (a_ix_l, &a_ts_l.clone().lift(*a_ts_lift)),
                (b_ix_l, &b_ts_l.clone().lift(*b_ts_lift)),
                compare_func,
            );
            compare(
                (a_ix_r, &a_ts_r.clone().lift(*a_ts_lift)),
                (b_ix_r, &b_ts_r.clone().lift(*b_ts_lift)),
                compare_func,
            );
            return;
        }
        (
            (ItcIndex::SubTree(a_ix_l, a_ix_r), EventTree::SubTree(a_ts_lift, a_ts_l, a_ts_r)),
            (b_ix, b_ts),
        ) => {
            compare(
                (a_ix_l, &a_ts_l.clone().lift(*a_ts_lift)),
                (b_ix, b_ts),
                compare_func,
            );
            compare(
                (a_ix_r, &a_ts_r.clone().lift(*a_ts_lift)),
                (b_ix, b_ts),
                compare_func,
            );
            return;
        }
        (
            (a_ix, a_ts),
            (ItcIndex::SubTree(b_ix_l, b_ix_r), EventTree::SubTree(b_ts_lift, b_ts_l, b_ts_r)),
        ) => {
            compare(
                (a_ix, a_ts),
                (b_ix_l, &b_ts_l.clone().lift(*b_ts_lift)),
                compare_func,
            );
            compare(
                (a_ix, a_ts),
                (b_ix_r, &b_ts_r.clone().lift(*b_ts_lift)),
                compare_func,
            );
            return;
        }

        _ => panic!("Data corruption in the ItcMap implementation"),
    };

    compare_func(a, b);
}

impl fmt::Display for ItcIndex {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> Result<(), fmt::Error> {
        use ItcIndex::*;
        match self {
            Unknown => write!(f, "?"),
            Leaf(id) => write!(f, "{}", id),
            SubTree(l, r) => write!(f, "[{}, {}]", l, r),
        }
    }
}

#[derive(Clone, Debug)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Patch<T> {
    pub timestamp: EventTree,
    pub inner: Vec<(IdTree, T)>,
}

impl<T> Patch<T> {
    pub fn transpose(&mut self, offset: &IdTree, lift: u64) {
        self.timestamp = self.timestamp.transpose(offset, lift);
        self.inner = self
            .inner
            .drain(..)
            .map(|(id, d)| (id.transpose(offset), d))
            .collect();
    }
}

impl<T: fmt::Display> fmt::Display for Patch<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> Result<(), fmt::Error> {
        let inner = self
            .inner
            .iter()
            .map(|(id, d)| format!("{id}: {d}"))
            .collect::<Vec<_>>()
            .join(", ");
        write!(f, "TS:{} INNER:{}", self.timestamp, inner)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::IdTree;
    use proptest::prelude::*;
    use std::collections::HashSet;
    use crate::{
        id_tree::tests::{assert_proper_fork, arb_ideal_id},
        event_tree::tests::arb_event_tree,
    };

    /// Runs the free `compare` function and collects every `(a, b)` pair it reports, in
    /// traversal order.
    fn collect_compare(
        a: (&ItcIndex, &EventTree),
        b: (&ItcIndex, &EventTree),
    ) -> Vec<(Option<(usize, u64)>, Option<(usize, u64)>)> {
        use std::cell::RefCell;

        let results = RefCell::new(Vec::new());
        compare(a, b, &|x, y| results.borrow_mut().push((x, y)));
        results.into_inner()
    }

    #[test]
    fn test_compare_both_empty() {
        let ix = ItcIndex::Unknown;
        let ts = EventTree::Leaf(0);

        assert_eq!(collect_compare((&ix, &ts), (&ix, &ts)), vec![(None, None)]);
    }

    #[test]
    fn test_compare_leaf_vs_empty() {
        let a_ix = ItcIndex::Leaf(0);
        let a_ts = EventTree::Leaf(5);
        let b_ix = ItcIndex::Unknown;
        let b_ts = EventTree::Leaf(0);

        assert_eq!(
            collect_compare((&a_ix, &a_ts), (&b_ix, &b_ts)),
            vec![(Some((0, 5)), None)]
        );
        // And the mirror image.
        assert_eq!(
            collect_compare((&b_ix, &b_ts), (&a_ix, &a_ts)),
            vec![(None, Some((0, 5)))]
        );
    }

    #[test]
    fn test_compare_leaf_vs_leaf() {
        let a_ix = ItcIndex::Leaf(0);
        let a_ts = EventTree::Leaf(5);
        let b_ix = ItcIndex::Leaf(1);
        let b_ts = EventTree::Leaf(9);

        assert_eq!(
            collect_compare((&a_ix, &a_ts), (&b_ix, &b_ts)),
            vec![(Some((0, 5)), Some((1, 9)))]
        );
    }

    #[test]
    fn test_compare_matching_subtrees() {
        // a: left=2+3=5, right=2+4=6
        let a_ix = ItcIndex::subtree(ItcIndex::Leaf(0), ItcIndex::Leaf(1));
        let a_ts = EventTree::subtree(2, EventTree::Leaf(3), EventTree::Leaf(4));

        // b: left=0+2=2, right=0+0=0 (Unknown, so it must pair with an effective-0 leaf)
        let b_ix = ItcIndex::subtree(ItcIndex::Leaf(2), ItcIndex::Unknown);
        let b_ts = EventTree::subtree(0, EventTree::Leaf(2), EventTree::Leaf(0));

        assert_eq!(
            collect_compare((&a_ix, &a_ts), (&b_ix, &b_ts)),
            vec![(Some((0, 5)), Some((2, 2))), (Some((1, 6)), None)]
        );
    }

    #[test]
    fn test_compare_subtree_vs_leaf() {
        // a: left=2+1=3, right=2+3=5
        let a_ix = ItcIndex::subtree(ItcIndex::Leaf(0), ItcIndex::Leaf(1));
        let a_ts = EventTree::subtree(2, EventTree::Leaf(1), EventTree::Leaf(3));

        // b has no substructure at all here, so it is compared against each of a's leaves in turn.
        let b_ix = ItcIndex::Leaf(9);
        let b_ts = EventTree::Leaf(4);

        assert_eq!(
            collect_compare((&a_ix, &a_ts), (&b_ix, &b_ts)),
            vec![(Some((0, 3)), Some((9, 4))), (Some((1, 5)), Some((9, 4)))]
        );
        // And the mirror image.
        assert_eq!(
            collect_compare((&b_ix, &b_ts), (&a_ix, &a_ts)),
            vec![(Some((9, 4)), Some((0, 3))), (Some((9, 4)), Some((1, 5)))]
        );
    }

    #[test]
    fn test_compare_subtree_vs_unknown() {
        let a_ix = ItcIndex::subtree(ItcIndex::Leaf(0), ItcIndex::Leaf(1));
        let a_ts = EventTree::subtree(2, EventTree::Leaf(1), EventTree::Leaf(3));

        let b_ix = ItcIndex::Unknown;
        let b_ts = EventTree::Leaf(0);

        assert_eq!(
            collect_compare((&a_ix, &a_ts), (&b_ix, &b_ts)),
            vec![(Some((0, 3)), None), (Some((1, 5)), None)]
        );
    }

    #[test]
    fn test_compare_nested_subtrees() {
        // Regression test for a monomorphization bug: the recursive calls used to pass
        // `&compare_func` (rather than the already-reference-typed `compare_func`), so each
        // level of recursion instantiated `compare` at a new type (`F`, `&F`, `&&F`, ...).
        // That compiled fine as unused dead code, but blew the compiler's recursion limit the
        // moment `compare` actually recursed more than a couple of levels, i.e. on any input with
        // real nested structure like this one.
        let a_ix = ItcIndex::subtree(
            ItcIndex::subtree(ItcIndex::Leaf(0), ItcIndex::Leaf(1)),
            ItcIndex::Leaf(2),
        );
        // left-left=1+2+0=3, left-right=1+2+3=6, right=1+5=6
        let a_ts = EventTree::subtree(
            1,
            EventTree::subtree(2, EventTree::Leaf(0), EventTree::Leaf(3)),
            EventTree::Leaf(5),
        );

        let b_ix = ItcIndex::Leaf(9);
        let b_ts = EventTree::Leaf(4);

        assert_eq!(
            collect_compare((&a_ix, &a_ts), (&b_ix, &b_ts)),
            vec![
                (Some((0, 3)), Some((9, 4))),
                (Some((1, 6)), Some((9, 4))),
                (Some((2, 6)), Some((9, 4))),
            ]
        );
    }

    #[test]
    #[should_panic(expected = "Data corruption")]
    fn test_compare_panics_on_inconsistent_shapes() {
        // `ItcIndex::Unknown` must always be paired with an effective-0 `EventTree::Leaf`; any
        // other pairing means the index and timestamp trees have diverged, which `compare`
        // treats as a fatal invariant violation rather than silently producing a wrong answer.
        let a_ix = ItcIndex::Unknown;
        let a_ts = EventTree::Leaf(3);

        let b_ix = ItcIndex::Leaf(0);
        let b_ts = EventTree::Leaf(1);

        collect_compare((&a_ix, &a_ts), (&b_ix, &b_ts));
    }

    #[test]
    fn test_inserts_basic() {
        let mut map: ItcMap<&'static str> = ItcMap::new();
        let i0 = IdTree::one();
        map.insert(i0.clone(), "test");

        let (i0, i1) = i0.fork();
        map.insert(i1.clone(), "world");
        map.insert(i0.clone(), "test2");

        assert_eq!(map.get(&i0), Some(&"test2"));
        assert_eq!(map.get(&i1), Some(&"world"));
    }

    #[test]
    fn test_inserts_upsert() {
        let mut map: ItcMap<&'static str> = ItcMap::new();

        // Check our basic inserts
        let i0 = IdTree::SubTree(Box::new(IdTree::One), Box::new(IdTree::Zero));
        let i1 = IdTree::SubTree(Box::new(IdTree::Zero), Box::new(IdTree::One));

        let rs = map.insert(i0.clone(), "hello");
        assert!(rs.is_empty());
        assert_eq!(map.index.to_string(), "[0, ?]".to_string());

        let rs = map.insert(i1.clone(), "world");
        assert!(rs.is_empty());
        assert_eq!(map.index.to_string(), "[0, 1]".to_string());

        // Check our basic inserts with removals
        let i1 = IdTree::SubTree(
            Box::new(IdTree::Zero),
            Box::new(IdTree::SubTree(
                Box::new(IdTree::One),
                Box::new(IdTree::Zero),
            )),
        );
        let i2 = IdTree::SubTree(
            Box::new(IdTree::Zero),
            Box::new(IdTree::SubTree(
                Box::new(IdTree::Zero),
                Box::new(IdTree::One),
            )),
        );

        let mut rs = map.insert(i1.clone(), "worldl");
        let rs: Vec<_> = rs.drain(..).map(|(id, x)| format!("{id}: {x}")).collect();
        assert_eq!(rs, vec!["(0, 1): world".to_string()]);
        assert_eq!(map.index.to_string(), "[0, [2, ?]]".to_string());

        let rs = map.insert(i2.clone(), "worldr");
        assert!(rs.is_empty());
        assert_eq!(map.index.to_string(), "[0, [2, 1]]".to_string());
    }

    #[test]
    fn test_removals_basic() {
        let mut map: ItcMap<&'static str> = ItcMap::new();
        let i0 = IdTree::one();
        map.insert(i0.clone(), "test");

        let (i0, i1) = i0.fork();
        map.insert(i1.clone(), "world");

        let i0 = i0.join(i1.clone());
        map.insert(i0.clone(), "test2");

        assert_eq!(map.get(&i0), Some(&"test2"));
        assert_eq!(map.get(&i1), None);
    }

    #[test]
    fn test_patches_1() {
        let mut ma: ItcMap<i32> = ItcMap::new();
        let mut mb: ItcMap<i32> = ItcMap::new();
        let mut mc: ItcMap<i32> = ItcMap::new();

        let i0 = IdTree::one();
        let (il, ir) = i0.fork();
        let (ill, _ilr) = il.fork();
        let (irl, irr) = ir.fork();

        ma.insert(ill.clone(), 2);

        mc.insert(irl.clone(), 1);

        let patch = ma.diff(mc.timestamp()).expect("Some patch");
        mc.apply(patch);
        assert_eq!(&format!("{}", ma.timestamp()), "(0, (0, 1, 0), 0)");
        assert_eq!(&format!("{}", mc.timestamp()), "(0, (0, 1, 0), (0, 1, 0))");
        assert_eq!(mc.get(&ill), Some(&2));

        mb.insert(irr.clone(), 3);
        mb.insert(irr.clone(), 4);
        mb.insert(irr.clone(), 5);

        let patch = mc.diff(mb.timestamp()).expect("Some patch");
        mb.apply(patch);

        assert_eq!(&format!("{}", mb.timestamp()), "(0, (0, 1, 0), (1, 0, 2))");
        assert_eq!(mb.get(&ill), Some(&2));
        assert_eq!(mb.get(&irr), Some(&5));
        assert_eq!(mb.get(&irl), Some(&1)); // 2 <3
    }

    #[test]
    fn test_patches_2() {
        let mut ma: ItcMap<i32> = ItcMap::new();
        let mut mb: ItcMap<i32> = ItcMap::new();

        let i0 = IdTree::one();
        ma.insert(i0.clone(), 1);
        ma.insert(i0.clone(), 2);

        assert_eq!(ma.timestamp().to_string(), "2");

        let (i0, i1) = i0.fork();
        dbg!(&i0, &i1);

        ma.insert(i0.clone(), 3);
        assert_eq!(ma.timestamp().to_string(), "(2, 1, 0)");

        let patch = ma.diff(mb.timestamp()).expect("Some patch");

        mb.insert(i1.clone(), 99);
        assert_eq!(mb.timestamp().to_string(), "(0, 0, 1)");

        mb.apply(patch);

        assert_eq!(mb.timestamp().to_string(), "(2, 1, 0)");
    }

    #[test]
    fn test_patches_3() {
        // Check our basic patching
        let mut map0: ItcMap<&'static str> = ItcMap::new();
        let i0 = IdTree::SubTree(Box::new(IdTree::One), Box::new(IdTree::Zero));
        let i1 = IdTree::SubTree(Box::new(IdTree::Zero), Box::new(IdTree::One));

        let rs = map0.insert(i0.clone(), "hello");
        assert!(rs.is_empty());
        assert_eq!(map0.index.to_string(), "[0, ?]".to_string());
        assert_eq!(map0.timestamp().to_string(), "(0, 1, 0)".to_string());

        let mut map1 = patch_clone(&map0);

        let rs = map1.insert(i1.clone(), "world");
        assert!(rs.is_empty());
        assert_eq!(map1.index.to_string(), "[0, 1]".to_string());
        assert_eq!(map1.timestamp().to_string(), "1".to_string());

        // Split
        let (i1, i2) = i1.fork();

        let mut rs = map1.insert(i1.clone(), "worldl");
        let rs: Vec<_> = rs.drain(..).map(|(id, x)| format!("{id}: {x}")).collect();
        assert_eq!(rs, vec!["(0, 1): world".to_string()]);
        assert_eq!(map1.index.to_string(), "[0, [2, ?]]".to_string());
        assert_eq!(
            map1.timestamp().to_string(),
            "(1, 0, (0, 1, 0))".to_string()
        );

        let mut map2 = patch_clone(&map1);
        let rs = map2.insert(i2.clone(), "worldr");
        assert!(rs.is_empty());
        assert_eq!(map2.timestamp().to_string(), "(1, 0, 1)".to_string());
    }

    #[test]
    fn test_patches_none() {
        let mut m: ItcMap<i32> = ItcMap::new();

        let i0 = IdTree::one();
        let (il, _) = i0.fork();

        m.insert(il.clone(), 2);

        assert!(matches!(m.diff(m.timestamp()), None));
    }

    #[test]
    fn test_patches_skew() {
        let mut map0 = ItcMap {
            timestamp: EventTree::Leaf(5),
            index: ItcIndex::subtree(ItcIndex::Leaf(0), ItcIndex::Leaf(1)),
            data: vec![
                Some((IdTree::subtree(IdTree::One, IdTree::Zero), "foo")),
                Some((IdTree::subtree(IdTree::Zero, IdTree::One), "bar")),
            ],
        };

        let map1 = ItcMap {
            timestamp: EventTree::subtree(4, EventTree::Leaf(2), EventTree::Leaf(0)),
            index: ItcIndex::subtree(
                ItcIndex::subtree(ItcIndex::Leaf(0), ItcIndex::Leaf(2)),
                ItcIndex::Leaf(1),
            ),
            data: vec![
                Some((
                    IdTree::subtree(IdTree::subtree(IdTree::One, IdTree::Zero), IdTree::Zero),
                    "foo",
                )),
                Some((IdTree::subtree(IdTree::Zero, IdTree::One), "bar")),
                Some((
                    IdTree::subtree(IdTree::subtree(IdTree::Zero, IdTree::One), IdTree::Zero),
                    "baz",
                )),
            ],
        };

        assert_eq!(
            map0.to_string(),
            "TS:5 INDEX:[0, 1] DATA:{ (1, 0): foo, (0, 1): bar }".to_string()
        );
        assert_eq!(map1.to_string(), "TS:(4, 2, 0) INDEX:[[0, 2], 1] DATA:{ ((1, 0), 0): foo, (0, 1): bar, ((0, 1), 0): baz }".to_string());

        let patch = map1.diff(map0.timestamp()).expect("Some patch");
        map0.apply(patch);

        assert_eq!(map0.timestamp().to_string(), "(5, 1, 0)");
    }

    fn patch_clone<T: Clone>(map: &ItcMap<T>) -> ItcMap<T> {
        let mut new_map = ItcMap::new();

        let patch = map.diff(&EventTree::Leaf(0)).expect("Some patch");
        new_map.apply(patch);

        new_map
    }

    #[test]
    fn test_fold_recursive() {
        let mut map0: ItcMap<i32> = ItcMap::new();
        let mut map1: ItcMap<i32> = ItcMap::new();
        let i = IdTree::one();
        let (i, i2) = i.fork();
        let (i0, i1) = i.fork();
        map0.insert(i0.clone(), 5);
        map0.insert(i1.clone(), 12);
        map0.insert(i2.clone(), 24);

        // Different order; different result
        map1.insert(i0.clone(), 24);
        map1.insert(i1.clone(), 12);
        map1.insert(i2.clone(), 5);

        let res0 = map0.fold_recursive(&|x| *x, &|x, y| x - y);
        let res1 = map1.fold_recursive(&|x| *x, &|x, y| x - y);
        assert_eq!(res0, -31);
        assert_eq!(res1, 7);
    }

    #[test]
    fn test_itcmap_regression_1() {
        #[derive(serde::Deserialize)]
        struct NodeInfo {
            uuid: String,
            addr: u32,
            timestamp: u32,
            status: String,
        }

        let map: ItcMap<NodeInfo> = serde_json::from_str(r#"{"timestamp":{"SubTree":[0,{"SubTree":[0,{"Leaf":0},{"SubTree":[0,{"SubTree":[0,{"SubTree":[0,{"Leaf":0},{"SubTree":[0,{"SubTree":[0,{"Leaf":13},{"Leaf":0}]},{"Leaf":0}]}]},{"Leaf":0}]},{"Leaf":0}]}]},{"Leaf":0}]},"data":[[{"SubTree":[{"SubTree":["Zero",{"SubTree":[{"SubTree":[{"SubTree":["Zero",{"SubTree":["One","Zero"]}]},"Zero"]},"Zero"]}]},"Zero"]},{"uuid":"cbc969ed-5551-77ef-ade1-b341a3c67996","addr":7,"timestamp":7,"status":"Healthy"}]],"index":{"SubTree":[{"SubTree":["Unknown",{"SubTree":[{"SubTree":[{"SubTree":["Unknown",{"SubTree":[{"Leaf":0},"Unknown"]}]},"Unknown"]},"Unknown"]}]},"Unknown"]}}"#).unwrap();

        let id = "((0, (((0, (1, 0)), 0), 0)), 0)".parse().unwrap();

        assert!(map.get(&id).is_some());
        assert_eq!(
            map.timestamp().to_string(),
            "(0, (0, 0, (0, (0, (0, 0, (0, (0, 13, 0), 0)), 0), 0)), 0)"
        );
    }


    pub fn arb_ideal_id_vec(length: usize) -> impl Strategy<Value = Vec<IdTree>> {
        prop::collection::vec(arb_ideal_id(), length)
    }

    fn arb_update_list(max_length: usize) -> impl Strategy<Value = Vec<(IdTree, i32)>> {
        (1..max_length)
            .prop_flat_map(|length| {
                (
                    arb_ideal_id_vec(length),
                    prop::collection::vec(1..100, length),
                )
            })
            .prop_map(|(mut ids, mut vals)| {
                ids.drain(..)
                    .zip(vals.drain(..))
                    .collect::<Vec<_>>()
            })
    }

    pub fn arb_itc_map(max_splits: usize) -> impl Strategy<Value = ItcMap<u32>> {
        (1..max_splits)
            .prop_flat_map(|splits| {
                (
                    prop::collection::vec(1..u32::MAX, splits),
                )
            })
            .prop_map(|(values,)| {
                let mut map = ItcMap::new();

                let id = IdTree::one();
                let mut ids = id.fork_many(values.len());
                for (id, val) in ids.drain(..).zip(values.iter()) {
                    let res = map.insert(id, *val);
                    assert!(res.is_empty());
                }

                map
            })
    }

    proptest! {
        #[test]
        fn test_patch_identical(inserts in arb_update_list(100)) {
            let mut map = ItcMap::new();
            for (id, val) in inserts {
                map.insert(id, val);
            }

            let patch = map.diff(&EventTree::new()).unwrap();
            println!("{patch}");
            if patch.inner.len() > 10 {
                panic!("Whoops!");
            }

            let mut new_map = ItcMap::new();
            new_map.apply(patch);

            assert_eq!(map, new_map);
        }
    }

    proptest! {
        #[test]
        fn test_transpose(mut map_a in arb_itc_map(32), mut map_b in arb_itc_map(32), idx in 0..32usize) {
            let a_values: HashSet<u32> = map_a.iter().map(|(_, v)| v).copied().collect();
            let mut b_values: HashSet<u32> = map_b.iter().map(|(_, v)| v).copied().collect();
            // Bias towards front; doesn't matter
            let idx_for_fork_base = idx % map_b.data.len();

            // Prep map_b for split
            let val: Option<(IdTree, u32)> = map_b.data[idx_for_fork_base].clone();
            let val = val.unwrap();
            let base_split_id = val.0;
            let (lift, value) = map_b.get_with_max_timestamp(&base_split_id).unwrap();
            let value = *value;
            b_values.remove(&value);

            // Transpose the patch
            let mut patch = map_a.diff(&EventTree::new()).unwrap();
            patch.transpose(&base_split_id, lift);

            // Apply patch and verify
            let (mut added, mut removed) = map_b.apply(patch);
            let (added_ids, added_values): (Vec<IdTree>, Vec<&u32>) = added.drain(..).collect();
            assert_proper_fork(&base_split_id, &added_ids);
            assert_eq!(added_values.iter().copied().copied().collect::<HashSet<u32>>(), a_values);
            assert_eq!(removed, vec![(base_split_id, value)]);

            let (mut final_ids, final_values): (Vec<&IdTree>, HashSet<u32>) = map_b.iter().unzip();
            let final_ids: Vec<IdTree> = final_ids.drain(..).cloned().collect();
            assert_proper_fork(&IdTree::One, &final_ids);

            let joined_values = a_values.union(&b_values).copied().collect();
            assert_eq!(final_values, joined_values);
        }
    }
}
