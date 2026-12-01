use alloc::{sync::Arc, vec::Vec};

use serde::{Deserialize, Serialize};
use spin::Mutex;

use crate::{
    buffer_pool::{AudioBufferPool, PooledBuffer},
    graph::{AudioBuffer, AutomationBuffer},
};

/// Represents a value flowing through the graph.
#[derive(Debug, Default)]
pub enum DataValue {
    /// Audio data (buffer of f32).
    Audio(AudioBuffer),
    /// MIDI data (buffer of `TimedMidiEvent`).
    Midi(PooledBuffer<crate::events::TimedMidiEvent>),
    /// Control value (f32).
    Control(f32),
    /// Shared audio asset data (e.g., loaded samples or wavetables).
    Asset(Arc<Vec<f32>>),
    /// A mutable, shared memory buffer, e.g. for recording and resampling into.
    MemoryBuffer(Arc<Mutex<Vec<f32>>>),
    /// Automation data (buffer of f32 for single parameter).
    Automation(AutomationBuffer),
    /// No value.
    #[default]
    None,
}

impl PartialEq for DataValue {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Control(a), Self::Control(b)) => a == b,
            (Self::None, Self::None) => true,
            (Self::Asset(a), Self::Asset(b)) => Arc::ptr_eq(a, b),
            // Buffer types lack meaningful value equality.
            _ => false,
        }
    }
}

/// Trait for types that can be extracted from a `DataValue`.
pub trait FromDataValue: Sized {
    /// Attempts to extract this type from a `DataValue`.
    ///
    /// # Errors
    /// Returns `Err(val)` with the original value if the variant does not match.
    fn from_data_value(val: DataValue) -> Result<Self, DataValue>;
}

impl FromDataValue for AudioBuffer {
    fn from_data_value(val: DataValue) -> Result<Self, DataValue> {
        match val {
            DataValue::Audio(b) => Ok(b),
            _ => Err(val),
        }
    }
}

impl FromDataValue for PooledBuffer<crate::events::TimedMidiEvent> {
    fn from_data_value(val: DataValue) -> Result<Self, DataValue> {
        match val {
            DataValue::Midi(b) => Ok(b),
            _ => Err(val),
        }
    }
}

