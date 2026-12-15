use crate::EventTree;
use std::collections::VecDeque;

#[cfg(feature = "parse")]
pub mod parser;

#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum IdTree {
    Zero,
    #[default]
    One,
    SubTree(Box<IdTree>, Box<IdTree>),
}

impl IdTree {
    /// Initial tree is the full interval (1)
    pub fn one() -> Self {
        Self::default()
    }

    /// Initial tree is the empty interval (0)
    pub fn zero() -> Self {
        Self::Zero
    }

    /// Does not automatically call `norm`. Must be done manually.
    pub fn subtree(left: IdTree, right: IdTree) -> Self {
        Self::SubTree(Box::new(left), Box::new(right))
    }

    /// Consumes to create id_left and id_right
    pub fn fork(self) -> (Self, Self) {
        use IdTree::*;
        match self {
            Zero => (Zero, Zero),
            One => (
                SubTree(Box::new(One), Box::new(Zero)),
                SubTree(Box::new(Zero), Box::new(One)),
            ),
            SubTree(a, b) if a.is_zero() => {
                let (a, b) = b.fork();
                (
                    SubTree(Box::new(Zero), Box::new(a)),
                    SubTree(Box::new(Zero), Box::new(b)),
                )
            }
            SubTree(a, b) if b.is_zero() => {
                let (a, b) = a.fork();
                (
                    SubTree(Box::new(a), Box::new(Zero)),
                    SubTree(Box::new(b), Box::new(Zero)),
                )
            }
            SubTree(a, b) => (SubTree(a, Box::new(Zero)), SubTree(Box::new(Zero), b)),
        }
    }

    /// Consumes to create many Ids
    pub fn fork_many(self, count: usize) -> Vec<Self> {
        // TODO: Use a type for this
        assert!(count > 0, "IdTree::fork_many count must be greater than 0");

        if count == 1 {
            return vec![self];
        }

        // TODO: There is certainly a more efficient method than this, but this definitely works and
        // keeps it somewhat balanced.
        let mut ids = VecDeque::new();
        let (l, r) = self.fork();
        ids.push_back(l);
        ids.push_back(r);

        while ids.len() < count {
            let f = ids
                .pop_front()
                .expect("Bug in this algorithm; VecDeque should never be empty");
            let (l, r) = f.fork();
            ids.push_back(l);
            ids.push_back(r);
        }

        ids.into()
    }

    /// Consumes to merge two ids
    pub fn join(self, other: Self) -> Self {
        use IdTree::*;
        match (self, other) {
            (Zero, b) => b,
            (a, Zero) => a,
            (One, _) | (_, One) => One,
            (SubTree(l0, r0), SubTree(l1, r1)) => {
                let l = l0.join(*l1).norm();
                let r = r0.join(*r1).norm();
                SubTree(Box::new(l), Box::new(r)).norm()
            }
        }
    }

    pub fn norm(self) -> Self {
        use IdTree::*;
        match self {
            SubTree(l, r) => {
                let l = l.norm();
                let r = r.norm();

                match (&l, &r) {
                    (&Zero, &Zero) => return Zero,
                    (&One, &One) => return One,
                    _ => {}
                }

                SubTree(Box::new(l), Box::new(r))
            }
            _ => self.clone(),
        }
    }

    pub fn is_zero(&self) -> bool {
        matches!(self, IdTree::Zero)
    }

    pub fn contains(&self, other: &IdTree) -> bool {
        use IdTree::*;
        match (self, other) {
            (_, Zero) => true,
            (Zero, _) => false,
            (One, _) => true,
            (_, One) => false,
            (SubTree(l0, r0), SubTree(l1, r1)) => l0.contains(l1) && r0.contains(r1),
        }
    }

    pub fn overlaps(&self, other: &IdTree) -> bool {
        use IdTree::*;
        match (self, other) {
            (_, Zero) => false,
            (Zero, _) => false,
            (One, _) => true,
            (_, One) => true,
            (SubTree(l0, r0), SubTree(l1, r1)) => l0.overlaps(l1) || r0.overlaps(r1),
        }
    }

    pub fn set_value(&self, value: u64) -> EventTree {
        use IdTree::*;
        match self {
            Zero => EventTree::Leaf(0),
            One => EventTree::Leaf(value),
            SubTree(l, r) => EventTree::subtree(0, l.set_value(value), r.set_value(value)).norm(),
        }
    }

