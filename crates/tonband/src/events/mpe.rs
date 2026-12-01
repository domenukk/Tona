//! Allocation-free `no_std` MIDI Polyphonic Expression (MPE) v1.1 RPN state machine and voice router.
//!
//! Tracks MPE Lower and Upper Zones via MPE Configuration Messages (MCM, `RPN #6`) and
//! independent Manager/Member Pitch Bend Sensitivity (`RPN #0`), implementing MPE v1.1
//! Appendix B overlapping channel stealing, pre-NoteOn controller reset triplets, and
//! fixed-array (`[MpeChannelSlot; 16]`) voice allocation with proper `0x90 vel=0` NoteOff handling.

use core::ops::RangeInclusive;

use serde::{Deserialize, Serialize};

use super::midi::MidiEvent;

/// Total number of MIDI 1.0 channels (`0..=15`).
pub const MIDI_CHANNEL_COUNT: usize = 16;
/// Zero-based MIDI channel index for the Lower Zone Manager Channel (MIDI Ch 1).
pub const MPE_LOWER_MANAGER_CHANNEL: u8 = 0;
/// Zero-based MIDI channel index for the Upper Zone Manager Channel (MIDI Ch 16).
pub const MPE_UPPER_MANAGER_CHANNEL: u8 = 15;
/// Maximum member channels in a single MPE zone (`15` when the opposing zone is inactive).
pub const MAX_MPE_MEMBER_COUNT: u8 = 15;
/// Maximum combined member channels when both zones are active (channels `1..=14`).
pub const MAX_DUAL_ZONE_MEMBER_COUNT: u8 = 14;
/// Default Manager Channel pitch bend sensitivity in semitones per MPE v1.1 (`2.0`).
pub const DEFAULT_MANAGER_PITCH_BEND_SEMITONES: f32 = 2.0;
/// Default Member Channel pitch bend sensitivity in semitones per MPE v1.1 (`48.0`).
pub const DEFAULT_MEMBER_PITCH_BEND_SEMITONES: f32 = 48.0;
/// Maximum accepted pitch bend sensitivity in semitones (`96`).
pub const MAX_PITCH_BEND_SEMITONES: u8 = 96;
/// Maximum simultaneous stacked notes tracked per member channel without heap allocation.
pub const MAX_NOTES_PER_MPE_CHANNEL: usize = 8;

/// MIDI CC number for RPN MSB (`CC#101`).
pub const MIDI_CC_RPN_MSB: u8 = 101;
/// MIDI CC number for RPN LSB (`CC#100`).
pub const MIDI_CC_RPN_LSB: u8 = 100;
/// MIDI CC number for NRPN MSB (`CC#99`).
pub const MIDI_CC_NRPN_MSB: u8 = 99;
/// MIDI CC number for NRPN LSB (`CC#98`).
pub const MIDI_CC_NRPN_LSB: u8 = 98;
/// MIDI CC number for Data Entry MSB (`CC#6`).
pub const MIDI_CC_DATA_ENTRY_MSB: u8 = 6;
/// MIDI CC number for Data Entry LSB (`CC#38`).
pub const MIDI_CC_DATA_ENTRY_LSB: u8 = 38;
/// MIDI CC number for MPE per-note Timbre / Slide (`CC#74`).
pub const MIDI_CC_MPE_TIMBRE: u8 = 74;

const RPN_NULL_VALUE: u8 = 127;
const RPN_PITCH_BEND_MSB: u8 = 0;
const RPN_PITCH_BEND_LSB: u8 = 0;
const RPN_MCM_MSB: u8 = 0;
const RPN_MCM_LSB: u8 = 6;

const MIDI_STATUS_NOTE_OFF: u8 = 0x80;
const MIDI_STATUS_NOTE_ON: u8 = 0x90;
const MIDI_STATUS_CONTROL_CHANGE: u8 = 0xB0;
const MIDI_STATUS_CHANNEL_PRESSURE: u8 = 0xD0;
const MIDI_STATUS_PITCH_BEND: u8 = 0xE0;
const MIDI_STATUS_MASK: u8 = 0xF0;
const MIDI_CHANNEL_MASK: u8 = 0x0F;
const MIDI_DATA_MASK: u8 = 0x7F;
const PITCH_BEND_CENTER_LSB: u8 = 0x00;
const PITCH_BEND_CENTER_MSB: u8 = 0x40;
const MIDI_MAX_DATA_F32: f32 = 127.0;
const CENTS_PER_SEMITONE_F32: f32 = 100.0;
const MAX_CENTS_BYTE: u8 = 99;

/// MPE v1.1 Zone polarity (Lower Zone anchored at channel 0, Upper Zone anchored at channel 15).
#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum MpeZoneKind {
    /// Lower Zone: Manager Channel `0`, Member Channels `1..=N`.
    Lower = 0,
    /// Upper Zone: Manager Channel `15`, Member Channels `(15 - N)..=14`.
    Upper = 1,
}