impl DataValue {
    /// Returns the name of this `DataValue` variant as a static string.
    #[must_use]
    pub const fn variant_name(&self) -> &'static str {
        match self {
            Self::Audio(_) => "Audio",
            Self::Midi(_) => "Midi",
            Self::Control(_) => "Control",
            Self::Asset(_) => "Asset",
            Self::MemoryBuffer(_) => "MemoryBuffer",
            Self::Automation(_) => "Automation",
            Self::None => "None",
        }
    }

    #[must_use]
    pub fn is_silent(&self) -> bool {
        match self {
            Self::Audio(buf) => buf.is_silent(),
            Self::Midi(events) => events.as_vec().is_empty(),
            Self::Control(val) => *val == 0.0,
            Self::Asset(a) => a.is_empty(),
            Self::MemoryBuffer(b) => b.try_lock().is_some_and(|g| g.is_empty()),
            Self::Automation(buf) => buf.audio.is_silent(),
            Self::None => true,
        }
    }

    #[must_use]
    pub fn as_control(&self) -> Option<f32> {
        match self {
            Self::Control(v) => Some(*v),
            Self::Automation(buf) => buf.as_raw().first().copied(),
            Self::Audio(buf) => buf.as_raw().first().copied(),
            _ => None,
        }
    }

    #[must_use]
    pub fn into_audio(self) -> Option<AudioBuffer> {
        match self {
            Self::Audio(v) => Some(v),
            _ => None,
        }
    }

    #[must_use]
    pub fn into_midi(self) -> Option<PooledBuffer<crate::events::TimedMidiEvent>> {
        match self {
            Self::Midi(v) => Some(v),
            _ => None,
        }
    }

    #[must_use]
    pub fn into_asset(self) -> Option<Arc<Vec<f32>>> {
        match self {
            Self::Asset(v) => Some(v),
            _ => None,
        }
    }

    #[must_use]
    pub fn into_memory_buffer(self) -> Option<Arc<Mutex<Vec<f32>>>> {
        match self {
            Self::MemoryBuffer(v) => Some(v),
            _ => None,
        }
    }

    #[must_use]
    pub fn into_automation(self) -> Option<AutomationBuffer> {
        match self {
            Self::Automation(v) => Some(v),
            _ => None,
        }
    }

    #[must_use]
    pub fn into_control(self) -> Option<f32> {
        match self {
            Self::Control(v) => Some(v),
            _ => None,
        }
    }

    #[must_use]
    pub const fn is_audio(&self) -> bool {
        matches!(self, Self::Audio(_))
    }

    #[must_use]
    pub const fn as_audio(&self) -> Option<&AudioBuffer> {
        match self {
            Self::Audio(v) => Some(v),
            Self::Automation(v) => Some(&v.audio),
            _ => None,
        }
    }

    #[must_use]
    pub const fn as_midi(&self) -> Option<&PooledBuffer<crate::events::TimedMidiEvent>> {
        match self {
            Self::Midi(v) => Some(v),
            _ => None,
        }
    }

    #[must_use]
    pub const fn as_asset(&self) -> Option<&Arc<Vec<f32>>> {
        match self {
            Self::Asset(v) => Some(v),
            _ => None,
        }
    }

    #[must_use]
    pub const fn as_memory_buffer(&self) -> Option<&Arc<Mutex<Vec<f32>>>> {
        match self {
            Self::MemoryBuffer(v) => Some(v),
            _ => None,
        }
    }

    #[must_use]
    pub const fn as_automation(&self) -> Option<&AutomationBuffer> {
        match self {
            Self::Automation(v) => Some(v),
            _ => None,
        }
    }

    #[must_use]
    pub fn clone_with_pool(&self, pool: &mut AudioBufferPool) -> Self {
        match self {
            Self::Audio(buf) => Self::Audio(buf.clone_with_pool(pool)),
            Self::Midi(buf) => Self::Midi(buf.clone_midi_with_pool(pool)),
            Self::Control(v) => Self::Control(*v),
            Self::Asset(a) => Self::Asset(a.clone()),
            Self::MemoryBuffer(b) => Self::MemoryBuffer(b.clone()),
            Self::Automation(buf) => Self::Automation(buf.clone_with_pool(pool)),
            Self::None => Self::None,
        }
    }

    pub fn recycle(self, pool: &mut AudioBufferPool) {
        match self {
            Self::Audio(buf) => pool.return_audio_buffer(buf),
            Self::Midi(buf) => pool.return_midi_buffer(buf),
            Self::Asset(_) | Self::None | Self::Control(_) | Self::MemoryBuffer(_) => {}
            Self::Automation(buf) => pool.return_audio_buffer(buf.audio),
        }
    }

    /// Scrubs non-finite (`NaN` / `±Inf`) samples in `Audio` / `Automation` buffers to `0.0`
    /// and replaces non-finite `Control` values with `DataValue::None` so corrupted scalars
    /// never poison downstream DSP nodes or escape onto output ports.
    #[inline]
    pub fn sanitize_non_finite_in_batch(&mut self) {
        match self {
            Self::Audio(buf) => buf.sanitize_non_finite(),
            Self::Automation(buf) => buf.audio.sanitize_non_finite(),
            Self::Control(v) if !v.is_finite() => *self = Self::None,
            _ => {}
        }
    }
}

impl From<AudioBuffer> for DataValue {
    fn from(mut v: AudioBuffer) -> Self {
        v.sanitize_non_finite();
        Self::Audio(v)
    }
}

impl From<f32> for DataValue {
    fn from(v: f32) -> Self {
        Self::Control(if v.is_finite() { v } else { 0.0 })
    }
}

impl From<PooledBuffer<crate::events::TimedMidiEvent>> for DataValue {
    fn from(v: PooledBuffer<crate::events::TimedMidiEvent>) -> Self {
        Self::Midi(v)
    }
}

/// Type of data a port usually handles.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "bevy", derive(bevy_reflect::Reflect))]
#[derive(Default)]
pub enum DataType {
    /// Audio signal.
    Audio,
    /// MIDI signal.
    Midi,
    /// Control signal.
    #[default]
    Control,
    /// Any type (wildcard).
    Any,
    /// Shared Asset
    Asset,
    /// Shared mutable memory buffer
    MemoryBuffer,
    /// Automation data
    Automation,
}

