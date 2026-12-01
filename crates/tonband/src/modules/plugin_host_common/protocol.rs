//! Typed binary shared-memory protocol and lock-free SPSC rings for
//! out-of-process plugin hosting (CLAP, VST3, AU, LV2).

use core::{
    cell::UnsafeCell,
    fmt,
    marker::PhantomData,
    mem::{align_of, size_of},
    ops::Range,
    ptr::NonNull,
    sync::atomic::{AtomicU32, AtomicU64, Ordering},
};

use serde::{Deserialize, Serialize};

use crate::{
    events::{MidiEvent, TimedMidiEvent},
    graph::{NoteExpression, Transport},
    shm::SHM_STATE_RESERVED_SIZE,
};

/// Shared-memory protocol constants (magic, version, alignment, slab capacities, event flags).
pub const PLUGIN_SHM_MAGIC: u32 = 0x5642_5049;
pub const PLUGIN_SHM_VERSION: u32 = 1;
pub const SHM_REGION_ALIGN: usize = 64;
pub const SHM_PAGE_ALIGN: usize = 4096;
pub const MAX_PLANAR_CHANNELS: usize = 32;
pub const MAX_PLANAR_FRAMES: usize = 8192;
pub const MAX_MOD_SLOTS: usize = 16;
pub const DEFAULT_AUDIO_RATE_MOD_STRIDE: u32 = 16;
pub const PARAM_IN_RING_CAPACITY: usize = 1024;
pub const PARAM_ECHO_RING_CAPACITY: usize = 1024;
pub const MIDI_IN_RING_CAPACITY: usize = 1024;
pub const MIDI_OUT_RING_CAPACITY: usize = 1024;
pub const SHM_CTRL_SCRATCH_SIZE: usize = SHM_STATE_RESERVED_SIZE;
pub const PLUGIN_SHM_TOTAL_SIZE: usize = PluginShmLayout::DEFAULT.total_size;
pub const SHM_MIDI_STATUS_NOTE_EXPRESSION: u8 = 0xFE;
pub const PARAM_ECHO_FLAG_GESTURE_BEGIN: u32 = 1 << 0;
pub const PARAM_ECHO_FLAG_GESTURE_END: u32 = 1 << 1;

const MIN_RING_CAPACITY: usize = 2;
const RING_CACHELINE_PAD_WORDS: usize = 15;
const DEFAULT_TIME_SIG_NUM: u32 = 4;
const DEFAULT_TIME_SIG_DEN: u32 = 4;

/// Supported external plugin formats hosted out-of-process.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PluginFormat {
    Clap,
    Vst3,
    Au,
    Lv2,
}

impl PluginFormat {
    /// Lowercase CLI format tag passed to `--format <fmt>`.
    #[must_use]
    pub const fn as_cli_str(self) -> &'static str {
        match self {
            Self::Clap => "clap",
            Self::Vst3 => "vst3",
            Self::Au => "au",
            Self::Lv2 => "lv2",
        }
    }

    /// Default Tona out-of-process host daemon executable name for this format.
    #[must_use]
    pub const fn default_daemon_binary(self) -> &'static str {
        match self {
            Self::Clap => "tonband-clap-host",
            Self::Vst3 => "tonband-plugin-host",
            Self::Au => "tonband-au-host",
            Self::Lv2 => "tona-lv2-host",
        }
    }
}

impl fmt::Display for PluginFormat {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_cli_str())
    }
}