impl MpeZoneKind {
    /// Returns the 0-based Manager Channel for this zone kind (`0` for Lower, `15` for Upper).
    #[inline]
    #[must_use]
    pub const fn manager_channel(self) -> u8 {
        match self {
            Self::Lower => MPE_LOWER_MANAGER_CHANNEL,
            Self::Upper => MPE_UPPER_MANAGER_CHANNEL,
        }
    }

    /// Resolves a 0-based channel index into its [`MpeZoneKind`] if it is a valid Manager Channel.
    #[inline]
    #[must_use]
    pub const fn from_manager_channel(channel: u8) -> Option<Self> {
        match channel {
            MPE_LOWER_MANAGER_CHANNEL => Some(Self::Lower),
            MPE_UPPER_MANAGER_CHANNEL => Some(Self::Upper),
            _ => None,
        }
    }
}

/// Active configuration for a single MPE v1.1 Zone (Lower or Upper).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct MpeZoneConfig {
    /// Manager Channel (`0` for Lower Zone, `15` for Upper Zone).
    pub manager_channel: u8,
    /// Number of allocated Member Channels (`1..=15`).
    pub member_count: u8,
    /// Manager Channel pitch bend sensitivity in semitones (default `2.0`).
    pub manager_pitch_bend_range: f32,
    /// Member Channel pitch bend sensitivity in semitones (default `48.0`).
    pub member_pitch_bend_range: f32,
}

impl MpeZoneConfig {
    /// Creates a new [`MpeZoneConfig`] with MPE v1.1 default pitch bend ranges (`2.0` / `48.0`).
    /// Returns `None` if `member_count == 0` or `member_count > 15`.
    #[must_use]
    pub const fn new(kind: MpeZoneKind, member_count: u8) -> Option<Self> {
        if member_count == 0 || member_count > MAX_MPE_MEMBER_COUNT {
            return None;
        }
        Some(Self {
            manager_channel: kind.manager_channel(),
            member_count,
            manager_pitch_bend_range: DEFAULT_MANAGER_PITCH_BEND_SEMITONES,
            member_pitch_bend_range: DEFAULT_MEMBER_PITCH_BEND_SEMITONES,
        })
    }

    /// Returns the zone polarity ([`MpeZoneKind::Lower`] or [`MpeZoneKind::Upper`]).
    #[inline]
    #[must_use]
    pub const fn kind(&self) -> MpeZoneKind {
        if self.manager_channel == MPE_LOWER_MANAGER_CHANNEL {
            MpeZoneKind::Lower
        } else {
            MpeZoneKind::Upper
        }
    }

    /// Returns the inclusive 0-based MIDI channel range owned as Member Channels by this zone.
    #[inline]
    #[must_use]
    pub const fn member_channel_range(&self) -> RangeInclusive<u8> {
        let count = if self.member_count > MAX_MPE_MEMBER_COUNT {
            MAX_MPE_MEMBER_COUNT
        } else if self.member_count == 0 {
            1
        } else {
            self.member_count
        };
        match self.kind() {
            MpeZoneKind::Lower => 1..=count,
            MpeZoneKind::Upper => {
                (MPE_UPPER_MANAGER_CHANNEL - count)..=(MPE_UPPER_MANAGER_CHANNEL - 1)
            }
        }
    }

    /// Returns `true` if `channel` is the Manager Channel of this zone.
    #[inline]
    #[must_use]
    pub const fn is_manager(&self, channel: u8) -> bool {
        (channel & MIDI_CHANNEL_MASK) == self.manager_channel
    }

    /// Returns `true` if `channel` is a Member Channel of this zone.
    #[inline]
    #[must_use]
    pub fn is_member(&self, channel: u8) -> bool {
        self.member_channel_range()
            .contains(&(channel & MIDI_CHANNEL_MASK))
    }

    /// Returns `true` if `channel` belongs to this zone as either Manager or Member.
    #[inline]
    #[must_use]
    pub fn contains(&self, channel: u8) -> bool {
        self.is_manager(channel) || self.is_member(channel)
    }

    fn apply_pitch_bend_range(&mut self, channel: u8, semitones: f32) -> Option<MpeStateChange> {
        if self.is_manager(channel) {
            self.manager_pitch_bend_range = semitones;
        } else if self.is_member(channel) {
            self.member_pitch_bend_range = semitones;
        } else {
            return None;
        }
        Some(MpeStateChange::PitchBendRangeUpdated {
            zone: self.kind(),
            channel,
            semitones,
        })
    }
}