impl DataType {
    #[must_use]
    pub const fn is_compatible_with(&self, other: &Self) -> bool {
        matches!(
            (self, other),
            (Self::Any, _)
                | (_, Self::Any)
                | (Self::Midi, Self::Midi)
                | (
                    Self::Audio | Self::Control | Self::Automation,
                    Self::Audio | Self::Control
                )
                | (Self::Automation, Self::Automation)
                | (Self::Asset, Self::Asset)
                | (Self::MemoryBuffer, Self::MemoryBuffer)
        )
    }
}

impl core::fmt::Display for DataType {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        let name = match self {
            Self::Audio => "Audio",
            Self::Midi => "Midi",
            Self::Control => "Control",
            Self::Any => "Any",
            Self::Asset => "Asset",
            Self::MemoryBuffer => "MemoryBuffer",
            Self::Automation => "Automation",
        };
        write!(f, "{name}")
    }
}

/// A collection of `DataValue`s for a node's inputs or outputs.
#[derive(Debug, Default)]
pub struct DataBatch(pub PooledBuffer<DataValue>);

impl DataBatch {
    /// Gets the value at the given index.
    #[must_use]
    pub fn get(&self, index: usize) -> Option<&DataValue> {
        self.0.as_vec().get(index)
    }

    /// Gets a mutable reference to the value at the given index.
    pub fn take(&mut self, index: usize) -> Option<DataValue> {
        self.get_mut(index).map(|v| {
            let mut val = core::mem::replace(v, DataValue::None);
            val.sanitize_non_finite_in_batch();
            val
        })
    }

    pub fn take_as<T: FromDataValue>(
        &mut self,
        index: usize,
        pool: &mut AudioBufferPool,
    ) -> Option<T> {
        match self.take(index) {
            Some(val) => match T::from_data_value(val) {
                Ok(t) => Some(t),
                Err(val) => {
                    // Wrong type, recycle it
                    val.recycle(pool);
                    None
                }
            },
            None => None,
        }
    }

    /// Takes the audio buffer at the given index, replacing it with `DataValue::None`.
    /// Returns `None` if the index is out of bounds or the value is not `Audio`.
    /// Non-audio values at the index are recycled back to the pool.
    pub fn take_audio(&mut self, index: usize, pool: &mut AudioBufferPool) -> Option<AudioBuffer> {
        self.take_as::<AudioBuffer>(index, pool)
    }

    /// Takes the MIDI buffer at the given index, replacing it with `DataValue::None`.
    /// Returns `None` if the index is out of bounds or the value is not `Midi`.
    /// Non-MIDI values at the index are recycled back to the pool.
    pub fn take_midi(
        &mut self,
        index: usize,
        pool: &mut AudioBufferPool,
    ) -> Option<PooledBuffer<crate::events::TimedMidiEvent>> {
        self.take_as::<PooledBuffer<crate::events::TimedMidiEvent>>(index, pool)
    }

    /// Returns a shared slice over all `DataValue` slots in this batch.
    #[inline]
    #[must_use]
    pub fn as_slice(&self) -> &[DataValue] {
        self.0.as_vec()
    }

    /// Returns a mutable slice over all `DataValue` slots in this batch.
    #[inline]
    pub fn as_mut_slice(&mut self) -> &mut [DataValue] {
        self.0.as_vec_mut().as_mut_slice()
    }

    /// Takes the automation buffer at the given index, replacing it with `DataValue::None`.
    pub fn take_automation(
        &mut self,
        index: usize,
        pool: &mut AudioBufferPool,
    ) -> Option<AutomationBuffer> {
        match self.take(index) {
            Some(DataValue::Automation(buf)) => Some(buf),
            Some(other) => {
                other.recycle(pool);
                None
            }
            None => None,
        }
    }

    pub fn get_mut(&mut self, index: usize) -> Option<&mut DataValue> {
        self.0.as_vec_mut().get_mut(index)
    }

