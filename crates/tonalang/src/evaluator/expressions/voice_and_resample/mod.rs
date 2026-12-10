//! Vocal synthesis (`Voice(...)` / `ferrisLM`) and in-script audio resampling (`resample(...)`).

mod resample_and_cache;
mod voice_helpers;

use alloc::{
    format,
    string::{String, ToString},
    vec::Vec,
};

use audio_engine::dsp::vocal_synth::{
    VocalSynthConfig, VoicePreset, VoiceSynthModel, split_lyrics_into_lines,
    split_lyrics_into_syllables,
};
use hashbrown::HashMap;

use crate::{
    evaluator::{
        Environment, Evaluator,
        constants::{
            DEFAULT_STEP_GATE, DEFAULT_VELOCITY, EVENT_NOTE_ON, MODULE_AMPLIFIER, MODULE_SAMPLER,
            NODE_OUT, PARAM_DECAY, PARAM_DURATION_BEATS, PARAM_GAIN, PARAM_NOTE, PARAM_RELEASE,
            PARAM_SAMPLE, PARAM_SUSTAIN, PARAM_TYPE, PARAM_VELOCITY, SEVERITY_ERROR,
        },
        routing_graph,
        values::RuntimeValue,
    },
    theory::parse_note,
    types::{AudioConnection, AudioNodeConfig, Diagnostic, Expression, ScheduledEvent},
};

/// Minimum linear gain accepted on `Voice(gain: ...)` (`0.0`, silence).
pub const VOICE_MIN_GAIN_LINEAR: f64 = 0.0;
/// Maximum linear gain accepted on `Voice(gain: ...)` (`4.0`, +12.04 dB, matching `AmplifierNode`).
pub const VOICE_MAX_GAIN_LINEAR: f64 = 4.0;
/// Unity linear gain used on a `Voice` post-gain stage when `automix: off` and no `gain:` was set.
pub const VOICE_UNITY_GAIN_LINEAR: f64 = 1.0;
/// Infix marker identifying a `Voice` track's dedicated post-gain `Amplifier` node.
pub const VOICE_POST_GAIN_TAG: &str = "_voice_gain_";
/// Maximum audio hops searched downstream from a `Voice` root `Sampler` for its post-gain stage.
const MAX_VOICE_STAGE_HOPS: usize = 4;
/// Minimum vibrato depth accepted on `Voice(vibrato: ...)` in semitones (`SPEC.md` §14.4).
pub const VOICE_MIN_VIBRATO_SEMITONES: f64 = 0.0;
/// Maximum vibrato depth accepted on `Voice(vibrato: ...)` in semitones (`SPEC.md` §14.4).
pub const VOICE_MAX_VIBRATO_SEMITONES: f64 = 2.0;
/// Minimum breathiness accepted on `Voice(breath: ...)` (`SPEC.md` §14.4).
pub const VOICE_MIN_BREATHINESS: f64 = 0.0;
/// Maximum breathiness accepted on `Voice(breath: ...)` (`SPEC.md` §14.4).
pub const VOICE_MAX_BREATHINESS: f64 = 1.0;
/// Minimum formant shift accepted on `Voice(formant: ...)` in semitones (`SPEC.md` §14.4).
pub const VOICE_MIN_FORMANT_SEMITONES: f64 = -12.0;
/// Maximum formant shift accepted on `Voice(formant: ...)` in semitones (`SPEC.md` §14.4).
pub const VOICE_MAX_FORMANT_SEMITONES: f64 = 12.0;
/// Internal transient node parameter marking an explicit `Voice(vibrato: ...)` argument.
pub const KEY_VOICE_VIBRATO_EXPLICIT: &str = "__voice_vibrato_explicit";
/// Default sample rate for synthesized initial `Voice(...)` buffers in Hz.
const DEFAULT_VOICE_SAMPLE_RATE_HZ: f32 = 44_100.0;
/// Minimum safe sample rate denominator in Hz when converting sample frames to seconds.
const MIN_VOICE_SAMPLE_RATE_HZ: f32 = 8_000.0;

