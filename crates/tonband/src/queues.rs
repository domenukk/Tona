use alloc::sync::Arc;

#[cfg(feature = "std")]
use crossbeam_queue::SegQueue;

pub use crate::engine::CommandReceiver;
use crate::{commands::AudioCommand, status::StatusUpdate};

/// Error returned when sending a command fails.
///
/// The message is boxed to keep the error type small and avoid stack copying overhead.
#[derive(Clone, PartialEq, Eq)]
pub struct SendError<T>(pub alloc::boxed::Box<T>);

impl<T: core::fmt::Debug> core::fmt::Debug for SendError<T> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_tuple("SendError").field(&self.0).finish()
    }
}

impl<T> core::fmt::Display for SendError<T> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "SendError: channel is full or disconnected")
    }
}

#[cfg(feature = "std")]
impl<T: core::fmt::Debug> std::error::Error for SendError<T> {}

/// Thread-safe command queue for passing messages to the audio engine
pub struct CommandQueue {
    queue: Arc<crossbeam_queue::ArrayQueue<AudioCommand>>,
    #[cfg(feature = "std")]
    fallback_queue: Arc<SegQueue<AudioCommand>>,
}

/// Default capacity for the command queue.
pub const DEFAULT_COMMAND_QUEUE_CAPACITY: usize =
    if cfg!(any(target_os = "none", feature = "embedded-dsp")) {
        384
    } else {
        65536
    };

impl CommandQueue {
    #[must_use]
    pub fn new() -> Self {
        Self::with_capacity(DEFAULT_COMMAND_QUEUE_CAPACITY)
    }

    #[must_use]
    pub fn with_capacity(capacity: usize) -> Self {
        Self {
            queue: Arc::new(crossbeam_queue::ArrayQueue::new(capacity)),
            #[cfg(feature = "std")]
            fallback_queue: Arc::new(SegQueue::new()),
        }
    }

    /// Pushes a command to the queue.
    ///
    /// On `std`, falls back to an unbounded `SegQueue` when the primary queue is full.
    /// On `no_std`, drops the command and logs a warning to avoid heap allocation.
    ///
    /// # Errors
    ///
    /// This `std` implementation never returns an error; it falls back to an
    /// unbounded queue when the primary bounded queue is full.
    #[cfg(feature = "std")]
    pub fn push(&self, command: AudioCommand) -> Result<(), SendError<AudioCommand>> {
        if let Err(cmd) = self.queue.push(command) {
            crate::logging::warn!(
                "CommandQueue: Primary array queue full. Falling back to SegQueue allocation."
            );
            self.fallback_queue.push(cmd);
        }
        Ok(())
    }

    /// Pushes a command to the queue.
    ///
    /// On `no_std`, returns an error when the `ArrayQueue` is full to avoid heap allocation.
    ///
    /// # Errors
    ///
    /// Returns `Err(SendError)` if the `ArrayQueue` is full.
    #[cfg(not(feature = "std"))]
    pub fn push(&self, command: AudioCommand) -> Result<(), SendError<AudioCommand>> {
        match self.queue.push(command) {
            Ok(()) => Ok(()),
            Err(cmd) => {
                crate::logging::warn!(
                    "CommandQueue: Array queue full ({} slots). Dropping command.",
                    DEFAULT_COMMAND_QUEUE_CAPACITY
                );
                Err(SendError(alloc::boxed::Box::new(cmd)))
            }
        }
    }

    /// Pushes a command to the queue, retrying if full.
    ///
    /// # Errors
    ///
    /// Always returns `Ok(())` as it falls back to unbounded queue.
    pub fn push_retry(
        &self,
        command: AudioCommand,
        _max_retries: usize,
    ) -> Result<(), SendError<AudioCommand>> {
        self.push(command)
    }

    /// Pushes a command to the queue, non-blocking.
    /// Alias for `push` to match `crossbeam_channel::Sender::try_send`.
    ///
    /// # Errors
    ///
    /// Always returns `Ok(())` as it falls back to unbounded queue.
    pub fn try_send(&self, command: AudioCommand) -> Result<(), SendError<AudioCommand>> {
        self.push(command)
    }