/// State transition emitted when an RPN message mutates [`MpeZoneState`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum MpeStateChange {
    /// An MPE Configuration Message (`RPN #6`) configured or deactivated `zone`.
    ZoneConfigured {
        /// Zone polarity targeted by the MCM.
        zone: MpeZoneKind,
        /// New member count (`0` means deactivated).
        member_count: u8,
    },
    /// Pitch Bend Sensitivity (`RPN #0`) updated a zone's Manager or Member bend range.
    PitchBendRangeUpdated {
        /// Zone whose bend sensitivity was modified.
        zone: MpeZoneKind,
        /// Channel on which `RPN #0` was received.
        channel: u8,
        /// Updated pitch bend sensitivity in semitones.
        semitones: f32,
    },
}

/// Allocation-free `no_std` MPE v1.1 Zone and RPN parser state machine.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct MpeZoneState {
    lower: Option<MpeZoneConfig>,
    upper: Option<MpeZoneConfig>,
    #[serde(skip)]
    rpn_msb: [Option<u8>; MIDI_CHANNEL_COUNT],
    #[serde(skip)]
    rpn_lsb: [Option<u8>; MIDI_CHANNEL_COUNT],
    #[serde(skip)]
    rpn_data_msb: [u8; MIDI_CHANNEL_COUNT],
}

impl Default for MpeZoneState {
    fn default() -> Self {
        Self::new()
    }
}