impl Evaluator {
    /// Evaluates `Voice(text, voice: #nova, model: #formant | #flm | #tts, ...)` (and aliases
    /// `voice(...)`, `tts(...)`, `ferris_voice(...)`, `vocal(...)`).
    pub(crate) fn eval_builtin_voice(
        &mut self,
        args: &[Expression],
        named_args: Option<&HashMap<String, Expression>>,
        env: &mut Environment,
    ) -> RuntimeValue {
        let lyrics = self.extract_voice_lyrics(args, named_args, env);
        let mut preset = VoicePreset::Nova;
        let mut explicit_midi: Option<u8> = None;

        if let Some(second_arg) = args.get(1) {
            let v = self.eval_expression(second_arg, env);
            let s = v.as_str();
            let clean = s.trim().trim_start_matches('#').trim_start_matches(':');
            if matches!(
                clean.to_ascii_lowercase().as_str(),
                "nova"
                    | "soprano"
                    | "female"
                    | "lead"
                    | "shimmer"
                    | "airy"
                    | "whisper"
                    | "breath"
                    | "echo"
                    | "tenor"
                    | "high_male"
                    | "fable"
                    | "alto"
                    | "warm"
                    | "onyx"
                    | "baritone"
                    | "bass"
                    | "deep"
                    | "male"
                    | "robot"
                    | "cyber"
                    | "droid"
                    | "vocoder"
                    | "monotone"
                    | "choir"
                    | "ensemble"
                    | "angel"
                    | "pad"
            ) {
                preset = VoicePreset::from_name(clean);
            } else if let Some(n) = parse_note(clean) {
                explicit_midi = Some(n.midi.round().clamp(24.0, 96.0) as u8);
            } else if let RuntimeValue::Number(num) = v {
                explicit_midi = Some(Self::number_to_midi_note(num));
            }
        }

        if let Some(v_expr) = named_args.and_then(|n| {
            n.get("voice")
                .or_else(|| n.get("preset"))
                .or_else(|| n.get("speaker"))
                .or_else(|| n.get("timbre"))
        }) {
            let s = self.eval_expression(v_expr, env).as_str();
            preset = VoicePreset::from_name(&s);
        }

        let requested_model = named_args
            .and_then(|n| n.get("model"))
            .map_or(VoiceSynthModel::Formant, |m_expr| {
                self.parse_voice_model_expr(m_expr, "model", env)
            });

        let fallback_model = named_args
            .and_then(|n| n.get("fallback"))
            .map(|fb_expr| self.parse_voice_model_expr(fb_expr, "fallback", env));

        let (model, model_installed) = self.resolve_voice_model_with_fallback(
            requested_model,
            fallback_model,
            named_args,
            args,
        );

        if let Some(p_expr) = named_args.and_then(|n| {
            n.get("pitch")
                .or_else(|| n.get("note"))
                .or_else(|| n.get("root"))
                .or_else(|| n.get("midi"))
        }) {
            let v = self.eval_expression(p_expr, env);
            match v {
                RuntimeValue::Str(ref s) => {
                    if let Some(n) = parse_note(s) {
                        explicit_midi = Some(n.midi.round().clamp(24.0, 96.0) as u8);
                    } else if let Some(pc) = Self::parse_pitch_class(s) {
                        let def_oct = i32::from(preset.default_base_midi() / 12);
                        explicit_midi = Some((def_oct * 12 + i32::from(pc)).clamp(24, 96) as u8);
                    }
                }
                RuntimeValue::Number(num) => {
                    explicit_midi = Some(Self::number_to_midi_note(num));
                }
                _ => {}
            }
        }

        let base_midi = explicit_midi.unwrap_or_else(|| preset.default_base_midi());

        let syllable_duration_secs = if let Some(d_expr) =
            named_args.and_then(|n| n.get("syllable_dur").or_else(|| n.get("dur")))
        {
            self.eval_duration_to_seconds(d_expr, env).clamp(0.06, 4.0) as f32
        } else if let Some(r_expr) =
            named_args.and_then(|n| n.get("rate").or_else(|| n.get("speed")))
        {
            let rate = self.eval_expression(r_expr, env).as_f64().clamp(0.1, 8.0) as f32;
            (0.32 / rate).clamp(0.06, 4.0)
        } else if named_args.is_some_and(|n| n.contains_key("vowel"))
            || (matches!(preset, VoicePreset::Choir) && !lyrics.trim().contains(' '))
        {
            (2.0 * self.beats_per_bar * (60.0 / self.bpm.max(1.0))).clamp(1.0, 4.0) as f32
        } else {
            0.32
        };

        let breathiness_override = self.eval_voice_breath_override(named_args, env);
        let formant_shift_semitones = self.eval_voice_formant_shift(named_args, env);

        let slice_arg_val = named_args
            .and_then(|n| n.get("slice").or_else(|| n.get("slices")))
            .map(|e| self.eval_expression(e, env));
        let slice_by_line = slice_arg_val.as_ref().is_some_and(|v| {
            matches!(
                v.as_str()
                    .trim()
                    .trim_start_matches('#')
                    .trim_start_matches(':')
                    .to_ascii_lowercase()
                    .as_str(),
                "line" | "lines" | "bar" | "bars" | "verse"
            )
        });
        let explicit_slice_arg = slice_arg_val.as_ref().map(|v| match v {
            RuntimeValue::Bool(b) => *b,
            RuntimeValue::Number(num) => *num > 0.0,
            RuntimeValue::Str(s) => !matches!(
                s.trim()
                    .trim_start_matches('#')
                    .to_ascii_lowercase()
                    .as_str(),
                "false" | "off" | "none" | "0" | "phrase" | "legato"
            ),
            _ => true,
        });
        let explicit_legato = named_args
            .and_then(|n| n.get("legato").or_else(|| n.get("phrase_mode")))
            .is_some_and(|e| {
                let v = self.eval_expression(e, env);
                match v {
                    RuntimeValue::Bool(b) => b,
                    RuntimeValue::Number(num) => num > 0.0,
                    _ => true,
                }
            });
        let lines = split_lyrics_into_lines(&lyrics);
        let has_explicit_bars_or_line_dur = named_args.is_some_and(|n| {
            n.contains_key("bars") || n.contains_key("line_dur") || n.contains_key("line_duration")
        });
        let phrase_legato = !slice_by_line
            && (explicit_legato
                || explicit_slice_arg == Some(false)
                || ((model == VoiceSynthModel::NeuralTts
                    || (matches!(
                        model,
                        VoiceSynthModel::FerrisLm
                            | VoiceSynthModel::PocketTts
                            | VoiceSynthModel::FerrisLmRvq
                    ) && (has_explicit_bars_or_line_dur || lines.len() > 1)))
                    && explicit_slice_arg != Some(true)));
        let auto_slice = if phrase_legato {
            false
        } else {
            slice_by_line || explicit_slice_arg != Some(false)
        };
        let bar_dur_secs = self.beats_per_bar * (60.0 / self.bpm.max(1.0));
        let line_duration_secs: Option<f32> = if let Some(ld_expr) =
            named_args.and_then(|n| n.get("line_dur").or_else(|| n.get("line_duration")))
        {
            Some(
                self.eval_duration_to_seconds(ld_expr, env)
                    .clamp(0.25, 60.0) as f32,
            )
        } else if let Some(bars_expr) = named_args.and_then(|n| n.get("bars")) {
            let total_bars = self.eval_expression(bars_expr, env).as_f64().max(0.25);
            let total_secs = total_bars * bar_dur_secs;
            Some((total_secs / (lines.len().max(1) as f64)).clamp(0.25, 60.0) as f32)
        } else if lines.len() > 1 && phrase_legato {
            let max_line_syls = lines
                .iter()
                .map(|l| split_lyrics_into_syllables(l).len())
                .max()
                .unwrap_or(1);
            let bars_per_line = if max_line_syls > 7 { 2.0 } else { 1.0 };
            Some((bars_per_line * bar_dur_secs).clamp(0.5, 30.0) as f32)
        } else {
            None
        };

        let cfg = VocalSynthConfig {
            text: lyrics.clone(),
            voice: preset,
            model,
            base_midi,
            syllable_duration_secs,
            sample_rate: DEFAULT_VOICE_SAMPLE_RATE_HZ,
            formant_shift_semitones,
            breathiness_override,
        };
        let mut voice_synth_cfg = audio_engine::dsp::vocal_synth::VoiceSynthConfig::from(&cfg);
        if let Some(vw_expr) = named_args.and_then(|n| n.get("vowel")) {
            let vw = self.eval_expression(vw_expr, env).as_str();
            voice_synth_cfg.vowel = Some(
                vw.trim()
                    .trim_start_matches('#')
                    .trim_start_matches(':')
                    .to_string(),
            );
        }
        let vibrato_override = self.eval_voice_vibrato_override(named_args, env);
        if let Some(vib) = vibrato_override {
            voice_synth_cfg.vibrato_depth = vib;
        }
        let has_phrase_kwarg = named_args.is_some_and(|n| n.contains_key("phrase"));
        let explicit_phrase_slices = if has_phrase_kwarg {
            match slice_arg_val.as_ref() {
                Some(RuntimeValue::Number(num)) if num.is_finite() && *num >= 2.0 => {
                    Some(libm::round(*num) as usize)
                }
                _ => None,
            }
        } else {
            None
        };
        let has_explicit_text = Self::has_explicit_voice_text_arg(args, named_args);
        let voice_id = format!("voice_{}", self.inline_counter);
        self.inline_counter += 1;

        let (vocal_base_midi, vocal_duration_secs, effective_slice_count, sample_name) =
            if has_explicit_text && model_installed {
                let vocal = Self::synthesize_initial_vocal_sample(
                    &cfg,
                    &voice_synth_cfg,
                    vibrato_override,
                    line_duration_secs,
                    slice_by_line,
                );
                let syllable_count = vocal.syllables.len().max(1);
                let total_frames = (vocal.pcm.len() / vocal.channels.max(1)) as f32;
                let dur_secs = f64::from(total_frames)
                    / f64::from(vocal.sample_rate.max(MIN_VOICE_SAMPLE_RATE_HZ));
                let exact_slices = Self::build_initial_voice_slices(
                    &vocal.slices,
                    total_frames,
                    auto_slice,
                    explicit_phrase_slices,
                );
                let slice_count = explicit_phrase_slices.unwrap_or(syllable_count);
                let text_hash = Self::hash_voice_identity(
                    &cfg,
                    (vocal.base_midi, slice_by_line),
                    (line_duration_secs, voice_synth_cfg.vibrato_depth),
                    voice_synth_cfg.vowel.as_deref(),
                );
                let name = format!("@voice/{voice_id}_{text_hash:016x}");
                let sample_buf = crate::runtime::SampleBuffer {
                    data: vocal.pcm,
                    sample_rate: vocal.sample_rate,
                    channels: vocal.channels,
                    slices: exact_slices,
                };
                self.sample_buffers.insert(name.clone(), sample_buf.clone());
                self.sample_buffers
                    .insert(format!("@voice/{voice_id}"), sample_buf);
                (vocal.base_midi, dur_secs, slice_count, name)
            } else {
                // Singer declarations without explicit `phrase:`/`text:` defer fallback vowel
                // rendering to `finalize_sung_voice_phrases` so lyric-sung tracks synthesize once
                // and missing neural models report `ModelNotInstalled` without wasted work.
                let syllable_count = if slice_by_line {
                    lines.len().max(1)
                } else {
                    split_lyrics_into_syllables(&lyrics).len().max(1)
                };
                let dur_secs = line_duration_secs.map_or_else(
                    || f64::from(syllable_duration_secs) * (syllable_count as f64),
                    |ld| f64::from(ld) * (lines.len().max(1) as f64),
                );
                let slice_count = explicit_phrase_slices.unwrap_or(syllable_count);
                let text_hash = Self::hash_voice_identity(
                    &cfg,
                    (base_midi, slice_by_line),
                    (line_duration_secs, voice_synth_cfg.vibrato_depth),
                    voice_synth_cfg.vowel.as_deref(),
                );
                let name = format!("@voice/{voice_id}_{text_hash:016x}");
                (base_midi, dur_secs, slice_count, name)
            };

        let vocal_duration_beats = vocal_duration_secs * (self.bpm.max(1.0) / 60.0);
        let vibrato_val = f64::from(voice_synth_cfg.vibrato_depth);
        let vowel_param = voice_synth_cfg.vowel.clone();
        self.voice_configs.insert(voice_id.clone(), voice_synth_cfg);

        let mut params = HashMap::new();
        params.insert(
            PARAM_SAMPLE.to_string(),
            serde_json::Value::from(sample_name),
        );
        params.insert(
            "vibrato_depth".to_string(),
            serde_json::Value::from(vibrato_val),
        );
        if vibrato_override.is_some() {
            params.insert(
                KEY_VOICE_VIBRATO_EXPLICIT.to_string(),
                serde_json::Value::Bool(true),
            );
        }
        params.insert(
            PARAM_TYPE.to_string(),
            serde_json::Value::from(PARAM_SAMPLE),
        );
        params.insert(
            PARAM_DECAY.to_string(),
            serde_json::Value::from((vocal_duration_secs + 2.0).max(6.0)),
        );
        params.insert(PARAM_SUSTAIN.to_string(), serde_json::Value::from(1.0));
        params.insert(PARAM_RELEASE.to_string(), serde_json::Value::from(0.04));
        params.insert(
            crate::types::constants::PARAM_SLICE_COUNT.to_string(),
            serde_json::Value::from(if auto_slice { effective_slice_count } else { 1 }),
        );
        params.insert(
            "voice_phrase_mode".to_string(),
            serde_json::Value::Bool(has_phrase_kwarg),
        );
        params.insert(
            "voice_syllables".to_string(),
            serde_json::Value::Bool(auto_slice),
        );
        params.insert(
            "voice_slice_by_line".to_string(),
            serde_json::Value::Bool(slice_by_line),
        );
        params.insert(
            "voice_line_dur_secs".to_string(),
            serde_json::Value::from(f64::from(line_duration_secs.unwrap_or(0.0))),
        );
        params.insert(
            "voice_phrase_legato".to_string(),
            serde_json::Value::Bool(phrase_legato),
        );
        params.insert(
            "voice_duration_secs".to_string(),
            serde_json::Value::from(vocal_duration_secs),
        );
        params.insert(
            "sample_duration_beats".to_string(),
            serde_json::Value::from(vocal_duration_beats),
        );
        params.insert(
            "voice_base_midi".to_string(),
            serde_json::Value::from(f64::from(vocal_base_midi)),
        );
        params.insert("voice_text".to_string(), serde_json::Value::from(lyrics));
        params.insert(
            "voice_preset".to_string(),
            serde_json::Value::from(preset.as_str()),
        );
        params.insert(
            "voice_model".to_string(),
            serde_json::Value::from(model.as_str()),
        );
        if requested_model != model {
            params.insert(
                "voice_requested_model".to_string(),
                serde_json::Value::from(requested_model.as_str()),
            );
            if fallback_model.is_none()
                && crate::capabilities::frozen_tracks::active_missing_policy()
                    == crate::capabilities::MissingPolicy::Replace
            {
                params.insert(
                    String::from(crate::types::constants::PARAM_MISSING_POLICY),
                    serde_json::Value::from(crate::capabilities::MISSING_POLICY_REPLACE),
                );
            }
        } else if !model_installed
            && crate::capabilities::frozen_tracks::active_missing_policy()
                == crate::capabilities::MissingPolicy::Ignore
        {
            params.remove(PARAM_SAMPLE);
            params.insert(
                String::from(crate::types::constants::PARAM_MISSING_POLICY),
                serde_json::Value::from(crate::capabilities::MISSING_POLICY_IGNORE),
            );
            params.insert(
                String::from(crate::types::constants::PARAM_MUTED),
                serde_json::Value::Bool(true),
            );
            params.insert(String::from(PARAM_GAIN), serde_json::Value::from(0.0));
        }
        params.insert(
            "voice_formant_shift".to_string(),
            serde_json::Value::from(f64::from(formant_shift_semitones)),
        );
        if let Some(br) = breathiness_override {
            params.insert(
                "voice_breathiness".to_string(),
                serde_json::Value::from(f64::from(br)),
            );
        }
        if let Some(vw) = vowel_param {
            params.insert("voice_vowel".to_string(), serde_json::Value::from(vw));
        }

        let voice_gain_override = self.eval_voice_gain_linear(named_args, env);

        self.nodes.insert(
            voice_id.clone(),
            AudioNodeConfig {
                id: voice_id.clone(),
                module_type: MODULE_SAMPLER.to_string(),
                params,
            },
        );
        crate::capabilities::frozen_tracks::attach_held_error_to_node(&voice_id);
        self.connections
            .push(AudioConnection::audio(&voice_id, NODE_OUT));

        let mut tail_id = voice_id.clone();

        if let Some(at_expr) = named_args.and_then(|n| {
            n.get("pitch_lock")
                .or_else(|| n.get("pitchlock"))
                .or_else(|| n.get("tune"))
        }) {
            let at_val = self.eval_expression(at_expr, env);
            let enabled = match &at_val {
                RuntimeValue::Bool(b) => *b,
                RuntimeValue::Number(n) => *n > 0.0,
                RuntimeValue::Str(s) => !matches!(
                    s.trim()
                        .trim_start_matches('#')
                        .to_ascii_lowercase()
                        .as_str(),
                    "false" | "off" | "none" | "0"
                ),
                _ => true,
            };
            if enabled {
                let at_id = format!("{voice_id}_pitch_lock_{}", self.inline_counter);
                self.inline_counter += 1;
                let mut at_params = HashMap::new();
                if let Some(mode_num) =
                    routing_graph::resolve_symbolic_enum_param("PitchLock", "mode", &at_val)
                {
                    at_params.insert("mode".to_string(), serde_json::Value::from(mode_num));
                }
                self.apply_default_pitch_lock_key_and_scale(&mut at_params, true);
                let ref_hz = audio_engine::theory::midi_to_freq(f64::from(vocal_base_midi));
                at_params.insert(
                    "reference_pitch".to_string(),
                    serde_json::Value::from(ref_hz),
                );
                self.nodes.insert(
                    at_id.clone(),
                    AudioNodeConfig {
                        id: at_id.clone(),
                        module_type: "PitchLock".to_string(),
                        params: at_params,
                    },
                );
                self.connections
                    .retain(|c| !(c.source_id == tail_id && c.target_id == NODE_OUT));
                self.connect_audio_nodes(&tail_id, &at_id);
                self.connections
                    .push(AudioConnection::audio(&at_id, NODE_OUT));
                tail_id = at_id;
            }
        }

        let gain_id = format!("{voice_id}{VOICE_POST_GAIN_TAG}{}", self.inline_counter);
        self.inline_counter += 1;
        let mut gain_params = HashMap::new();
        if let Some(post_gain_lin) = voice_gain_override {
            gain_params.insert(
                PARAM_GAIN.to_string(),
                serde_json::Value::from(post_gain_lin),
            );
        }
        self.nodes.insert(
            gain_id.clone(),
            AudioNodeConfig {
                id: gain_id.clone(),
                module_type: MODULE_AMPLIFIER.to_string(),
                params: gain_params,
            },
        );
        self.connections
            .retain(|c| !(c.source_id == tail_id && c.target_id == NODE_OUT));
        self.connect_audio_nodes(&tail_id, &gain_id);
        self.connections
            .push(AudioConnection::audio(&gain_id, NODE_OUT));
        tail_id = gain_id;

        RuntimeValue::NodeRef(tail_id)
    }

