//! HDR sliding loudness windowing and perceptual priority voice-stealing allocator.
//!
//! Designed to pair directly with [`crate::dsp::loudness_meter::LoudnessMeter`] and
//! [`crate::modules::true_peak_maximizer::TruePeakMaximizerNode`].

const MIN_SAMPLE_RATE_HZ: f32 = 8_000.0;
const DB_FLOOR: f32 = -120.0;
/// Soft linear feather zone above the HDR floor avoiding a hard amplitude cliff at cutoff.
const HDR_FLOOR_FEATHER_DB: f32 = 3.0;
/// Promotion hysteresis above the HDR floor preventing rapid Active <-> Virtual oscillation.
const HDR_PROMOTE_HYSTERESIS_DB: f32 = 1.0;

/// Configuration for [`HdrLoudnessWindow`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct HdrWindowConfig {
    /// Dynamic range of the active HDR window in dB (typically `18.0..=36.0`, default `24.0`).
    pub window_range_db: f32,
    /// Minimum resting top-of-window threshold in dB (e.g. `60.0` dB SPL / `-12.0` dBFS proxy).
    pub min_threshold_db: f32,
    /// Maximum peak window top in dB (e.g. `110.0` dB SPL).
    pub max_threshold_db: f32,
    /// Envelope attack time constant in seconds when loud transients arrive (e.g. `0.008 s`).
    pub attack_secs: f32,
    /// Envelope release time constant in seconds as transients subside (e.g. `0.65 s`).
    pub release_secs: f32,
    /// Broadcast/game integrated target loudness in LUFS (e.g. `-14.0` or `-23.0`).
    pub target_lufs: f32,
    /// True-peak safety ceiling in dBTP paired with `TruePeakMaximizerNode` (e.g. `-1.0`).
    pub true_peak_ceiling_dbtp: f32,
}

impl Default for HdrWindowConfig {
    fn default() -> Self {
        Self {
            window_range_db: 24.0,
            min_threshold_db: 56.0,
            max_threshold_db: 112.0,
            attack_secs: 0.008,
            release_secs: 0.65,
            target_lufs: -14.0,
            true_peak_ceiling_dbtp: -1.0,
        }
    }
}

/// Sliding HDR dynamic-range loudness window.
///
/// Tracks the loudest active voice in the scene (`window_top_db`) with fast attack and smooth
/// release so explosive peaks automatically duck quiet ambience without crushing transients.
#[derive(Debug, Clone, Copy)]
pub struct HdrLoudnessWindow {
    config: HdrWindowConfig,
    window_top_db: f32,
    makeup_gain_db: f32,
}

impl HdrLoudnessWindow {
    /// Creates an HDR loudness window initialized at `config.min_threshold_db`.
    #[must_use]
    pub const fn new(config: HdrWindowConfig) -> Self {
        Self {
            window_top_db: config.min_threshold_db,
            makeup_gain_db: 0.0,
            config,
        }
    }

    /// Advances the sliding window ceiling toward `scene_peak_db` over `dt_secs`.
    pub fn update(&mut self, scene_peak_db: f32, dt_secs: f32) {
        let dt = if dt_secs.is_finite() {
            dt_secs.clamp(0.0, 0.25)
        } else {
            0.0
        };
        let lo = self.config.min_threshold_db;
        let hi = self.config.max_threshold_db.max(lo);
        let target = if scene_peak_db.is_finite() {
            scene_peak_db.clamp(lo, hi)
        } else {
            lo
        };
        let tau = if target > self.window_top_db {
            self.config.attack_secs.max(1e-4)
        } else {
            self.config.release_secs.max(1e-3)
        };
        let coeff = 1.0 - crate::fast_math::fast_exp(-dt / tau);
        self.window_top_db =
            (self.window_top_db + coeff * (target - self.window_top_db)).clamp(lo, hi);
    }