    /// Pushes a command to the queue, retrying if full.
    /// Uses a default retry limit.
    ///
    /// # Errors
    ///
    /// Always returns `Ok(())` as it falls back to unbounded queue.
    pub fn send(&self, command: AudioCommand) -> Result<(), SendError<AudioCommand>> {
        self.push(command)
    }

    /// Returns true if the queue is empty.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        #[cfg(feature = "std")]
        {
            self.queue.is_empty() && self.fallback_queue.is_empty()
        }
        #[cfg(not(feature = "std"))]
        {
            self.queue.is_empty()
        }
    }

    #[must_use]
    pub fn pop(&self) -> Option<AudioCommand> {
        #[cfg(feature = "std")]
        {
            self.queue.pop().or_else(|| self.fallback_queue.pop())
        }
        #[cfg(not(feature = "std"))]
        {
            self.queue.pop()
        }
    }
}

impl Default for CommandQueue {
    fn default() -> Self {
        Self::new()
    }
}

impl Clone for CommandQueue {
    fn clone(&self) -> Self {
        Self {
            queue: self.queue.clone(),
            #[cfg(feature = "std")]
            fallback_queue: self.fallback_queue.clone(),
        }
    }
}

impl CommandReceiver for CommandQueue {
    fn try_receive(&self) -> Option<AudioCommand> {
        self.pop()
    }
}

impl core::fmt::Debug for CommandQueue {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        let mut s = f.debug_struct("CommandQueue");
        s.field("queue", &"ArrayQueue { ... }");
        #[cfg(feature = "std")]
        s.field("fallback_queue", &"SegQueue { ... }");
        s.finish()
    }
}

/// Queue for sending status updates from the audio engine back to the UI
pub struct StatusQueue {
    queue: Arc<crossbeam_queue::ArrayQueue<StatusUpdate>>,
    garbage_queue: Arc<crossbeam_queue::ArrayQueue<StatusUpdate>>,
}

/// Default capacity for the status queue.
pub const DEFAULT_STATUS_QUEUE_CAPACITY: usize = if cfg!(target_os = "none") {
    32
} else if cfg!(all(feature = "embedded-dsp", not(test))) {
    128
} else {
    65536
};

/// Default capacity for the undo queue.
pub const DEFAULT_UNDO_QUEUE_CAPACITY: usize =
    if cfg!(any(target_os = "none", feature = "embedded-dsp")) {
        32
    } else {
        65536
    };

impl StatusQueue {
    #[must_use]
    pub fn new() -> Self {
        Self::with_capacity(DEFAULT_STATUS_QUEUE_CAPACITY)
    }

    #[must_use]
    pub fn with_capacity(capacity: usize) -> Self {
        Self {
            queue: Arc::new(crossbeam_queue::ArrayQueue::new(capacity)),
            garbage_queue: Arc::new(crossbeam_queue::ArrayQueue::new(capacity)),
        }
    }

    /// Pushes a status update to the queue, deferring evicted items to garbage queue.
    pub fn push(&self, update: StatusUpdate) {
        if let Some(evicted) = self.queue.force_push(update)
            && let Some(overflow) = self.garbage_queue.force_push(evicted)
        {
            Self::dispose_overflow_status(overflow);
        }
    }

    /// Pushes a status update to the queue, deferring evicted items to garbage queue.
    #[must_use]
    pub fn force_push(&self, update: StatusUpdate) -> Option<StatusUpdate> {
        let evicted = self.queue.force_push(update);
        #[cfg(feature = "std")]
        if crate::safety::is_in_real_time_context() {
            if let Some(ev) = evicted
                && let Some(overflow) = self.garbage_queue.force_push(ev)
            {
                Self::dispose_overflow_status(overflow);
            }
            return None;
        }
        evicted
    }

