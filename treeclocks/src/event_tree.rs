use crate::IdTree;
use std::cmp::Ordering;

#[cfg(feature = "parse")]
pub mod parser;

/// A near one-to-one replication of the original paper.
#[derive(Clone, Debug, Hash, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum EventTree {
    Leaf(u64),
    SubTree(u64, Box<EventTree>, Box<EventTree>),
}

impl EventTree {
    pub fn new() -> Self {
        Self::default()
    }

    /// Does not return a normalized subtree, you must manually call `norm`.
    pub fn subtree(val: u64, left: EventTree, right: EventTree) -> Self {
        Self::SubTree(val, Box::new(left), Box::new(right))
    }

    pub fn join(self, other: Self) -> Self {
        use EventTree::*;
        match (self, other) {
            (Leaf(a), Leaf(b)) => Leaf(a.max(b)),
            (l @ Leaf(a), r @ SubTree(b, _, _))
            | (l @ SubTree(a, _, _), r @ Leaf(b))
            | (l @ SubTree(a, _, _), r @ SubTree(b, _, _))
                if a > b =>
            {
                r.join(l)
            }
            (Leaf(_), r @ SubTree(_, _, _)) => r,
            (l @ SubTree(_, _, _), Leaf(b)) => {
                l.join(SubTree(b, Box::new(Leaf(0)), Box::new(Leaf(0))))
            }
            (SubTree(a, l0, r0), SubTree(b, l1, r1)) => SubTree(
                a,
                Box::new(l0.join(l1.lift(b - a))),
                Box::new(r0.join(r1.lift(b - a))),
            )
            .norm(),
        }
    }

    /// Panics if IdTree is Zero
    pub fn event(self, id: &IdTree) -> Self {
        assert!(!id.is_zero());
        let fill = self.fill(id);
        if fill == self {
            #[allow(non_snake_case)]
            let N = self.depth(0);
            let (tree, _) = self.grow(id, N + 1);
            tree.norm()
        } else {
            fill
        }
    }

    /// Saturating substraction of the other EventTree
    ///
    /// This uses a rather naive algorithm that forces each tree to be identical in structure and
    /// then does a saturating_sub of the leaves. There is likely a more efficient algorithm.
    pub fn diff(self, other: &Self) -> Self {
        use EventTree::*;
        match (self, other) {
            (Leaf(a), Leaf(b)) => Leaf(a.saturating_sub(*b)),
            (a @ SubTree(..), Leaf(b)) => a.diff(&Self::subtree(0, Leaf(*b), Leaf(*b))).norm(),
            (Leaf(a), b @ SubTree(..)) => Self::subtree(0, Leaf(a), Leaf(a)).diff(b).norm(),
            (SubTree(a, l0, r0), SubTree(b, l1, r1)) => Self::subtree(
                0,
                l0.lift(a).diff(&l1.clone().lift(*b)),
                r0.lift(a).diff(&r1.clone().lift(*b)),
            )
            .norm(),
        }
    }

    pub fn transpose(&self, offset: &IdTree, lift: u64) -> Self {
        match (self, offset) {
            (_s, IdTree::Zero) => EventTree::Leaf(0),
            (s, IdTree::One) => s.clone().lift(lift),
            (s, IdTree::SubTree(l, r)) => {
                // NOTE: No need to `norm()` here because its an ideal IdTree
                EventTree::subtree(0, s.transpose(&l, lift), s.transpose(&r, lift))
            }
        }
    }

    /// Returns an `EventTree` shaped like `self`, with every part not owned
    /// by `id` zeroed out.
    pub fn get(self, id: &IdTree) -> EventTree {
        use EventTree::*;
        match (self, id) {
            (_, IdTree::Zero) => Leaf(0),
            (e, IdTree::One) => e,
            (Leaf(val), IdTree::SubTree(l, r)) => {
                EventTree::subtree(0, Leaf(val).get(l), Leaf(val).get(r)).norm()
            }
            (SubTree(val, l0, r0), IdTree::SubTree(l1, r1)) => {
                EventTree::subtree(0, l0.lift(val).get(l1), r0.lift(val).get(r1)).norm()
            }
        }
    }

    pub fn get_max(&self, id: &IdTree) -> Option<u64> {
        use EventTree::*;
        match (self, id) {
            (_, IdTree::Zero) => None,
            (e, IdTree::One) => Some(e.max()),
            (Leaf(val), IdTree::SubTree(l, r)) => {
                let lmax = Leaf(*val).get_max(l);
                let rmax = Leaf(*val).get_max(r);
                // TODO: I feel like there is a fancy rust trick to simplify this
                match (lmax, rmax) {
                    (Some(l), Some(r)) => Some(l.max(r)),
                    (None, Some(v)) | (Some(v), None) => Some(v),
                    (None, None) => None,
                }
            }
            (SubTree(val, l0, r0), IdTree::SubTree(l1, r1)) => {
                let lmax = l0.clone().lift(*val).get_max(l1);
                let rmax = r0.clone().lift(*val).get_max(r1);
                match (lmax, rmax) {
                    (Some(l), Some(r)) => Some(l.max(r)),
                    (None, Some(v)) | (Some(v), None) => Some(v),
                    (None, None) => None,
                }
            }
        }
    }

