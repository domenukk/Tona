//! Live 12 `.als` native instrument/FX `<Devices>` mapping, `<AutomationTarget>` allocation,
//! and referentially sound `<AutomationEnvelopes>` serialization (`M40.4`).

use alloc::{format, string::String, vec::Vec};

use super::{
    TonaWorkspace,
    als_clips::{
        BEAT_EPSILON, DEFAULT_AUDIO_CLIP_BEATS, find_constructor_sample_path,
        push_als_sample_ref_xml,
    },
    als_schema::AlsIdAllocator,
    db_to_als_linear_volume, push_f64_fixed, push_u32_str, push_xml_escaped,
};
use crate::ast::{SongRow, Statement};

/// Pre-allocated `<AutomationTarget Id>` handles for a `<Mixer>` block inside a `<DeviceChain>`.
#[derive(Debug, Clone)]
pub(super) struct MixerAutomationTargets {
    pub volume_id: usize,
    pub pan_id: usize,
    pub tempo_id: Option<usize>,
    pub send_ids: Vec<(String, usize)>,
}

impl MixerAutomationTargets {
    /// Allocates unique monotonic `<AutomationTarget Id>` values for a track or return `<Mixer>`.
    pub(super) fn alloc_for_track(ids: &mut AlsIdAllocator, return_bus_ids: &[String]) -> Self {
        let send_ids = return_bus_ids
            .iter()
            .map(|bus| (bus.clone(), ids.alloc()))
            .collect();
        Self {
            volume_id: ids.alloc(),
            pan_id: ids.alloc(),
            tempo_id: None,
            send_ids,
        }
    }

    /// Allocates unique monotonic `<AutomationTarget Id>` values for `<MasterTrack><Mixer>`.
    pub(super) const fn alloc_for_master(ids: &mut AlsIdAllocator) -> Self {
        Self {
            volume_id: ids.alloc(),
            pan_id: ids.alloc(),
            tempo_id: Some(ids.alloc()),
            send_ids: Vec::new(),
        }
    }
}

/// Extracted raw parameter automation envelope (`param_name`, `[(beat, value, curve_slope)]`).
#[derive(Debug, Clone)]
pub(super) struct AlsAutomationEnvelopeSpec {
    pub param_name: String,
    pub points: Vec<(f64, f64, f64)>,
}

/// Referentially bound Live 12 `<AutomationEnvelope>` pointing to a real `<AutomationTarget Id>`.
#[derive(Debug, Clone)]
pub(super) struct BoundAlsAutomationEnvelope {
    pub pointee_id: usize,
    pub points: Vec<(f64, f64, f64)>,
}

/// Automatable Live 12 device parameter carrying its allocated `<AutomationTarget Id>`.
#[derive(Debug, Clone)]
pub(super) struct AlsDeviceParamSpec {
    pub xml_tag: &'static str,
    pub manual_value: f64,
    pub target_id: usize,
}

/// Mapped Live 12 native device element descriptor with pre-allocated `<AutomationTarget>` IDs.
#[derive(Debug, Clone)]
pub(super) struct AlsDeviceSpec {
    pub xml_tag: &'static str,
    pub user_name: String,
    pub is_enabled: bool,
    pub on_target_id: usize,
    pub sample_path: Option<String>,
    pub params: Vec<AlsDeviceParamSpec>,
}

/// Appends a schema-valid Live 12 inline `<AutomationTarget Id="X"><LockEnvelope Value="0" /></AutomationTarget>`.
pub(super) fn push_inline_automation_target_xml(xml: &mut String, target_id: usize) {
    xml.push_str("<AutomationTarget Id=\"");
    push_u32_str(xml, target_id);
    xml.push_str("\"><LockEnvelope Value=\"0\" /></AutomationTarget>");
}

fn map_instrument_xml_tag(module_name: &str) -> &'static str {
    let lower = module_name.trim().to_ascii_lowercase();
    match lower.as_str() {
        "wavetable" | "vectorsynth" | "supersaw" => "InstrumentVector",
        "fm" | "fmsynth" | "dx" => "Operator",
        "drum" | "drummachine" | "drumsynth" | "drumkit" | "drumrack" | "kit" | "kicksynth"
        | "snaresynth" | "hihatsynth" | "clapsynth" => "DrumGroupDevice",
        "sampler" | "sample" | "granular" => "OriginalSimpler",
        "modalsynth" | "karplus" | "karplusstrong" | "pluck" => "Collision",
        "strings" | "bowed" => "StringStudio",
        "electric" | "epiano" | "keys" => "LoungeLizard",
        _ => "UltraAnalog",
    }
}