    /// Finds the dedicated post-gain `Amplifier` stage (`{voice}_voice_gain_{N}`) owned by a
    /// `Voice` root `Sampler` node `root_id`, walking downstream through plain audio connections.
    #[must_use]
    pub(crate) fn find_voice_post_gain_node(&self, root_id: &str) -> Option<String> {
        let mut current = root_id;
        for _ in 0..MAX_VOICE_STAGE_HOPS {
            let next = self
                .connections
                .iter()
                .find(|c| c.source_id == current && !c.is_modulation && c.target_param.is_none())
                .map(|c| c.target_id.as_str())?;
            if next.contains(VOICE_POST_GAIN_TAG)
                && self
                    .nodes
                    .get(next)
                    .is_some_and(|n| n.module_type == MODULE_AMPLIFIER)
            {
                return Some(next.to_string());
            }
            current = next;
        }
        None
    }

    pub(super) fn eval_voice_breath_override(
        &mut self,
        named_args: Option<&HashMap<String, Expression>>,
        env: &mut Environment,
    ) -> Option<f32> {
        let b_expr = named_args.and_then(|n| {
            n.get("breath")
                .or_else(|| n.get("breathiness"))
                .or_else(|| n.get("air"))
        })?;
        let loc = b_expr.location().clone();
        let raw_breath = self.eval_expression(b_expr, env).as_f64();
        if !raw_breath.is_finite()
            || !(VOICE_MIN_BREATHINESS..=VOICE_MAX_BREATHINESS).contains(&raw_breath)
        {
            self.diagnostics.push(Diagnostic::new(
                format!(
                    "Voice 'breath' value {raw_breath} is out of range ({VOICE_MIN_BREATHINESS:.1}..={VOICE_MAX_BREATHINESS:.1})"
                ),
                loc.line.max(1),
                loc.column.max(1),
                SEVERITY_ERROR,
            ));
        }
        Some(raw_breath.clamp(VOICE_MIN_BREATHINESS, VOICE_MAX_BREATHINESS) as f32)
    }