    /// Calibrates master make-up gain smoothly from a [`crate::dsp::loudness_meter::LoudnessMeter`]
    /// reading (`momentary_or_short_term_lufs`), clamped to preserve headroom under
    /// `true_peak_ceiling_dbtp`.
    pub fn calibrate_from_lufs(
        &mut self,
        measured_lufs: f32,
        current_true_peak_dbtp: f32,
        dt_secs: f32,
    ) -> f32 {
        if !measured_lufs.is_finite() || measured_lufs <= -70.0 {
            return crate::fast_math::db_to_linear(self.makeup_gain_db);
        }
        let desired_db = (self.config.target_lufs - measured_lufs).clamp(-12.0, 12.0);
        let peak_headroom_db = if current_true_peak_dbtp.is_finite() {
            (self.config.true_peak_ceiling_dbtp - current_true_peak_dbtp).clamp(-12.0, 12.0)
        } else {
            0.0
        };
        let safe_target = desired_db.min(peak_headroom_db);
        let dt = if dt_secs.is_finite() {
            dt_secs.clamp(0.0, 0.25)
        } else {
            0.0
        };
        let coeff = 1.0 - crate::fast_math::fast_exp(-dt / 0.8);
        self.makeup_gain_db += coeff * (safe_target - self.makeup_gain_db);
        crate::fast_math::db_to_linear(self.makeup_gain_db)
    }

    /// Returns current sliding window ceiling in dB.
    #[inline]
    #[must_use]
    pub const fn window_top_db(&self) -> f32 {
        self.window_top_db
    }

    /// Returns current sliding window floor in dB (`window_top_db - window_range_db`).
    #[inline]
    #[must_use]
    pub fn window_floor_db(&self) -> f32 {
        self.window_top_db - self.config.window_range_db.max(1.0)
    }

    /// Returns HDR-relative attenuation in dB (`<= 0.0`) for a voice at `voice_loudness_db`.
    #[inline]
    #[must_use]
    pub fn voice_attenuation_db(&self, voice_loudness_db: f32) -> f32 {
        if !voice_loudness_db.is_finite() {
            return DB_FLOOR;
        }
        let delta = voice_loudness_db - self.window_top_db;
        if delta >= 0.0 {
            0.0
        } else if delta <= -self.config.window_range_db.max(1.0) {
            DB_FLOOR
        } else {
            delta
        }
    }

    /// Returns linear gain in `[0.0, 1.0]` for a voice at `voice_loudness_db`, feathered smoothly
    /// to `0.0` across the bottom `HDR_FLOOR_FEATHER_DB` (`3 dB`) of the HDR window.
    #[inline]
    #[must_use]
    pub fn voice_gain_linear(&self, voice_loudness_db: f32) -> f32 {
        let db = self.voice_attenuation_db(voice_loudness_db);
        if db <= DB_FLOOR + 0.5 {
            return 0.0;
        }
        let range = self.config.window_range_db.max(1.0);
        let feather = HDR_FLOOR_FEATHER_DB.min(range * 0.5);
        let above_floor_db = db + range;
        let taper = if above_floor_db < feather {
            (above_floor_db / feather).clamp(0.0, 1.0)
        } else {
            1.0
        };
        (crate::fast_math::db_to_linear(db) * taper).clamp(0.0, 1.0)
    }

    /// Returns `true` when `voice_loudness_db` falls below the HDR window floor and may be
    /// virtualized with zero DSP CPU cost.
    #[inline]
    #[must_use]
    pub fn is_below_floor(&self, voice_loudness_db: f32) -> bool {
        !voice_loudness_db.is_finite() || voice_loudness_db < self.window_floor_db()
    }
}

/// Strongly-typed category tag for concurrency caps and category-scoped voice stealing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct VoiceCategoryId(pub u16);

/// Strategy used when the active voice budget or per-category cap is full.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum StealPolicy {
    /// Steal the voice with the lowest perceptual prominence score (loudness + priority - distance - age).
    #[default]
    QuietestPerceptual,
    /// Prefer stealing the oldest voice within the same category before global quietest fallback.
    OldestSameCategory,
    /// Steal the farthest voice from the listener.
    Farthest,
}

/// Lifecycle state of a slot inside [`PerceptualVoiceAllocator`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum VoiceLifecycle {
    /// Slot is free for immediate reuse.
    #[default]
    Free,
    /// Slot is actively rendering DSP audio.
    Active,
    /// Slot is below the HDR loudness floor; clock advances with `0%` DSP synthesis cost.
    Virtual,
    /// Slot is performing a short click-free fade-out before returning to [`Self::Free`].
    Stopping,
}