    pub fn is_ideal(&self) -> bool {
        let (contains_one, contains_more) = self.is_ideal_inner();

        contains_one && !contains_more
    }

    // -> (Contains a One; Contains more than one One)
    pub fn is_ideal_inner(&self) -> (bool, bool) {
        use IdTree::*;
        match self {
            Zero => (false, false),
            One => (true, false),
            SubTree(l, r) => {
                let (l1, lm) = l.is_ideal_inner();
                let (r1, rm) = r.is_ideal_inner();
                match (l1, r1) {
                    (true, true) => (true, true),
                    (true, false) | (false, true) => (true, lm || rm),
                    (false, false) => (false, lm || rm),
                }
            }
        }
    }

    pub fn transpose(&self, offset: &IdTree) -> Self {
        use IdTree::*;
        match (self, offset) {
            (s, One) => s.clone(),
            (_s, Zero) => Zero,
            (s, SubTree(l, r)) => IdTree::subtree(s.transpose(l), s.transpose(r)),
        }
    }
}

impl std::fmt::Display for IdTree {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> Result<(), std::fmt::Error> {
        use IdTree::*;
        match self {
            Zero => write!(f, "0"),
            One => write!(f, "1"),
            SubTree(l, r) => write!(f, "({}, {})", l, r),
        }
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use proptest::prelude::*;

    #[test]
    fn test_fork_1() {
        let i = IdTree::one();
        let (il, ir) = i.fork();
        let (irl, irr) = ir.fork();
        let (ill, ilr) = il.fork();

        assert_eq!(&irl.to_string(), "(0, (1, 0))");
        assert_eq!(&irr.to_string(), "(0, (0, 1))");
        assert_eq!(&ill.to_string(), "((1, 0), 0)");
        assert_eq!(&ilr.to_string(), "((0, 1), 0)");
    }

    #[test]
    fn test_fork_2() {
        let i = IdTree::subtree(
            IdTree::subtree(IdTree::one(), IdTree::zero()),
            IdTree::subtree(IdTree::zero(), IdTree::one()),
        );

        let (il, ir) = i.fork();

        assert_eq!(&il.to_string(), "((1, 0), 0)");
        assert_eq!(&ir.to_string(), "(0, (0, 1))");
    }

    #[test]
    fn test_fork_join() {
        let i0 = IdTree::one();
        let (i0, i1) = i0.fork();
        let (_i1, i2) = i1.fork();
        let i0 = i0.join(i2);

        assert_eq!(&i0.to_string(), "(1, (0, 1))");
    }

    #[test]
    fn test_fork_multi_1() {
        let i = IdTree::one();

        let ids = i.fork_many(5);

        assert_eq!(&ids[0].to_string(), "((0, 1), 0)");
        assert_eq!(&ids[1].to_string(), "(0, (1, 0))");
        assert_eq!(&ids[2].to_string(), "(0, (0, 1))");
        assert_eq!(&ids[3].to_string(), "(((1, 0), 0), 0)");
        assert_eq!(&ids[4].to_string(), "(((0, 1), 0), 0)");
    }

    #[test]
    fn test_contains() {
        let one = IdTree::one();
        let zero = IdTree::zero();
        let (l, r) = one.clone().fork();

        // Every id contains the empty id; the empty id contains only itself.
        assert!(one.contains(&zero));
        assert!(l.contains(&zero));
        assert!(zero.contains(&zero));
        assert!(!zero.contains(&one));
        assert!(!zero.contains(&l));

        // Containment is reflexive, and the full id contains everything.
        assert!(one.contains(&one));
        assert!(l.contains(&l));
        assert!(one.contains(&l));
        assert!(one.contains(&r));
        assert!(!l.contains(&one));

        // Siblings from a fork contain neither each other nor the parent.
        assert!(!l.contains(&r));
        assert!(!r.contains(&l));

        let (ll, lr) = l.clone().fork();
        assert!(l.contains(&ll));
        assert!(l.contains(&lr));
        assert!(!ll.contains(&lr));
        assert!(!r.contains(&ll));

        // A join contains both of its parts, but nothing more.
        let joined = ll.clone().join(r.clone());
        assert!(joined.contains(&ll));
        assert!(joined.contains(&r));
        assert!(!joined.contains(&lr));
    }