    /// Returns the exact value at `id`, `None` if `id` points to a subtree.
    /// TODO: Also assert this is an Ideal IdTree; this only works for ideal
    ///
    /// NOTE: This doesn't work in a number of situations, even when working with
    /// only Ideal IDTrees. Use `get(&id).max()` instead, way more reliable.
    #[deprecated]
    pub fn get_exact(self, id: &IdTree) -> Option<u64> {
        println!("self={self} id={id}");
        use EventTree::*;
        match (self, id) {
            (_, IdTree::Zero) => {
                println!("None");
                None
            }
            (Leaf(val), IdTree::One) => {
                println!("Some");
                Some(val)
            }
            (SubTree(..), IdTree::One) => {
                println!("None");
                None
            }
            (Leaf(val), IdTree::SubTree(..)) => {
                println!("Some");
                Some(val)
            }
            (SubTree(val, l0, r0), IdTree::SubTree(l1, r1)) => {
                println!("Branch");
                l0.lift(val)
                    .get_exact(l1)
                    .or_else(|| r0.lift(val).get_exact(r1))
            }
        }
    }

    pub fn contains(&self, id: &IdTree) -> bool {
        match (self, id) {
            (EventTree::Leaf(0), _) | (_, IdTree::Zero) => false,
            (EventTree::Leaf(_), IdTree::One | IdTree::SubTree(..)) => true,
            (EventTree::SubTree(a, l, r), id @ IdTree::One) => {
                l.clone().lift(*a).contains(id) || r.clone().lift(*a).contains(id)
            }
            (EventTree::SubTree(a, l0, r0), IdTree::SubTree(l1, r1)) => {
                l0.clone().lift(*a).contains(l1) || r0.clone().lift(*a).contains(r1)
            }
        }
    }

    /// Returns an EventTree with values only where `other` is non-zero.
    pub fn mask(&self, other: &Self) -> Self {
        use EventTree::*;
        match (self, other) {
            (_, Leaf(0)) => Leaf(0),
            (a, Leaf(_)) => a.clone(),
            (Leaf(a), b @ SubTree(..)) => Self::subtree(0, Leaf(*a), Leaf(*a)).mask(b).norm(),
            (SubTree(a, l0, r0), SubTree(b, l1, r1)) => Self::subtree(
                0,
                l0.clone().lift(*a).mask(&l1.clone().lift(*b)),
                r0.clone().lift(*a).mask(&r1.clone().lift(*b)),
            )
            .norm(),
        }
    }

    /// Mask out a specific IdTree
    pub fn mask_out(self, id: &IdTree) -> Self {
        match (self, id) {
            (_, IdTree::One) => EventTree::Leaf(0),
            (a, IdTree::Zero) => a,
            (a @ EventTree::Leaf(_), IdTree::SubTree(l, r)) => {
                Self::subtree(0, a.clone().mask_out(l), a.clone().mask_out(r)).norm()
            }
            (EventTree::SubTree(a, l0, r0), IdTree::SubTree(l1, r1)) => {
                Self::subtree(0, l0.lift(a).mask_out(l1), r0.lift(a).mask_out(r1)).norm()
            }
        }
    }

    pub fn norm(&self) -> Self {
        use EventTree::*;
        match self {
            Leaf(_) => self.clone(),
            SubTree(val, l, r) => {
                let l = l.norm();
                let r = r.norm();
                if matches!((&l, &r), (Leaf(m0), Leaf(m1)) if m0 == m1) {
                    Leaf(val + l.value())
                } else {
                    let m = l.value().min(r.value());
                    SubTree(val + m, Box::new(l.sink(m)), Box::new(r.sink(m)))
                }
            }
        }
    }

    fn value(&self) -> u64 {
        use EventTree::*;
        match self {
            Leaf(val) => *val,
            SubTree(val, _, _) => *val,
        }
    }

    fn depth(&self, at: u64) -> u64 {
        use EventTree::*;
        match self {
            Leaf(_) => at + 1,
            SubTree(_, l, r) => {
                let at = at + 1;
                l.depth(at).max(r.depth(at))
            }
        }
    }

    pub(crate) fn lift(self, m: u64) -> Self {
        use EventTree::*;
        match self {
            Leaf(val) => Leaf(val + m),
            SubTree(val, l, r) => SubTree(val + m, l, r),
        }
    }

    fn sink(self, m: u64) -> Self {
        use EventTree::*;
        match self {
            Leaf(val) => Leaf(val - m),
            SubTree(val, l, r) => SubTree(val - m, l, r),
        }
    }

    pub fn min(&self) -> u64 {
        use EventTree::*;
        match self {
            Leaf(val) => *val,
            SubTree(val, l, r) => val + l.min().min(r.min()),
        }
    }

    pub fn min_index(&self) -> (IdTree, u64) {
        use EventTree::*;
        match self {
            Leaf(val) => (IdTree::One, *val),
            SubTree(val, l, r) => {
                let (li, lv) = l.min_index();
                let (ri, rv) = r.min_index();

                match lv.cmp(&rv) {
                    Ordering::Less => (IdTree::subtree(li, IdTree::Zero), lv + val),
                    Ordering::Greater => (IdTree::subtree(IdTree::Zero, ri), rv + val),
                    Ordering::Equal => (IdTree::One, lv + val),
                }
            }
        }
    }

    pub fn max(&self) -> u64 {
        use EventTree::*;
        match self {
            Leaf(val) => *val,
            SubTree(val, l, r) => val + l.max().max(r.max()),
        }
    }