    pub(super) fn eval_voice_formant_shift(
        &mut self,
        named_args: Option<&HashMap<String, Expression>>,
        env: &mut Environment,
    ) -> f32 {
        const MIN_FORMANT_SCALE: f64 = 0.5;
        const MAX_FORMANT_SCALE: f64 = 2.0;
        const SEMITONES_PER_OCTAVE: f32 = 12.0;

        if let Some(f_expr) =
            named_args.and_then(|n| n.get("formant_shift").or_else(|| n.get("formant")))
        {
            let loc = f_expr.location().clone();
            let raw_formant = self.eval_expression(f_expr, env).as_f64();
            if !raw_formant.is_finite()
                || !(VOICE_MIN_FORMANT_SEMITONES..=VOICE_MAX_FORMANT_SEMITONES)
                    .contains(&raw_formant)
            {
                self.diagnostics.push(Diagnostic::new(
                    format!(
                        "Voice 'formant' shift {raw_formant} is out of range ({VOICE_MIN_FORMANT_SEMITONES:.1}..={VOICE_MAX_FORMANT_SEMITONES:.1} semitones)"
                    ),
                    loc.line.max(1),
                    loc.column.max(1),
                    SEVERITY_ERROR,
                ));
            }
            return raw_formant.clamp(VOICE_MIN_FORMANT_SEMITONES, VOICE_MAX_FORMANT_SEMITONES)
                as f32;
        }
        if let Some(fs_expr) = named_args.and_then(|n| n.get("formant_scale")) {
            let loc = fs_expr.location().clone();
            let raw_scale = self.eval_expression(fs_expr, env).as_f64();
            if !raw_scale.is_finite()
                || !(MIN_FORMANT_SCALE..=MAX_FORMANT_SCALE).contains(&raw_scale)
            {
                self.diagnostics.push(Diagnostic::new(
                    format!(
                        "Voice 'formant_scale' value {raw_scale} is out of range ({MIN_FORMANT_SCALE:.1}..={MAX_FORMANT_SCALE:.1})"
                    ),
                    loc.line.max(1),
                    loc.column.max(1),
                    SEVERITY_ERROR,
                ));
            }
            let scale = raw_scale.clamp(MIN_FORMANT_SCALE, MAX_FORMANT_SCALE) as f32;
            return (SEMITONES_PER_OCTAVE * libm::log2f(scale)).clamp(
                VOICE_MIN_FORMANT_SEMITONES as f32,
                VOICE_MAX_FORMANT_SEMITONES as f32,
            );
        }
        0.0
    }

