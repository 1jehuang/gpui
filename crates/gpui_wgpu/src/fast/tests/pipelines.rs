use crate::fast::pipelines::{Job, bounded_workers, default_workers, run_jobs};
use std::sync::{
    Barrier, Mutex,
    atomic::{AtomicUsize, Ordering},
};

#[test]
fn default_parallelism_is_limited_to_linux_vulkan() {
    assert_eq!(
        default_workers(wgpu::Backend::Vulkan),
        if cfg!(target_os = "linux") { 4 } else { 1 }
    );
    for backend in [
        wgpu::Backend::Gl,
        wgpu::Backend::Metal,
        wgpu::Backend::Dx12,
        wgpu::Backend::BrowserWebGpu,
    ] {
        assert_eq!(default_workers(backend), 1);
    }
}

#[test]
fn worker_limit_respects_available_parallelism_and_override() {
    assert_eq!(bounded_workers(32, 32), 4);
    assert_eq!(bounded_workers(2, 4), 2);
    assert_eq!(bounded_workers(32, 1), 1);
    assert_eq!(bounded_workers(0, 0), 1);
}

#[test]
fn serial_jobs_preserve_order_and_optional_results() {
    let order = Mutex::new(Vec::new());
    let jobs = std::array::from_fn::<_, 9, _>(|index| {
        let order = &order;
        move || {
            order.lock().unwrap().push(index);
            (index != 6).then_some(index)
        }
    });
    let refs: [&Job<'_, Option<usize>>; 9] = std::array::from_fn(|index| &jobs[index] as _);
    assert_eq!(
        run_jobs(&refs, 1),
        std::array::from_fn(|index| (index != 6).then_some(index))
    );
    assert_eq!(*order.lock().unwrap(), (0..9).collect::<Vec<_>>());
}

#[test]
fn parallel_jobs_run_once_keep_result_order_and_obey_bound() {
    let active = AtomicUsize::new(0);
    let peak = AtomicUsize::new(0);
    let calls: [AtomicUsize; 9] = std::array::from_fn(|_| AtomicUsize::new(0));
    let barrier = Barrier::new(4);
    let jobs = std::array::from_fn::<_, 9, _>(|index| {
        let (active, peak, calls, barrier) = (&active, &peak, &calls, &barrier);
        move || {
            calls[index].fetch_add(1, Ordering::SeqCst);
            let count = active.fetch_add(1, Ordering::SeqCst) + 1;
            peak.fetch_max(count, Ordering::SeqCst);
            // The first four cannot finish until all four workers are active.
            if index < 4 {
                barrier.wait();
            }
            active.fetch_sub(1, Ordering::SeqCst);
            index
        }
    });
    let refs: [&Job<'_, usize>; 9] = std::array::from_fn(|index| &jobs[index] as _);
    assert_eq!(run_jobs(&refs, 64), std::array::from_fn(|index| index));
    assert_eq!(peak.load(Ordering::SeqCst), 4);
    assert!(calls.iter().all(|count| count.load(Ordering::SeqCst) == 1));
}

#[test]
fn empty_and_single_job_do_not_spawn_workers() {
    let empty: [&Job<'_, usize>; 0] = [];
    assert!(run_jobs(&empty, 4).is_empty());
    let thread = std::thread::current().id();
    let job = || std::thread::current().id();
    assert_eq!(run_jobs(&[&job], 4), [thread]);
}

#[test]
#[should_panic]
fn scoped_worker_panics_are_propagated() {
    let panic = || -> usize { panic!("test pipeline failure") };
    run_jobs(&[&panic, &panic], 2);
}
