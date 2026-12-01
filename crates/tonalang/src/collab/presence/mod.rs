//! Real-time peer presence, 30 Hz ephemeral cursor/selection/knob-scrub frames (`M8.3`),
//! NTP-style clock offset estimation (`M8.4`), and synchronized vs independent audition transport.

mod clock_and_transport;

use alloc::{collections::BTreeMap, string::String, vec::Vec};

use serde::{Deserialize, Serialize};

pub use self::clock_and_transport::*;
use super::{
    ActiveCollabSession, CollabServerEvent, CollabSessionManager, DEFAULT_INITIAL_SCRIPT,
    DEFAULT_SESSION_TITLE, PeerPresence, current_unix_ms, normalize_session_hash,
};

/// Minimum interval in milliseconds between ephemeral presence broadcasts per peer (`30 Hz` = `~33 ms`).
pub const PRESENCE_BROADCAST_INTERVAL_MS: u64 = 33;

/// Number of RTT/offset samples retained in the sliding-window NTP clock-offset median filter (`M8.4`).
pub const NTP_CLOCK_WINDOW_SIZE: usize = 8;

/// Collaborator role in the session room.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[derive(Default)]
pub enum PeerRole {
    #[default]
    Producer,
    Mixer,
    Vocalist,
    Agent,
    Viewer,
}

/// Target GUI element currently engaged by a user touch or drag.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum TouchTarget {
    TrackFader {
        track_id: String,
    },
    TrackPan {
        track_id: String,
    },
    DeviceKnob {
        track_id: String,
        device_id: String,
        param_name: String,
    },
    PianoRollNote {
        track_id: String,
        note_id: String,
    },
    ClipBoundary {
        track_id: String,
        clip_id: String,
    },
}

/// Real-time touch state broadcast when a collaborator scrubs a parameter.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ActiveTouchState {
    pub target: TouchTarget,
    pub parameter_name: String,
    pub current_value: f64,
    pub display_unit: String,
    pub is_dragging: bool,
}

/// Real-time remote peer slider adjustment ("slider slidie") state.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RemoteSliderSlidieState {
    pub peer_id: String,
    pub display_name: String,
    pub color_hex: String,
    pub target: TouchTarget,
    pub param_name: String,
    pub value: f64,
    pub unit: String,
}

impl RemoteSliderSlidieState {
    #[must_use]
    pub fn formatted_value(&self) -> String {
        alloc::format!("{:.1}{}", self.value, self.unit)
    }
}

/// Ephemeral live knob scrub payload embedded in a [`PeerPresenceFrame`] (`M8.3`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ActiveKnobScrub {
    pub track_id: String,
    pub device_idx: usize,
    pub param_id: String,
    pub normalized_value: f64,
    pub formatted_value: String,
}

impl ActiveKnobScrub {
    /// Creates a new [`ActiveKnobScrub`] with `normalized_value` clamped to `[0.0, 1.0]`.
    #[must_use]
    pub fn new(
        track_id: impl Into<String>,
        device_idx: usize,
        param_id: impl Into<String>,
        normalized_value: f64,
        formatted_value: impl Into<String>,
    ) -> Self {
        Self {
            track_id: track_id.into(),
            device_idx,
            param_id: param_id.into(),
            normalized_value: normalized_value.clamp(0.0, 1.0),
            formatted_value: formatted_value.into(),
        }
    }
}

/// Typed UI/workspace element focus broadcast in [`PeerPresenceFrame`] (`M13.7`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum PeerFocus {
    Lane {
        track: String,
    },
    Device {
        track: String,
        slot: usize,
    },
    Param {
        track: String,
        slot: usize,
        name: String,
    },
    Clip {
        track: String,
        start_beat: f64,
    },
    Section {
        tag: String,
    },
    PatternStep {
        track: String,
        section: String,
        step: usize,
    },
}

impl PeerFocus {
    /// Returns the track identifier associated with this focus target, if any (`M13.7`).
    #[must_use]
    pub const fn track(&self) -> Option<&str> {
        match self {
            Self::Lane { track }
            | Self::Device { track, .. }
            | Self::Param { track, .. }
            | Self::Clip { track, .. }
            | Self::PatternStep { track, .. } => Some(track.as_str()),
            Self::Section { .. } => None,
        }
    }
}