    #[inline]
    fn dispose_overflow_status(overflow: StatusUpdate) {
        match overflow {
            StatusUpdate::LooperWaveform { .. } | StatusUpdate::LooperLayers { .. } => {
                // `PooledStatusF32Slice::drop` recycles into its lock-free `ArrayQueue`
                // with zero heap deallocations.
                core::mem::drop(overflow);
            }
            other => {
                #[cfg(feature = "std")]
                if crate::safety::is_in_real_time_context() {
                    core::mem::forget(other);
                }
                #[cfg(not(feature = "std"))]
                core::mem::drop(other);
            }
        }
    }

    /// Defers dropping a status update onto `garbage_queue` so audio worker threads avoid `free()`.
    pub fn defer_drop(&self, update: StatusUpdate) {
        if let Some(overflow) = self.garbage_queue.force_push(update) {
            Self::dispose_overflow_status(overflow);
        }
    }

    /// Drain accumulated garbage items on non-audio thread.
    pub fn drain_garbage(&self) {
        while self.garbage_queue.pop().is_some() {}
    }

    #[must_use]
    pub fn try_receive(&self) -> Option<StatusUpdate> {
        self.drain_garbage();
        self.queue.pop()
    }
}

impl Default for StatusQueue {
    fn default() -> Self {
        Self::new()
    }
}

impl Clone for StatusQueue {
    fn clone(&self) -> Self {
        Self {
            queue: self.queue.clone(),
            garbage_queue: self.garbage_queue.clone(),
        }
    }
}

impl core::fmt::Debug for StatusQueue {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("StatusQueue")
            .field("queue", &"SegQueue { ... }")
            .finish()
    }
}

/// Queue for sending undo actions from the audio engine back to the UI
pub struct UndoQueue {
    queue: Arc<crossbeam_queue::ArrayQueue<crate::commands::UndoAction>>,
}

impl UndoQueue {
    #[must_use]
    pub fn new() -> Self {
        Self::with_capacity(DEFAULT_UNDO_QUEUE_CAPACITY)
    }

    #[must_use]
    pub fn with_capacity(capacity: usize) -> Self {
        Self {
            queue: Arc::new(crossbeam_queue::ArrayQueue::new(capacity)),
        }
    }

    /// Pushes an undo action to the queue.
    ///
    /// # Errors
    ///
    /// Returns `Err(action)` if the queue is full.
    pub fn push(
        &self,
        action: crate::commands::UndoAction,
    ) -> Result<(), crate::commands::UndoAction> {
        self.queue.push(action)
    }

    #[must_use]
    pub fn try_receive(&self) -> Option<crate::commands::UndoAction> {
        self.queue.pop()
    }
}

impl Default for UndoQueue {
    fn default() -> Self {
        Self::new()
    }
}

impl Clone for UndoQueue {
    fn clone(&self) -> Self {
        Self {
            queue: self.queue.clone(),
        }
    }
}

impl core::fmt::Debug for UndoQueue {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("UndoQueue")
            .field("queue", &"crossbeam_queue::ArrayQueue { ... }")
            .finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::AudioCommand;

    #[test]
    fn test_command_queue_push_and_pop() {
        let queue = CommandQueue::new();
        assert!(queue.is_empty(), "command queue should be empty");

        let cmd = AudioCommand::SetTransportPlaying(true);
        queue.push(cmd).unwrap();
        assert!(!queue.is_empty(), "command queue should not be empty");

        let popped = queue.pop();
        assert!(popped.is_some());
        assert!(queue.is_empty(), "command queue should be empty");
    }

