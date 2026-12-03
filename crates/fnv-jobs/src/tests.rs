use super::*;
use std::sync::mpsc;
use std::time::Duration;

#[test]
fn returns_results() {
    let js = JobSystem::new(4);
    let handles: Vec<_> = (0..100)
        .map(|i| js.submit(Priority::Normal, move || i * 2))
        .collect();
    let sum: i32 = handles.into_iter().map(|h| h.wait().unwrap()).sum();
    assert_eq!(sum, (0..100).map(|i| i * 2).sum());
    assert_eq!(js.stats().completed, 100);
}

#[test]
fn higher_priorities_run_first() {
    let js = JobSystem::new(1);
    // Hold the single worker so everything else queues up behind it.
    let (release, gate) = mpsc::channel::<()>();
    let blocker = js.submit(Priority::Critical, move || gate.recv().ok());
    while js.stats().running == 0 {
        std::thread::yield_now();
    }
    let order = Arc::new(Mutex::new(Vec::new()));
    let mut handles = Vec::new();
    for (p, tag) in [
        (Priority::Background, 'e'),
        (Priority::Low, 'd'),
        (Priority::Normal, 'c'),
        (Priority::High, 'b'),
        (Priority::Critical, 'a'),
        (Priority::Normal, 'C'),
    ] {
        let o = order.clone();
        handles.push(js.submit(p, move || o.lock().unwrap().push(tag)));
    }
    assert_eq!(js.stats().queued, [1, 1, 2, 1, 1]);
    release.send(()).unwrap();
    blocker.wait().unwrap();
    for h in handles {
        h.wait().unwrap();
    }
    assert_eq!(*order.lock().unwrap(), vec!['a', 'b', 'c', 'C', 'd', 'e']);
}

#[test]
fn cancelled_jobs_do_not_run() {
    let js = JobSystem::new(1);
    let (release, gate) = mpsc::channel::<()>();
    let blocker = js.submit(Priority::Normal, move || gate.recv().ok());
    let ran = Arc::new(AtomicBool::new(false));
    let r = ran.clone();
    let h = js.submit(Priority::Normal, move || r.store(true, Ordering::SeqCst));
    h.cancel();
    release.send(()).unwrap();
    blocker.wait().unwrap();
    assert_eq!(h.wait(), Err(JobError::Cancelled));
    assert!(!ran.load(Ordering::SeqCst));
}

#[test]
fn panics_are_contained() {
    let js = JobSystem::new(2);
    let bad = js.submit(Priority::High, || -> u32 { panic!("bad asset") });
    assert_eq!(bad.wait(), Err(JobError::Panicked("bad asset".into())));
    // Workers survive and keep serving jobs.
    assert_eq!(js.submit(Priority::Low, || 7).wait(), Ok(7));
    assert_eq!(js.stats().panicked, 1);
}

#[test]
fn polling_never_blocks() {
    let js = JobSystem::new(1);
    let h = js.submit(Priority::Normal, || {
        std::thread::sleep(Duration::from_millis(30));
        5
    });
    assert!(h.try_take().is_none());
    let start = std::time::Instant::now();
    let v = loop {
        if let Some(v) = h.try_take() {
            break v;
        }
        std::thread::sleep(Duration::from_millis(1));
    };
    assert_eq!(v, Ok(5));
    assert!(start.elapsed() < Duration::from_secs(5));
}

#[test]
fn drop_finishes_queued_work() {
    let done = Arc::new(AtomicUsize::new(0));
    {
        let js = JobSystem::new(3);
        for _ in 0..200 {
            let d = done.clone();
            js.submit(Priority::Background, move || {
                d.fetch_add(1, Ordering::SeqCst)
            });
        }
    }
    assert_eq!(done.load(Ordering::SeqCst), 200);
}

#[test]
fn stress_many_threads_many_jobs() {
    let js = Arc::new(JobSystem::new(8));
    let producers: Vec<_> = (0..4)
        .map(|t| {
            let js = js.clone();
            std::thread::spawn(move || {
                let hs: Vec<_> = (0..2_000u64)
                    .map(|i| {
                        js.submit(
                            [Priority::High, Priority::Normal, Priority::Low][(i % 3) as usize],
                            move || i + t,
                        )
                    })
                    .collect();
                hs.into_iter().map(|h| h.wait().unwrap()).sum::<u64>()
            })
        })
        .collect();
    let total: u64 = producers.into_iter().map(|p| p.join().unwrap()).sum();
    let expected: u64 = (0..4u64)
        .map(|t| (0..2_000u64).map(|i| i + t).sum::<u64>())
        .sum();
    assert_eq!(total, expected);
}