/// Parameters describing a new or updated voice for perceptual scoring and stealing.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct VoiceDescriptor {
    /// Category ID (e.g. footsteps, gunfire, vehicles, dialogue, ambience).
    pub category: VoiceCategoryId,
    /// Designer priority weight in `[0.0, 100.0]` (higher wins).
    pub priority: f32,
    /// Perceived source loudness in dB (SPL or normalized scale matching [`HdrLoudnessWindow`]).
    pub loudness_db: f32,
    /// Current distance from listener in meters.
    pub distance_m: f32,
    /// Optional per-category active voice cap (`0` = unlimited).
    pub category_cap: u16,
    /// Extra prominence bonus for player-owned / focused sources (dB-equivalent).
    pub is_player_focus: bool,
    /// Whether this voice may enter [`VoiceLifecycle::Virtual`] when below HDR floor.
    pub allow_virtualize: bool,
}

/// Handle uniquely identifying an allocated voice slot (ABA-safe via `generation`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct VoiceHandle {
    pub slot: usize,
    pub generation: u32,
}

/// Result of attempting to allocate a voice slot.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VoiceAllocOutcome {
    /// Allocated an active DSP slot; `stolen` reports a displaced voice handle if stealing occurred.
    Active {
        handle: VoiceHandle,
        stolen: Option<VoiceHandle>,
    },
    /// Allocated directly into [`VoiceLifecycle::Virtual`] because loudness fell below HDR floor.
    Virtual { handle: VoiceHandle },
    /// Denied because all competing voices have strictly higher perceptual prominence.
    Rejected,
}

#[derive(Debug, Clone, Copy)]
struct VoiceSlot {
    lifecycle: VoiceLifecycle,
    generation: u32,
    desc: VoiceDescriptor,
    age_secs: f32,
    score: f32,
    fade_remaining_samples: u32,
}

impl Default for VoiceSlot {
    fn default() -> Self {
        Self {
            lifecycle: VoiceLifecycle::Free,
            generation: 1,
            desc: VoiceDescriptor {
                category: VoiceCategoryId(0),
                priority: 0.0,
                loudness_db: DB_FLOOR,
                distance_m: 0.0,
                category_cap: 0,
                is_player_focus: false,
                allow_virtualize: true,
            },
            age_secs: 0.0,
            score: f32::NEG_INFINITY,
            fade_remaining_samples: 0,
        }
    }
}

/// Computes perceptual prominence score combining priority, loudness, distance penalty, age decay,
/// and player-focus boost.
#[inline]
#[must_use]
pub fn perceptual_prominence_score(desc: &VoiceDescriptor, age_secs: f32) -> f32 {
    let dist = desc.distance_m.max(0.0);
    let dist_penalty = 6.0 * libm::log2f(1.0 + dist * 0.25);
    let age_penalty = (age_secs.max(0.0) * 1.5).min(18.0);
    let focus_bonus = if desc.is_player_focus { 14.0 } else { 0.0 };
    desc.priority + desc.loudness_db - dist_penalty - age_penalty + focus_bonus
}

/// Fixed-capacity, zero-allocation perceptual priority voice-stealing & HDR virtualization manager.
#[derive(Debug, Clone)]
pub struct PerceptualVoiceAllocator<const MAX_VOICES: usize> {
    slots: [VoiceSlot; MAX_VOICES],
    max_active_dsp: usize,
    steal_policy: StealPolicy,
    default_fade_samples: u32,
}

impl<const MAX_VOICES: usize> PerceptualVoiceAllocator<MAX_VOICES> {
    /// Creates a new zero-alloc allocator with up to `max_active_dsp` simultaneous audible voices.
    #[must_use]
    pub fn new(max_active_dsp: usize, sample_rate_hz: f32, steal_policy: StealPolicy) -> Self {
        let sr = sample_rate_hz.max(MIN_SAMPLE_RATE_HZ);
        let fade = ((0.008 * sr) as u32).max(32);
        Self {
            slots: [VoiceSlot::default(); MAX_VOICES],
            max_active_dsp: max_active_dsp.clamp(1, MAX_VOICES.max(1)),
            steal_policy,
            default_fade_samples: fade,
        }
    }