fn map_effect_xml_tag(method_name: &str) -> &'static str {
    let lower = method_name
        .trim()
        .trim_start_matches('.')
        .to_ascii_lowercase();
    match lower.as_str() {
        "reverb" | "springreverb" | "spring_reverb" | "shimmer" | "hall" | "plate" => "Reverb",
        "delay" | "pingpong" | "pingpongdelay" | "ping_pong_delay" | "echo" => "Delay",
        "compress" | "compressor" | "comp" => "Compressor2",
        "multiband" | "multibandcompressor" | "multiband_compressor" => "MultibandDynamics",
        "limiter" | "limit" => "Limiter",
        "eq" | "dynamiceq" | "dynamic_eq" | "linearphaseeq" | "linear_phase_eq" => "Eq8",
        "lpf" | "hpf" | "bpf" | "filter" | "lowpass" | "highpass" | "ladder" | "ladderfilter"
        | "zdffilter" | "djfilter" => "AutoFilter",
        "chorus" => "Chorus2",
        "phaser" | "flanger" => "PhaserNew",
        "distort" | "distortion" | "overdrive" | "saturate" | "saturation" | "drive"
        | "wavefolder" | "tape" | "tapeeffect" => "Saturator",
        "bitcrush" | "bitcrusher" | "crush" | "redux" => "Redux2",
        "autopan" | "auto_pan" | "tremolo" => "AutoPan",
        "gate" | "noisegate" | "noise_gate" => "Gate",
        "stereoimager" | "stereo_imager" | "widen" | "gain" | "utility" => "StereoGain",
        _ => "AudioEffectGroupDevice",
    }
}

fn canonical_als_device_param_tag(raw_key: &str) -> Option<&'static str> {
    let tail = raw_key.rsplit('.').next().unwrap_or(raw_key).trim();
    match tail.to_ascii_lowercase().as_str() {
        "cutoff" | "freq" | "frequency" | "filter_cutoff" | "lpf" | "hpf" => {
            Some("FilterFrequency")
        }
        "res" | "resonance" | "q" | "filter_res" => Some("FilterResonance"),
        "mix" | "wet" | "dry_wet" => Some("DryWet"),
        "room" | "room_size" | "size" => Some("RoomSize"),
        "decay" | "decay_time" => Some("DecayTime"),
        "feedback" | "fb" => Some("Feedback"),
        "thresh" | "threshold" => Some("Threshold"),
        "ratio" => Some("Ratio"),
        "ceiling" => Some("Ceiling"),
        "attack" | "att" => Some("Attack"),
        "release" | "rel" => Some("Release"),
        "sustain" | "sus" => Some("Sustain"),
        "drive" | "sat" | "saturation" => Some("Drive"),
        "gain" | "makeup" => Some("Gain"),
        "mpe_bend" | "pitch_bend" | "bend" | "detune" | "pitch" | "transpose" => Some("PitchBend"),
        "vibrato_depth" | "vibrato" | "mod_wheel" | "lfo_depth" | "depth" => Some("VibratoAmount"),
        "morph" | "position" | "wavetable_pos" | "shape" => Some("OscillatorPosition"),
        "width" | "stereo_width" | "spread" => Some("StereoWidth"),
        "time" | "delay_time" | "rate" => Some("DelayTime"),
        _ => None,
    }
}