    pub(super) fn extract_voice_lyrics(
        &mut self,
        args: &[Expression],
        named_args: Option<&HashMap<String, Expression>>,
        env: &mut Environment,
    ) -> String {
        let expr_opt = named_args
            .and_then(|n| {
                n.get("text")
                    .or_else(|| n.get("lyrics"))
                    .or_else(|| n.get("lines"))
                    .or_else(|| n.get("phrase"))
                    .or_else(|| n.get("prompt"))
            })
            .or_else(|| args.first());

        let Some(expr) = expr_opt else {
            if let Some(vw_expr) = named_args.and_then(|n| n.get("vowel")) {
                let s = self.eval_expression(vw_expr, env).as_str();
                let clean = s.trim().trim_start_matches('#').trim_start_matches(':');
                if !clean.is_empty() {
                    return clean.to_string();
                }
            }
            return "aah".to_string();
        };
        let val = self.eval_expression(expr, env);
        match val {
            RuntimeValue::Array(items) => {
                let joined: Vec<String> = items
                    .iter()
                    .map(|it| it.as_str().trim().trim_start_matches('#').to_string())
                    .filter(|s| !s.is_empty())
                    .collect();
                if joined.is_empty() {
                    "la la la".to_string()
                } else {
                    joined.join("\n")
                }
            }
            other => {
                let s = other.as_str();
                let clean = s.trim().trim_start_matches('#').trim_start_matches(':');
                if clean.is_empty() {
                    "la la la".to_string()
                } else {
                    clean.to_string()
                }
            }
        }
    }

