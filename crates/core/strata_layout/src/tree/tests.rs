use super::IntrinsicCacheCell;
use crate::intrinsic::MinMaxSizes;

    #[test]
    fn intrinsic_cache_holds_none_and_three_distinct_widths_without_thrashing() {
        let cell = IntrinsicCacheCell::empty();
        let s0 = MinMaxSizes::new(10.0, 20.0);
        let s1 = MinMaxSizes::new(30.0, 40.0);
        let s2 = MinMaxSizes::new(50.0, 60.0);
        let s3 = MinMaxSizes::new(70.0, 80.0);

        cell.set(None, s0);
        cell.set(Some(100.0), s1);
        cell.set(Some(200.0), s2);
        cell.set(Some(300.0), s3);

        assert_eq!(cell.get(None), Some(s0));
        assert_eq!(cell.get(Some(100.0)), Some(s1));
        assert_eq!(cell.get(Some(200.0)), Some(s2));
        assert_eq!(cell.get(Some(300.0)), Some(s3));

        // 4th distinct width evicts oldest slot (100.0) while preserving None and other two widths.
        let s4 = MinMaxSizes::new(90.0, 100.0);
        cell.set(Some(400.0), s4);
        assert_eq!(cell.get(None), Some(s0));
        assert_eq!(cell.get(Some(100.0)), None);
        assert_eq!(cell.get(Some(200.0)), Some(s2));
        assert_eq!(cell.get(Some(300.0)), Some(s3));
        assert_eq!(cell.get(Some(400.0)), Some(s4));

        cell.clear();
        assert_eq!(cell.get(None), None);
        assert_eq!(cell.get(Some(400.0)), None);
    }