fn parse_named_numeric_args(args_text: &str, ids: &mut AlsIdAllocator) -> Vec<AlsDeviceParamSpec> {
    let mut out: Vec<AlsDeviceParamSpec> = Vec::new();
    for part in args_text.split(',') {
        let Some((raw_k, raw_v)) = part.split_once(':') else {
            continue;
        };
        let Some(xml_tag) = canonical_als_device_param_tag(raw_k.trim()) else {
            continue;
        };
        let val_trim = raw_v.trim();
        let lower_v = val_trim.to_ascii_lowercase();
        let is_khz = lower_v.ends_with("khz");
        let is_ms = lower_v.ends_with("ms");
        let num_str =
            val_trim.trim_end_matches(|c: char| c.is_ascii_alphabetic() || c == '%' || c == '.');
        let Ok(mut val) = num_str.trim().parse::<f64>() else {
            continue;
        };
        if !val.is_finite() {
            continue;
        }
        if is_khz {
            val *= 1_000.0;
        } else if is_ms {
            val /= 1_000.0;
        }
        if !out.iter().any(|existing| existing.xml_tag == xml_tag) {
            out.push(AlsDeviceParamSpec {
                xml_tag,
                manual_value: val,
                target_id: ids.alloc(),
            });
        }
    }
    out
}

/// Extracts mapped Live 12 instrument and FX [`AlsDeviceSpec`] devices with unique target IDs.
pub(super) fn collect_track_devices(
    workspace: &TonaWorkspace,
    ids: &mut AlsIdAllocator,
    track_id: &str,
    track_src: &str,
    is_audio_track: bool,
) -> Vec<AlsDeviceSpec> {
    let chain = match crate::lens::devices::extract_track_device_chain(track_src, track_id) {
        Ok(found) => found,
        Err(stem_err) => {
            tracing::trace!(track_id, error = %stem_err, "Checking master_source for device chain");
            match crate::lens::devices::extract_track_device_chain(
                &workspace.master_source,
                track_id,
            ) {
                Ok(found) => found,
                Err(master_err) => {
                    tracing::trace!(
                        track_id,
                        error = %master_err,
                        "No track device chain found for .als device mapping"
                    );
                    return Vec::new();
                }
            }
        }
    };
    let mut devices: Vec<AlsDeviceSpec> = Vec::new();
    let ctor = chain.base_constructor.trim();
    let (ctor_name, ctor_args) = match ctor.split_once('(') {
        Some((name, rest)) => (name.trim(), rest.trim_end_matches(')')),
        None => (ctor, ""),
    };

    if !is_audio_track && !ctor_name.is_empty() {
        let xml_tag = map_instrument_xml_tag(ctor_name);
        let sample_path = if xml_tag == "OriginalSimpler" {
            find_constructor_sample_path(track_src, track_id)
                .or_else(|| find_constructor_sample_path(&workspace.master_source, track_id))
        } else {
            None
        };
        devices.push(AlsDeviceSpec {
            xml_tag,
            user_name: String::from(ctor_name),
            is_enabled: !ctor_args.contains("bypass: true"),
            on_target_id: ids.alloc(),
            sample_path,
            params: parse_named_numeric_args(ctor_args, ids),
        });
    }

    for fx in &chain.devices {
        devices.push(AlsDeviceSpec {
            xml_tag: map_effect_xml_tag(&fx.method_name),
            user_name: fx.method_name.clone(),
            is_enabled: !fx.is_bypassed,
            on_target_id: ids.alloc(),
            sample_path: None,
            params: parse_named_numeric_args(&fx.args_text, ids),
        });
    }
    devices
}

/// Extracts master-bus Live 12 FX devices from `master_source` with allocated target IDs.
pub(super) fn collect_master_devices(
    master_source: &str,
    ids: &mut AlsIdAllocator,
) -> Vec<AlsDeviceSpec> {
    let mut devices = Vec::new();
    for line in master_source.lines() {
        let code = line.split("//").next().unwrap_or("").trim();
        let Some((lhs, rhs)) = code.split_once('=') else {
            continue;
        };
        if lhs.trim().is_empty() || rhs.starts_with('=') {
            continue;
        }
        let Some((callee, args_tail)) = rhs.trim().split_once('(') else {
            continue;
        };
        let callee_clean = callee.trim();
        let is_master_fx = lhs.trim().to_ascii_lowercase().contains("master")
            || matches!(callee_clean, "Limiter" | "MultibandCompressor");
        if is_master_fx {
            let args = args_tail.split(')').next().unwrap_or("");
            devices.push(AlsDeviceSpec {
                xml_tag: map_effect_xml_tag(callee_clean),
                user_name: String::from(callee_clean),
                is_enabled: !args.contains("bypass: true"),
                on_target_id: ids.alloc(),
                sample_path: None,
                params: parse_named_numeric_args(args, ids),
            });
        }
    }
    devices
}