/// Lightweight 30 Hz (`33 ms` throttle) ephemeral presence frame (`M8.3`, `M13.7`).
///
/// Carries live peer identity, active file, editor cursor/selection, typed focus, and active knob scrub
/// state. Broadcast strictly over the ephemeral channel and never written to the `.wal` log.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PeerPresenceFrame {
    pub peer_id: String,
    pub display_name: String,
    pub color_hex: String,
    #[serde(default)]
    pub avatar_head: String,
    #[serde(default = "super::types::default_relative_path")]
    pub file: String,
    #[serde(default)]
    pub cursor_line: u32,
    #[serde(default)]
    pub cursor_col: u32,
    #[serde(default)]
    pub selection_range: Option<(u32, u32)>,
    #[serde(default)]
    pub focus: Option<PeerFocus>,
    #[serde(default)]
    pub selected_track_id: Option<String>,
    #[serde(default)]
    pub selected_clip_id: Option<String>,
    #[serde(default)]
    pub active_knob_drag: Option<ActiveKnobScrub>,
}

impl PeerPresenceFrame {
    /// Creates a new [`PeerPresenceFrame`] for a collaborator.
    #[must_use]
    pub fn new(
        peer_id: impl Into<String>,
        display_name: impl Into<String>,
        color_hex: impl Into<String>,
        avatar_head: impl Into<String>,
    ) -> Self {
        Self {
            peer_id: peer_id.into(),
            display_name: display_name.into(),
            color_hex: color_hex.into(),
            avatar_head: avatar_head.into(),
            file: super::types::default_relative_path(),
            cursor_line: 1,
            cursor_col: 1,
            selection_range: None,
            focus: None,
            selected_track_id: None,
            selected_clip_id: None,
            active_knob_drag: None,
        }
    }

    /// Returns a copy with updated workspace relative `file` path (`M13.7`).
    #[must_use]
    pub fn with_file(mut self, file: impl Into<String>) -> Self {
        self.file = file.into();
        self
    }

    /// Returns a copy with updated 1-indexed `cursor_line` and `cursor_col`.
    #[must_use]
    pub const fn with_cursor(mut self, cursor_line: u32, cursor_col: u32) -> Self {
        self.cursor_line = cursor_line;
        self.cursor_col = cursor_col;
        self
    }

    /// Returns a copy with updated 1-indexed line `selection_range` (`M13.7`).
    #[must_use]
    pub const fn with_selection_range(mut self, selection_range: Option<(u32, u32)>) -> Self {
        self.selection_range = selection_range;
        self
    }

    /// Returns a copy with updated typed [`PeerFocus`] (`M13.7`).
    #[must_use]
    pub fn with_focus(mut self, focus: Option<PeerFocus>) -> Self {
        if let Some(ref f) = focus
            && let Some(track) = f.track()
            && self.selected_track_id.is_none()
        {
            self.selected_track_id = Some(String::from(track));
        }
        self.focus = focus;
        self
    }

    /// Returns a copy with updated `selected_track_id` and `selected_clip_id`.
    #[must_use]
    pub fn with_selection(
        mut self,
        selected_track_id: Option<String>,
        selected_clip_id: Option<String>,
    ) -> Self {
        self.selected_track_id = selected_track_id;
        self.selected_clip_id = selected_clip_id;
        self
    }

    /// Returns a copy with updated `active_knob_drag`.
    #[must_use]
    pub fn with_active_knob_drag(mut self, active_knob_drag: Option<ActiveKnobScrub>) -> Self {
        self.active_knob_drag = active_knob_drag;
        self
    }

    /// Returns the avatar badge glyph/monogram (`avatar_head` if non-empty, otherwise first char of `display_name`).
    #[must_use]
    pub fn resolved_avatar_head(&self) -> String {
        let trimmed = self.avatar_head.trim();
        if !trimmed.is_empty() {
            return String::from(trimmed);
        }
        self.display_name
            .trim()
            .chars()
            .next()
            .map_or_else(|| String::from("?"), |c| c.to_uppercase().collect())
    }
}