    /// Sets the value at the given index.
    pub fn set(&mut self, index: usize, mut value: DataValue, pool: &mut AudioBufferPool) {
        value.sanitize_non_finite_in_batch();
        let v = self.0.as_vec_mut();
        if index < v.len() {
            let old = core::mem::replace(&mut v[index], value);
            old.recycle(pool);
        } else {
            while v.len() < index {
                v.push(DataValue::None);
            }
            v.push(value);
        }
    }

    /// Replaces the value at the given index, returning old value to pool.
    pub fn replace(&mut self, index: usize, value: DataValue, pool: &mut AudioBufferPool) {
        self.set(index, value, pool);
    }

    /// Merges an intra-DAG upstream wire value into `dst_port` with zero real-time heap allocations,
    /// mirroring `AudioThreadState::dispatch_output_buffers` so pre-populated `DataValue::Midi`
    /// inputs (e.g. live `InjectMidi` / `process_midi_mappings` or multi-source MIDI fan-in) are
    /// preserved and chronologically merged rather than overwritten by empty `Midi([])` outputs.
    pub fn merge_dag_wire_input(
        &mut self,
        dst_port: usize,
        src_val: &DataValue,
        pool: &mut AudioBufferPool,
    ) {
        if matches!(src_val, DataValue::None) {
            return;
        }
        if let DataValue::Midi(src_buf) = src_val
            && let Some(DataValue::Midi(dst_buf)) = self.get_mut(dst_port)
        {
            let src_events = src_buf.as_vec();
            if src_events.is_empty() {
                return;
            }
            let needed = dst_buf.as_vec().len() + src_events.len();
            if dst_buf.capacity() < needed {
                let mut larger = pool.get_midi_buffer_with_capacity(needed);
                for &ev in dst_buf.as_vec() {
                    crate::dsp::sub_block_slicer::push_vec_clamped_preserving_releases(
                        larger.as_vec_mut(),
                        ev,
                    );
                }
                let old = core::mem::replace(dst_buf, larger);
                pool.return_midi_buffer(old);
            }
            for &ev in src_events {
                crate::dsp::sub_block_slicer::push_vec_clamped_preserving_releases(
                    dst_buf.as_vec_mut(),
                    ev,
                );
            }
            let vec = dst_buf.as_vec_mut();
            for i in 1..vec.len() {
                let mut j = i;
                while j > 0 && vec[j - 1].timing > vec[j].timing {
                    vec.swap(j - 1, j);
                    j -= 1;
                }
            }
            return;
        }
        let cloned = src_val.clone_with_pool(pool);
        self.set(dst_port, cloned, pool);
    }

    /// Pushes a value to the batch.
    pub fn push(&mut self, mut value: DataValue) {
        value.sanitize_non_finite_in_batch();
        let v = self.0.as_vec_mut();
        v.push(value);
    }

    /// Clears the batch and returns all buffers to the pool.
    pub fn clear(&mut self, pool: &mut AudioBufferPool) {
        for val in self.0.as_vec_mut().drain(..) {
            val.recycle(pool);
        }
    }