fn curve_tag_to_als_slope(curve: Option<&str>) -> f64 {
    match curve
        .map(|s| s.trim().trim_start_matches('#').to_ascii_lowercase())
        .as_deref()
    {
        Some("exp") => 0.5,
        Some("log") => -0.5,
        _ => 0.0,
    }
}

/// Extracts parameter automation envelopes for `track_id` (or `"master"` for global `bpm`).
pub(super) fn collect_automation_envelopes(
    workspace: &TonaWorkspace,
    track_id: &str,
    track_src: &str,
    beats_per_bar: f64,
) -> Vec<AlsAutomationEnvelopeSpec> {
    let safe_bpb = if beats_per_bar.is_finite() && beats_per_bar > 0.0 {
        beats_per_bar
    } else {
        4.0
    };
    let is_master = track_id.eq_ignore_ascii_case("master");
    let prefix = format!("{}.", track_id.to_ascii_lowercase());
    let mut envelopes: Vec<AlsAutomationEnvelopeSpec> = Vec::new();

    for source in [workspace.master_source.as_str(), track_src] {
        if source.trim().is_empty() {
            continue;
        }
        let prog = crate::parser::parse_script_lenient(source);
        for stmt in &prog.body {
            let Statement::Song(sb) = stmt else { continue };
            for row in &sb.rows {
                let SongRow::Automation(lane) = row else {
                    continue;
                };
                let target_low = lane.target.trim().to_ascii_lowercase();
                let param_name = if is_master {
                    if matches!(target_low.as_str(), "bpm" | "master.bpm") {
                        String::from("Tempo")
                    } else if let Some(rest) = target_low.strip_prefix("master.") {
                        String::from(rest)
                    } else {
                        continue;
                    }
                } else if let Some(rest) = target_low.strip_prefix(&prefix) {
                    String::from(rest)
                } else {
                    continue;
                };
                if envelopes.iter().any(|e| e.param_name == param_name) {
                    continue;
                }
                let mut points: Vec<(f64, f64, f64)> = Vec::new();
                for pt in &lane.points {
                    let Some(mut val) = pt.value.num else {
                        continue;
                    };
                    if !val.is_finite() {
                        continue;
                    }
                    if pt
                        .value
                        .unit
                        .as_deref()
                        .is_some_and(|u| u.eq_ignore_ascii_case("db"))
                        && matches!(param_name.as_str(), "gain" | "volume" | "level" | "amp")
                    {
                        val = db_to_als_linear_volume(val as f32);
                    }
                    points.push((
                        pt.pos.to_beats(safe_bpb).max(0.0),
                        val,
                        curve_tag_to_als_slope(pt.curve.as_deref()),
                    ));
                }
                if !points.is_empty() {
                    points.sort_by(|a, b| a.0.total_cmp(&b.0));
                    envelopes.push(AlsAutomationEnvelopeSpec { param_name, points });
                }
            }
        }
    }
    envelopes
}

fn parse_ascii_usize(raw: &str) -> Option<usize> {
    if raw.is_empty() || !raw.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let mut acc = 0_usize;
    for b in raw.bytes() {
        acc = acc.checked_mul(10)?.checked_add(usize::from(b - b'0'))?;
    }
    Some(acc)
}

fn resolve_send_target_id(param_low: &str, send_ids: &[(String, usize)]) -> Option<usize> {
    if let Some(bus_name) = param_low
        .strip_prefix("send.")
        .or_else(|| param_low.strip_prefix("send_"))
    {
        if let Some((_, id)) = send_ids
            .iter()
            .find(|(b, _)| b.eq_ignore_ascii_case(bus_name))
        {
            return Some(*id);
        }
        let idx = match bus_name {
            "a" | "0" | "1" | "reverb" => Some(0),
            "b" | "2" | "delay" => Some(1),
            _ => parse_ascii_usize(bus_name),
        };
        if let Some(i) = idx
            && let Some((_, id)) = send_ids.get(i)
        {
            return Some(*id);
        }
    }
    None
}