    fn fill(&self, id: &IdTree) -> Self {
        match (id, self) {
            (IdTree::Zero, e) => e.clone(),
            (IdTree::One, e) => EventTree::Leaf(e.max()),
            (_, n @ EventTree::Leaf(_)) => n.clone(),
            (IdTree::SubTree(il, ir), EventTree::SubTree(n, el, er)) => {
                let il: &IdTree = il;
                let ir: &IdTree = ir;
                match (il, ir) {
                    (&IdTree::One, ir) => {
                        let er = er.fill(ir);
                        EventTree::SubTree(
                            *n,
                            Box::new(EventTree::Leaf(el.max().max(er.min()))),
                            Box::new(er),
                        )
                        .norm()
                    }
                    (il, &IdTree::One) => {
                        let el = el.fill(il);
                        EventTree::SubTree(
                            *n,
                            Box::new(el.clone()),
                            Box::new(EventTree::Leaf(er.max().max(el.min()))),
                        )
                        .norm()
                    }
                    (il, ir) => {
                        EventTree::SubTree(*n, Box::new(el.fill(il)), Box::new(er.fill(ir))).norm()
                    }
                }
            }
        }
    }

    /// IdTree must be non-zero
    #[allow(non_snake_case)]
    fn grow(&self, id: &IdTree, N: u64) -> (Self, u64) {
        match (id, self) {
            (IdTree::One, EventTree::Leaf(val)) => (EventTree::Leaf(val + 1), 0),
            (_, EventTree::Leaf(val)) => {
                let (e, c) = EventTree::SubTree(
                    *val,
                    Box::new(EventTree::Leaf(0)),
                    Box::new(EventTree::Leaf(0)),
                )
                .grow(id, N);
                (e, c + N)
            }
            (IdTree::SubTree(il, ir), EventTree::SubTree(n, el, er)) => {
                let il: &IdTree = il;
                let ir: &IdTree = ir;
                match (il, ir) {
                    (&IdTree::Zero, ir) => {
                        let (er, c) = er.grow(ir, N);
                        (EventTree::SubTree(*n, el.clone(), Box::new(er)), c + 1)
                    }
                    (il, &IdTree::Zero) => {
                        let (el, c) = el.grow(il, N);
                        (EventTree::SubTree(*n, Box::new(el), er.clone()), c + 1)
                    }
                    (il, ir) => {
                        let (erg, cr) = er.grow(ir, N);
                        let (elg, cl) = el.grow(il, N);
                        if cl < cr {
                            (EventTree::SubTree(*n, Box::new(elg), er.clone()), cl + 1)
                        } else {
                            (EventTree::SubTree(*n, el.clone(), Box::new(erg)), cr + 1)
                        }
                    }
                }
            }
            _ => panic!("Failed precondition"),
        }
    }
}

impl Default for EventTree {
    fn default() -> Self {
        EventTree::Leaf(0)
    }
}

impl PartialOrd for EventTree {
    /// Only works if both EventTrees are normalized.
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        use EventTree::*;
        match (self, other) {
            (Leaf(a), Leaf(b)) => Some(a.cmp(b)),
            (Leaf(a), SubTree(b, l, r)) => {
                // TODO: Is there a way to avoid these clones? Ditto below.
                let l_cmp = Leaf(*a).partial_cmp(&l.clone().lift(*b))?;
                let r_cmp = Leaf(*a).partial_cmp(&r.clone().lift(*b))?;
                match (l_cmp, r_cmp) {
                    (Ordering::Greater, Ordering::Greater) => Some(Ordering::Greater),
                    (Ordering::Less, Ordering::Less) => Some(Ordering::Less),
                    (Ordering::Equal, x) | (x, Ordering::Equal) => Some(x),
                    (Ordering::Less, Ordering::Greater) | (Ordering::Greater, Ordering::Less) => {
                        None
                    }
                }
            }
            (SubTree(a, l, r), Leaf(b)) => {
                let l_cmp = l.clone().lift(*a).partial_cmp(&Leaf(*b))?;
                let r_cmp = r.clone().lift(*a).partial_cmp(&Leaf(*b))?;
                match (l_cmp, r_cmp) {
                    (Ordering::Greater, Ordering::Greater) => Some(Ordering::Greater),
                    (Ordering::Less, Ordering::Less) => Some(Ordering::Less),
                    (Ordering::Equal, x) | (x, Ordering::Equal) => Some(x),
                    (Ordering::Less, Ordering::Greater) | (Ordering::Greater, Ordering::Less) => {
                        None
                    }
                }
            }
            (SubTree(a, l0, r0), SubTree(b, l1, r1)) => {
                let l_cmp = l0.clone().lift(*a).partial_cmp(&l1.clone().lift(*b))?;
                let r_cmp = r0.clone().lift(*a).partial_cmp(&r1.clone().lift(*b))?;
                match (l_cmp, r_cmp) {
                    (Ordering::Greater, Ordering::Greater) => Some(Ordering::Greater),
                    (Ordering::Less, Ordering::Less) => Some(Ordering::Less),
                    (Ordering::Equal, x) | (x, Ordering::Equal) => Some(x),
                    (Ordering::Less, Ordering::Greater) | (Ordering::Greater, Ordering::Less) => {
                        None
                    }
                }
            }
        }
    }
}