    pub fn drain_all(&mut self) -> alloc::vec::Drain<'_, DataValue> {
        self.0.as_vec_mut().drain(..)
    }

    /// Returns the batch container itself to the pool if it was retrieved from one.
    pub fn return_to_pool(self, pool: &mut AudioBufferPool) {
        pool.return_data_batch(self);
    }

    /// Checks if the batch is empty.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.0.as_vec().is_empty()
    }

    pub fn first_mut(&mut self) -> Option<&mut DataValue> {
        self.0.as_vec_mut().first_mut()
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.0.as_vec().len()
    }

    pub fn pop(&mut self) -> Option<DataValue> {
        self.0.as_vec_mut().pop()
    }

    pub fn remove(&mut self, index: usize) -> DataValue {
        self.0.as_vec_mut().remove(index)
    }

    pub fn swap_remove(&mut self, index: usize) -> DataValue {
        self.0.as_vec_mut().swap_remove(index)
    }

    pub fn truncate(&mut self, len: usize) {
        self.0.as_vec_mut().truncate(len);
    }

    #[must_use]
    pub fn clone_with_pool(&self, pool: &mut AudioBufferPool) -> Self {
        let mut new_batch = pool.get_data_batch(self.len());
        for val in self.0.as_vec() {
            new_batch.push(val.clone_with_pool(pool));
        }
        new_batch
    }

    #[must_use]
    pub fn get_control_or(&self, index: usize, default_value: f32) -> f32 {
        self.get(index)
            .and_then(DataValue::as_control)
            .filter(|v| v.is_finite())
            .unwrap_or(default_value)
    }

    pub fn with_capacity_and_pool(cap: usize, pool: &mut AudioBufferPool) -> Self {
        let mut batch = pool.get_data_batch(cap);
        batch.truncate(0); // Ensure it's empty but has capacity
        batch
    }

    #[must_use]
    pub fn new(mut vec: Vec<DataValue>) -> Self {
        for val in &mut vec {
            val.sanitize_non_finite_in_batch();
        }
        Self(PooledBuffer::new(vec))
    }

    #[must_use]
    pub fn into_inner(self) -> Vec<DataValue> {
        let Self(pb) = self;
        pb.into_inner()
    }

    pub const fn take_inner(&mut self) -> Option<Vec<DataValue>> {
        self.0.data.take()
    }

    pub fn pop_audio_or_zeroed(
        &mut self,
        pool: &mut AudioBufferPool,
        frames: usize,
        channels: usize,
    ) -> DataValue {
        if let Some(val) = self.pop() {
            if let DataValue::Audio(_) = val {
                return val;
            }
            val.recycle(pool);
        }
        DataValue::Audio(pool.get_audio_buffer(frames, channels))
    }

    pub const fn reserve_with_pool(&mut self, _additional: usize, _pool: &mut AudioBufferPool) {
        // No-op for Vec backed batch
    }

    pub fn push_with_pool(&mut self, val: DataValue, _pool: &mut AudioBufferPool) {
        self.push(val);
    }

    /// Resolves a modulation input from the batch.
    /// Returns the base value and an optional buffer for per-sample modulation.
    #[must_use]
    pub fn resolve_mod_input(
        &mut self,
        idx: usize,
        base: f32,
        pool: &mut AudioBufferPool,
    ) -> (f32, Option<PooledBuffer<f32>>) {
        if let Some(val) = self.get_mut(idx) {
            match val {
                DataValue::Control(v) => (if v.is_finite() { *v } else { base }, None),
                DataValue::Automation(buf) => {
                    let src = buf.as_raw();
                    let mut new_buf = pool.get_audio_buffer(src.len(), 1).into_inner();
                    let dst = new_buf.as_vec_mut();
                    let copy_len = dst.len().min(src.len());
                    dst[..copy_len].copy_from_slice(&src[..copy_len]);
                    (src.first().copied().unwrap_or(base), Some(new_buf))
                }
                DataValue::Audio(b) => {
                    b.bake_gain();
                    let src = b.as_raw();
                    let mut new_buf = pool.get_audio_buffer(src.len(), 1).into_inner();
                    let dst = new_buf.as_vec_mut();
                    let copy_len = dst.len().min(src.len());
                    dst[..copy_len].copy_from_slice(&src[..copy_len]);
                    (base, Some(new_buf))
                }
                _ => (base, None),
            }
        } else {
            (base, None)
        }
    }
}

impl core::ops::Deref for DataBatch {
    type Target = [DataValue];
    fn deref(&self) -> &Self::Target {
        self.0.as_vec()
    }
}

impl core::ops::DerefMut for DataBatch {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.0.as_vec_mut()[..]
    }
}

#[cfg(test)]
mod type_tests {
    use super::*;

    #[test]
    fn test_datatype_compatibility() {
        assert!(DataType::Audio.is_compatible_with(&DataType::Audio));
        assert!(DataType::Midi.is_compatible_with(&DataType::Midi));
        assert!(DataType::Control.is_compatible_with(&DataType::Control));
        assert!(DataType::Automation.is_compatible_with(&DataType::Automation));

        assert!(DataType::Audio.is_compatible_with(&DataType::Control));
        assert!(DataType::Control.is_compatible_with(&DataType::Audio));
        assert!(DataType::Automation.is_compatible_with(&DataType::Control));
        assert!(DataType::Automation.is_compatible_with(&DataType::Audio));

        assert!(!DataType::Midi.is_compatible_with(&DataType::Audio));
        assert!(!DataType::Midi.is_compatible_with(&DataType::Control));
        assert!(!DataType::Audio.is_compatible_with(&DataType::Midi));
        assert!(!DataType::Control.is_compatible_with(&DataType::Midi));
        assert!(!DataType::Automation.is_compatible_with(&DataType::Midi));
    }