/// Binds every [`AlsAutomationEnvelopeSpec`] to a real `<AutomationTarget Id>` emitted inside the
/// same `<DeviceChain>` (either on `<Mixer>` or on a mapped/synthesized `<Devices>` parameter).
pub(super) fn bind_automation_envelopes_to_targets(
    ids: &mut AlsIdAllocator,
    mixer: &MixerAutomationTargets,
    devices: &mut Vec<AlsDeviceSpec>,
    envelopes: &[AlsAutomationEnvelopeSpec],
) -> Vec<BoundAlsAutomationEnvelope> {
    let mut bound = Vec::with_capacity(envelopes.len());
    for env in envelopes {
        let low = env.param_name.trim().to_ascii_lowercase();
        let initial_val = env.points.first().map_or(0.0, |p| p.1);
        let pointee_id = if matches!(low.as_str(), "tempo" | "bpm")
            && let Some(tempo_id) = mixer.tempo_id
        {
            tempo_id
        } else if matches!(low.as_str(), "volume" | "gain" | "level" | "amp" | "fader") {
            mixer.volume_id
        } else if matches!(low.as_str(), "pan" | "balance") {
            mixer.pan_id
        } else if let Some(send_id) = resolve_send_target_id(&low, &mixer.send_ids) {
            send_id
        } else if matches!(low.as_str(), "on" | "enabled" | "bypass")
            && let Some(first_dev) = devices.first()
        {
            first_dev.on_target_id
        } else {
            let xml_tag = canonical_als_device_param_tag(&low).unwrap_or("Macro0");
            if let Some(existing_id) = devices
                .iter()
                .flat_map(|d| d.params.iter())
                .find(|p| p.xml_tag == xml_tag)
                .map(|p| p.target_id)
            {
                existing_id
            } else {
                let new_target_id = ids.alloc();
                let preferred_idx = devices.iter().position(|d| {
                    matches!(
                        (xml_tag, d.xml_tag),
                        ("FilterFrequency" | "FilterResonance", "AutoFilter")
                            | ("RoomSize" | "DecayTime", "Reverb")
                            | ("Feedback" | "DelayTime", "Delay")
                            | ("Threshold" | "Ratio", "Compressor2")
                            | ("Ceiling", "Limiter")
                            | ("Drive", "Saturator")
                            | ("StereoWidth", "StereoGain")
                    )
                });
                let target_dev = if let Some(idx) = preferred_idx {
                    devices.get_mut(idx)
                } else {
                    devices.first_mut()
                };
                if let Some(dev) = target_dev {
                    dev.params.push(AlsDeviceParamSpec {
                        xml_tag,
                        manual_value: initial_val,
                        target_id: new_target_id,
                    });
                } else {
                    devices.push(AlsDeviceSpec {
                        xml_tag: "AudioEffectGroupDevice",
                        user_name: String::from("Automation Rack"),
                        is_enabled: true,
                        on_target_id: ids.alloc(),
                        sample_path: None,
                        params: alloc::vec![AlsDeviceParamSpec {
                            xml_tag,
                            manual_value: initial_val,
                            target_id: new_target_id,
                        }],
                    });
                }
                new_target_id
            }
        };
        bound.push(BoundAlsAutomationEnvelope {
            pointee_id,
            points: env.points.clone(),
        });
    }
    bound
}