impl std::fmt::Display for EventTree {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> Result<(), std::fmt::Error> {
        use EventTree::*;
        match self {
            Leaf(val) => write!(f, "{}", val),
            SubTree(val, l, r) => write!(f, "({}, {}, {})", val, l, r),
        }
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use proptest::prelude::*;
    use crate::id_tree::tests::arb_ideal_id;

    #[test]
    fn test_joins_1() {
        use EventTree::*;

        let e0 = SubTree(3, Box::new(Leaf(3)), Box::new(Leaf(0)));
        let e1 = SubTree(3, Box::new(Leaf(0)), Box::new(Leaf(4)));

        let e2 = e0.join(e1);
        assert_eq!(e2, SubTree(6, Box::new(Leaf(0)), Box::new(Leaf(1))));
    }

    #[test]
    fn test_joins_2() {
        use EventTree::*;

        let e0 = SubTree(3, Box::new(Leaf(3)), Box::new(Leaf(0)));
        let e1 = SubTree(0, Box::new(Leaf(0)), Box::new(Leaf(4)));

        let e2 = e0.join(e1);
        assert_eq!(e2, SubTree(4, Box::new(Leaf(2)), Box::new(Leaf(0))));
    }

    #[test]
    fn test_larger_leaf() {
        use EventTree::*;

        let e0 = SubTree(0, Box::new(Leaf(0)), Box::new(Leaf(1)));
        let e1 = Leaf(1);

        let e2 = e0.join(e1);
        assert_eq!(e2, Leaf(1));
    }

    #[test]
    fn test_ordering_1() {
        let e0 = EventTree::Leaf(3);
        let e1 = EventTree::SubTree(
            2,
            Box::new(EventTree::Leaf(1)),
            Box::new(EventTree::Leaf(0)),
        );

        assert!(e0 > e1);
        assert!(e1 < e0);
    }

    #[test]
    fn test_ordering_2() {
        let e0 = EventTree::SubTree(
            1,
            Box::new(EventTree::Leaf(3)),
            Box::new(EventTree::Leaf(0)),
        );
        let e1 = EventTree::SubTree(
            2,
            Box::new(EventTree::Leaf(1)),
            Box::new(EventTree::Leaf(4)),
        );

        assert!(e0 != e1);

        assert!(!(e0 > e1));
        assert!(!(e0 < e1));
        assert!(!(e0 >= e1));
        assert!(!(e0 <= e1));
        assert!(!(e1 > e0));
        assert!(!(e1 < e0));
        assert!(!(e1 >= e0));
        assert!(!(e1 <= e0));
    }

    #[test]
    fn test_ordering_equal_leaves() {
        let e0 = EventTree::Leaf(5);
        let e1 = EventTree::Leaf(5);

        assert_eq!(e0.partial_cmp(&e1), Some(Ordering::Equal));
        assert!(e0 == e1);
        assert!(e0 <= e1);
        assert!(e0 >= e1);
        assert!(!(e0 < e1));
        assert!(!(e0 > e1));
    }

    #[test]
    fn test_ordering_equal_subtrees() {
        let e0: EventTree = "(1, 2, 3)".parse().unwrap();
        let e1: EventTree = "(1, 2, 3)".parse().unwrap();

        assert_eq!(e0.partial_cmp(&e1), Some(Ordering::Equal));
        assert!(e0 == e1);
        assert!(e0 <= e1);
        assert!(e0 >= e1);
        assert!(!(e0 < e1));
        assert!(!(e0 > e1));
    }

    #[test]
    fn test_ordering_reflexive() {
        let e: EventTree = "(2, (0, 1, 0), 3)".parse().unwrap();

        assert_eq!(e.partial_cmp(&e), Some(Ordering::Equal));
        assert!(e <= e);
        assert!(e >= e);
    }

    #[test]
    fn test_ordering_leaf_less_than_subtree() {
        // Effective leaf values of the SubTree are 1+2=3 and 1+3=4, both above 2.
        let e0 = EventTree::Leaf(2);
        let e1: EventTree = "(1, 2, 3)".parse().unwrap();

        assert!(e0 < e1);
        assert!(e1 > e0);
        assert!(e0 <= e1);
        assert!(e1 >= e0);
    }

    #[test]
    fn test_ordering_leaf_greater_than_subtree() {
        // Effective leaf values of the SubTree are 1+2=3 and 1+3=4, both below 10.
        let e0 = EventTree::Leaf(10);
        let e1: EventTree = "(1, 2, 3)".parse().unwrap();

        assert!(e0 > e1);
        assert!(e1 < e0);
        assert!(e0 >= e1);
        assert!(e1 <= e0);
    }

    #[test]
    fn test_ordering_leaf_incomparable_with_subtree() {
        // Effective leaf values of the SubTree are 1+0=1 and 1+5=6, straddling 3.
        let e0 = EventTree::Leaf(3);
        let e1: EventTree = "(1, 0, 5)".parse().unwrap();

        assert_eq!(e0.partial_cmp(&e1), None);
        assert!(e0 != e1);
        assert!(!(e0 < e1));
        assert!(!(e0 > e1));
        assert!(!(e0 <= e1));
        assert!(!(e0 >= e1));
    }

    #[test]
    fn test_ordering_subtree_less_than_subtree() {
        let e0: EventTree = "(0, 1, 1)".parse().unwrap();
        let e1: EventTree = "(0, 3, 3)".parse().unwrap();

        assert!(e0 < e1);
        assert!(e1 > e0);
    }