macro_rules! define_u32_wire_enum {
    (
        $(#[$meta:meta])*
        pub enum $name:ident {
            $($variant:ident = $val:literal),+ $(,)?
        }
    ) => {
        $(#[$meta])*
        #[repr(u32)]
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
        pub enum $name {
            $($variant = $val),+
        }

        impl $name {
            /// Converts to the raw `u32` wire representation.
            #[must_use]
            pub const fn as_u32(self) -> u32 {
                self as u32
            }

            /// Decodes from a raw `u32` wire representation.
            #[must_use]
            pub const fn from_u32(raw: u32) -> Option<Self> {
                match raw {
                    $($val => Option::Some(Self::$variant),)+
                    _ => Option::None,
                }
            }
        }
    };
}

define_u32_wire_enum! {
    /// Non-RT control RPC opcode stored in [`PluginShmHeader::ctrl_request_type`].
    pub enum PluginControlRequest {
        None = 0,
        QueryParams = 1,
        SaveState = 2,
        LoadState = 3,
        ShowGui = 4,
        HideGui = 5,
        ResizePorts = 6,
        QueryLatency = 7,
    }
}

define_u32_wire_enum! {
    /// Control RPC completion status stored in [`PluginShmHeader::ctrl_status`].
    pub enum PluginControlStatus {
        Idle = 0,
        Ok = 1,
        Err = 2,
        Unsupported = 3,
    }
}

define_u32_wire_enum! {
    /// Plugin editor window hosting mode stored in [`PluginShmHeader::gui_mode`].
    pub enum PluginGuiMode {
        Floating = 0,
        Embedded = 1,
    }
}

define_u32_wire_enum! {
    /// Native windowing API identifier stored in [`PluginShmHeader::gui_parent_api`].
    pub enum PluginGuiParentApi {
        None = 0,
        X11 = 1,
        Wayland = 2,
        Win32 = 3,
        AppKit = 4,
    }
}

/// Plain-data transport snapshot copied into SHM once per audio block (`64` bytes).
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ShmTransport {
    pub playing: u32,
    pub recording: u32,
    pub sample_pos: u64,
    pub bpm_bits: u64,
    pub bar_beat_bits: u64,
    pub time_sig_num: u32,
    pub time_sig_den: u32,
    pub loop_enabled: u32,
    /// Explicit alignment padding keeping `loop_start_beats_bits` 8-byte aligned.
    pub reserved: u32,
    pub loop_start_beats_bits: u64,
    pub loop_end_beats_bits: u64,
}

impl ShmTransport {
    /// Constructs a [`ShmTransport`] snapshot from the engine's [`Transport`].
    #[must_use]
    pub fn from_engine_transport(t: &Transport) -> Self {
        let (num, den) = t.get_time_signature(t.bar_beat);
        Self {
            playing: u32::from(t.playing),
            recording: u32::from(t.recording),
            sample_pos: t.position_samples.max(0) as u64,
            bpm_bits: f64::from(t.bpm).to_bits(),
            bar_beat_bits: t.bar_beat.to_bits(),
            time_sig_num: u32::from(num).max(if num == 0 { DEFAULT_TIME_SIG_NUM } else { 0 }),
            time_sig_den: u32::from(den).max(if den == 0 { DEFAULT_TIME_SIG_DEN } else { 0 }),
            loop_enabled: u32::from(t.loop_enabled),
            reserved: 0,
            loop_start_beats_bits: t.loop_start.to_bits(),
            loop_end_beats_bits: t.loop_end.to_bits(),
        }
    }

    #[must_use]
    pub const fn is_playing(&self) -> bool {
        self.playing != 0
    }
    #[must_use]
    pub const fn is_recording(&self) -> bool {
        self.recording != 0
    }
    #[must_use]
    pub const fn is_loop_enabled(&self) -> bool {
        self.loop_enabled != 0
    }
    #[must_use]
    pub const fn bpm(&self) -> f64 {
        f64::from_bits(self.bpm_bits)
    }
    #[must_use]
    pub const fn bar_beat(&self) -> f64 {
        f64::from_bits(self.bar_beat_bits)
    }
    #[must_use]
    pub const fn loop_start_beats(&self) -> f64 {
        f64::from_bits(self.loop_start_beats_bits)
    }
    #[must_use]
    pub const fn loop_end_beats(&self) -> f64 {
        f64::from_bits(self.loop_end_beats_bits)
    }
}

/// Atomic SHM slot with identical `#[repr(C)]` ABI to [`ShmTransport`].
#[repr(C)]
#[derive(Debug)]
pub struct ShmAtomicTransport {
    pub playing: AtomicU32,
    pub recording: AtomicU32,
    pub sample_pos: AtomicU64,
    pub bpm_bits: AtomicU64,
    pub bar_beat_bits: AtomicU64,
    pub time_sig_num: AtomicU32,
    pub time_sig_den: AtomicU32,
    pub loop_enabled: AtomicU32,
    pub reserved: AtomicU32,
    pub loop_start_beats_bits: AtomicU64,
    pub loop_end_beats_bits: AtomicU64,
}

impl ShmAtomicTransport {
    /// Stores a [`ShmTransport`] snapshot atomically.
    pub fn store(&self, t: ShmTransport) {
        let ord = Ordering::Relaxed;
        self.playing.store(t.playing, ord);
        self.recording.store(t.recording, ord);
        self.sample_pos.store(t.sample_pos, ord);
        self.bpm_bits.store(t.bpm_bits, ord);
        self.bar_beat_bits.store(t.bar_beat_bits, ord);
        self.time_sig_num.store(t.time_sig_num, ord);
        self.time_sig_den.store(t.time_sig_den, ord);
        self.loop_enabled.store(t.loop_enabled, ord);
        self.reserved.store(0, ord);
        self.loop_start_beats_bits
            .store(t.loop_start_beats_bits, ord);
        self.loop_end_beats_bits.store(t.loop_end_beats_bits, ord);
    }

    /// Loads the [`ShmTransport`] snapshot atomically.
    #[must_use]
    pub fn load(&self) -> ShmTransport {
        let ord = Ordering::Relaxed;
        ShmTransport {
            playing: self.playing.load(ord),
            recording: self.recording.load(ord),
            sample_pos: self.sample_pos.load(ord),
            bpm_bits: self.bpm_bits.load(ord),
            bar_beat_bits: self.bar_beat_bits.load(ord),
            time_sig_num: self.time_sig_num.load(ord),
            time_sig_den: self.time_sig_den.load(ord),
            loop_enabled: self.loop_enabled.load(ord),
            reserved: 0,
            loop_start_beats_bits: self.loop_start_beats_bits.load(ord),
            loop_end_beats_bits: self.loop_end_beats_bits.load(ord),
        }
    }
}

/// Typed `#[repr(C)]` shared-memory header placed at byte offset `0` (`256` bytes).
#[repr(C)]
#[derive(Debug)]
pub struct PluginShmHeader {
    pub magic: u32,
    pub version: u32,
    pub ready: AtomicU32,
    pub shutdown_request: AtomicU32,
    pub sample_rate_bits: AtomicU32,
    pub block_size: AtomicU32,
    pub num_in_channels: AtomicU32,
    pub num_out_channels: AtomicU32,
    pub aux_out_buses: AtomicU32,
    pub sidechain_in_channels: AtomicU32,
    pub block_request_counter: AtomicU32,
    pub block_response_counter: AtomicU32,
    pub ctrl_request_type: AtomicU32,
    pub ctrl_request_counter: AtomicU32,
    pub ctrl_response_counter: AtomicU32,
    pub ctrl_status: AtomicU32,
    pub ctrl_payload_len: AtomicU32,
    /// Current plugin latency in samples (typed atomic; zero raw offset hacks).
    pub latency_samples: AtomicU32,
    pub tail_samples: AtomicU32,
    pub state_dirty: AtomicU32,
    pub gui_mode: AtomicU32,
    pub gui_parent_api: AtomicU32,
    pub gui_parent_window: AtomicU64,
    pub gui_width: AtomicU32,
    pub gui_height: AtomicU32,
    pub mod_slot_count: AtomicU32,
    pub mod_stride: AtomicU32,
    pub mod_slot_param_ids: [AtomicU32; MAX_MOD_SLOTS],
    pub transport: ShmAtomicTransport,
    pub reserved: [u32; 4],
}

impl PluginShmHeader {
    pub fn set_sample_rate(&self, sample_rate: f32) {
        self.sample_rate_bits
            .store(sample_rate.to_bits(), Ordering::Release);
    }
    #[must_use]
    pub fn sample_rate(&self) -> f32 {
        f32::from_bits(self.sample_rate_bits.load(Ordering::Acquire))
    }
    pub fn write_transport(&self, transport: ShmTransport) {
        self.transport.store(transport);
    }
    #[must_use]
    pub fn read_transport(&self) -> ShmTransport {
        self.transport.load()
    }
    #[must_use]
    pub fn is_ready(&self) -> bool {
        self.ready.load(Ordering::Acquire) != 0
    }
    #[must_use]
    pub fn is_shutdown_requested(&self) -> bool {
        self.shutdown_request.load(Ordering::Acquire) != 0
    }
    #[must_use]
    pub fn latency_samples(&self) -> u32 {
        self.latency_samples.load(Ordering::Acquire)
    }
    #[must_use]
    pub fn tail_samples(&self) -> u32 {
        self.tail_samples.load(Ordering::Acquire)
    }
    /// Atomically consumes and clears the `state_dirty` flag.
    #[must_use]
    pub fn take_state_dirty(&self) -> bool {
        self.state_dirty.swap(0, Ordering::AcqRel) != 0
    }
    /// Initializes header metadata from `params`.
    fn init_header(&self, params: ShmInitParams, layout: PluginShmLayout) {
        let ord = Ordering::Relaxed;
        self.set_sample_rate(params.sample_rate);
        self.block_size
            .store(params.max_block_size.min(layout.max_frames) as u32, ord);
        self.num_in_channels
            .store(params.num_in_channels.min(layout.max_channels) as u32, ord);
        self.num_out_channels
            .store(params.num_out_channels.min(layout.max_channels) as u32, ord);
        self.aux_out_buses.store(params.aux_out_buses as u32, ord);
        self.sidechain_in_channels
            .store(params.sidechain_in_channels as u32, ord);
        self.mod_stride.store(DEFAULT_AUDIO_RATE_MOD_STRIDE, ord);
    }
}

const _: () = {
    assert!(size_of::<ShmTransport>() == 64);
    assert!(size_of::<ShmAtomicTransport>() == size_of::<ShmTransport>());
    assert!(align_of::<ShmAtomicTransport>() == align_of::<ShmTransport>());
    assert!(size_of::<PluginShmHeader>() == 256);
    assert!(align_of::<PluginShmHeader>() == 8);
    assert!(size_of::<ShmParamEvent>() == 16);
    assert!(size_of::<ShmParamEcho>() == 16);
    assert!(size_of::<ShmMidiEvent>() == 16);
};

/// Sample-accurate host -> plugin parameter change event (`16` bytes, `#[repr(C)]`).
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct ShmParamEvent {
    pub param_id: u32,
    pub sample_offset: u32,
    pub value: f64,
}

/// Plugin -> host parameter echo event (`16` bytes, `#[repr(C)]`).
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct ShmParamEcho {
    pub param_id: u32,
    pub flags: u32,
    pub value: f64,
}

/// Sample-accurate bidirectional MIDI / MPE / CLAP note-expression event (`16` bytes).
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct ShmMidiEvent {
    pub sample_offset: u32,
    pub status: u8,
    pub data1: u8,
    pub data2: u8,
    pub port: u8,
    pub note_id: i32,
    pub expression_value: f32,
}

impl ShmMidiEvent {
    #[must_use]
    pub fn from_timed_midi_event(timed: &TimedMidiEvent, port: u8) -> Self {
        if let MidiEvent::NoteExpression {
            channel,
            note,
            expression,
        } = timed.event
        {
            return Self {
                sample_offset: timed.timing,
                status: SHM_MIDI_STATUS_NOTE_EXPRESSION,
                data1: channel & 0x0F,
                data2: note & 0x7F,
                port,
                note_id: expression.clap_id(),
                expression_value: expression.value() as f32,
            };
        }
        let [status, data1, data2] = timed.event.to_raw();
        Self {
            sample_offset: timed.timing,
            status,
            data1,
            data2,
            port,
            note_id: -1,
            expression_value: 0.0,
        }
    }

    /// Decodes back into an engine [`TimedMidiEvent`], returning `None` if malformed.
    #[must_use]
    pub fn to_timed_midi_event(&self) -> Option<TimedMidiEvent> {
        if self.status == SHM_MIDI_STATUS_NOTE_EXPRESSION {
            let val = f64::from(self.expression_value);
            let expression = match self.note_id {
                0 => NoteExpression::Volume(val),
                1 => NoteExpression::Pan(val),
                2 => NoteExpression::Tuning(val),
                3 => NoteExpression::Vibrato(val),
                4 => NoteExpression::Expression(val),
                5 => NoteExpression::Brightness(val),
                6 => NoteExpression::Pressure(val),
                _ => return None,
            };
            return Some(TimedMidiEvent {
                timing: self.sample_offset,
                event: MidiEvent::NoteExpression {
                    channel: self.data1 & 0x0F,
                    note: self.data2 & 0x7F,
                    expression,
                },
            });
        }
        Some(TimedMidiEvent {
            timing: self.sample_offset,
            event: MidiEvent::from_raw(&[self.status, self.data1, self.data2])?,
        })
    }
}

/// Lock-free `#[repr(C)]` single-producer, single-consumer ring buffer residing in SHM.
#[repr(C)]
pub struct ShmSpscRing<T: Copy, const CAP: usize> {
    write_idx: AtomicU32,
    _pad0: [u32; RING_CACHELINE_PAD_WORDS],
    read_idx: AtomicU32,
    _pad1: [u32; RING_CACHELINE_PAD_WORDS],
    slots: [UnsafeCell<T>; CAP],
}

// SAFETY: Single-producer / single-consumer slot ownership is synchronized via
// `Release`/`Acquire` atomic indices; `T` is `Copy + Send`.
unsafe impl<T: Copy + Send, const CAP: usize> Sync for ShmSpscRing<T, CAP> {}

impl<T: Copy, const CAP: usize> fmt::Debug for ShmSpscRing<T, CAP> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ShmSpscRing")
            .field("capacity", &CAP)
            .field("len", &self.len())
            .finish()
    }
}