    #[test]
    fn test_datatype_any_is_compatible_with_everything() {
        let all_types = [
            DataType::Audio,
            DataType::Midi,
            DataType::Control,
            DataType::Any,
            DataType::Asset,
            DataType::MemoryBuffer,
            DataType::Automation,
        ];
        for dt in &all_types {
            assert!(
                DataType::Any.is_compatible_with(dt),
                "Any should be compatible with {dt:?}"
            );
            assert!(
                dt.is_compatible_with(&DataType::Any),
                "{dt:?} should be compatible with Any"
            );
        }
    }

    #[test]
    fn test_datatype_asset_only_compatible_with_asset_and_any() {
        assert!(DataType::Asset.is_compatible_with(&DataType::Asset));
        assert!(DataType::Asset.is_compatible_with(&DataType::Any));
        assert!(!DataType::Asset.is_compatible_with(&DataType::Audio));
        assert!(!DataType::Asset.is_compatible_with(&DataType::Midi));
        assert!(!DataType::Asset.is_compatible_with(&DataType::Control));
    }

    #[test]
    fn test_datatype_display() {
        assert_eq!(format!("{}", DataType::Audio), "Audio");
        assert_eq!(format!("{}", DataType::Midi), "Midi");
        assert_eq!(format!("{}", DataType::Control), "Control");
        assert_eq!(format!("{}", DataType::Any), "Any");
        assert_eq!(format!("{}", DataType::Asset), "Asset");
        assert_eq!(format!("{}", DataType::MemoryBuffer), "MemoryBuffer");
        assert_eq!(format!("{}", DataType::Automation), "Automation");
    }

    #[test]
    fn test_datatype_default_is_control() {
        assert_eq!(DataType::default(), DataType::Control);
    }
}

#[cfg(test)]
mod data_value_tests {
    use alloc::{sync::Arc, vec, vec::Vec};

    use super::*;
    use crate::buffer_pool::PooledBuffer;

    #[test]
    fn test_variant_name_for_all_variants() {
        assert_eq!(DataValue::None.variant_name(), "None");
        assert_eq!(DataValue::Control(1.0).variant_name(), "Control");
        assert_eq!(
            DataValue::Asset(Arc::new(vec![1.0])).variant_name(),
            "Asset"
        );

        let buf = AudioBuffer::empty();
        assert_eq!(DataValue::Audio(buf).variant_name(), "Audio");

        let midi = PooledBuffer::new(Vec::new());
        assert_eq!(DataValue::Midi(midi).variant_name(), "Midi");

        let mb = Arc::new(spin::Mutex::new(Vec::<f32>::new()));
        assert_eq!(DataValue::MemoryBuffer(mb).variant_name(), "MemoryBuffer");
    }

    #[test]
    fn test_is_silent_for_each_variant() {
        assert!(DataValue::None.is_silent());
        assert!(DataValue::Control(0.0).is_silent());
        assert!(!DataValue::Control(0.5).is_silent());
        assert!(DataValue::Asset(Arc::new(Vec::new())).is_silent());
        assert!(!DataValue::Asset(Arc::new(vec![1.0])).is_silent());

        let mb_empty = Arc::new(spin::Mutex::new(Vec::<f32>::new()));
        assert!(DataValue::MemoryBuffer(mb_empty).is_silent());

        let mb_full = Arc::new(spin::Mutex::new(vec![1.0f32]));
        assert!(!DataValue::MemoryBuffer(mb_full).is_silent());
    }

    #[test]
    fn test_as_control_from_control_variant() {
        let val = DataValue::Control(42.0);
        assert_eq!(val.as_control(), Some(42.0));
    }

    #[test]
    fn test_as_control_from_non_control_variant_returns_none() {
        assert!(DataValue::None.as_control().is_none());
        assert!(
            DataValue::Asset(Arc::new(Vec::new()))
                .as_control()
                .is_none()
        );
    }

