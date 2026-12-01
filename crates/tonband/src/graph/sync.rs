/// A wrapper for `rtrb::Producer` that allows sending between threads.
#[derive(Debug)]
pub struct SendProducer<T>(pub rtrb::Producer<T>);
// SAFETY: `SendProducer` is created on one thread and moved to the audio thread exclusively; single-producer guarantee upheld by engine architecture.
unsafe impl<T: Send> Send for SendProducer<T> {}

/// A wrapper for `rtrb::Consumer` that allows sending between threads.
#[derive(Debug)]
pub struct SendConsumer<T>(pub rtrb::Consumer<T>);
// SAFETY: `SendConsumer` is moved to the consuming thread and used exclusively; single-consumer guarantee upheld by engine architecture.
unsafe impl<T: Send> Send for SendConsumer<T> {}

impl<T> core::ops::Deref for SendProducer<T> {
    type Target = rtrb::Producer<T>;
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl<T> core::ops::DerefMut for SendProducer<T> {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.0
    }
}

impl<T> core::ops::Deref for SendConsumer<T> {
    type Target = rtrb::Consumer<T>;
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl<T> core::ops::DerefMut for SendConsumer<T> {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.0
    }
}