    #[test]
    fn test_overlaps() {
        let one = IdTree::one();
        let zero = IdTree::zero();
        let (l, r) = one.clone().fork();

        // Nothing overlaps the empty id.
        assert!(!one.overlaps(&zero));
        assert!(!zero.overlaps(&one));
        assert!(!zero.overlaps(&zero));
        assert!(!l.overlaps(&zero));

        // Overlap is reflexive on non-empty ids, and the full id overlaps them all.
        assert!(one.overlaps(&one));
        assert!(l.overlaps(&l));
        assert!(one.overlaps(&l));
        assert!(l.overlaps(&one));

        // Forking produces disjoint ids.
        assert!(!l.overlaps(&r));
        assert!(!r.overlaps(&l));

        let (ll, lr) = l.clone().fork();
        assert!(!ll.overlaps(&lr));
        assert!(!ll.overlaps(&r));
        assert!(!r.overlaps(&ll));

        // Containment implies overlap.
        assert!(l.overlaps(&ll));
        assert!(ll.overlaps(&l));

        // Rejoining the halves recovers the overlap with each of them.
        let joined = ll.clone().join(r.clone());
        assert!(joined.overlaps(&ll));
        assert!(joined.overlaps(&r));
        assert!(!joined.overlaps(&lr));
    }

    #[test]
    fn test_fork_multi_2() {
        let i = IdTree::one();

        let ids = i.clone().fork_many(1);
        assert_eq!(&ids[0].to_string(), "1");

        let ids = i.fork_many(2);
        assert_eq!(&ids[0].to_string(), "(1, 0)");
        assert_eq!(&ids[1].to_string(), "(0, 1)");
    }

    #[test]
    fn test_transpose() {
        let i0: IdTree = "(0, (0, (1, 0)))".parse().unwrap();
        let i1: IdTree = "((1, 0), 0)".parse().unwrap();

        let i1p = i1.transpose(&i0);

        assert_eq!(i1p.to_string(), "(0, (0, (((1, 0), 0), 0)))");
    }

    pub fn arb_id() -> impl Strategy<Value = IdTree> {
        let leaf = prop_oneof![Just(IdTree::Zero), Just(IdTree::One),];

        leaf.prop_recursive(8, 256, 10, |inner| {
            prop_oneof![(inner.clone(), inner).prop_map(|(l, r)| IdTree::subtree(l, r).norm())]
        })
    }

    proptest! {
        #[test]
        fn test_is_ideal(id in arb_id()) {
            let ones_count = id.to_string().split('1').count() - 1;
            if id.is_ideal() {
                assert_eq!(ones_count, 1);
            } else {
                assert_ne!(ones_count, 1);
            }
        }
    }

    pub fn arb_ideal_id() -> impl Strategy<Value = IdTree> {
        arb_id().prop_filter("one One", |id| id.is_ideal())
    }

    proptest! {
        #[test]
        fn really_test_transpose(a in arb_ideal_id(), b in arb_ideal_id()) {
            let a_s = a.to_string();
            let b_s = b.to_string();
            let t_s = b_s.replace('1', &a_s);
            let t = a.transpose(&b);

            assert_eq!(t.to_string(), t_s);
        }
    }

    pub fn assert_proper_fork(start: &IdTree, pieces: &[IdTree]) {
            for id in pieces.iter() {
                assert!(start.contains(&id));

                // TODO: Efficiency
                for other_id in pieces.iter().filter(|o| id != *o) {
                    assert!(!id.overlaps(&other_id));
                }
            }

            let joined = pieces.iter().cloned().reduce(|acc, id| acc.join(id)).unwrap();
            assert_eq!(start, &joined);
    }

    proptest! {
        #[test]
        fn really_test_forking_0(a in arb_ideal_id(), splits in 1..20usize) {
            let start = a.clone();
            let mut forked_ids = a.fork_many(splits);

            assert_proper_fork(&start, &forked_ids);
            /*
            for id in forked_ids.iter() {
                assert!(start.contains(&id));

                for other_id in forked_ids.iter().filter(|o| id != *o) {
                    assert!(!id.overlaps(&other_id));
                }
            }

            let joined = forked_ids.drain(..).reduce(|acc, id| acc.join(id)).unwrap();

            assert_eq!(start, joined);
            */
        }
    }
}
