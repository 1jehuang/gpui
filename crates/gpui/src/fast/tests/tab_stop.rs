use crate::{FocusHandle, FocusMap, TabStopMap, tab_stop as baseline};
use std::{hint::black_box, sync::Arc, time::Instant};

#[test]
fn replay_split_group_and_duplicate_after_query() {
    let focus = Arc::new(FocusMap::default());
    let a = FocusHandle::new(&focus).tab_stop(true).tab_index(2);
    let b = FocusHandle::new(&focus).tab_stop(true).tab_index(1);
    let mut src = TabStopMap::default();
    src.begin_group(3);
    src.insert(&b);
    src.end_group();
    let mut dst = TabStopMap::default();
    dst.insert(&a);
    dst.replay(&src.insertion_history[..1]);
    assert_eq!(dst.prev(None), Some(a.clone()));
    dst.replay(&src.insertion_history[1..]);
    assert_eq!(dst.next(Some(&a.id)), Some(b.clone()));
    dst.insert(&a.clone().tab_stop(false).tab_index(4));
    assert_eq!(dst.tab_stop_count(), 1);
    assert_eq!(dst.prev(Some(&a.id)), Some(b));
    assert_eq!(dst.next(Some(&a.id)), Some(a));
    dst.clear();
    assert_eq!(dst.next(None), None);
}

#[test]
fn stale_handle_refreshes_only_on_replay() {
    let focus = Arc::new(FocusMap::default());
    let a = FocusHandle::new(&focus).tab_stop(true);
    let _updated = a.clone().tab_stop(false);
    let mut frame = TabStopMap::default();
    frame.insert(&a);
    assert_eq!(frame.tab_stop_count(), 1);
    assert_eq!(frame.next(None), Some(a));
    let mut replay = TabStopMap::default();
    replay.replay(&frame.insertion_history);
    assert_eq!(replay.tab_stop_count(), 0);
    assert_eq!(replay.next(None), None);
}

#[test]
#[ignore = "CPU microbenchmark"]
fn compare_construction() {
    let focus = Arc::new(FocusMap::default());
    let handles: Vec<_> = (0..100)
        .map(|i| {
            FocusHandle::new(&focus)
                .tab_stop(i % 4 != 0)
                .tab_index(i % 7)
        })
        .collect();
    macro_rules! sample {
        ($ty:ty) => {{
            let mut map = <$ty>::default();
            let start = Instant::now();
            for _ in 0..1000 {
                map.clear();
                for h in &handles {
                    map.insert(h);
                }
                black_box(&map);
            }
            start.elapsed().as_nanos() / 1000
        }};
    }
    for _ in 0..5 {
        eprintln!(
            "ns/100 registrations: original={} lazy={}",
            sample!(baseline::TabStopMap),
            sample!(TabStopMap)
        );
    }
}