impl MpeZoneState {
    /// Creates an inactive [`MpeZoneState`] with both Lower and Upper Zones disabled.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            lower: None,
            upper: None,
            rpn_msb: [None; MIDI_CHANNEL_COUNT],
            rpn_lsb: [None; MIDI_CHANNEL_COUNT],
            rpn_data_msb: [0; MIDI_CHANNEL_COUNT],
        }
    }

    /// Returns the active Lower Zone configuration, if enabled.
    #[inline]
    #[must_use]
    pub const fn lower(&self) -> Option<&MpeZoneConfig> {
        self.lower.as_ref()
    }

    /// Returns the active Upper Zone configuration, if enabled.
    #[inline]
    #[must_use]
    pub const fn upper(&self) -> Option<&MpeZoneConfig> {
        self.upper.as_ref()
    }

    /// Returns `true` if either the Lower Zone or Upper Zone is active.
    #[inline]
    #[must_use]
    pub const fn is_active(&self) -> bool {
        self.lower.is_some() || self.upper.is_some()
    }

    /// Returns the primary active zone (preferring Lower Zone when both are active).
    #[inline]
    #[must_use]
    pub const fn active_zone(&self) -> Option<&MpeZoneConfig> {
        if self.lower.is_some() {
            self.lower.as_ref()
        } else {
            self.upper.as_ref()
        }
    }

    /// Returns `true` if `channel` (`0..=15`) is a Manager Channel of any active MPE zone.
    #[inline]
    #[must_use]
    pub fn is_manager_channel(&self, channel: u8) -> bool {
        let ch = channel & MIDI_CHANNEL_MASK;
        self.lower.as_ref().is_some_and(|z| z.is_manager(ch))
            || self.upper.as_ref().is_some_and(|z| z.is_manager(ch))
    }

    /// Returns `true` if `channel` (`0..=15`) is a Member Channel of any active MPE zone.
    #[inline]
    #[must_use]
    pub fn is_member_channel(&self, channel: u8) -> bool {
        let ch = channel & MIDI_CHANNEL_MASK;
        self.lower.as_ref().is_some_and(|z| z.is_member(ch))
            || self.upper.as_ref().is_some_and(|z| z.is_member(ch))
    }

    /// Returns the [`MpeZoneConfig`] that owns `channel` (Manager or Member), if any.
    #[inline]
    #[must_use]
    pub fn zone_for_channel(&self, channel: u8) -> Option<&MpeZoneConfig> {
        let ch = channel & MIDI_CHANNEL_MASK;
        if let Some(ref lower) = self.lower
            && lower.contains(ch)
        {
            return Some(lower);
        }
        if let Some(ref upper) = self.upper
            && upper.contains(ch)
        {
            return Some(upper);
        }
        None
    }

    /// Returns the active pitch bend range in semitones for `channel` (`0..=15`).
    #[inline]
    #[must_use]
    pub fn pitch_bend_semitones_for_channel(&self, channel: u8) -> f32 {
        let ch = channel & MIDI_CHANNEL_MASK;
        if let Some(zone) = self.zone_for_channel(ch) {
            if zone.is_manager(ch) {
                zone.manager_pitch_bend_range
            } else {
                zone.member_pitch_bend_range
            }
        } else {
            DEFAULT_MANAGER_PITCH_BEND_SEMITONES
        }
    }

    /// Configures or deactivates an MPE zone with MPE v1.1 Appendix B overlapping channel stealing.
    pub const fn configure_zone(&mut self, kind: MpeZoneKind, member_count: u8) -> bool {
        if member_count > MAX_MPE_MEMBER_COUNT {
            return false;
        }
        if member_count == 0 {
            match kind {
                MpeZoneKind::Lower => self.lower = None,
                MpeZoneKind::Upper => self.upper = None,
            }
            return true;
        }
        let Some(new_zone) = MpeZoneConfig::new(kind, member_count) else {
            return false;
        };
        let max_other = MAX_DUAL_ZONE_MEMBER_COUNT.saturating_sub(member_count);
        let (target, opposing) = match kind {
            MpeZoneKind::Lower => (&mut self.lower, &mut self.upper),
            MpeZoneKind::Upper => (&mut self.upper, &mut self.lower),
        };
        if let Some(mut other) = *opposing {
            if max_other == 0 {
                *opposing = None;
            } else if other.member_count > max_other {
                other.member_count = max_other;
                *opposing = Some(other);
            }
        }
        *target = Some(new_zone);
        true
    }

    /// Feeds a 7-bit Control Change `(channel, controller, value)` into the MPE RPN parser.
    pub fn feed_cc(&mut self, channel: u8, controller: u8, value: u8) -> Option<MpeStateChange> {
        let ch = channel & MIDI_CHANNEL_MASK;
        let idx = usize::from(ch);
        let cc = controller & MIDI_DATA_MASK;
        let val = value & MIDI_DATA_MASK;

        match cc {
            MIDI_CC_RPN_MSB => {
                if val == RPN_NULL_VALUE && self.rpn_lsb[idx] == Some(RPN_NULL_VALUE) {
                    self.clear_rpn(idx);
                } else {
                    self.rpn_msb[idx] = Some(val);
                    self.rpn_lsb[idx] = None;
                }
                None
            }
            MIDI_CC_RPN_LSB => {
                if val == RPN_NULL_VALUE && self.rpn_msb[idx] == Some(RPN_NULL_VALUE) {
                    self.clear_rpn(idx);
                } else if self.rpn_msb[idx].is_some() {
                    self.rpn_lsb[idx] = Some(val);
                }
                None
            }
            MIDI_CC_NRPN_MSB | MIDI_CC_NRPN_LSB => {
                self.clear_rpn(idx);
                None
            }
            MIDI_CC_DATA_ENTRY_MSB => self.apply_rpn_data_msb(ch, val),
            MIDI_CC_DATA_ENTRY_LSB => self.apply_rpn_data_lsb(ch, val),
            _ => None,
        }
    }

    /// Feeds a raw MIDI 1.0 message slice (3-byte `0xBn` Control Change) into the MPE RPN parser.
    pub fn feed_raw(&mut self, bytes: &[u8]) -> Option<MpeStateChange> {
        if bytes.len() < 3 || (bytes[0] & MIDI_STATUS_MASK) != MIDI_STATUS_CONTROL_CHANGE {
            return None;
        }
        self.feed_cc(bytes[0] & MIDI_CHANNEL_MASK, bytes[1], bytes[2])
    }

    /// Feeds a [`MidiEvent`] into the MPE RPN parser (inspecting [`MidiEvent::ControlChange`]).
    pub fn feed_midi_event(&mut self, event: &MidiEvent) -> Option<MpeStateChange> {
        if let MidiEvent::ControlChange {
            channel,
            controller,
            value,
        } = *event
        {
            let val_u8 = if value <= 1.0 {
                libm::roundf(value.clamp(0.0, 1.0) * MIDI_MAX_DATA_F32) as u8
            } else {
                libm::roundf(value.clamp(0.0, MIDI_MAX_DATA_F32)) as u8
            };
            self.feed_cc(channel, controller, val_u8)
        } else {
            None
        }
    }

    /// Resets both zones and clears all pending RPN selection state.
    pub const fn reset(&mut self) {
        self.lower = None;
        self.upper = None;
        self.rpn_msb = [None; MIDI_CHANNEL_COUNT];
        self.rpn_lsb = [None; MIDI_CHANNEL_COUNT];
        self.rpn_data_msb = [0; MIDI_CHANNEL_COUNT];
    }

    fn apply_rpn_data_msb(&mut self, ch: u8, value: u8) -> Option<MpeStateChange> {
        let idx = usize::from(ch);
        let (Some(msb), Some(lsb)) = (self.rpn_msb[idx], self.rpn_lsb[idx]) else {
            return None;
        };
        if msb == RPN_MCM_MSB && lsb == RPN_MCM_LSB {
            self.clear_rpn(idx);
            let zone = MpeZoneKind::from_manager_channel(ch)?;
            return self
                .configure_zone(zone, value)
                .then_some(MpeStateChange::ZoneConfigured {
                    zone,
                    member_count: value,
                });
        }
        if msb == RPN_PITCH_BEND_MSB && lsb == RPN_PITCH_BEND_LSB {
            let clamped = value.min(MAX_PITCH_BEND_SEMITONES);
            self.rpn_data_msb[idx] = clamped;
            return self.set_pitch_bend_range_for_channel(ch, f32::from(clamped));
        }
        None
    }

    fn apply_rpn_data_lsb(&mut self, ch: u8, value: u8) -> Option<MpeStateChange> {
        let idx = usize::from(ch);
        if self.rpn_msb[idx] == Some(RPN_PITCH_BEND_MSB)
            && self.rpn_lsb[idx] == Some(RPN_PITCH_BEND_LSB)
        {
            let cents = f32::from(value.min(MAX_CENTS_BYTE)) / CENTS_PER_SEMITONE_F32;
            let total_semitones = f32::from(self.rpn_data_msb[idx]) + cents;
            self.clear_rpn(idx);
            return self.set_pitch_bend_range_for_channel(ch, total_semitones);
        }
        None
    }

    fn set_pitch_bend_range_for_channel(
        &mut self,
        ch: u8,
        semitones: f32,
    ) -> Option<MpeStateChange> {
        if let Some(ref mut lower) = self.lower
            && let Some(change) = lower.apply_pitch_bend_range(ch, semitones)
        {
            return Some(change);
        }
        if let Some(ref mut upper) = self.upper {
            return upper.apply_pitch_bend_range(ch, semitones);
        }
        None
    }

    const fn clear_rpn(&mut self, idx: usize) {
        self.rpn_msb[idx] = None;
        self.rpn_lsb[idx] = None;
    }
}