impl<T: Copy, const CAP: usize> ShmSpscRing<T, CAP> {
    const ASSERT_POWER_OF_TWO: () = {
        assert!(CAP >= MIN_RING_CAPACITY && CAP.is_power_of_two());
    };
    const MASK: usize = CAP - 1;

    #[must_use]
    pub const fn capacity(&self) -> usize {
        let () = Self::ASSERT_POWER_OF_TWO;
        CAP
    }

    #[must_use]
    pub fn len(&self) -> usize {
        let w = self.write_idx.load(Ordering::Acquire);
        let r = self.read_idx.load(Ordering::Acquire);
        (w.wrapping_sub(r) as usize).min(CAP)
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn reset_indices(&self) {
        self.write_idx.store(0, Ordering::Relaxed);
        self.read_idx.store(0, Ordering::Relaxed);
    }

    /// # Safety
    /// Caller must uphold single-producer exclusivity on this ring.
    unsafe fn push_unchecked(&self, item: T) -> Result<(), T> {
        let () = Self::ASSERT_POWER_OF_TWO;
        let write = self.write_idx.load(Ordering::Relaxed);
        let read = self.read_idx.load(Ordering::Acquire);
        if (write.wrapping_sub(read) as usize) >= CAP {
            return Err(item);
        }
        // SAFETY: Masked slot is `< CAP`; single producer owns it until `Release`.
        unsafe { self.slots[(write as usize) & Self::MASK].get().write(item) };
        self.write_idx
            .store(write.wrapping_add(1), Ordering::Release);
        Ok(())
    }

    /// # Safety
    /// Caller must uphold single-consumer exclusivity on this ring.
    unsafe fn pop_unchecked(&self) -> Option<T> {
        let () = Self::ASSERT_POWER_OF_TWO;
        let read = self.read_idx.load(Ordering::Relaxed);
        let write = self.write_idx.load(Ordering::Acquire);
        let avail = write.wrapping_sub(read) as usize;
        if avail == 0 || avail > CAP {
            return None;
        }
        // SAFETY: Masked slot is `< CAP`; `Acquire` pairs with producer `Release`.
        let item = unsafe { self.slots[(read as usize) & Self::MASK].get().read() };
        self.read_idx.store(read.wrapping_add(1), Ordering::Release);
        Some(item)
    }
}

macro_rules! impl_ring_half_metrics {
    ($ty:ident) => {
        impl<T: Copy, const CAP: usize> $ty<'_, T, CAP> {
            #[must_use]
            pub fn len(&self) -> usize {
                self.ring.len()
            }
            #[must_use]
            pub fn is_empty(&self) -> bool {
                self.ring.is_empty()
            }
            #[must_use]
            pub const fn capacity(&self) -> usize {
                self.ring.capacity()
            }
        }
    };
}