    #[test]
    fn test_into_audio_success_and_failure() {
        let buf = AudioBuffer::empty();
        let val = DataValue::Audio(buf);
        assert!(val.into_audio().is_some());

        assert!(DataValue::Control(1.0).into_audio().is_none());
    }

    #[test]
    fn test_into_control_success_and_failure() {
        assert_eq!(DataValue::Control(2.78).into_control(), Some(2.78));
        assert!(DataValue::None.into_control().is_none());
    }

    #[test]
    fn test_into_asset_success_and_failure() {
        let data = Arc::new(vec![1.0f32, 2.0]);
        let val = DataValue::Asset(data);
        let result = val.into_asset();
        assert!(result.is_some());
        assert_eq!(result.unwrap().len(), 2);

        assert!(DataValue::Control(1.0).into_asset().is_none());
    }

    #[test]
    fn test_into_memory_buffer_success_and_failure() {
        let mb = Arc::new(spin::Mutex::new(vec![1.0f32]));
        let val = DataValue::MemoryBuffer(mb);
        assert!(val.into_memory_buffer().is_some());
        assert!(DataValue::None.into_memory_buffer().is_none());
    }

    #[test]
    fn test_is_audio_predicate() {
        let buf = AudioBuffer::empty();
        assert!(DataValue::Audio(buf).is_audio());
        assert!(!DataValue::Control(1.0).is_audio());
        assert!(!DataValue::None.is_audio());
    }

    #[test]
    fn test_as_audio_ref() {
        let buf = AudioBuffer::empty();
        let val = DataValue::Audio(buf);
        assert!(val.as_audio().is_some());
        assert!(DataValue::None.as_audio().is_none());
    }

    #[test]
    fn test_as_asset_ref() {
        let data = Arc::new(vec![1.0f32]);
        let val = DataValue::Asset(data);
        assert!(val.as_asset().is_some());
        assert!(DataValue::None.as_asset().is_none());
    }

    #[test]
    fn test_as_memory_buffer_ref() {
        let mb = Arc::new(spin::Mutex::new(Vec::<f32>::new()));
        let val = DataValue::MemoryBuffer(mb);
        assert!(val.as_memory_buffer().is_some());
        assert!(DataValue::None.as_memory_buffer().is_none());
    }

    #[test]
    fn test_default_is_none() {
        let val = DataValue::default();
        assert!(matches!(val, DataValue::None));
        assert!(val.is_silent());
    }

    #[test]
    fn test_from_f32_creates_control() {
        let val: DataValue = 42.0f32.into();
        assert_eq!(val.as_control(), Some(42.0));
    }

    #[test]
    fn test_from_audio_buffer_creates_audio() {
        let buf = AudioBuffer::empty();
        let val: DataValue = buf.into();
        assert!(val.is_audio());
    }

    #[test]
    fn test_from_pooled_midi_creates_midi() {
        let midi = PooledBuffer::<crate::events::TimedMidiEvent>::new(Vec::new());
        let val: DataValue = midi.into();
        assert!(val.as_midi().is_some());
    }

    #[test]
    fn test_data_batch_push_and_len() {
        let mut pool = AudioBufferPool::new();
        let mut batch = DataBatch::new(Vec::new());
        assert_eq!(batch.len(), 0);
        assert_eq!(batch.len(), 0);

        batch.push(DataValue::Control(1.0));
        batch.push(DataValue::Control(2.0));
        assert_eq!(batch.len(), 2);
        assert_ne!(batch.len(), 0);

        batch.clear(&mut pool);
        assert_eq!(batch.len(), 0);
    }

    #[test]
    fn test_data_batch_get_control_or_default() {
        let mut batch = DataBatch::new(Vec::new());
        batch.push(DataValue::Control(5.0));

        assert_eq!(batch.get_control_or(0, 0.0), 5.0);
        assert_eq!(batch.get_control_or(1, 99.0), 99.0);
    }

    #[test]
    fn test_data_batch_take_replaces_with_none() {
        let mut batch = DataBatch::new(Vec::new());
        batch.push(DataValue::Control(7.0));

        let taken = batch.take(0);
        assert!(taken.is_some());
        assert_eq!(taken.unwrap().as_control(), Some(7.0));

        // After take, the slot should be None
        let remaining = batch.get(0);
        assert!(remaining.is_some());
        assert!(matches!(remaining.unwrap(), DataValue::None));
    }