    #[test]
    fn test_ordering_nested_subtrees() {
        let e0: EventTree = "(0, (0, 1, 0), 0)".parse().unwrap();
        let e1: EventTree = "(0, (0, 2, 0), 1)".parse().unwrap();

        assert!(e0 < e1);
        assert!(e1 > e0);
    }

    #[test]
    fn test_diff_1() {
        let e0 = EventTree::Leaf(5);
        let e1 = EventTree::subtree(4, EventTree::Leaf(2), EventTree::Leaf(0));

        let diff = e0.diff(&e1);
        assert_eq!(diff.to_string(), "(0, 0, 1)".to_string());
    }

    #[test]
    fn test_diff_2() {
        let e0 = EventTree::Leaf(5);
        let e1 = EventTree::subtree(4, EventTree::Leaf(2), EventTree::Leaf(0));

        let diff = e1.diff(&e0);
        assert_eq!(diff.to_string(), "(0, 1, 0)".to_string());
    }

    #[test]
    fn test_diff_none() {
        let e0 = EventTree::Leaf(5);
        let e1 = EventTree::subtree(4, EventTree::Leaf(1), EventTree::Leaf(1));

        let diff = e0.diff(&e1);
        assert_eq!(diff.to_string(), "0".to_string());
    }

    #[test]
    fn test_norm() {
        let e = EventTree::subtree(0, EventTree::Leaf(0), EventTree::Leaf(0));
        let e = e.norm();
        assert_eq!(e.to_string(), "0".to_string());
    }

    #[test]
    fn test_mask_0() {
        use EventTree::*;

        let e0 = EventTree::subtree(5, Leaf(1), Leaf(0));
        let e1 = EventTree::subtree(0, Leaf(0), Leaf(2));

        let e = e0.mask(&e1);
        assert_eq!(e.to_string(), "(0, 0, 5)");

        let e = e1.mask(&e0);
        assert_eq!(e.to_string(), "(0, 0, 2)");
    }

    #[test]
    fn test_mask_1() {
        use EventTree::*;

        let e0 = EventTree::subtree(0, Leaf(1), Leaf(0));
        let e1 = EventTree::subtree(0, Leaf(0), Leaf(2));

        let e = e0.mask(&e1);
        assert_eq!(e.to_string(), "0");

        let e = e1.mask(&e0);
        assert_eq!(e.to_string(), "0");
    }

    #[test]
    fn test_from_str_leaf() {
        let e: EventTree = "3".parse().unwrap();
        assert_eq!(e, EventTree::Leaf(3));
    }

    #[test]
    fn test_from_str_subtree() {
        let e: EventTree = "(1, 2, (3, 4, 5))".parse().unwrap();
        assert_eq!(
            e,
            EventTree::subtree(
                1,
                EventTree::Leaf(2),
                EventTree::subtree(3, EventTree::Leaf(4), EventTree::Leaf(5)),
            )
        );
    }

    #[test]
    fn test_from_str_invalid() {
        assert!("(1, 2, 3".parse::<EventTree>().is_err());
        assert!("".parse::<EventTree>().is_err());
        assert!("1, 2".parse::<EventTree>().is_err());
    }

    #[test]
    fn test_from_str_roundtrip() {
        let e = EventTree::subtree(
            6,
            EventTree::Leaf(0),
            EventTree::subtree(0, EventTree::Leaf(2), EventTree::Leaf(1)),
        )
        .norm();
        let s = e.to_string();
        let parsed: EventTree = s.parse().unwrap();
        assert_eq!(e, parsed);
    }

    #[test]
    fn test_mask_2() {
        use EventTree::*;

        let e0 = EventTree::subtree(2, Leaf(1), Leaf(0));
        let e1 = EventTree::subtree(1, Leaf(0), Leaf(2));

        let e = e0.mask(&e1);
        assert_eq!(e.to_string(), "(2, 1, 0)");

        let e = e1.mask(&e0);
        assert_eq!(e.to_string(), "(1, 0, 2)");
    }

    #[test]
    fn test_get_zero_id() {
        let e = EventTree::subtree(2, EventTree::Leaf(1), EventTree::Leaf(3));
        assert_eq!(e.get(&IdTree::zero()), EventTree::Leaf(0));
    }

    #[test]
    fn test_get_one_id() {
        let e = EventTree::subtree(2, EventTree::Leaf(1), EventTree::Leaf(3));
        assert_eq!(e.clone().get(&IdTree::one()), e);
    }

    #[test]
    fn test_get_leaf() {
        let e = EventTree::Leaf(5);

        let l = IdTree::subtree(IdTree::one(), IdTree::zero());
        assert_eq!(e.clone().get(&l).to_string(), "(0, 5, 0)");

        let r = IdTree::subtree(IdTree::zero(), IdTree::one());
        assert_eq!(e.clone().get(&r).to_string(), "(0, 0, 5)");

        let l2 = IdTree::subtree(
            IdTree::subtree(IdTree::one(), IdTree::zero()),
            IdTree::zero(),
        );
        assert_eq!(e.get(&l2).to_string(), "(0, (0, 5, 0), 0)");
    }

    #[test]
    fn test_get_subtree() {
        let e = EventTree::subtree(2, EventTree::Leaf(1), EventTree::Leaf(3));

        let l = IdTree::subtree(IdTree::one(), IdTree::zero());
        assert_eq!(e.clone().get(&l).to_string(), "(0, 3, 0)");

        let r = IdTree::subtree(IdTree::zero(), IdTree::one());
        assert_eq!(e.get(&r).to_string(), "(0, 0, 5)");
    }