/// Typed producer half of a [`ShmSpscRing`] (push-only ownership).
#[derive(Debug)]
pub struct ShmSpscProducer<'a, T: Copy, const CAP: usize> {
    ring: &'a ShmSpscRing<T, CAP>,
}

impl_ring_half_metrics!(ShmSpscProducer);

impl<T: Copy, const CAP: usize> ShmSpscProducer<'_, T, CAP> {
    /// Attempts to enqueue `item`.
    ///
    /// # Errors
    /// Returns `Err(item)` when the ring is full.
    pub fn try_push(&mut self, item: T) -> Result<(), T> {
        // SAFETY: Exclusively constructed by the designated producer view.
        unsafe { self.ring.push_unchecked(item) }
    }
}

/// Typed consumer half of a [`ShmSpscRing`] (pop-only ownership).
#[derive(Debug)]
pub struct ShmSpscConsumer<'a, T: Copy, const CAP: usize> {
    ring: &'a ShmSpscRing<T, CAP>,
}

impl_ring_half_metrics!(ShmSpscConsumer);

impl<T: Copy, const CAP: usize> ShmSpscConsumer<'_, T, CAP> {
    #[must_use]
    pub fn try_pop(&mut self) -> Option<T> {
        // SAFETY: Exclusively constructed by the designated consumer view.
        unsafe { self.ring.pop_unchecked() }
    }

    /// Drains up to `dest.len()` queued items into `dest`, returning the count written.
    pub fn drain_into(&mut self, dest: &mut [T]) -> usize {
        let mut count = 0;
        for slot in dest.iter_mut() {
            let Some(item) = self.try_pop() else {
                break;
            };
            *slot = item;
            count += 1;
        }
        count
    }
}