/// Ephemeral 30 Hz (`33 ms` throttle) presence channel state (`M8.3`, `M13.7`).
#[derive(Debug, Clone, Default)]
pub struct EphemeralPresenceChannel {
    latest_frames: BTreeMap<String, PeerPresenceFrame>,
    last_broadcast_ms: BTreeMap<String, u64>,
    pending_coalesced: BTreeMap<String, PeerPresenceFrame>,
    total_ingested: u64,
    total_broadcast: u64,
}

impl EphemeralPresenceChannel {
    /// Creates an empty [`EphemeralPresenceChannel`].
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Ingests an incoming [`PeerPresenceFrame`] at `now_ms`.
    pub fn ingest_frame(
        &mut self,
        frame: PeerPresenceFrame,
        now_ms: u64,
    ) -> Option<PeerPresenceFrame> {
        self.total_ingested += 1;
        let peer_id = frame.peer_id.clone();
        self.latest_frames.insert(peer_id.clone(), frame.clone());
        let due = self.last_broadcast_ms.get(&peer_id).is_none_or(|&last_ms| {
            now_ms.saturating_sub(last_ms) >= PRESENCE_BROADCAST_INTERVAL_MS
        });
        if due {
            self.last_broadcast_ms.insert(peer_id.clone(), now_ms);
            self.pending_coalesced.remove(&peer_id);
            self.total_broadcast += 1;
            Some(frame)
        } else {
            self.pending_coalesced.insert(peer_id, frame);
            None
        }
    }

    /// Ingests and immediately emits a [`PeerPresenceFrame`] at `now_ms` (bypassing throttle wait).
    pub fn ingest_unthrottled(
        &mut self,
        frame: PeerPresenceFrame,
        now_ms: u64,
    ) -> PeerPresenceFrame {
        self.total_ingested += 1;
        self.total_broadcast += 1;
        let peer_id = frame.peer_id.clone();
        self.latest_frames.insert(peer_id.clone(), frame.clone());
        self.last_broadcast_ms.insert(peer_id.clone(), now_ms);
        self.pending_coalesced.remove(&peer_id);
        frame
    }

    /// Flushes any coalesced frames whose `33 ms` throttle window has matured by `now_ms`.
    pub fn flush_due(&mut self, now_ms: u64) -> Vec<PeerPresenceFrame> {
        let ready_peers: Vec<String> = self
            .pending_coalesced
            .keys()
            .filter(|peer_id| {
                self.last_broadcast_ms.get(*peer_id).is_none_or(|&last_ms| {
                    now_ms.saturating_sub(last_ms) >= PRESENCE_BROADCAST_INTERVAL_MS
                })
            })
            .cloned()
            .collect();
        let mut out = Vec::with_capacity(ready_peers.len());
        for peer_id in ready_peers {
            if let Some(frame) = self.pending_coalesced.remove(&peer_id) {
                self.last_broadcast_ms.insert(peer_id, now_ms);
                self.total_broadcast += 1;
                out.push(frame);
            }
        }
        out
    }

    /// Removes a disconnected peer from the ephemeral presence map.
    pub fn remove_peer(&mut self, peer_id: &str) -> Option<PeerPresenceFrame> {
        self.last_broadcast_ms.remove(peer_id);
        self.pending_coalesced.remove(peer_id);
        self.latest_frames.remove(peer_id)
    }

    /// Returns all active peers' latest [`PeerPresenceFrame`] snapshots in deterministic peer order.
    #[must_use]
    pub fn latest_frames(&self) -> Vec<PeerPresenceFrame> {
        self.latest_frames.values().cloned().collect()
    }

    /// Returns the latest [`PeerPresenceFrame`] for `peer_id`, if present.
    #[must_use]
    pub fn peer_frame(&self, peer_id: &str) -> Option<&PeerPresenceFrame> {
        self.latest_frames.get(peer_id)
    }

    /// Returns all peers currently viewing/editing `file` (`M13.7`).
    #[must_use]
    pub fn peers_in_file(&self, file: &str) -> Vec<PeerPresenceFrame> {
        self.latest_frames
            .values()
            .filter(|f| f.file == file)
            .cloned()
            .collect()
    }