    #[test]
    fn test_get_complicated_id() {
        let e = EventTree::subtree(
            0,
            EventTree::subtree(0, EventTree::Leaf(5), EventTree::Leaf(2)),
            EventTree::subtree(0, EventTree::Leaf(1), EventTree::Leaf(9)),
        );

        let id = IdTree::subtree(
            IdTree::subtree(IdTree::one(), IdTree::zero()),
            IdTree::subtree(IdTree::zero(), IdTree::one()),
        );

        assert_eq!(e.get(&id).to_string(), "(0, (0, 5, 0), (0, 0, 9))");
    }

    #[test]
    fn test_get_fragments_recombine_via_join() {
        let e = EventTree::subtree(3, EventTree::Leaf(2), EventTree::Leaf(0));

        let l = IdTree::subtree(IdTree::one(), IdTree::zero());
        let r = IdTree::subtree(IdTree::zero(), IdTree::one());

        let recombined = e.clone().get(&l).join(e.clone().get(&r));
        assert_eq!(recombined, e);
    }

    #[test]
    fn test_mask_out_1() {
        let e: EventTree = "(11, (2, 0, 13), 3)".parse().unwrap();
        let id: IdTree = "(1, (0, 1))".parse().unwrap();

        assert_eq!(e.mask_out(&id).to_string(), "(0, 0, (0, 14, 0))");
    }

    #[test]
    fn test_contains_recurses_into_subtree_ids() {
        // Events live only on the left, so only left-owning ids are contained.
        let e: EventTree = "(0, 2, 0)".parse().unwrap();

        let l = IdTree::subtree(IdTree::one(), IdTree::zero());
        let r = IdTree::subtree(IdTree::zero(), IdTree::one());

        assert!(e.contains(&l));
        assert!(!e.contains(&r));
        assert!(e.contains(&IdTree::one()));
        assert!(!e.contains(&IdTree::zero()));

        // Deeper ids resolve against the matching side of the tree.
        let e: EventTree = "(0, (0, 0, 1), 0)".parse().unwrap();
        let ll = IdTree::subtree(
            IdTree::subtree(IdTree::one(), IdTree::zero()),
            IdTree::zero(),
        );
        let lr = IdTree::subtree(
            IdTree::subtree(IdTree::zero(), IdTree::one()),
            IdTree::zero(),
        );
        assert!(!e.contains(&ll));
        assert!(e.contains(&lr));
    }

    #[test]
    fn test_contains_nonzero_root_covers_every_id() {
        // A non-zero root lifts every leaf, so any non-empty id owns events.
        let e: EventTree = "(1, 0, 0)".parse().unwrap();
        assert!(e.contains(&IdTree::subtree(IdTree::one(), IdTree::zero())));
        assert!(e.contains(&IdTree::subtree(IdTree::zero(), IdTree::one())));
        assert!(!e.contains(&IdTree::zero()));
    }

    #[test]
    fn test_contains_rejects_non_normalized_empty_ids() {
        // `(0, 0)` and friends own nothing, just like a bare `0`.
        let empty = IdTree::subtree(
            IdTree::subtree(IdTree::zero(), IdTree::zero()),
            IdTree::zero(),
        )
        .norm();

        assert!(!EventTree::Leaf(2).contains(&empty));
        assert!(!EventTree::subtree(1, EventTree::Leaf(0), EventTree::Leaf(3)).contains(&empty));
        assert!(!EventTree::subtree(0, EventTree::Leaf(0), EventTree::Leaf(3)).contains(&empty));
    }

    #[test]
    #[should_panic]
    fn test_event_with_zero_id_panics() {
        // Used to hit `unreachable!()` deep inside `grow`.
        let _ = EventTree::Leaf(0).event(&IdTree::zero());
    }

    #[test]
    fn test_eq_still_separates_different_events() {
        let a = EventTree::Leaf(3);
        let b = EventTree::subtree(0, EventTree::Leaf(3), EventTree::Leaf(4));

        assert_ne!(a, b);
        assert_eq!(a.partial_cmp(&b), Some(Ordering::Less));
    }

    #[test]
    fn test_fill_0() {
        let e: EventTree = "(3, 0, 2)".parse().unwrap();
        let id: IdTree = "(1, 0)".parse().unwrap();
        assert_eq!(e.fill(&id).to_string(), "5");
    }

    #[test]
    fn test_fill_1() {
        let e: EventTree = "(3, (0, 0, 3), 2)".parse().unwrap();
        let id: IdTree = "(1, 0)".parse().unwrap();
        assert_eq!(e.fill(&id).to_string(), "(5, 1, 0)");
    }

    #[test]
    fn test_fill_2() {
        let e: EventTree = "(3, (0, 0, 3), 2)".parse().unwrap();
        let id: IdTree = "((0, 1), 0)".parse().unwrap();
        assert_eq!(e.fill(&id).to_string(), "(3, (0, 0, 3), 2)");
    }