/// Type aliases for the four typed SHM SPSC rings and halves.
pub type ParamInRing = ShmSpscRing<ShmParamEvent, PARAM_IN_RING_CAPACITY>;
pub type ParamEchoRing = ShmSpscRing<ShmParamEcho, PARAM_ECHO_RING_CAPACITY>;
pub type MidiInRing = ShmSpscRing<ShmMidiEvent, MIDI_IN_RING_CAPACITY>;
pub type MidiOutRing = ShmSpscRing<ShmMidiEvent, MIDI_OUT_RING_CAPACITY>;
pub type ParamInProducer<'a> = ShmSpscProducer<'a, ShmParamEvent, PARAM_IN_RING_CAPACITY>;
pub type ParamInConsumer<'a> = ShmSpscConsumer<'a, ShmParamEvent, PARAM_IN_RING_CAPACITY>;
pub type ParamEchoProducer<'a> = ShmSpscProducer<'a, ShmParamEcho, PARAM_ECHO_RING_CAPACITY>;
pub type ParamEchoConsumer<'a> = ShmSpscConsumer<'a, ShmParamEcho, PARAM_ECHO_RING_CAPACITY>;
pub type MidiInProducer<'a> = ShmSpscProducer<'a, ShmMidiEvent, MIDI_IN_RING_CAPACITY>;
pub type MidiInConsumer<'a> = ShmSpscConsumer<'a, ShmMidiEvent, MIDI_IN_RING_CAPACITY>;
pub type MidiOutProducer<'a> = ShmSpscProducer<'a, ShmMidiEvent, MIDI_OUT_RING_CAPACITY>;
pub type MidiOutConsumer<'a> = ShmSpscConsumer<'a, ShmMidiEvent, MIDI_OUT_RING_CAPACITY>;

/// Errors returned when validating or attaching to a binary plugin SHM layout.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProtocolError {
    LayoutOverflow,
    BufferTooSmall {
        actual: usize,
        required: usize,
    },
    UnalignedBase {
        address: usize,
        required_align: usize,
    },
    InvalidMagic {
        found: u32,
        expected: u32,
    },
    UnsupportedVersion {
        found: u32,
        expected: u32,
    },
}

impl fmt::Display for ProtocolError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::LayoutOverflow => f.write_str("plugin SHM layout overflow"),
            Self::BufferTooSmall { actual, required } => write!(f, "SHM {actual} < {required} B"),
            Self::UnalignedBase {
                address,
                required_align,
            } => write!(f, "SHM 0x{address:x} align<{required_align}"),
            Self::InvalidMagic { found, expected } => {
                write!(f, "SHM magic 0x{found:08x} != 0x{expected:08x}")
            }
            Self::UnsupportedVersion { found, expected } => {
                write!(f, "SHM ver {found} != {expected}")
            }
        }
    }
}

impl std::error::Error for ProtocolError {}

#[must_use]
const fn checked_align_up(value: usize, align: usize) -> Option<usize> {
    if align == 0 || !align.is_power_of_two() {
        return None;
    }
    match value.checked_add(align - 1) {
        Some(added) => Some(added & !(align - 1)),
        None => None,
    }
}

macro_rules! const_try {
    ($expr:expr) => {
        match $expr {
            Some(v) => v,
            None => return None,
        }
    };
}

#[must_use]
const fn place_region(cursor: usize, size: usize) -> Option<(usize, usize)> {
    let off = const_try!(checked_align_up(cursor, SHM_REGION_ALIGN));
    Some((off, const_try!(off.checked_add(size))))
}

/// Computed, overflow-checked byte geometry of a binary plugin SHM mapping.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PluginShmLayout {
    pub max_channels: usize,
    pub max_frames: usize,
    pub max_mod_slots: usize,
    pub ctrl_scratch_size: usize,
    pub header_offset: usize,
    pub param_in_ring_offset: usize,
    pub param_echo_ring_offset: usize,
    pub midi_in_ring_offset: usize,
    pub midi_out_ring_offset: usize,
    pub audio_in_offset: usize,
    pub audio_in_bytes: usize,
    pub audio_out_offset: usize,
    pub audio_out_bytes: usize,
    pub mod_slab_offset: usize,
    pub mod_slab_bytes: usize,
    pub ctrl_scratch_offset: usize,
    pub total_size: usize,
}

impl PluginShmLayout {
    /// Canonical production SHM layout (`32` ch × `8192` frames + `16` mod slots + `4 MiB` scratch).
    pub const DEFAULT: Self = match Self::compute(
        MAX_PLANAR_CHANNELS,
        MAX_PLANAR_FRAMES,
        MAX_MOD_SLOTS,
        SHM_CTRL_SCRATCH_SIZE,
    ) {
        Some(layout) => layout,
        None => panic!("default PluginShmLayout dimensions overflowed usize"),
    };