    pub(super) fn eval_duration_to_seconds(
        &mut self,
        expr: &Expression,
        env: &mut Environment,
    ) -> f64 {
        let unit_opt = match expr {
            Expression::NumberLiteral { unit, .. } => unit.as_deref(),
            Expression::MemberAccess { property, .. } => Some(property.as_str()),
            _ => None,
        };
        let raw = self.eval_expression(expr, env).as_f64();
        match unit_opt.map(|u| u.to_ascii_lowercase()) {
            Some(u) if matches!(u.as_str(), "beat" | "beats" | "b" | "bar" | "bars") => {
                raw * (60.0 / self.bpm.max(1.0))
            }
            _ => raw,
        }
    }

    pub(super) fn number_to_midi_note(num: f64) -> u8 {
        if num > 127.0 {
            let midi = 69.0 + 12.0 * (num / 440.0).log2();
            midi.round().clamp(24.0, 96.0) as u8
        } else {
            num.round().clamp(24.0, 96.0) as u8
        }
    }

    /// Parses a musical pitch class name (`"C"`, `"C#"`, `"Eb"`, `"F#"`, ..., `"B"`) into `0..=11`.
    #[must_use]
    pub fn parse_pitch_class(raw: &str) -> Option<u8> {
        let clean = raw
            .trim()
            .trim_start_matches('#')
            .trim_start_matches(':')
            .trim_matches('"')
            .trim_matches('\'');
        match clean.to_ascii_lowercase().as_str() {
            "c" | "b#" => Some(0),
            "c#" | "db" | "cs" => Some(1),
            "d" => Some(2),
            "d#" | "eb" | "ds" => Some(3),
            "e" | "fb" => Some(4),
            "f" | "e#" => Some(5),
            "f#" | "gb" | "fs" => Some(6),
            "g" => Some(7),
            "g#" | "ab" | "gs" => Some(8),
            "a" => Some(9),
            "a#" | "bb" | "as" => Some(10),
            "b" | "cb" => Some(11),
            _ => parse_note(clean).map(|n| (n.midi.round() as i32).rem_euclid(12) as u8),
        }
    }