    #[test]
    fn test_data_batch_set_extends_if_needed() {
        let mut pool = AudioBufferPool::new();
        let mut batch = DataBatch::new(Vec::new());

        // Set at index 3 should auto-extend
        batch.set(3, DataValue::Control(42.0), &mut pool);
        assert_eq!(batch.len(), 4);
        assert_eq!(batch.get_control_or(3, 0.0), 42.0);
    }

    #[test]
    fn test_data_batch_pop_and_remove() {
        let mut batch = DataBatch::new(Vec::new());
        batch.push(DataValue::Control(1.0));
        batch.push(DataValue::Control(2.0));
        batch.push(DataValue::Control(3.0));

        let popped = batch.pop();
        assert_eq!(popped.unwrap().as_control(), Some(3.0));
        assert_eq!(batch.len(), 2);
    }

    #[test]
    fn test_data_batch_deref_slice() {
        let mut batch = DataBatch::new(Vec::new());
        batch.push(DataValue::Control(1.0));
        batch.push(DataValue::Control(2.0));

        // Use Deref to iterate
        let slice: &[DataValue] = &batch;
        assert_eq!(slice.len(), 2);
    }

    #[test]
    fn test_data_batch_first_mut() {
        let mut batch = DataBatch::new(Vec::new());
        batch.push(DataValue::Control(1.0));

        let first = batch.first_mut().unwrap();
        assert_eq!(first.as_control(), Some(1.0));
    }

    #[test]
    fn test_data_batch_truncate() {
        let mut batch = DataBatch::new(Vec::new());
        batch.push(DataValue::Control(1.0));
        batch.push(DataValue::Control(2.0));
        batch.push(DataValue::Control(3.0));

        batch.truncate(1);
        assert_eq!(batch.len(), 1);
        assert_eq!(batch.get_control_or(0, 0.0), 1.0);
    }

    #[test]
    fn test_data_batch_into_inner() {
        let mut batch = DataBatch::new(Vec::new());
        batch.push(DataValue::Control(10.0));

        let inner = batch.into_inner();
        assert_eq!(inner.len(), 1);
    }

    #[test]
    fn test_merge_dag_wire_input_preserves_and_sorts_midi_without_rt_alloc() {
        use crate::events::{MidiEvent, TimedMidiEvent};

        let mut pool = AudioBufferPool::new();
        pool.ensure_warm(8);
        let mut batch = pool.get_data_batch(2);
        let mut live_midi = pool.get_midi_buffer();
        live_midi.as_vec_mut().push(TimedMidiEvent {
            timing: 12,
            event: MidiEvent::NoteOn {
                channel: 0,
                note: 60,
                velocity: 0.9,
            },
        });
        batch.push(DataValue::Midi(live_midi));

        let empty_upstream = DataValue::Midi(pool.get_midi_buffer());
        let mut upstream_buf = pool.get_midi_buffer();
        upstream_buf.as_vec_mut().push(TimedMidiEvent {
            timing: 4,
            event: MidiEvent::NoteOn {
                channel: 0,
                note: 48,
                velocity: 0.8,
            },
        });
        let non_empty_upstream = DataValue::Midi(upstream_buf);

        #[cfg(feature = "std")]
        let rt_guard = crate::safety::RealTimeGuard::new();
        // Empty upstream `Midi([])` (e.g. ExternalMidiSourceNode) must NOT wipe live InjectMidi!
        batch.merge_dag_wire_input(0, &empty_upstream, &mut pool);
        batch.merge_dag_wire_input(0, &DataValue::None, &mut pool);
        // Non-empty upstream Midi must merge in chronological order with zero RT allocs.
        batch.merge_dag_wire_input(0, &non_empty_upstream, &mut pool);
        #[cfg(feature = "std")]
        drop(rt_guard);

        let merged = batch[0].as_midi().expect("midi port 0");
        assert_eq!(merged.len(), 2);
        assert_eq!(merged[0].timing, 4);
        assert_eq!(merged[1].timing, 12);
        empty_upstream.recycle(&mut pool);
        non_empty_upstream.recycle(&mut pool);
        batch.return_to_pool(&mut pool);
    }
}