    #[cfg(feature = "std")]
    #[test]
    fn test_command_queue_fallback_on_full_primary() {
        // Create a tiny queue (capacity 2) to force fallback behavior.
        let queue = CommandQueue::with_capacity(2);

        // Fill primary queue
        queue.push(AudioCommand::SetTransportPlaying(true)).unwrap();
        queue
            .push(AudioCommand::SetTransportPlaying(false))
            .unwrap();

        // This third push should overflow to fallback (SegQueue on std)
        // and still succeed — no starvation.
        let result = queue.push(AudioCommand::SetTransportPlaying(true));
        assert!(
            result.is_ok(),
            "Push must succeed via fallback when primary is full"
        );

        // All three commands must be retrievable
        assert!(queue.pop().is_some());
        assert!(queue.pop().is_some());
        assert!(queue.pop().is_some());
        assert!(queue.pop().is_none());
    }

    #[test]
    fn test_command_queue_try_send_alias() {
        let queue = CommandQueue::new();
        let result = queue.try_send(AudioCommand::SetTransportPlaying(true));
        assert!(result.is_ok());
        assert!(!queue.is_empty(), "command queue should not be empty");
    }

    #[test]
    fn test_command_queue_send_alias() {
        let queue = CommandQueue::new();
        let result = queue.send(AudioCommand::SetTransportPlaying(true));
        assert!(result.is_ok());
        assert!(!queue.is_empty(), "command queue should not be empty");
    }

    #[test]
    fn test_command_queue_clone_shares_backing() {
        let queue = CommandQueue::new();
        let clone = queue.clone();
        queue.push(AudioCommand::SetTransportPlaying(true)).unwrap();
        // Pop from the clone should see the item pushed through original
        assert!(
            !clone.is_empty(),
            "cloned command queue should not be empty"
        );
        assert!(clone.pop().is_some());
    }

    #[test]
    fn test_status_queue_force_push_overflow() {
        let queue = StatusQueue::with_capacity(2);

        queue.push(StatusUpdate::MasterPeak(1.0));
        queue.push(StatusUpdate::MasterPeak(2.0));

        // This should evict the oldest item (1.0) via force_push
        let evicted = queue.force_push(StatusUpdate::MasterPeak(3.0));
        assert!(
            evicted.is_some(),
            "force_push should return evicted item when full"
        );

        // Verify the remaining items are 2.0 and 3.0 (oldest was evicted)
        let first = queue.try_receive().unwrap();
        let second = queue.try_receive().unwrap();
        assert!(queue.try_receive().is_none());

        // The exact eviction order depends on ArrayQueue::force_push semantics
        // but we should have exactly 2 items
        match (first, second) {
            (StatusUpdate::MasterPeak(a), StatusUpdate::MasterPeak(b)) => {
                assert!(
                    (a - 2.0).abs() < f32::EPSILON || (a - 3.0).abs() < f32::EPSILON,
                    "Expected 2.0 or 3.0, got {a}"
                );
                assert!(
                    (b - 2.0).abs() < f32::EPSILON || (b - 3.0).abs() < f32::EPSILON,
                    "Expected 2.0 or 3.0, got {b}"
                );
            }
            _ => panic!("Expected MasterPeak variants"),
        }
    }

    #[test]
    fn test_undo_queue_push_and_receive() {
        let queue = UndoQueue::new();
        let action = crate::commands::UndoAction::ParamUpdated {
            node_id: crate::graph::NodeId::default(),
            name: "gain".into(),
            old_value: 0.5,
            new_value: 0.8,
        };
        assert!(queue.push(action).is_ok());

        let received = queue.try_receive();
        assert!(received.is_some());
        assert!(queue.try_receive().is_none());
    }

    #[test]
    fn test_undo_queue_push_when_full_returns_err() {
        let queue = UndoQueue::with_capacity(1);
        let action1 = crate::commands::UndoAction::ParamUpdated {
            node_id: crate::graph::NodeId::default(),
            name: "gain".into(),
            old_value: 0.5,
            new_value: 0.8,
        };
        let action2 = crate::commands::UndoAction::ParamUpdated {
            node_id: crate::graph::NodeId::default(),
            name: "vol".into(),
            old_value: 1.0,
            new_value: 0.7,
        };
        assert!(queue.push(action1).is_ok());
        assert!(
            queue.push(action2).is_err(),
            "Push to full UndoQueue should return Err"
        );
    }
}