    /// Maps a scale name (`"major"`, `"minor"`, `"dorian"`, `"pent_minor"`, `"blues"`, ...)
    /// to `PitchLockNode`'s `SCALE_INTERVALS` index (`0..=20`) via the `audio_engine::theory` SSOT.
    #[must_use]
    pub fn parse_pitch_lock_scale_index(raw: &str) -> Option<u8> {
        audio_engine::theory::parse_scale_index(raw)
    }

    /// Populates `root` and `scale` on a `PitchLock` node parameter map from the active
    /// song/section `self.root` and `self.scale` when not explicitly overridden.
    pub(crate) fn apply_default_pitch_lock_key_and_scale(
        &self,
        params: &mut HashMap<String, serde_json::Value>,
        force_scale_default: bool,
    ) {
        if !params.contains_key("root")
            && let Some(pc) = Self::parse_pitch_class(&self.root)
        {
            params.insert("root".to_string(), serde_json::Value::from(f64::from(pc)));
        }
        let song_has_custom_key =
            !self.root.eq_ignore_ascii_case("C") || !self.scale.eq_ignore_ascii_case("major");
        let mode_is_chord = params
            .get("mode")
            .and_then(serde_json::Value::as_f64)
            .is_some_and(|m| (m - 2.0).abs() < 1e-4);
        if !params.contains_key("scale")
            && (force_scale_default || song_has_custom_key || mode_is_chord)
            && let Some(sc_idx) = Self::parse_pitch_lock_scale_index(&self.scale)
        {
            params.insert(
                "scale".to_string(),
                serde_json::Value::from(f64::from(sc_idx)),
            );
        }
    }