/// Serializes mapped Live 12 `<Devices>` inside a track, return, or master `<DeviceChain>`.
pub(super) fn push_als_devices_xml(
    xml: &mut String,
    ids: &mut AlsIdAllocator,
    devices: &[AlsDeviceSpec],
    bpm: f64,
    indent: &str,
) {
    xml.push_str(indent);
    xml.push_str("<DeviceChain>\n");
    xml.push_str(indent);
    if devices.is_empty() {
        xml.push_str("  <Devices />\n");
    } else {
        xml.push_str("  <Devices>\n");
        for dev in devices {
            let dev_id = ids.alloc();
            xml.push_str(indent);
            xml.push_str("    <");
            xml.push_str(dev.xml_tag);
            xml.push_str(" Id=\"");
            push_u32_str(xml, dev_id);
            xml.push_str("\">\n");
            xml.push_str(indent);
            xml.push_str("      <LomId Value=\"0\" />\n");
            xml.push_str(indent);
            xml.push_str("      <IsExpanded Value=\"true\" />\n");
            xml.push_str(indent);
            xml.push_str("      <On>\n");
            xml.push_str(indent);
            xml.push_str("        <Manual Value=\"");
            xml.push_str(if dev.is_enabled { "true" } else { "false" });
            xml.push_str("\" />\n");
            xml.push_str(indent);
            xml.push_str("        ");
            push_inline_automation_target_xml(xml, dev.on_target_id);
            xml.push('\n');
            xml.push_str(indent);
            xml.push_str("      </On>\n");
            xml.push_str(indent);
            xml.push_str("      <UserName Value=\"");
            push_xml_escaped(xml, &dev.user_name);
            xml.push_str("\" />\n");
            if let Some(ref sample_path) = dev.sample_path {
                let sub_indent = format!("{indent}      ");
                push_als_sample_ref_xml(
                    xml,
                    sample_path,
                    DEFAULT_AUDIO_CLIP_BEATS,
                    bpm,
                    &sub_indent,
                );
            }
            for param in &dev.params {
                xml.push_str(indent);
                xml.push_str("      <");
                xml.push_str(param.xml_tag);
                xml.push_str(">\n");
                xml.push_str(indent);
                xml.push_str("        <Manual Value=\"");
                push_f64_fixed(xml, param.manual_value, 4);
                xml.push_str("\" />\n");
                xml.push_str(indent);
                xml.push_str("        ");
                push_inline_automation_target_xml(xml, param.target_id);
                xml.push('\n');
                xml.push_str(indent);
                xml.push_str("      </");
                xml.push_str(param.xml_tag);
                xml.push_str(">\n");
            }
            xml.push_str(indent);
            xml.push_str("    </");
            xml.push_str(dev.xml_tag);
            xml.push_str(">\n");
        }
        xml.push_str(indent);
        xml.push_str("  </Devices>\n");
    }
    xml.push_str(indent);
    xml.push_str("</DeviceChain>\n");
}

/// Serializes schema-valid Live 12 `<AutomationEnvelopes>` bound via `<PointeeId>` to real
/// `<AutomationTarget Id>` elements in the same `<DeviceChain>`.
pub(super) fn push_als_automation_envelopes_xml(
    xml: &mut String,
    ids: &mut AlsIdAllocator,
    envelopes: &[BoundAlsAutomationEnvelope],
    indent: &str,
) {
    xml.push_str(indent);
    xml.push_str("<AutomationEnvelopes>\n");
    xml.push_str(indent);
    if envelopes.is_empty() {
        xml.push_str("  <Envelopes />\n");
    } else {
        xml.push_str("  <Envelopes>\n");
        for env in envelopes {
            let env_id = ids.alloc();
            xml.push_str(indent);
            xml.push_str("    <AutomationEnvelope Id=\"");
            push_u32_str(xml, env_id);
            xml.push_str("\">\n");
            xml.push_str(indent);
            xml.push_str("      <EnvelopeTarget>\n");
            xml.push_str(indent);
            xml.push_str("        <PointeeId Value=\"");
            push_u32_str(xml, env.pointee_id);
            xml.push_str("\" />\n");
            xml.push_str(indent);
            xml.push_str("      </EnvelopeTarget>\n");
            xml.push_str(indent);
            xml.push_str("      <Automation>\n");
            xml.push_str(indent);
            xml.push_str("        <Events>\n");
            for &(beat, val, slope) in &env.points {
                let ev_id = ids.alloc();
                xml.push_str(indent);
                xml.push_str("          <FloatEvent Id=\"");
                push_u32_str(xml, ev_id);
                xml.push_str("\" Time=\"");
                push_f64_fixed(xml, beat, 3);
                xml.push_str("\" Value=\"");
                push_f64_fixed(xml, val, 4);
                if slope.abs() > BEAT_EPSILON {
                    xml.push_str("\" CurveControl1X=\"0.500\" CurveControl1Y=\"");
                    push_f64_fixed(xml, (0.5 + slope * 0.4).clamp(0.05, 0.95), 3);
                }
                xml.push_str("\" />\n");
            }
            xml.push_str(indent);
            xml.push_str("        </Events>\n");
            xml.push_str(indent);
            xml.push_str("      </Automation>\n");
            xml.push_str(indent);
            xml.push_str("    </AutomationEnvelope>\n");
        }
        xml.push_str(indent);
        xml.push_str("  </Envelopes>\n");
    }
    xml.push_str(indent);
    xml.push_str("</AutomationEnvelopes>\n");
}