    /// Computes a validated, cache-line-aligned layout with overflow-checked arithmetic.
    #[must_use]
    pub const fn compute(
        max_channels: usize,
        max_frames: usize,
        max_mod_slots: usize,
        ctrl_scratch_size: usize,
    ) -> Option<Self> {
        if max_channels == 0
            || max_frames == 0
            || max_mod_slots == 0
            || max_mod_slots > MAX_MOD_SLOTS
        {
            return None;
        }
        let channel_bytes = const_try!(max_frames.checked_mul(size_of::<f32>()));
        let audio_bytes = const_try!(max_channels.checked_mul(channel_bytes));
        let mod_bytes = const_try!(max_mod_slots.checked_mul(channel_bytes));

        let (param_in_ring_offset, c) = const_try!(place_region(
            size_of::<PluginShmHeader>(),
            size_of::<ParamInRing>()
        ));
        let (param_echo_ring_offset, c) = const_try!(place_region(c, size_of::<ParamEchoRing>()));
        let (midi_in_ring_offset, c) = const_try!(place_region(c, size_of::<MidiInRing>()));
        let (midi_out_ring_offset, c) = const_try!(place_region(c, size_of::<MidiOutRing>()));
        let (audio_in_offset, c) = const_try!(place_region(c, audio_bytes));
        let (audio_out_offset, c) = const_try!(place_region(c, audio_bytes));
        let (mod_slab_offset, c) = const_try!(place_region(c, mod_bytes));
        let (ctrl_scratch_offset, c) = const_try!(place_region(c, ctrl_scratch_size));
        let total_size = const_try!(checked_align_up(c, SHM_PAGE_ALIGN));

        Some(Self {
            max_channels,
            max_frames,
            max_mod_slots,
            ctrl_scratch_size,
            header_offset: 0,
            param_in_ring_offset,
            param_echo_ring_offset,
            midi_in_ring_offset,
            midi_out_ring_offset,
            audio_in_offset,
            audio_in_bytes: audio_bytes,
            audio_out_offset,
            audio_out_bytes: audio_bytes,
            mod_slab_offset,
            mod_slab_bytes: mod_bytes,
            ctrl_scratch_offset,
            total_size,
        })
    }

    /// Validates that a backing buffer of `actual` bytes covers this layout.
    ///
    /// # Errors
    /// Returns [`ProtocolError::BufferTooSmall`] when `actual < self.total_size`.
    pub const fn validate_buffer_len(&self, actual: usize) -> Result<(), ProtocolError> {
        if actual < self.total_size {
            Err(ProtocolError::BufferTooSmall {
                actual,
                required: self.total_size,
            })
        } else {
            Ok(())
        }
    }

    #[must_use]
    pub const fn audio_in_channel_range(&self, ch: usize, frames: usize) -> Option<Range<usize>> {
        self.planar_slot_range(self.audio_in_offset, self.max_channels, ch, frames)
    }
    #[must_use]
    pub const fn audio_out_channel_range(&self, ch: usize, frames: usize) -> Option<Range<usize>> {
        self.planar_slot_range(self.audio_out_offset, self.max_channels, ch, frames)
    }
    #[must_use]
    pub const fn mod_slot_range(&self, slot: usize, frames: usize) -> Option<Range<usize>> {
        self.planar_slot_range(self.mod_slab_offset, self.max_mod_slots, slot, frames)
    }
    #[must_use]
    pub const fn ctrl_scratch_range(&self, len: usize) -> Option<Range<usize>> {
        if len > self.ctrl_scratch_size {
            return None;
        }
        let end = const_try!(self.ctrl_scratch_offset.checked_add(len));
        if end <= self.total_size {
            Some(self.ctrl_scratch_offset..end)
        } else {
            None
        }
    }
    #[must_use]
    const fn planar_slot_range(
        &self,
        slab_offset: usize,
        max_slots: usize,
        slot: usize,
        frames: usize,
    ) -> Option<Range<usize>> {
        if slot >= max_slots || frames > self.max_frames {
            return None;
        }
        let stride = const_try!(self.max_frames.checked_mul(size_of::<f32>()));
        let start = const_try!(slab_offset.checked_add(const_try!(slot.checked_mul(stride))));
        let end = const_try!(start.checked_add(const_try!(frames.checked_mul(size_of::<f32>()))));
        if end <= self.total_size {
            Some(start..end)
        } else {
            None
        }
    }
}

/// Initial stream geometry written into a freshly allocated plugin SHM segment.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ShmInitParams {
    pub sample_rate: f32,
    pub max_block_size: usize,
    pub num_in_channels: usize,
    pub num_out_channels: usize,
    pub aux_out_buses: usize,
    pub sidechain_in_channels: usize,
}

/// Initializes a freshly created SHM buffer with zeroed rings/slabs and a typed [`PluginShmHeader`].
///
/// # Errors
/// Returns [`ProtocolError`] if `buf` is too small or misaligned for `layout`.
pub fn init_plugin_shm(
    buf: &mut [u8],
    layout: PluginShmLayout,
    params: ShmInitParams,
) -> Result<(), ProtocolError> {
    layout.validate_buffer_len(buf.len())?;
    let base_addr = buf.as_ptr() as usize;
    let required_align = align_of::<PluginShmHeader>();
    if !base_addr.is_multiple_of(required_align) {
        return Err(ProtocolError::UnalignedBase {
            address: base_addr,
            required_align,
        });
    }
    buf[..layout.total_size].fill(0);

    let header_ptr = buf.as_mut_ptr().cast::<()>().cast::<PluginShmHeader>();
    // SAFETY: `buf` is uniquely borrowed, aligned to `PluginShmHeader`, and >= `layout.total_size`.
    unsafe {
        (*header_ptr).magic = PLUGIN_SHM_MAGIC;
        (*header_ptr).version = PLUGIN_SHM_VERSION;
        (*header_ptr).init_header(params, layout);
    }
    Ok(())
}

/// Validated low-level shared-memory view providing typed header and ring pointers.
#[derive(Debug, Clone, Copy)]
pub struct PluginShmView<'a> {
    base: NonNull<u8>,
    len: usize,
    layout: PluginShmLayout,
    _marker: PhantomData<&'a [u8]>,
}

