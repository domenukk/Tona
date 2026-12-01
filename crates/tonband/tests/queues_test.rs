#![cfg(feature = "std")]

use tonband::{
    commands::AudioCommand,
    engine::CommandReceiver,
    queues::{CommandQueue, StatusQueue},
    status::StatusUpdate,
};

#[test]
fn test_command_queue_basic() {
    let queue = CommandQueue::new();

    queue.push(AudioCommand::ForceRebuild).unwrap();
    let cmd = queue.try_receive();
    assert!(cmd.is_some());
    match cmd.unwrap() {
        AudioCommand::ForceRebuild => {}
        _ => panic!("Expected ForceRebuild"),
    }

    assert!(queue.try_receive().is_none());
}

#[test]
fn test_status_queue_basic() {
    let queue = StatusQueue::new();

    queue.push(StatusUpdate::MeterLevels([1.0; 16]));
    let update = queue.try_receive();
    assert!(update.is_some());
    match update.unwrap() {
        StatusUpdate::MeterLevels(levels) => {
            assert!(levels.iter().all(|&l| (l - 1.0).abs() < f32::EPSILON));
        }
        _ => panic!("Expected MeterLevels"),
    }

    assert!(queue.try_receive().is_none());
}

#[test]
fn test_command_queue_capacity() {
    let queue = CommandQueue::with_capacity(1);
    assert!(queue.push(AudioCommand::ForceRebuild).is_ok());

    // This should succeed because it is now unbounded
    assert!(queue.push(AudioCommand::ForceRebuild).is_ok());

    let cmd = queue.try_receive();
    assert!(cmd.is_some());
    assert!(queue.try_receive().is_some());
    assert!(queue.try_receive().is_none());
}

#[test]
fn test_status_queue_capacity() {
    let queue = StatusQueue::with_capacity(1);
    queue.push(StatusUpdate::MeterLevels([1.0; 16]));
    // This should succeed even if capacity is 1 because it overwrites the oldest
    queue.push(StatusUpdate::MeterLevels([2.0; 16]));

    let update = queue.try_receive();
    assert!(update.is_some());
    match update.unwrap() {
        StatusUpdate::MeterLevels(levels) => {
            // It should have overwritten 1.0 with 2.0
            assert!(levels.iter().all(|&l| (l - 2.0).abs() < f32::EPSILON));
        }
        _ => panic!("Expected MeterLevels"),
    }
    assert!(queue.try_receive().is_none());
}

#[test]
fn test_status_queue_overflow_offloading() {
    let queue = StatusQueue::with_capacity(4);

    // Fill queue to capacity
    for i in 0..4 {
        queue.push(StatusUpdate::MeterLevels([i as f32; 16]));
    }

    // Push past capacity on "audio thread" inside RealTimeGuard
    {
        let rt_guard = tonband::safety::RealTimeGuard::new();
        queue.push(StatusUpdate::MeterLevels([100.0; 16]));
        drop(rt_guard);
    }

    // Main thread receives and drains garbage without panic
    let r = queue.try_receive();
    assert!(r.is_some());
}

#[test]
fn test_command_queue_threaded_spsc() {
    let queue = CommandQueue::with_capacity(1024);
    let queue_clone = queue.clone();

    let handle = std::thread::spawn(move || {
        for _ in 0..1000 {
            queue_clone.push(AudioCommand::ForceRebuild).unwrap();
        }
    });

    let mut count = 0;
    let mut retries = 0;
    while count < 1000 && retries < 1_000_000 {
        if queue.try_receive().is_some() {
            count += 1;
        } else {
            retries += 1;
            std::thread::yield_now();
        }
    }

    handle.join().unwrap();
    assert_eq!(
        count, 1000,
        "Failed to receive all items, only got {count}. Retries: {retries}"
    );
}

#[test]
fn test_command_queue_threaded_mpsc() {
    let queue = CommandQueue::with_capacity(2048);

    let mut handles = vec![];
    for _ in 0..4 {
        let queue_clone = queue.clone();
        handles.push(std::thread::spawn(move || {
            for _ in 0..250 {
                queue_clone.push(AudioCommand::ForceRebuild).unwrap();
            }
        }));
    }

    let mut count = 0;
    let mut retries = 0;
    while count < 1000 && retries < 1_000_000 {
        if queue.try_receive().is_some() {
            count += 1;
        } else {
            retries += 1;
            std::thread::yield_now();
        }
    }

    for handle in handles {
        handle.join().unwrap();
    }
    assert_eq!(
        count, 1000,
        "Failed to receive all items, only got {count}. Retries: {retries}"
    );
}

#[test]
fn test_status_queue_threaded_spsc() {
    let queue = StatusQueue::with_capacity(1024);
    let queue_clone = queue.clone();

    let handle = std::thread::spawn(move || {
        for _ in 0..1000 {
            queue_clone.push(StatusUpdate::MeterLevels([1.0; 16]));
        }
    });

    let mut count = 0;
    let mut retries = 0;
    while count < 1000 && retries < 1_000_000 {
        if queue.try_receive().is_some() {
            count += 1;
        } else {
            retries += 1;
            std::thread::yield_now();
        }
    }

    handle.join().unwrap();
    assert_eq!(
        count, 1000,
        "Failed to receive all items, only got {count}. Retries: {retries}"
    );
}

#[test]
fn test_status_queue_threaded_mpsc() {
    let queue = StatusQueue::with_capacity(2048);

    let mut handles = vec![];
    for _ in 0..4 {
        let queue_clone = queue.clone();
        handles.push(std::thread::spawn(move || {
            for _ in 0..250 {
                queue_clone.push(StatusUpdate::MeterLevels([1.0; 16]));
            }
        }));
    }

    let mut count = 0;
    let mut retries = 0;
    while count < 1000 && retries < 1_000_000 {
        if queue.try_receive().is_some() {
            count += 1;
        } else {
            retries += 1;
            std::thread::yield_now();
        }
    }

    for handle in handles {
        handle.join().unwrap();
    }
    assert_eq!(
        count, 1000,
        "Failed to receive all items, only got {count}. Retries: {retries}"
    );
}

#[test]
fn test_command_queue_push_retry() {
    let queue = CommandQueue::with_capacity(1);
    queue.push(AudioCommand::ForceRebuild).unwrap();

    let queue_clone = queue.clone();
    let handle = std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(50));
        queue_clone.try_receive().unwrap();
    });

    // This should block/retry and eventually succeed when the background thread drains the queue
    assert!(
        queue
            .push_retry(AudioCommand::ForceRebuild, 1_000_000)
            .is_ok()
    );

    handle.join().unwrap();
}

#[test]
fn test_command_queue_send_try_send() {
    let queue = CommandQueue::with_capacity(1);
    assert!(queue.try_send(AudioCommand::ForceRebuild).is_ok());
    // Since queue is unbounded, try_send is always Ok
    assert!(queue.try_send(AudioCommand::ForceRebuild).is_ok());

    let queue_clone = queue.clone();
    let handle = std::thread::spawn(move || {
        queue_clone.try_receive().unwrap();
        queue_clone.try_receive().unwrap();
    });

    assert!(queue.send(AudioCommand::ForceRebuild).is_ok());
    handle.join().unwrap();
}