    /// Returns all peers currently focusing/selecting `track_id` (`M8.3`, `M13.7`).
    #[must_use]
    pub fn peers_focusing_track(&self, track_id: &str) -> Vec<PeerPresenceFrame> {
        let lane_file = alloc::format!("tracks/{track_id}.tona");
        self.latest_frames
            .values()
            .filter(|f| {
                f.selected_track_id.as_deref() == Some(track_id)
                    || f.file == lane_file
                    || f.focus
                        .as_ref()
                        .and_then(PeerFocus::track)
                        .is_some_and(|t| t == track_id)
            })
            .cloned()
            .collect()
    }

    /// Returns all peers currently focusing lane `track_id` (`M13.7`).
    #[must_use]
    pub fn peers_focusing_lane(&self, track_id: &str) -> Vec<PeerPresenceFrame> {
        self.peers_focusing_track(track_id)
    }

    /// Returns all peers currently focusing device `(track, slot)` (`M13.7`).
    #[must_use]
    pub fn peers_focusing_device(&self, track: &str, slot: usize) -> Vec<PeerPresenceFrame> {
        self.latest_frames
            .values()
            .filter(|f| {
                matches!(
                    &f.focus,
                    Some(
                        PeerFocus::Device {
                            track: t,
                            slot: s
                        } | PeerFocus::Param {
                            track: t,
                            slot: s,
                            ..
                        }
                    ) if t == track && *s == slot
                ) || f
                    .active_knob_drag
                    .as_ref()
                    .is_some_and(|k| k.track_id == track && k.device_idx == slot)
            })
            .cloned()
            .collect()
    }

    /// Returns all peers currently focusing parameter `(track, slot, name)` (`M13.7`).
    #[must_use]
    pub fn peers_focusing_param(
        &self,
        track: &str,
        slot: usize,
        name: &str,
    ) -> Vec<PeerPresenceFrame> {
        self.latest_frames
            .values()
            .filter(|f| {
                matches!(
                    &f.focus,
                    Some(PeerFocus::Param {
                        track: t,
                        slot: s,
                        name: n,
                    }) if t == track && *s == slot && n == name
                )
            })
            .cloned()
            .collect()
    }

    /// Returns all peers currently focusing clip `(track, start_beat)` (`M13.7`).
    #[must_use]
    pub fn peers_focusing_clip(&self, track: &str, start_beat: f64) -> Vec<PeerPresenceFrame> {
        self.latest_frames
            .values()
            .filter(|f| {
                matches!(
                    &f.focus,
                    Some(PeerFocus::Clip {
                        track: t,
                        start_beat: b,
                    }) if t == track && (*b - start_beat).abs() < 1e-4
                )
            })
            .cloned()
            .collect()
    }

    /// Returns all peers currently focusing section `tag` (`M13.7`).
    #[must_use]
    pub fn peers_focusing_section(&self, tag: &str) -> Vec<PeerPresenceFrame> {
        let clean = tag.trim().trim_start_matches('#');
        self.latest_frames
            .values()
            .filter(|f| {
                matches!(
                    &f.focus,
                    Some(PeerFocus::Section { tag: t })
                        if t.trim().trim_start_matches('#') == clean
                )
            })
            .cloned()
            .collect()
    }

    /// Returns all peers currently focusing pattern step `(track, section, step)` (`M13.7`).
    #[must_use]
    pub fn peers_focusing_pattern_step(
        &self,
        track: &str,
        section: &str,
        step: usize,
    ) -> Vec<PeerPresenceFrame> {
        let clean_sec = section.trim().trim_start_matches('#');
        self.latest_frames
            .values()
            .filter(|f| {
                matches!(
                    &f.focus,
                    Some(PeerFocus::PatternStep {
                        track: t,
                        section: sec,
                        step: st,
                    }) if t == track && sec.trim().trim_start_matches('#') == clean_sec && *st == step
                )
            })
            .cloned()
            .collect()
    }