    /// Evaluates identifier * count as repeated note scheduling.
    pub(crate) fn eval_multiply_identifier(
        &mut self,
        name: &str,
        r_val: &RuntimeValue,
    ) -> RuntimeValue {
        let inject_role_gain = !self.automix_off;
        let target_id = routing_graph::ensure_node_provisioned(
            name,
            &mut self.nodes,
            &mut self.connections,
            inject_role_gain,
        );
        let count = r_val.as_f64().max(1.0) as usize;
        let duration_beats = self
            .current_section_duration
            .unwrap_or(8.0 * self.beats_per_bar);
        let bar_len = self.beats_per_bar / self.current_time_scale;
        let bar_count = (duration_beats / bar_len).ceil() as usize;
        let step_dur = bar_len / (count as f64);
        for bar in 0..bar_count {
            for step in 0..count {
                let event_time =
                    self.current_loop_offset + (bar as f64) * bar_len + (step as f64) * step_dur;
                if event_time < self.current_loop_offset + duration_beats {
                    let mut params = HashMap::new();
                    params.insert(PARAM_NOTE.to_string(), serde_json::Value::from(36.0));
                    params.insert(
                        PARAM_DURATION_BEATS.to_string(),
                        serde_json::Value::from(step_dur * DEFAULT_VELOCITY),
                    );
                    params.insert(
                        PARAM_VELOCITY.to_string(),
                        serde_json::Value::from(DEFAULT_STEP_GATE),
                    );
                    self.events.push(ScheduledEvent {
                        time_in_beats: event_time,
                        target_id: target_id.clone(),
                        event_type: EVENT_NOTE_ON.to_string(),
                        params,
                        source_spans: alloc::vec::Vec::new(),
                    });
                }
            }
        }
        self.current_loop_duration = self
            .current_loop_duration
            .max(self.current_loop_offset + duration_beats);
        RuntimeValue::NodeRef(target_id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{compile, runtime::AudioRuntime};

    const TEST_SAMPLE_RATE_HZ: f32 = 44_100.0;
    const EXPECTED_PLUS_6DB: f64 = 6.020_6;
    const GAIN_TOLERANCE_DB: f64 = 0.75;

    fn render_window_rms_db(script: &str, start_secs: f32, dur_secs: f32) -> f64 {
        let res = compile(script);
        assert!(
            res.diagnostics.is_empty(),
            "Expected zero diagnostics, got: {:?}",
            res.diagnostics
        );
        let graph = res.graph.expect("clean compile produces graph");
        let mut runtime = AudioRuntime::new(TEST_SAMPLE_RATE_HZ);
        runtime.load_graph(graph, false);
        runtime.play();
        let skip_frames = (start_secs * TEST_SAMPLE_RATE_HZ) as usize;
        if skip_frames > 0 {
            let (wl, wr) = runtime.process_block(skip_frames);
            assert_eq!(wl.len(), wr.len());
        }
        let frames = (dur_secs * TEST_SAMPLE_RATE_HZ) as usize;
        let (left, right) = runtime.process_block(frames);
        let sum_sq: f64 = left
            .iter()
            .zip(right.iter())
            .map(|(&l, &r)| f64::midpoint(f64::from(l).powi(2), f64::from(r).powi(2)))
            .sum();
        let rms = (sum_sq / (frames.max(1) as f64)).sqrt();
        20.0 * rms.max(1e-12).log10()
    }

    #[test]
    fn voice_gain_ramp_and_later_section_override_route_to_single_post_gain_stage() {
        // 1. Voice declared WITHOUT `gain:` still gets a post-gain Amplifier so a later section
        //    `lead.gain = 2.0` reaches 2.0 (+6.02 dB vs 1.0) without clamping on Sampler at 1.0.
        let later_sec_script = "\
bpm: 120
mastering: #raw
automix: false
lead = Voice(voice: #nova, model: #formant)
#s1 1bar {
    lead [C4@0.2:4 E4@0.2:4 G4@0.2:4 C5@0.2:4]
        \"la la la la\"
}
#s2 1bar {
    lead.gain = 2.0
    lead [C4@0.2:4 E4@0.2:4 G4@0.2:4 C5@0.2:4]
        \"la la la la\"
}
";
        let db_s1 = render_window_rms_db(later_sec_script, 0.0, 2.0);
        let db_s2 = render_window_rms_db(later_sec_script, 2.0, 2.0);
        assert!(
            ((db_s2 - db_s1) - EXPECTED_PLUS_6DB).abs() <= GAIN_TOLERANCE_DB,
            "Later-section `lead.gain = 2.0` on `Voice()` must boost by +6.02 dB (never clamped at 1.0), got {:+.2} dB",
            db_s2 - db_s1
        );

        // 2. Section dB assignment `lead.gain = -6db` on `Voice(gain: 2.0)` converts dB -> linear
        //    on the single post-gain Amplifier, matching `Voice(gain: -6db)` directly.
        let direct_minus_6 = "\
bpm: 120
mastering: #raw
automix: false
lead = Voice(voice: #nova, model: #formant, gain: -6db)
#v 1bar {
    lead [C4@0.2:4 E4@0.2:4 G4@0.2:4 C5@0.2:4]
        \"la la la la\"
}
";
        let section_minus_6 = "\
bpm: 120
mastering: #raw
automix: false
lead = Voice(voice: #nova, model: #formant, gain: 2.0)
#v 1bar {
    lead.gain = -6db
    lead [C4@0.2:4 E4@0.2:4 G4@0.2:4 C5@0.2:4]
        \"la la la la\"
}
";
        let db_direct = render_window_rms_db(direct_minus_6, 0.0, 2.0);
        let db_sec = render_window_rms_db(section_minus_6, 0.0, 2.0);
        assert!(
            (db_sec - db_direct).abs() <= GAIN_TOLERANCE_DB,
            "Section `lead.gain = -6db` must match `Voice(gain: -6db)` ({db_direct:.2} dB), got {db_sec:.2} dB"
        );

        // 3. Ramp `lead.gain -> 0.5 over 1bar` on `Voice(gain: 2.0)` targets the single post-gain
        //    stage starting from 2.0 (never targeting Sampler).
        let ramp_script = "\
bpm: 120
mastering: #raw
automix: false
lead = Voice(voice: #nova, model: #formant, gain: 2.0)
#v 1bar {
    lead.gain -> 0.5 over 1bar
    lead [C4@0.2:4 E4@0.2:4 G4@0.2:4 C5@0.2:4]
        \"la la la la\"
}
";
        let ramp_graph = compile(ramp_script).graph.expect("ramp script compiles");
        let auto_ev = ramp_graph
            .events
            .iter()
            .find(|e| {
                e.event_type == "automate"
                    && e.params.get("parameter").and_then(|v| v.as_str()) == Some(PARAM_GAIN)
            })
            .expect("gain ramp event must be scheduled");
        assert!(
            auto_ev.target_id.contains(VOICE_POST_GAIN_TAG),
            "Voice gain ramp must target post-gain Amplifier, got target_id={}",
            auto_ev.target_id
        );
        assert_eq!(
            auto_ev
                .params
                .get("from")
                .and_then(serde_json::Value::as_f64),
            Some(2.0),
            "Voice gain ramp without explicit `from` must start from declared post-gain 2.0"
        );
        assert_eq!(
            auto_ev.params.get("to").and_then(serde_json::Value::as_f64),
            Some(0.5),
            "Voice gain ramp must end at 0.5"
        );
    }
}