/// MPE v1.1 pre-`NoteOn` per-note controller reset triplet emitted before every allocated `NoteOn`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MpeResetTriplet {
    /// Target MPE Member Channel (`0..=15`).
    pub channel: u8,
    /// Pitch Bend centered (`0.0` / `0x2000` -> `[0xE0 | ch, 0x00, 0x40]`).
    pub pitch_bend: MidiEvent,
    /// Channel Pressure zeroed (`0.0` -> `[0xD0 | ch, 0x00]`).
    pub channel_pressure: MidiEvent,
    /// CC#74 (Timbre / Slide) zeroed (`0.0` -> `[0xB0 | ch, 74, 0x00]`).
    pub timbre_cc74: MidiEvent,
}

impl MpeResetTriplet {
    /// Constructs the MPE v1.1 pre-NoteOn controller reset triplet for `channel`.
    #[inline]
    #[must_use]
    pub const fn new(channel: u8) -> Self {
        let ch = channel & MIDI_CHANNEL_MASK;
        Self {
            channel: ch,
            pitch_bend: MidiEvent::PitchBend {
                channel: ch,
                value: 0.0,
            },
            channel_pressure: MidiEvent::ChannelPressure {
                channel: ch,
                pressure: 0.0,
            },
            timbre_cc74: MidiEvent::ControlChange {
                channel: ch,
                controller: MIDI_CC_MPE_TIMBRE,
                value: 0.0,
            },
        }
    }

    /// Returns the reset triplet as a fixed 3-element [`MidiEvent`] array in transmission order.
    #[inline]
    #[must_use]
    pub const fn as_events(&self) -> [MidiEvent; 3] {
        [self.pitch_bend, self.channel_pressure, self.timbre_cc74]
    }

    /// Returns exact raw MIDI 1.0 wire messages `(pitch_bend_3b, channel_pressure_2b, cc74_3b)`.
    #[inline]
    #[must_use]
    pub const fn raw_messages(&self) -> ([u8; 3], [u8; 2], [u8; 3]) {
        let ch = self.channel & MIDI_CHANNEL_MASK;
        (
            [
                MIDI_STATUS_PITCH_BEND | ch,
                PITCH_BEND_CENTER_LSB,
                PITCH_BEND_CENTER_MSB,
            ],
            [MIDI_STATUS_CHANNEL_PRESSURE | ch, 0x00],
            [MIDI_STATUS_CONTROL_CHANGE | ch, MIDI_CC_MPE_TIMBRE, 0x00],
        )
    }
}

/// Constructs an MPE v1.1 pre-NoteOn controller reset triplet for `channel`.
#[inline]
#[must_use]
pub const fn emit_pre_note_on_reset_triplet(channel: u8) -> MpeResetTriplet {
    MpeResetTriplet::new(channel)
}

/// Output of [`MpeVoiceRouter::route_event`] / [`MpeVoiceRouter::route_raw`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum MpeAllocationResult {
    /// `NoteOn` allocated onto `channel` with its mandatory pre-`NoteOn` controller reset triplet.
    NoteOn {
        /// Allocated Member Channel (`0..=15`).
        channel: u8,
        /// Pre-`NoteOn` controller reset triplet (`0xE0`, `0xD0`, `0xB0 74`).
        reset_triplet: MpeResetTriplet,
        /// Rewritten [`MidiEvent::NoteOn`] targeting `channel`.
        event: MidiEvent,
        /// Pitch of the oldest voice stolen if all Member Channels were occupied.
        stolen_note: Option<u8>,
    },
    /// `NoteOff` (including `0x90` with `velocity == 0`) routed to the Member Channel owning the note.
    NoteOff {
        /// Member Channel that owned the released note (or incoming channel if untracked).
        channel: u8,
        /// Rewritten [`MidiEvent::NoteOff`] targeting `channel`.
        event: MidiEvent,
        /// `true` if a tracked active voice on `channel` was released.
        was_tracked: bool,
    },
    /// Non-note MIDI event passed through without channel reassignment.
    Passthrough(MidiEvent),
}