    /// Returns the remote peer and [`ActiveKnobScrub`] currently scrubbing `(track_id, device_idx, param_id)`.
    #[must_use]
    pub fn active_knob_scrub_for_param(
        &self,
        track_id: &str,
        device_idx: usize,
        param_id: &str,
    ) -> Option<(PeerPresenceFrame, ActiveKnobScrub)> {
        for frame in self.latest_frames.values() {
            if let Some(ref scrub) = frame.active_knob_drag
                && scrub.track_id == track_id
                && scrub.device_idx == device_idx
                && scrub.param_id == param_id
            {
                return Some((frame.clone(), scrub.clone()));
            }
        }
        None
    }

    /// Total frames ingested into this channel.
    #[must_use]
    pub const fn total_ingested(&self) -> u64 {
        self.total_ingested
    }

    /// Total frames emitted after 30 Hz (`33 ms`) throttling.
    #[must_use]
    pub const fn total_broadcast(&self) -> u64 {
        self.total_broadcast
    }
}

impl CollabSessionManager {
    /// Broadcasts a lightweight 30 Hz [`PeerPresenceFrame`] to all session subscribers without writing to the `.wal` log (`M8.3`).
    ///
    /// # Errors
    ///
    /// Returns an error string if the session lock is poisoned.
    pub fn broadcast_presence_frame(
        &self,
        session_hash: &str,
        frame: PeerPresenceFrame,
    ) -> Result<CollabServerEvent, String> {
        let norm_hash = normalize_session_hash(session_hash);
        let now_ms = current_unix_ms();
        self.with_ephemeral_session_mut(&norm_hash, |session| {
            let emitted = session.presence_channel.ingest_unthrottled(frame, now_ms);
            Self::sync_legacy_peer_entry(session, &emitted, now_ms);
            let ev = CollabServerEvent::PresenceFrameBroadcast { frame: emitted };
            session.broadcast(&ev);
            Ok(ev)
        })
    }

    /// Ingests a [`PeerPresenceFrame`] at `now_ms` with `33 ms` (30 Hz) per-peer throttling (`M8.3`).
    ///
    /// Returns `Ok(Some(PresenceFrameBroadcast))` if emitted immediately, or `Ok(None)` if coalesced
    /// into the current `33 ms` window. Never appends to the `.wal` log.
    ///
    /// # Errors
    ///
    /// Returns an error string if the session lock is poisoned.
    pub fn broadcast_presence_frame_at(
        &self,
        session_hash: &str,
        frame: PeerPresenceFrame,
        now_ms: u64,
    ) -> Result<Option<CollabServerEvent>, String> {
        let norm_hash = normalize_session_hash(session_hash);
        self.with_ephemeral_session_mut(&norm_hash, |session| {
            Self::sync_legacy_peer_entry(session, &frame, now_ms);
            if let Some(emitted) = session.presence_channel.ingest_frame(frame, now_ms) {
                let ev = CollabServerEvent::PresenceFrameBroadcast { frame: emitted };
                session.broadcast(&ev);
                Ok(Some(ev))
            } else {
                Ok(None)
            }
        })
    }

    /// Flushes any coalesced [`PeerPresenceFrame`] updates whose `33 ms` window has elapsed by `now_ms` (`M8.3`).
    ///
    /// # Errors
    ///
    /// Returns an error string if the session lock is poisoned.
    pub fn flush_coalesced_presence_frames(
        &self,
        session_hash: &str,
        now_ms: u64,
    ) -> Result<Vec<CollabServerEvent>, String> {
        let norm_hash = normalize_session_hash(session_hash);
        self.with_ephemeral_session_mut(&norm_hash, |session| {
            let frames = session.presence_channel.flush_due(now_ms);
            let mut events = Vec::with_capacity(frames.len());
            for frame in frames {
                let ev = CollabServerEvent::PresenceFrameBroadcast { frame };
                session.broadcast(&ev);
                events.push(ev);
            }
            Ok(events)
        })
    }

    /// Returns the latest [`PeerPresenceFrame`] for every active peer in `session_hash` (`M8.3`).
    ///
    /// # Errors
    ///
    /// Returns an error string if the session lock is poisoned.
    pub fn peer_presence_frames(
        &self,
        session_hash: &str,
    ) -> Result<Vec<PeerPresenceFrame>, String> {
        let norm_hash = normalize_session_hash(session_hash);
        self.with_ephemeral_session_mut(&norm_hash, |session| {
            Ok(session.presence_channel.latest_frames())
        })
    }

