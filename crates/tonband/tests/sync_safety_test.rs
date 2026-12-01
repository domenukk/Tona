use tonband::{
    graph::sync::{SendConsumer, SendProducer},
    spsc::{Receiver, Sender},
};

trait IsSync {
    const VALUE: bool = false;
}
impl<T: ?Sized> IsSync for T {}

struct SyncChecker<T: ?Sized>(core::marker::PhantomData<T>);
impl<T: ?Sized + Sync> SyncChecker<T> {
    const VALUE: bool = true;
}

#[test]
fn test_spsc_wrappers_are_not_sync() {
    assert!(std::hint::black_box(SyncChecker::<u8>::VALUE));
    assert!(!std::hint::black_box(
        SyncChecker::<SendProducer<u8>>::VALUE
    ));
    assert!(!std::hint::black_box(
        SyncChecker::<SendConsumer<u8>>::VALUE
    ));
    assert!(!std::hint::black_box(SyncChecker::<Sender<u8>>::VALUE));
    assert!(!std::hint::black_box(SyncChecker::<Receiver<u8>>::VALUE));
}

#[test]
fn test_send_producer_is_send() {
    fn assert_send<T: Send>() {}
    assert_send::<SendProducer<u8>>();
    assert_send::<SendConsumer<u8>>();
}