impl<'a> PluginShmView<'a> {
    /// Attaches to an initialized shared-memory region, validating bounds, alignment, magic, and version.
    ///
    /// # Errors
    /// Returns [`ProtocolError`] if any validation check fails.
    pub fn from_raw_parts(
        base: NonNull<u8>,
        len: usize,
        layout: PluginShmLayout,
    ) -> Result<Self, ProtocolError> {
        layout.validate_buffer_len(len)?;
        let addr = base.as_ptr() as usize;
        let required_align = align_of::<PluginShmHeader>();
        if !addr.is_multiple_of(required_align) {
            return Err(ProtocolError::UnalignedBase {
                address: addr,
                required_align,
            });
        }
        let header_ptr = base.as_ptr().cast::<()>().cast::<PluginShmHeader>();
        // SAFETY: Alignment and length validated above; `magic`/`version` are read-only post-init.
        let (magic, version) = unsafe { ((*header_ptr).magic, (*header_ptr).version) };
        if magic != PLUGIN_SHM_MAGIC {
            return Err(ProtocolError::InvalidMagic {
                found: magic,
                expected: PLUGIN_SHM_MAGIC,
            });
        }
        if version != PLUGIN_SHM_VERSION {
            return Err(ProtocolError::UnsupportedVersion {
                found: version,
                expected: PLUGIN_SHM_VERSION,
            });
        }
        Ok(Self {
            base,
            len,
            layout,
            _marker: PhantomData,
        })
    }

    /// Attaches to an initialized shared-memory byte slice.
    ///
    /// # Errors
    /// Returns [`ProtocolError`] if validation fails.
    pub fn attach(bytes: &'a [u8], layout: PluginShmLayout) -> Result<Self, ProtocolError> {
        let base =
            NonNull::new(bytes.as_ptr().cast_mut()).ok_or(ProtocolError::BufferTooSmall {
                actual: 0,
                required: layout.total_size,
            })?;
        Self::from_raw_parts(base, bytes.len(), layout)
    }

    #[must_use]
    pub const fn layout(&self) -> PluginShmLayout {
        self.layout
    }
    #[must_use]
    pub const fn len(&self) -> usize {
        self.len
    }
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.len == 0
    }
    #[must_use]
    pub const fn header(&self) -> &'a PluginShmHeader {
        // SAFETY: Validated in `from_raw_parts`; all mutable header fields are atomics.
        unsafe { &*self.base.as_ptr().cast::<()>().cast::<PluginShmHeader>() }
    }
    #[must_use]
    const fn ring_at<T: Copy, const CAP: usize>(&self, offset: usize) -> &'a ShmSpscRing<T, CAP> {
        // SAFETY: `offset` is `SHM_REGION_ALIGN`-aligned inside `layout.total_size <= self.len`;
        // internal mutation uses atomics + `UnsafeCell`.
        unsafe {
            &*self
                .base
                .as_ptr()
                .add(offset)
                .cast::<()>()
                .cast::<ShmSpscRing<T, CAP>>()
        }
    }
    // SAFETY: Caller guarantees `r` is a validated 4B-aligned `PluginShmLayout` range with no concurrent writer.
    #[must_use]
    const unsafe fn f32_slice(&self, r: Range<usize>) -> &'a [f32] {
        // SAFETY: Caller verified `r` from `PluginShmLayout` (4B-aligned, in bounds, disjoint).
        unsafe {
            core::slice::from_raw_parts(
                self.base.as_ptr().add(r.start).cast::<()>().cast::<f32>(),
                (r.end - r.start) / size_of::<f32>(),
            )
        }
    }
    // SAFETY: Caller guarantees `r` is a validated 4B-aligned `PluginShmLayout` range with exclusive access.
    #[must_use]
    const unsafe fn f32_slice_mut(&self, r: Range<usize>) -> &'a mut [f32] {
        // SAFETY: Caller verified `r` from `PluginShmLayout` and enforces single-writer ownership.
        unsafe {
            core::slice::from_raw_parts_mut(
                self.base.as_ptr().add(r.start).cast::<()>().cast::<f32>(),
                (r.end - r.start) / size_of::<f32>(),
            )
        }
    }
    // SAFETY: Caller guarantees the control scratch window has no concurrent writer during RPC read.
    #[must_use]
    unsafe fn ctrl_slice(&self, len: usize) -> Option<&'a [u8]> {
        let r = self.layout.ctrl_scratch_range(len)?;
        // SAFETY: `r` is in bounds and synchronized by control RPC handshake.
        Some(unsafe {
            core::slice::from_raw_parts(self.base.as_ptr().add(r.start), r.end - r.start)
        })
    }
    // SAFETY: Caller guarantees exclusive ownership of the control scratch window during RPC write.
    #[must_use]
    unsafe fn ctrl_slice_mut(&self, len: usize) -> Option<&'a mut [u8]> {
        let r = self.layout.ctrl_scratch_range(len)?;
        // SAFETY: `r` is in bounds and exclusively owned during control RPC staging.
        Some(unsafe {
            core::slice::from_raw_parts_mut(self.base.as_ptr().add(r.start), r.end - r.start)
        })
    }
}