    /// Asserts `e` is in the paper's normal form.
    ///
    /// `norm` is idempotent and canonical, so a tree is already normalized
    /// exactly when normalizing it is a no-op. Normal form is what makes the
    /// derived `PartialEq`/`Hash` on `EventTree` mean "same set of events":
    /// outside it, one event history has many representations.
    fn assert_normalized(e: &EventTree, what: &str) {
        assert_eq!(
            e.norm(),
            *e,
            "{what} returned {e}, which is not in normal form (should be {})",
            e.norm()
        );
    }

    // -------------------------------------------------------------------
    // `mask_out` does not normalize its SubTree/SubTree result
    //
    // Every other arm of `mask_out` ends in `.norm()`, and so does every arm
    // of its siblings `get`, `mask` and `diff`. The `(SubTree, SubTree)` arm
    // does not, so any `mask_out` that recurses through a SubTree id can
    // return a denormalized tree.
    // -------------------------------------------------------------------

    #[test]
    fn test_mask_out_result_is_normalized() {
        // The single event lives on the left, and is exactly what gets masked
        // out, so the result is the empty history: `0`.
        let e: EventTree = "(0, 0, 1)".parse().unwrap();
        let id: IdTree = "(0, 1)".parse().unwrap();

        let masked = e.mask_out(&id);
        assert_normalized(&masked, "mask_out");
        assert_eq!(masked.to_string(), "0");
        assert_eq!(masked, EventTree::Leaf(0));
    }

    #[test]
    fn test_mask_out_result_is_normalized_nested() {
        // Both events are masked out, so this is also the empty history.
        let e: EventTree = "(0, (0, 0, 1), (0, 0, 1))".parse().unwrap();
        let id: IdTree = "((0, 1), (0, 1))".parse().unwrap();

        let masked = e.mask_out(&id);
        assert_normalized(&masked, "mask_out");
        assert_eq!(masked, EventTree::Leaf(0));
    }

    #[test]
    fn test_mask_out_result_is_normalized_partial() {
        // Here events do survive, so the bug is not just "zero prints wrong":
        // the surviving `2` is left sitting under a redundant level of nesting.
        let e: EventTree = "(0, (0, 0, 1), (0, 0, 2))".parse().unwrap();
        let id: IdTree = "((0, 1), 0)".parse().unwrap();

        let masked = e.mask_out(&id);
        assert_normalized(&masked, "mask_out");
        assert_eq!(masked.to_string(), "(0, 0, (0, 0, 2))");
    }

    #[test]
    fn test_mask_out_result_survives_display_roundtrip() {
        // `FromStr` normalizes, so a denormalized result does not round-trip:
        // serializing and reparsing a timestamp silently changes it.
        let e: EventTree = "(0, 0, 1)".parse().unwrap();
        let id: IdTree = "(0, 1)".parse().unwrap();

        let masked = e.mask_out(&id);
        let reparsed: EventTree = masked.to_string().parse().unwrap();
        assert_eq!(masked, reparsed);
    }

    #[test]
    fn test_mask_out_result_hashes_as_its_own_value() {
        // `EventTree` derives `Hash` and `Eq`, so it is usable as a map key.
        // A denormalized result hashes differently from the same history in
        // normal form, so lookups miss.
        use std::collections::hash_map::DefaultHasher;
        use std::hash::{Hash, Hasher};

        fn hash(e: &EventTree) -> u64 {
            let mut h = DefaultHasher::new();
            e.hash(&mut h);
            h.finish()
        }

        let e: EventTree = "(0, 0, 1)".parse().unwrap();
        let id: IdTree = "(0, 1)".parse().unwrap();
        let masked = e.mask_out(&id);

        assert_eq!(hash(&masked), hash(&EventTree::Leaf(0)));
    }

    #[test]
    fn test_mask_out_then_join_is_recoverable_by_eq() {
        // `get`/`mask_out` split a timestamp into two halves that rejoin to the
        // original. Comparing a `mask_out` half against a freshly built tree
        // for equality should work; it does not, because only one side is
        // normalized.
        let e: EventTree = "(0, (0, 0, 1), (0, 0, 2))".parse().unwrap();
        let id: IdTree = "((0, 1), 0)".parse().unwrap();

        let kept = e.clone().get(&id);
        let dropped = e.clone().mask_out(&id);

        // Both halves describe the same history whichever way it is computed.
        assert_eq!(dropped, e.clone().diff(&kept));
    }

    #[test]
    fn test_partial_ord_consistent_with_eq_for_mask_out_result() {
        // The two bugs compose: a public-API call produces a value that
        // compares `Some(Equal)` to `Leaf(0)` while also being `!=` it, so
        // `a <= b && b <= a && a != b` all hold at once.
        let e: EventTree = "(0, 0, 1)".parse().unwrap();
        let id: IdTree = "(0, 1)".parse().unwrap();
        let masked = e.mask_out(&id);
        let empty = EventTree::Leaf(0);

        assert_eq!(
            masked.partial_cmp(&empty) == Some(Ordering::Equal),
            masked == empty,
            "partial_cmp says {:?} but == says {} for {masked} vs {empty}",
            masked.partial_cmp(&empty),
            masked == empty
        );
    }

    // -------------------------------------------------------------------
    // `grow`'s unstated precondition
    //
    // `grow` is a partial function, exactly as in the paper: it has no case
    // for `(One, SubTree)` or for a `Zero` id, and it does not normalize. That
    // is sound only because `event` calls it just when `fill(id, e) == e`,
    // which forces every `One` in the id to sit over a `Leaf` of the event
    // tree. Hand-built inputs that look perfectly well-formed -- normalized
    // id, normalized event tree -- can still sit outside it, so the
    // precondition is worth pinning down rather than leaving implicit.
    // -------------------------------------------------------------------