    /// Allocates a voice slot, stealing a weaker voice or virtualizing if below the HDR floor.
    pub fn allocate(
        &mut self,
        desc: VoiceDescriptor,
        hdr: Option<&HdrLoudnessWindow>,
    ) -> VoiceAllocOutcome {
        let new_score = perceptual_prominence_score(&desc, 0.0);
        let start_virtual =
            desc.allow_virtualize && hdr.is_some_and(|w| w.is_below_floor(desc.loudness_db));

        if !start_virtual && desc.category_cap > 0 {
            let cat_active = self
                .slots
                .iter()
                .filter(|s| {
                    s.lifecycle == VoiceLifecycle::Active && s.desc.category == desc.category
                })
                .count();
            if cat_active >= usize::from(desc.category_cap) {
                return self.try_steal_into(desc, new_score, Some(desc.category));
            }
        }

        let active_count = self.active_count();
        if !start_virtual
            && active_count < self.max_active_dsp
            && let Some(idx) = self.find_free_slot()
        {
            let handle = self.occupy(idx, desc, new_score, VoiceLifecycle::Active);
            return VoiceAllocOutcome::Active {
                handle,
                stolen: None,
            };
        }

        if start_virtual && let Some(idx) = self.find_free_slot() {
            let handle = self.occupy(idx, desc, new_score, VoiceLifecycle::Virtual);
            return VoiceAllocOutcome::Virtual { handle };
        }

        if !start_virtual {
            let stolen = self.try_steal_into(desc, new_score, None);
            if !matches!(stolen, VoiceAllocOutcome::Rejected) {
                return stolen;
            }
            if desc.allow_virtualize
                && let Some(idx) = self.find_free_slot()
            {
                let handle = self.occupy(idx, desc, new_score, VoiceLifecycle::Virtual);
                return VoiceAllocOutcome::Virtual { handle };
            }
        }
        VoiceAllocOutcome::Rejected
    }

    /// Updates a live voice's spatial/loudness parameters in place.
    pub fn update_voice(&mut self, handle: VoiceHandle, desc: VoiceDescriptor) -> bool {
        let Some(slot) = self.slot_mut(handle) else {
            return false;
        };
        slot.desc = desc;
        slot.score = perceptual_prominence_score(&desc, slot.age_secs);
        true
    }

    /// Transitions a voice into short fade-out (`Stopping`), returning `true` if found.
    pub fn release(&mut self, handle: VoiceHandle) -> bool {
        let fade = self.default_fade_samples;
        let Some(slot) = self.slot_mut(handle) else {
            return false;
        };
        if slot.lifecycle == VoiceLifecycle::Virtual {
            slot.lifecycle = VoiceLifecycle::Free;
            slot.fade_remaining_samples = 0;
        } else if slot.lifecycle == VoiceLifecycle::Active {
            slot.lifecycle = VoiceLifecycle::Stopping;
            slot.fade_remaining_samples = fade;
        }
        true
    }

    /// Advances voice ages, completes `Stopping` fades, updates [`HdrLoudnessWindow`] from the
    /// loudest active voice, and demotes/promotes virtualized voices with zero allocations.
    pub fn tick(&mut self, frames: u32, sample_rate_hz: f32, hdr: &mut HdrLoudnessWindow) {
        let sr = sample_rate_hz.max(MIN_SAMPLE_RATE_HZ);
        let dt = (frames as f32) / sr;
        let mut scene_peak_db = DB_FLOOR;

        for slot in &mut self.slots {
            match slot.lifecycle {
                VoiceLifecycle::Free => {}
                VoiceLifecycle::Stopping => {
                    slot.fade_remaining_samples =
                        slot.fade_remaining_samples.saturating_sub(frames);
                    if slot.fade_remaining_samples == 0 {
                        slot.lifecycle = VoiceLifecycle::Free;
                    }
                }
                VoiceLifecycle::Active | VoiceLifecycle::Virtual => {
                    slot.age_secs += dt;
                    slot.score = perceptual_prominence_score(&slot.desc, slot.age_secs);
                    if slot.desc.loudness_db > scene_peak_db {
                        scene_peak_db = slot.desc.loudness_db;
                    }
                }
            }
        }

        hdr.update(scene_peak_db, dt);

        // Demote active voices that fell below the HDR floor.
        for slot in &mut self.slots {
            if slot.lifecycle == VoiceLifecycle::Active
                && slot.desc.allow_virtualize
                && hdr.is_below_floor(slot.desc.loudness_db)
            {
                slot.lifecycle = VoiceLifecycle::Virtual;
            }
        }

        // Promote the highest-scoring virtual voices that re-entered the audible HDR window
        // (with 1 dB hysteresis and respecting per-category concurrency caps).
        let promote_floor_db = hdr.window_floor_db() + HDR_PROMOTE_HYSTERESIS_DB;
        while self.active_count() < self.max_active_dsp {
            let mut best_idx: Option<usize> = None;
            let mut best_score = f32::NEG_INFINITY;
            for (idx, slot) in self.slots.iter().enumerate() {
                if slot.lifecycle != VoiceLifecycle::Virtual
                    || !slot.desc.loudness_db.is_finite()
                    || slot.desc.loudness_db < promote_floor_db
                    || slot.score <= best_score
                {
                    continue;
                }
                if slot.desc.category_cap > 0
                    && self.active_in_category(slot.desc.category)
                        >= usize::from(slot.desc.category_cap)
                {
                    continue;
                }
                best_score = slot.score;
                best_idx = Some(idx);
            }
            if let Some(idx) = best_idx {
                self.slots[idx].lifecycle = VoiceLifecycle::Active;
            } else {
                break;
            }
        }
    }

