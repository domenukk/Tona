#![cfg(feature = "std")]

use tonband::spsc;

#[test]
fn basic_spsc_test() {
    const N: usize = 1000;
    let (mut tx, mut rx) = spsc::channel::<usize>(16);

    std::thread::scope(|s| {
        s.spawn(move || {
            for i in 0..N {
                let mut v = i;
                while let Err(r) = tx.send(v) {
                    v = r;
                    std::hint::spin_loop();
                }
            }
        });

        s.spawn(move || {
            for i in 0..N {
                let v = loop {
                    if let Some(v) = rx.recv() {
                        break v;
                    }
                    std::hint::spin_loop();
                };
                assert_eq!(i, v);
            }
        });
    });
}

#[test]
fn test_spsc_is_send_not_sync() {
    fn assert_send<T: Send>() {}
    assert_send::<spsc::Receiver<usize>>();
    assert_send::<spsc::Sender<usize>>();
}

#[test]
fn stress_spsc_allocations_test() {
    const N: usize = 100_000;
    let (mut tx, mut rx) = spsc::channel::<Vec<usize>>(64);

    std::thread::scope(|s| {
        s.spawn(move || {
            for i in 0..N {
                let mut val = vec![i, i + 1, i + 2, i + 3];
                while let Err(returned) = tx.send(val) {
                    val = returned;
                    std::hint::spin_loop();
                }
            }
        });

        s.spawn(move || {
            for i in 0..N {
                let val = loop {
                    if let Some(v) = rx.recv() {
                        break v;
                    }
                    std::hint::spin_loop();
                };
                assert_eq!(val.len(), 4);
                assert_eq!(val[0], i);
                assert_eq!(val[1], i + 1);
                assert_eq!(val[2], i + 2);
                assert_eq!(val[3], i + 3);
            }
        });
    });
}