impl MpeAllocationResult {
    /// Expands this result into `[MidiEvent; 4]` with zero heap allocations (`4` for `NoteOn`, `1` otherwise).
    #[must_use]
    pub const fn emit_into(&self, out: &mut [MidiEvent; 4]) -> usize {
        match *self {
            Self::NoteOn {
                reset_triplet,
                event,
                ..
            } => {
                out[0] = reset_triplet.pitch_bend;
                out[1] = reset_triplet.channel_pressure;
                out[2] = reset_triplet.timbre_cc74;
                out[3] = event;
                4
            }
            Self::NoteOff { event, .. } | Self::Passthrough(event) => {
                out[0] = event;
                1
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
struct ActiveMpeNote {
    active: bool,
    note: u8,
    age_seq: u64,
}

/// Fixed-size per-channel voice tracking slot inside [`MpeVoiceRouter`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MpeChannelSlot {
    active_count: u8,
    notes: [ActiveMpeNote; MAX_NOTES_PER_MPE_CHANNEL],
}

impl Default for MpeChannelSlot {
    fn default() -> Self {
        Self::empty()
    }
}

impl MpeChannelSlot {
    /// Creates an empty channel slot with zero active notes.
    #[must_use]
    pub const fn empty() -> Self {
        Self {
            active_count: 0,
            notes: [ActiveMpeNote {
                active: false,
                note: 0,
                age_seq: 0,
            }; MAX_NOTES_PER_MPE_CHANNEL],
        }
    }

    /// Returns the number of currently active notes on this channel.
    #[inline]
    #[must_use]
    pub const fn active_count(&self) -> u8 {
        self.active_count
    }

    fn oldest_active_index(&self) -> Option<usize> {
        let mut oldest_idx: Option<usize> = None;
        let mut oldest_seq = u64::MAX;
        for (idx, entry) in self.notes.iter().enumerate() {
            if entry.active && entry.age_seq < oldest_seq {
                oldest_seq = entry.age_seq;
                oldest_idx = Some(idx);
            }
        }
        oldest_idx
    }

    fn oldest_note_seq(&self) -> Option<u64> {
        self.oldest_active_index()
            .map(|idx| self.notes[idx].age_seq)
    }

    fn push_note(&mut self, note: u8, age_seq: u64) -> Option<u8> {
        for entry in &mut self.notes {
            if !entry.active {
                *entry = ActiveMpeNote {
                    active: true,
                    note,
                    age_seq,
                };
                self.active_count = self.active_count.saturating_add(1);
                return None;
            }
        }
        self.steal_oldest_and_replace(note, age_seq)
    }

    fn steal_oldest_and_replace(&mut self, note: u8, age_seq: u64) -> Option<u8> {
        let Some(idx) = self.oldest_active_index() else {
            return self.push_note(note, age_seq);
        };
        let stolen = self.notes[idx].note;
        self.notes[idx] = ActiveMpeNote {
            active: true,
            note,
            age_seq,
        };
        Some(stolen)
    }

    fn remove_note(&mut self, note: u8) -> Option<u64> {
        let mut match_idx: Option<usize> = None;
        let mut best_seq = 0u64;
        for (idx, entry) in self.notes.iter().enumerate() {
            if entry.active
                && entry.note == note
                && (match_idx.is_none() || entry.age_seq >= best_seq)
            {
                best_seq = entry.age_seq;
                match_idx = Some(idx);
            }
        }
        let idx = match_idx?;
        self.notes[idx] = ActiveMpeNote::default();
        self.active_count = self.active_count.saturating_sub(1);
        Some(best_seq)
    }
}

/// Allocation-free MPE v1.1 voice router backed by a fixed `[MpeChannelSlot; 16]` array.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MpeVoiceRouter {
    zone: MpeZoneConfig,
    slots: [MpeChannelSlot; MIDI_CHANNEL_COUNT],
    next_seq: u64,
    round_robin_offset: u8,
}

impl MpeVoiceRouter {
    /// Creates an [`MpeVoiceRouter`] for the given active [`MpeZoneConfig`].
    #[must_use]
    pub const fn new(zone: MpeZoneConfig) -> Self {
        Self {
            zone,
            slots: [MpeChannelSlot::empty(); MIDI_CHANNEL_COUNT],
            next_seq: 1,
            round_robin_offset: 0,
        }
    }

    /// Returns the active [`MpeZoneConfig`] governing this router.
    #[inline]
    #[must_use]
    pub const fn zone(&self) -> &MpeZoneConfig {
        &self.zone
    }

    /// Updates the zone configuration and clears all tracked voice slots.
    pub const fn set_zone(&mut self, zone: MpeZoneConfig) {
        self.zone = zone;
        self.reset();
    }

    /// Clears all tracked active voices and resets allocation cursors.
    pub const fn reset(&mut self) {
        self.slots = [MpeChannelSlot::empty(); MIDI_CHANNEL_COUNT];
        self.next_seq = 1;
        self.round_robin_offset = 0;
    }

    /// Returns the current number of active notes on `channel` (`0..=15`).
    #[inline]
    #[must_use]
    pub const fn channel_load(&self, channel: u8) -> u8 {
        self.slots[(channel & MIDI_CHANNEL_MASK) as usize].active_count()
    }

    /// Returns the total active voices tracked across all 16 channels.
    #[must_use]
    pub fn total_active_voices(&self) -> usize {
        self.slots
            .iter()
            .map(|slot| usize::from(slot.active_count()))
            .sum()
    }

    /// Returns the fixed 16-channel slot table for inspection.
    #[inline]
    #[must_use]
    pub const fn slots(&self) -> &[MpeChannelSlot; MIDI_CHANNEL_COUNT] {
        &self.slots
    }

    /// Emits the MPE v1.1 pre-NoteOn controller reset triplet for `channel`.
    #[inline]
    #[must_use]
    pub const fn emit_pre_note_on_reset_triplet(channel: u8) -> MpeResetTriplet {
        emit_pre_note_on_reset_triplet(channel)
    }

    /// Routes a decoded [`MidiEvent`] through the MPE voice allocator (`vel <= 0.0` treated as `NoteOff`).
    pub fn route_event(&mut self, event: MidiEvent) -> MpeAllocationResult {
        match event {
            MidiEvent::NoteOn {
                channel,
                note,
                velocity,
            } => {
                if velocity <= 0.0 {
                    self.handle_note_off(channel, note, 0.0)
                } else {
                    self.handle_note_on(channel, note, velocity)
                }
            }
            MidiEvent::NoteOff {
                channel,
                note,
                velocity,
            } => self.handle_note_off(channel, note, velocity),
            other => MpeAllocationResult::Passthrough(other),
        }
    }

    /// Routes a raw MIDI 1.0 message through the MPE voice allocator (`0x9n` with `vel == 0` is `NoteOff`).
    pub fn route_raw(&mut self, bytes: &[u8]) -> Option<MpeAllocationResult> {
        if bytes.is_empty() {
            return None;
        }
        let status = bytes[0];
        let cmd = status & MIDI_STATUS_MASK;
        let channel = status & MIDI_CHANNEL_MASK;
        if (cmd == MIDI_STATUS_NOTE_ON || cmd == MIDI_STATUS_NOTE_OFF) && bytes.len() >= 3 {
            let note = bytes[1] & MIDI_DATA_MASK;
            let vel = bytes[2] & MIDI_DATA_MASK;
            if cmd == MIDI_STATUS_NOTE_OFF || vel == 0 {
                return Some(self.handle_note_off(
                    channel,
                    note,
                    f32::from(vel) / MIDI_MAX_DATA_F32,
                ));
            }
            return Some(self.handle_note_on(channel, note, f32::from(vel) / MIDI_MAX_DATA_F32));
        }
        let mut raw = [0u8; 3];
        let copy_len = bytes.len().min(3);
        raw[..copy_len].copy_from_slice(&bytes[..copy_len]);
        Some(self.route_event(MidiEvent::from_raw(&raw)?))
    }

    fn handle_note_on(
        &mut self,
        incoming_channel: u8,
        note: u8,
        velocity: f32,
    ) -> MpeAllocationResult {
        let ch_in = incoming_channel & MIDI_CHANNEL_MASK;
        let pitch = note & MIDI_DATA_MASK;
        let seq = self.next_seq;
        self.next_seq = self.next_seq.saturating_add(1);

        let (allocated, stolen_note) = if self.zone.is_member(ch_in) {
            (ch_in, self.slots[usize::from(ch_in)].push_note(pitch, seq))
        } else {
            self.allocate_member_channel(pitch, seq)
        };

        MpeAllocationResult::NoteOn {
            channel: allocated,
            reset_triplet: MpeResetTriplet::new(allocated),
            event: MidiEvent::NoteOn {
                channel: allocated,
                note: pitch,
                velocity,
            },
            stolen_note,
        }
    }

    fn handle_note_off(
        &mut self,
        incoming_channel: u8,
        note: u8,
        velocity: f32,
    ) -> MpeAllocationResult {
        let ch_in = incoming_channel & MIDI_CHANNEL_MASK;
        let pitch = note & MIDI_DATA_MASK;

        if self.zone.is_member(ch_in) && self.slots[usize::from(ch_in)].remove_note(pitch).is_some()
        {
            return MpeAllocationResult::NoteOff {
                channel: ch_in,
                event: MidiEvent::NoteOff {
                    channel: ch_in,
                    note: pitch,
                    velocity,
                },
                was_tracked: true,
            };
        }

        let mut best_channel: Option<u8> = None;
        let mut best_seq = 0u64;
        for ch in self.zone.member_channel_range() {
            for entry in &self.slots[usize::from(ch)].notes {
                if entry.active
                    && entry.note == pitch
                    && (best_channel.is_none() || entry.age_seq >= best_seq)
                {
                    best_channel = Some(ch);
                    best_seq = entry.age_seq;
                }
            }
        }

        let (out_ch, was_tracked) = match best_channel {
            Some(released_ch) => {
                let tracked = self.slots[usize::from(released_ch)]
                    .remove_note(pitch)
                    .is_some();
                (released_ch, tracked)
            }
            None => (ch_in, false),
        };
        MpeAllocationResult::NoteOff {
            channel: out_ch,
            event: MidiEvent::NoteOff {
                channel: out_ch,
                note: pitch,
                velocity,
            },
            was_tracked,
        }
    }

    fn allocate_member_channel(&mut self, pitch: u8, seq: u64) -> (u8, Option<u8>) {
        let range = self.zone.member_channel_range();
        let start = *range.start();
        let end = *range.end();
        let count = end.saturating_sub(start).saturating_add(1);
        if count == 0 {
            return (start, None);
        }

        for step in 0..count {
            let offset = (self.round_robin_offset + step) % count;
            let ch = start + offset;
            if self.slots[usize::from(ch)].active_count() == 0 {
                self.round_robin_offset = (offset + 1) % count;
                return (ch, self.slots[usize::from(ch)].push_note(pitch, seq));
            }
        }

        let mut steal_ch = start;
        let mut oldest_seq = u64::MAX;
        for ch in start..=end {
            if let Some(age) = self.slots[usize::from(ch)].oldest_note_seq()
                && age < oldest_seq
            {
                oldest_seq = age;
                steal_ch = ch;
            }
        }
        self.round_robin_offset = (steal_ch.saturating_sub(start) + 1) % count;
        let stolen = self.slots[usize::from(steal_ch)].steal_oldest_and_replace(pitch, seq);
        (steal_ch, stolen)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_appendix_b_stealing_and_rpn0() {
        let mut state = MpeZoneState::new();
        assert_eq!(state.feed_cc(0, MIDI_CC_RPN_MSB, 0), None);
        assert_eq!(state.feed_cc(0, MIDI_CC_RPN_LSB, 6), None);
        assert!(state.feed_cc(0, MIDI_CC_DATA_ENTRY_MSB, 7).is_some());
        assert_eq!(state.lower().expect("lower").member_channel_range(), 1..=7);

        assert_eq!(state.feed_cc(15, MIDI_CC_RPN_MSB, 0), None);
        assert_eq!(state.feed_cc(15, MIDI_CC_RPN_LSB, 6), None);
        assert!(state.feed_cc(15, MIDI_CC_DATA_ENTRY_MSB, 10).is_some());
        assert_eq!(state.lower().expect("shrunk").member_channel_range(), 1..=4);
        assert_eq!(state.upper().expect("upper").member_channel_range(), 5..=14);

        assert_eq!(state.feed_cc(0, MIDI_CC_RPN_MSB, 0), None);
        assert_eq!(state.feed_cc(0, MIDI_CC_RPN_LSB, 0), None);
        assert!(state.feed_cc(0, MIDI_CC_DATA_ENTRY_MSB, 5).is_some());
        assert!(state.feed_cc(0, MIDI_CC_DATA_ENTRY_LSB, 50).is_some());
        assert!((state.pitch_bend_semitones_for_channel(0) - 5.5).abs() < 1e-5);
        assert!((state.pitch_bend_semitones_for_channel(2) - 48.0).abs() < 1e-5);
    }

    #[test]
    fn test_router_stealing_and_vel_zero_release() {
        let zone = MpeZoneConfig::new(MpeZoneKind::Lower, 2).expect("zone");
        let mut router = MpeVoiceRouter::new(zone);
        let r1 = router.route_raw(&[0x90, 60, 100]).expect("r1");
        let r2 = router.route_raw(&[0x90, 64, 100]).expect("r2");
        let r3 = router.route_raw(&[0x90, 67, 100]).expect("r3");
        assert!(matches!(r1, MpeAllocationResult::NoteOn { channel: 1, .. }));
        assert!(matches!(r2, MpeAllocationResult::NoteOn { channel: 2, .. }));
        assert!(matches!(
            r3,
            MpeAllocationResult::NoteOn {
                channel: 1,
                stolen_note: Some(60),
                ..
            }
        ));
        let off = router.route_raw(&[0x90, 67, 0]).expect("off");
        assert!(matches!(
            off,
            MpeAllocationResult::NoteOff {
                channel: 1,
                was_tracked: true,
                ..
            }
        ));
        assert_eq!(router.channel_load(1), 0);
        assert_eq!(router.total_active_voices(), 1);
    }
}