    /// Returns all peers currently focusing/selecting `track_id` in `session_hash` (`M8.3`).
    ///
    /// # Errors
    ///
    /// Returns an error string if the session lock is poisoned.
    pub fn peers_focusing_track(
        &self,
        session_hash: &str,
        track_id: &str,
    ) -> Result<Vec<PeerPresenceFrame>, String> {
        let norm_hash = normalize_session_hash(session_hash);
        self.with_ephemeral_session_mut(&norm_hash, |session| {
            Ok(session.presence_channel.peers_focusing_track(track_id))
        })
    }

    /// Returns the remote peer and [`ActiveKnobScrub`] currently scrubbing `(track_id, device_idx, param_id)` (`M8.3`).
    ///
    /// # Errors
    ///
    /// Returns an error string if the session lock is poisoned.
    pub fn active_knob_scrub_for_param(
        &self,
        session_hash: &str,
        track_id: &str,
        device_idx: usize,
        param_id: &str,
    ) -> Result<Option<(PeerPresenceFrame, ActiveKnobScrub)>, String> {
        let norm_hash = normalize_session_hash(session_hash);
        self.with_ephemeral_session_mut(&norm_hash, |session| {
            Ok(session
                .presence_channel
                .active_knob_scrub_for_param(track_id, device_idx, param_id))
        })
    }

    pub(super) fn with_ephemeral_session_mut<
        R,
        F: FnOnce(&mut ActiveCollabSession) -> Result<R, String>,
    >(
        &self,
        norm_hash: &str,
        f: F,
    ) -> Result<R, String> {
        {
            let mut guard = self
                .sessions
                .lock()
                .map_err(|e| alloc::format!("Session map lock poisoned: {e}"))?;
            if let Some(session) = guard.get_mut(norm_hash) {
                self.touch_lru(norm_hash);
                return f(session);
            }
        }
        let persisted_opt = self.storage.load_session(norm_hash)?;
        let mut guard = self
            .sessions
            .lock()
            .map_err(|e| alloc::format!("Session map lock poisoned: {e}"))?;
        if !guard.contains_key(norm_hash) {
            if let Some(rec) = persisted_opt {
                self.try_evict_sessions_to_cap(&mut guard)
                    .map_err(|err| err.to_string())?;
                guard.insert(
                    String::from(norm_hash),
                    ActiveCollabSession::from_record(rec),
                );
            } else {
                self.reserve_new_session_slot(&mut guard)
                    .map_err(|err| err.to_string())?;
                guard.insert(
                    String::from(norm_hash),
                    ActiveCollabSession::new(
                        String::from(norm_hash),
                        String::from(DEFAULT_SESSION_TITLE),
                        String::from(DEFAULT_INITIAL_SCRIPT),
                    ),
                );
            }
            self.touch_lru(norm_hash);
        }
        let session = guard
            .get_mut(norm_hash)
            .ok_or_else(|| alloc::format!("Session '{norm_hash}' missing after insertion"))?;
        let result = f(session);
        drop(guard);
        result
    }

    fn sync_legacy_peer_entry(
        session: &mut ActiveCollabSession,
        frame: &PeerPresenceFrame,
        now_ms: u64,
    ) {
        if let Some(existing) = session
            .peers
            .iter_mut()
            .find(|p| p.peer_id == frame.peer_id)
        {
            existing.display_name.clone_from(&frame.display_name);
            existing.color_hex.clone_from(&frame.color_hex);
            existing
                .active_instrument
                .clone_from(&frame.selected_track_id);
            existing.last_seen_unix_ms = now_ms;
        } else {
            session.peers.push(PeerPresence {
                peer_id: frame.peer_id.clone(),
                display_name: frame.display_name.clone(),
                color_hex: frame.color_hex.clone(),
                cursor_byte: 0,
                active_section: None,
                active_instrument: frame.selected_track_id.clone(),
                last_seen_unix_ms: now_ms,
            });
        }
    }
}

#[cfg(test)]
mod tests;