    #[test]
    fn test_grow_precondition_holds_wherever_event_calls_it() {
        // Each of these pairs reaches `unreachable!()` or a denormalized
        // result if handed straight to `grow`, and each is also outside
        // `grow`'s domain: `fill` changes the tree, so `event` returns the
        // filled tree and never calls `grow` at all.
        let cases: &[(&str, &str, &str)] = &[
            // (event tree, id, expected `event` result)
            ("(0, 0, 1)", "(1, 0)", "1"),
            ("(0, 0, 1)", "1", "1"),
            ("(0, (0, 0, 1), (0, 0, 1))", "((1, 0), 1)", "1"),
        ];

        for (es, is, expected) in cases {
            let e: EventTree = es.parse().unwrap();
            let id: IdTree = is.parse().unwrap();

            assert_ne!(
                e.fill(&id),
                e,
                "grow's precondition fill(id, e) == e unexpectedly holds for \
                 e={es} id={is}; grow is partial on this input"
            );
            let got = e.clone().event(&id);
            assert_eq!(got.to_string(), *expected, "event({es}, {is})");
            assert_normalized(&got, "event");
            assert!(got > e, "event({es}, {is}) = {got} did not add an event");
        }
    }

    #[test]
    fn test_event_result_is_normalized_when_grow_is_used() {
        // The complementary case: inputs where `fill` is a no-op, so `event`
        // really does go through `grow`. `grow` does not normalize, so this is
        // what actually protects `event`'s output.
        let ids = IdTree::one().fork_many(4);
        for id in &ids {
            let mut e = EventTree::new();
            for _ in 0..6 {
                let next = e.clone().event(id);
                assert_normalized(&next, "event");
                assert!(next > e, "event({e}, {id}) = {next} did not grow");
                e = next;
            }
        }
    }

    #[test]
    fn test_etree_regression_1() {
        let id: IdTree = "((0, (((0, (1, 0)), 0), 0)), 0)".parse().unwrap();
        let ts0: EventTree = "(5, (3, (0, (1, (0, (0, 1, 0), 3), 0), 0), (2, (0, (0, 0, (2, (0, 0, 1), 0)), 0), 1)), 0)".parse().unwrap();
        let ts1: EventTree =
            "(5, (3, (0, (1, (0, (0, 1, 0), 3), 0), 0), (2, (0, (0, 0, (2, 1, 0)), 0), 1)), 0)"
                .parse()
                .unwrap();

        let ts = ts0.event(&id);
        assert!(ts.get_exact(&id).is_some());
        assert!(ts1.get_exact(&id).is_some());
    }

    #[test]
    fn test_etree_regression_2() {
        let id: IdTree = "((0, (((0, (1, 0)), 0), 0)), 0) ".parse().unwrap();
        let ts0: EventTree =
            "(5, (3, (0, (1, (0, (0, 1, 0), 3), 0), 0), (2, (0, (0, 0, (2, 1, 0)), 0), 1)), 0)"
                .parse()
                .unwrap();

        let ts = ts0.event(&id);
        assert!(ts.get_exact(&id).is_some());
    }

    #[test]
    fn test_etree_regression_3() {
        let ts0: EventTree = "(5, (3, (0, (1, (0, (0, 1, 0), 3), 0), 0), (2, (0, (0, 0, (2, (0, 0, 1), 0)), 1), 3)), 0)".parse().unwrap();
        let ts1: EventTree =
            "(5, (3, (0, (1, (0, (0, 1, 0), 3), 0), 0), (2, (0, (0, 0, (2, 1, 0)), 0), 1)), 0)"
                .parse()
                .unwrap();

        let diff = ts1.clone().diff(&ts0);

        assert_eq!(
            diff.to_string(),
            "(0, (0, 0, (0, (0, (0, 0, (0, (0, 1, 0), 0)), 0), 0)), 0)"
        );
    }

    pub fn arb_event_tree_with_value(max_value: u64) -> impl Strategy<Value = EventTree> {
        let leaf = (0..max_value).prop_map(EventTree::Leaf);

        leaf.prop_recursive(8, 256, 10, move |inner| {
            (0..max_value, inner.clone(), inner).prop_map(|(v, l, r)| EventTree::subtree(v, l, r))
        })
    }

    pub fn arb_event_tree() -> impl Strategy<Value = EventTree> {
        arb_event_tree_with_value(10_000)
    }

    proptest! {
        #[test]
        fn test_transpose(e in arb_event_tree(), i in arb_ideal_id(), lift in 0..10_000u64) {
            let e_s = e.clone().lift(lift).to_string();
            let empty_e = EventTree::new();
            let i_s = empty_e.event(&i).to_string();
            let t_s = i_s.replace('1', &e_s);

            let t = e.transpose(&i, lift);

            assert_eq!(t.to_string(), t_s);
        }
    }

    proptest! {
        #[test]
        fn test_transpose_lift(e in arb_event_tree(), i in arb_ideal_id()) {
            let e_s = e.to_string();

            let empty_e = EventTree::new();
            let i_s = empty_e.event(&i).to_string();
            let t_s = i_s.replace('1', &e_s);

            let t = e.transpose(&i, 0);

            assert_eq!(t.to_string(), t_s);
        }
    }
}