macro_rules! impl_role_view_common {
    ($ty:ident) => {
        impl<'a> $ty<'a> {
            /// # Errors
            /// Returns [`ProtocolError`] if the SHM segment fails validation.
            pub fn from_raw_parts(
                base: NonNull<u8>,
                len: usize,
                layout: PluginShmLayout,
            ) -> Result<Self, ProtocolError> {
                Ok(Self {
                    view: PluginShmView::from_raw_parts(base, len, layout)?,
                })
            }

            /// # Errors
            /// Returns [`ProtocolError`] if the SHM segment fails validation.
            pub fn attach(bytes: &'a [u8], layout: PluginShmLayout) -> Result<Self, ProtocolError> {
                Ok(Self {
                    view: PluginShmView::attach(bytes, layout)?,
                })
            }

            #[must_use]
            pub const fn header(&self) -> &'a PluginShmHeader {
                self.view.header()
            }

            #[must_use]
            pub const fn layout(&self) -> PluginShmLayout {
                self.view.layout()
            }

            #[must_use]
            pub fn ctrl_scratch(&self, len: usize) -> Option<&[u8]> {
                // SAFETY: Synchronized by control RPC handshake.
                unsafe { self.view.ctrl_slice(len) }
            }

            #[must_use]
            pub fn ctrl_scratch_mut(&mut self, len: usize) -> Option<&mut [u8]> {
                // SAFETY: `&mut self` + control RPC handshake enforce exclusive write access.
                unsafe { self.view.ctrl_slice_mut(len) }
            }
        }
    };
}

/// Host (DAW)-side typed SHM view enforcing disjoint producer/consumer and slab ownership.
#[derive(Debug)]
pub struct PluginShmHostView<'a> {
    view: PluginShmView<'a>,
}

impl_role_view_common!(PluginShmHostView);

impl<'a> PluginShmHostView<'a> {
    #[must_use]
    pub const fn param_in_producer(&self) -> ParamInProducer<'a> {
        ShmSpscProducer {
            ring: self.view.ring_at(self.view.layout.param_in_ring_offset),
        }
    }
    #[must_use]
    pub const fn param_echo_consumer(&self) -> ParamEchoConsumer<'a> {
        ShmSpscConsumer {
            ring: self.view.ring_at(self.view.layout.param_echo_ring_offset),
        }
    }
    #[must_use]
    pub const fn midi_in_producer(&self) -> MidiInProducer<'a> {
        ShmSpscProducer {
            ring: self.view.ring_at(self.view.layout.midi_in_ring_offset),
        }
    }
    #[must_use]
    pub const fn midi_out_consumer(&self) -> MidiOutConsumer<'a> {
        ShmSpscConsumer {
            ring: self.view.ring_at(self.view.layout.midi_out_ring_offset),
        }
    }
    #[must_use]
    pub fn audio_in_channel_mut(&mut self, channel: usize, frames: usize) -> Option<&mut [f32]> {
        let r = self.view.layout.audio_in_channel_range(channel, frames)?;
        // SAFETY: `&mut self` guarantees exclusive host-side write access to `audio_in_slab`.
        Some(unsafe { self.view.f32_slice_mut(r) })
    }
    #[must_use]
    pub fn audio_out_channel(&self, channel: usize, frames: usize) -> Option<&[f32]> {
        let r = self.view.layout.audio_out_channel_range(channel, frames)?;
        // SAFETY: Read-only view of daemon-produced `audio_out_slab` after block completion.
        Some(unsafe { self.view.f32_slice(r) })
    }
    #[must_use]
    pub fn mod_slot_mut(&mut self, slot: usize, frames: usize) -> Option<&mut [f32]> {
        let r = self.view.layout.mod_slot_range(slot, frames)?;
        // SAFETY: `&mut self` guarantees exclusive host-side write access to `mod_slab`.
        Some(unsafe { self.view.f32_slice_mut(r) })
    }
}

/// Daemon (plugin process)-side typed SHM view enforcing the exact dual ownership.
#[derive(Debug)]
pub struct PluginShmDaemonView<'a> {
    view: PluginShmView<'a>,
}

impl_role_view_common!(PluginShmDaemonView);

impl<'a> PluginShmDaemonView<'a> {
    #[must_use]
    pub const fn param_in_consumer(&self) -> ParamInConsumer<'a> {
        ShmSpscConsumer {
            ring: self.view.ring_at(self.view.layout.param_in_ring_offset),
        }
    }
    #[must_use]
    pub const fn param_echo_producer(&self) -> ParamEchoProducer<'a> {
        ShmSpscProducer {
            ring: self.view.ring_at(self.view.layout.param_echo_ring_offset),
        }
    }
    #[must_use]
    pub const fn midi_in_consumer(&self) -> MidiInConsumer<'a> {
        ShmSpscConsumer {
            ring: self.view.ring_at(self.view.layout.midi_in_ring_offset),
        }
    }
    #[must_use]
    pub const fn midi_out_producer(&self) -> MidiOutProducer<'a> {
        ShmSpscProducer {
            ring: self.view.ring_at(self.view.layout.midi_out_ring_offset),
        }
    }
    #[must_use]
    pub fn audio_in_channel(&self, channel: usize, frames: usize) -> Option<&[f32]> {
        let r = self.view.layout.audio_in_channel_range(channel, frames)?;
        // SAFETY: Read-only access to host-produced `audio_in_slab` during active block.
        Some(unsafe { self.view.f32_slice(r) })
    }
    #[must_use]
    pub fn audio_out_channel_mut(&mut self, channel: usize, frames: usize) -> Option<&mut [f32]> {
        let r = self.view.layout.audio_out_channel_range(channel, frames)?;
        // SAFETY: `&mut self` guarantees exclusive daemon-side write access to `audio_out_slab`.
        Some(unsafe { self.view.f32_slice_mut(r) })
    }
    #[must_use]
    pub fn mod_slot(&self, slot: usize, frames: usize) -> Option<&[f32]> {
        let r = self.view.layout.mod_slot_range(slot, frames)?;
        // SAFETY: Read-only access to host-produced `mod_slab` during active block.
        Some(unsafe { self.view.f32_slice(r) })
    }
}
