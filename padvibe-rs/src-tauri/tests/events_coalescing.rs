use std::sync::Arc;
use std::time::{Duration, Instant};

use padvibe_lib::events::{Coalescer, Throttle};

#[test]
fn slow_consumer_drops_old_levels_not_new() {
    let q = Arc::new(Coalescer::default());
    let consumer = {
        let q = q.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(200)); // a webview that is busy
            let mut got = Vec::new();
            while let Some(v) = q.wait_take(Duration::from_millis(50)) {
                got.push(v);
            }
            got
        })
    };
    let started = Instant::now();
    for i in 0..1000u32 {
        q.push(i);
    }
    assert!(started.elapsed() < Duration::from_millis(100), "the producer waited for the consumer");
    assert_eq!(consumer.join().unwrap(), vec![999]);
}

#[test]
fn wait_take_wakes_on_push() {
    let q = Arc::new(Coalescer::default());
    let p = q.clone();
    let t = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(20));
        p.push("hi");
    });
    assert_eq!(q.wait_take(Duration::from_secs(2)), Some("hi"));
    t.join().unwrap();
    assert_eq!(q.wait_take(Duration::from_millis(1)), None);
}

#[test]
fn levels_throttle_allows_30_per_second() {
    let mut th = Throttle::new(Duration::from_nanos(1_000_000_000 / 30));
    let t0 = Instant::now();
    // A 10 ms tick for one second of an injected clock.
    let sent = (0..100).filter(|n| th.ready(t0 + Duration::from_millis(n * 10))).count();
    assert!((25..=30).contains(&sent), "sent {sent}");
    assert!(th.ready(t0 + Duration::from_secs(5)));
    assert!(!th.ready(t0 + Duration::from_secs(5) + Duration::from_millis(1)));
}