    /// Returns the lifecycle state of `handle` (`VoiceLifecycle::Free` if stale/expired).
    #[inline]
    #[must_use]
    pub fn lifecycle_of(&self, handle: VoiceHandle) -> VoiceLifecycle {
        self.slots
            .get(handle.slot)
            .filter(|s| s.generation == handle.generation)
            .map_or(VoiceLifecycle::Free, |s| s.lifecycle)
    }

    /// Returns number of currently active DSP voices.
    #[inline]
    #[must_use]
    pub fn active_count(&self) -> usize {
        self.slots
            .iter()
            .filter(|s| s.lifecycle == VoiceLifecycle::Active)
            .count()
    }

    /// Returns number of currently virtualized zero-DSP voices.
    #[inline]
    #[must_use]
    pub fn virtual_count(&self) -> usize {
        self.slots
            .iter()
            .filter(|s| s.lifecycle == VoiceLifecycle::Virtual)
            .count()
    }

    fn slot_mut(&mut self, handle: VoiceHandle) -> Option<&mut VoiceSlot> {
        self.slots
            .get_mut(handle.slot)
            .filter(|s| s.generation == handle.generation && s.lifecycle != VoiceLifecycle::Free)
    }

    fn find_free_slot(&self) -> Option<usize> {
        self.slots
            .iter()
            .position(|s| s.lifecycle == VoiceLifecycle::Free)
    }

    fn occupy(
        &mut self,
        idx: usize,
        desc: VoiceDescriptor,
        score: f32,
        lifecycle: VoiceLifecycle,
    ) -> VoiceHandle {
        let next_gen = self.slots[idx].generation.wrapping_add(1).max(1);
        self.slots[idx] = VoiceSlot {
            lifecycle,
            generation: next_gen,
            desc,
            age_secs: 0.0,
            score,
            fade_remaining_samples: 0,
        };
        VoiceHandle {
            slot: idx,
            generation: next_gen,
        }
    }

    #[inline]
    fn active_in_category(&self, category: VoiceCategoryId) -> usize {
        self.slots
            .iter()
            .filter(|s| s.lifecycle == VoiceLifecycle::Active && s.desc.category == category)
            .count()
    }

    fn try_steal_into(
        &mut self,
        desc: VoiceDescriptor,
        new_score: f32,
        restrict_category: Option<VoiceCategoryId>,
    ) -> VoiceAllocOutcome {
        let mut victim_idx: Option<usize> = None;
        let mut victim_metric = f32::INFINITY;
        for (idx, slot) in self.slots.iter().enumerate() {
            if slot.lifecycle != VoiceLifecycle::Active {
                continue;
            }
            if let Some(cat) = restrict_category
                && slot.desc.category != cat
            {
                continue;
            }
            let metric = match self.steal_policy {
                StealPolicy::QuietestPerceptual => slot.score,
                StealPolicy::OldestSameCategory => {
                    if slot.desc.category == desc.category {
                        -1_000.0 - slot.age_secs
                    } else {
                        slot.score
                    }
                }
                StealPolicy::Farthest => -slot.desc.distance_m,
            };
            if victim_idx.is_none() || metric < victim_metric {
                victim_idx = Some(idx);
                victim_metric = metric;
            }
        }
        let Some(v_idx) = victim_idx else {
            return VoiceAllocOutcome::Rejected;
        };
        if matches!(self.steal_policy, StealPolicy::QuietestPerceptual)
            && self.slots[v_idx].score > new_score
        {
            return VoiceAllocOutcome::Rejected;
        }
        let stolen_handle = VoiceHandle {
            slot: v_idx,
            generation: self.slots[v_idx].generation,
        };
        let handle = self.occupy(v_idx, desc, new_score, VoiceLifecycle::Active);
        VoiceAllocOutcome::Active {
            handle,
            stolen: Some(stolen_handle),
        }
    }
}
