//! Complete Live 12 `.als` `<LiveSet>` XML serializer with strictly monotonic unique `Id`s (`M40.4`).

use alloc::{format, string::String, vec::Vec};

use super::{
    MIN_MIDI_BPM, TonaWorkspace,
    als_clips::{
        build_track_midi_clips, collect_track_audio_clips, extract_arrangement_section_spans,
        has_audio_clip_rows_in_source, is_audio_clip_track_source, push_als_audio_clip_xml,
        push_als_midi_clip_xml,
    },
    als_devices::{
        AlsDeviceParamSpec, AlsDeviceSpec, MixerAutomationTargets,
        bind_automation_envelopes_to_targets, collect_automation_envelopes, collect_master_devices,
        collect_track_devices, push_als_automation_envelopes_xml, push_als_devices_xml,
        push_inline_automation_target_xml,
    },
    collect_track_scheduled_notes, db_to_als_linear_volume, find_mix_row_in_source, push_f64_fixed,
    push_u32_str, push_xml_escaped, resolve_track_als_mix_state, resolve_workspace_time_signature,
};

const MIN_NEXT_POINTEE_ID: usize = 20_000;
const ALS_PREHEAR_LINEAR_VOLUME: f64 = 0.707_946;
const ALS_DEFAULT_TIME_SIG_ID: usize = 201;
const ALS_MIN_SEND_LINEAR: f64 = 0.000_316;
const DEFAULT_ARRANGEMENT_BEATS: f64 = 16.0;

/// Document-wide strictly monotonic XML `Id` and `PointeeId` allocator.
#[derive(Debug, Clone)]
pub(super) struct AlsIdAllocator {
    next_id: usize,
}

impl AlsIdAllocator {
    #[must_use]
    pub const fn new(start_id: usize) -> Self {
        Self { next_id: start_id }
    }

    /// Allocates the next globally unique non-negative `Id` for an `.als` element.
    #[must_use]
    pub const fn alloc(&mut self) -> usize {
        let current = self.next_id;
        self.next_id = self.next_id.saturating_add(1);
        current
    }

    /// Returns a Live 12 `<NextPointeeId>` strictly larger than every allocated `Id`.
    #[must_use]
    pub fn next_pointee_id(&self) -> usize {
        self.next_id.saturating_add(1).max(MIN_NEXT_POINTEE_ID)
    }
}

#[derive(Debug, Clone)]
struct AlsReturnBusSpec {
    id: String,
    display_name: String,
    volume_db: f32,
    pan: f32,
    is_pre_fader: bool,
    device_tag: &'static str,
    device_name: String,
}

fn collect_return_busses(workspace: &TonaWorkspace) -> Vec<AlsReturnBusSpec> {
    let mut returns: Vec<AlsReturnBusSpec> = Vec::new();

    for sr in &workspace.manifest.master.sends {
        let lower = sr.name.to_ascii_lowercase();
        let (tag, dev_name) = if lower.contains("delay") || lower.contains("echo") {
            ("Delay", "Delay")
        } else {
            ("Reverb", "Reverb")
        };
        let vol_db = find_mix_row_in_source(&workspace.master_source, &sr.bus_name)
            .or_else(|| find_mix_row_in_source(&workspace.master_source, &sr.id))
            .and_then(|r| r.gain_db)
            .unwrap_or(0.0) as f32;
        returns.push(AlsReturnBusSpec {
            id: sr.bus_name.clone(),
            display_name: sr.name.clone(),
            volume_db: vol_db,
            pan: 0.0,
            is_pre_fader: false,
            device_tag: tag,
            device_name: String::from(dev_name),
        });
    }

    // Discover return bus declarations (`send_1 = Reverb(...)`, `return_a = Delay(...)`, or
    // named Reverb/Delay nodes routed directly `-> out`) in `master_source`.
    for line in workspace.master_source.lines() {
        let code = line.split("//").next().unwrap_or("").trim();
        let Some((lhs, rhs)) = code.split_once('=') else {
            continue;
        };
        if rhs.starts_with('=') {
            continue;
        }
        let bus_id = lhs.trim();
        if bus_id.is_empty()
            || workspace.manifest.tracks.iter().any(|t| t.id == bus_id)
            || returns.iter().any(|r| r.id == bus_id)
        {
            continue;
        }
        let Some((callee, _)) = rhs.trim().split_once('(') else {
            continue;
        };
        let callee_clean = callee.trim();
        let is_return = matches!(
            callee_clean,
            "Reverb" | "SpringReverb" | "Shimmer" | "Delay" | "PingPongDelay"
        );
        if !is_return {
            continue;
        }
        let idx_letter = char::from(b'A' + (returns.len().min(25) as u8));
        let tag = if callee_clean.contains("Delay") {
            "Delay"
        } else {
            "Reverb"
        };
        let is_pre = workspace
            .master_source
            .contains(&format!("@mix {bus_id} pre"))
            || workspace
                .master_source
                .contains(&format!("pre_fader: {bus_id}"));
        let vol_db = find_mix_row_in_source(&workspace.master_source, bus_id)
            .and_then(|r| r.gain_db)
            .unwrap_or(0.0) as f32;
        returns.push(AlsReturnBusSpec {
            id: String::from(bus_id),
            display_name: format!("{idx_letter}-{callee_clean}"),
            volume_db: vol_db,
            pan: 0.0,
            is_pre_fader: is_pre,
            device_tag: tag,
            device_name: String::from(callee_clean),
        });
    }

    if returns.is_empty() {
        returns.push(AlsReturnBusSpec {
            id: String::from("send_1"),
            display_name: String::from("A-Reverb"),
            volume_db: 0.0,
            pan: 0.0,
            is_pre_fader: false,
            device_tag: "Reverb",
            device_name: String::from("Reverb"),
        });
        returns.push(AlsReturnBusSpec {
            id: String::from("send_2"),
            display_name: String::from("B-Delay"),
            volume_db: 0.0,
            pan: 0.0,
            is_pre_fader: false,
            device_tag: "Delay",
            device_name: String::from("Delay"),
        });
    }
    returns
}

fn resolve_track_send_levels(
    workspace: &TonaWorkspace,
    track_id: &str,
    track_src: &str,
    returns: &[AlsReturnBusSpec],
) -> Vec<f64> {
    let mix_row = find_mix_row_in_source(track_src, track_id)
        .or_else(|| find_mix_row_in_source(&workspace.master_source, track_id));
    returns
        .iter()
        .enumerate()
        .map(|(idx, ret)| {
            let Some(ref row) = mix_row else {
                return ALS_MIN_SEND_LINEAR;
            };
            for prop in &row.props {
                if let crate::ast::MixProp::Send(ref send) = *prop {
                    let bus_low = send.bus.to_ascii_lowercase();
                    let matches_bus = send.bus.eq_ignore_ascii_case(&ret.id)
                        || (idx == 0
                            && matches!(
                                bus_low.as_str(),
                                "send_1" | "send_a" | "return_a" | "reverb"
                            ))
                        || (idx == 1
                            && matches!(
                                bus_low.as_str(),
                                "send_2" | "send_b" | "return_b" | "delay"
                            ));
                    if matches_bus {
                        let lin = db_to_als_linear_volume(send.gain_db as f32);
                        return lin.max(ALS_MIN_SEND_LINEAR);
                    }
                }
            }
            ALS_MIN_SEND_LINEAR
        })
        .collect()
}

struct TrackMixerParams<'a> {
    volume_db: f32,
    pan: f32,
    is_muted: bool,
    is_soloed: bool,
    sends: &'a [f64],
    targets: &'a MixerAutomationTargets,
}

fn push_als_track_mixer_xml(
    xml: &mut String,
    ids: &mut AlsIdAllocator,
    params: &TrackMixerParams<'_>,
) {
    let vol_linear = db_to_als_linear_volume(params.volume_db);
    let clamped_pan = if params.pan.is_finite() {
        f64::from(params.pan.clamp(-1.0, 1.0))
    } else {
        0.0
    };
    xml.push_str("          <Mixer>\n            <LomId Value=\"0\" />\n            <Sends>\n");
    for (idx, &send_lin) in params.sends.iter().enumerate() {
        let holder_id = ids.alloc();
        let send_target_id = params
            .targets
            .send_ids
            .get(idx)
            .map_or_else(|| ids.alloc(), |&(_, tid)| tid);
        xml.push_str("              <TrackSendHolder Id=\"");
        push_u32_str(xml, holder_id);
        xml.push_str("\">\n                <Send><Manual Value=\"");
        push_f64_fixed(xml, send_lin, 6);
        xml.push_str("\" />");
        push_inline_automation_target_xml(xml, send_target_id);
        xml.push_str(
            "</Send>\n                <ActiveByUser Value=\"true\" />\n              </TrackSendHolder>\n",
        );
    }
    xml.push_str("            </Sends>\n            <Speaker><Manual Value=\"");
    xml.push_str(if params.is_muted { "false" } else { "true" });
    xml.push_str("\" /></Speaker>\n            <SoloSink Value=\"");
    xml.push_str(if params.is_soloed { "true" } else { "false" });
    xml.push_str("\" />\n            <PanMode Value=\"0\" />\n            <Pan><Manual Value=\"");
    push_f64_fixed(xml, clamped_pan, 4);
    xml.push_str("\" />");
    push_inline_automation_target_xml(xml, params.targets.pan_id);
    xml.push_str("</Pan>\n            <Volume><Manual Value=\"");
    push_f64_fixed(xml, vol_linear, 6);
    xml.push_str("\" />");
    push_inline_automation_target_xml(xml, params.targets.volume_id);
    xml.push_str(
        "</Volume>\n            <CrossFadeState><Manual Value=\"1\" /></CrossFadeState>\n          </Mixer>\n",
    );
}

fn push_als_return_track_xml(
    xml: &mut String,
    ids: &mut AlsIdAllocator,
    ret: &AlsReturnBusSpec,
    return_bus_ids: &[String],
    bpm: f64,
) {
    let ret_id = ids.alloc();
    let sends = alloc::vec![ALS_MIN_SEND_LINEAR; return_bus_ids.len()];
    let mixer_targets = MixerAutomationTargets::alloc_for_track(ids, return_bus_ids);
    let devices = alloc::vec![AlsDeviceSpec {
        xml_tag: ret.device_tag,
        user_name: ret.device_name.clone(),
        is_enabled: true,
        on_target_id: ids.alloc(),
        sample_path: None,
        params: alloc::vec![AlsDeviceParamSpec {
            xml_tag: "DryWet",
            manual_value: 1.0,
            target_id: ids.alloc(),
        }],
    }];
    xml.push_str("      <ReturnTrack Id=\"");
    push_u32_str(xml, ret_id);
    xml.push_str(
        "\">\n        <LomId Value=\"0\" />\n        <Name>\n          <EffectiveName Value=\"",
    );
    push_xml_escaped(xml, &ret.display_name);
    xml.push_str("\" />\n          <UserName Value=\"");
    push_xml_escaped(xml, &ret.display_name);
    xml.push_str("\" />\n        </Name>\n        <Color Value=\"14\" />\n        <DeviceChain>\n");
    push_als_automation_envelopes_xml(xml, ids, &[], "          ");
    push_als_track_mixer_xml(
        xml,
        ids,
        &TrackMixerParams {
            volume_db: ret.volume_db,
            pan: ret.pan,
            is_muted: false,
            is_soloed: false,
            sends: &sends,
            targets: &mixer_targets,
        },
    );
    push_als_devices_xml(xml, ids, &devices, bpm, "          ");
    xml.push_str("        </DeviceChain>\n      </ReturnTrack>\n");
}

fn push_als_master_and_prehear_xml(
    xml: &mut String,
    ids: &mut AlsIdAllocator,
    workspace: &TonaWorkspace,
    bpm: f64,
    time_sig: (u8, u8),
    beats_per_bar: f64,
) {
    let master_db = find_mix_row_in_source(&workspace.master_source, "master")
        .and_then(|r| r.gain_db)
        .map_or(workspace.manifest.master.volume_db, |db| {
            if workspace.manifest.master.volume_db.abs() > 1.0e-4 && db.abs() <= 1.0e-4 {
                workspace.manifest.master.volume_db
            } else {
                db as f32
            }
        });
    let master_vol = db_to_als_linear_volume(master_db);
    let ts_id = ids.alloc();
    let master_mixer_targets = MixerAutomationTargets::alloc_for_master(ids);
    let master_tempo_id = master_mixer_targets
        .tempo_id
        .unwrap_or(master_mixer_targets.volume_id);
    let raw_master_envelopes = collect_automation_envelopes(workspace, "master", "", beats_per_bar);
    let mut master_devices = collect_master_devices(&workspace.master_source, ids);
    let bound_master_envelopes = bind_automation_envelopes_to_targets(
        ids,
        &master_mixer_targets,
        &mut master_devices,
        &raw_master_envelopes,
    );

    xml.push_str(
        "    <MasterTrack>\n      <LomId Value=\"0\" />\n      <Name>\n        <EffectiveName Value=\"Master\" />\n        <UserName Value=\"Master\" />\n      </Name>\n      <Color Value=\"-1\" />\n      <DeviceChain>\n",
    );
    push_als_automation_envelopes_xml(xml, ids, &bound_master_envelopes, "        ");
    xml.push_str("        <Mixer>\n          <LomId Value=\"0\" />\n          <Sends />\n          <Speaker><Manual Value=\"true\" /></Speaker>\n          <SoloSink Value=\"false\" />\n          <PanMode Value=\"0\" />\n          <Pan><Manual Value=\"0.0000\" />");
    push_inline_automation_target_xml(xml, master_mixer_targets.pan_id);
    xml.push_str("</Pan>\n          <Volume><Manual Value=\"");
    push_f64_fixed(xml, master_vol, 6);
    xml.push_str("\" />");
    push_inline_automation_target_xml(xml, master_mixer_targets.volume_id);
    xml.push_str("</Volume>\n          <Tempo><Manual Value=\"");
    push_f64_fixed(xml, bpm, 2);
    xml.push_str("\" />");
    push_inline_automation_target_xml(xml, master_tempo_id);
    xml.push_str("</Tempo>\n          <TimeSignature>\n            <TimeSignatures>\n              <RemoteableTimeSignature Id=\"");
    push_u32_str(xml, ts_id);
    xml.push_str("\">\n                <Numerator Value=\"");
    push_u32_str(xml, usize::from(time_sig.0));
    xml.push_str("\" />\n                <Denominator Value=\"");
    push_u32_str(xml, usize::from(time_sig.1));
    xml.push_str("\" />\n                <Time Value=\"0\" />\n              </RemoteableTimeSignature>\n            </TimeSignatures>\n          </TimeSignature>\n          <GlobalGrooveAmount><Manual Value=\"100\" /></GlobalGrooveAmount>\n          <CrossFade><Manual Value=\"0\" /></CrossFade>\n        </Mixer>\n");
    push_als_devices_xml(xml, ids, &master_devices, bpm, "        ");
    xml.push_str("      </DeviceChain>\n    </MasterTrack>\n");

    xml.push_str(
        "    <PreHearTrack>\n      <LomId Value=\"0\" />\n      <Name>\n        <EffectiveName Value=\"Master\" />\n        <UserName Value=\"\" />\n      </Name>\n      <DeviceChain>\n        <Mixer>\n          <LomId Value=\"0\" />\n          <Sends />\n          <Speaker><Manual Value=\"true\" /></Speaker>\n          <SoloSink Value=\"false\" />\n          <Pan><Manual Value=\"0.0000\" /></Pan>\n          <Volume><Manual Value=\"",
    );
    push_f64_fixed(xml, ALS_PREHEAR_LINEAR_VOLUME, 6);
    xml.push_str(
        "\" /></Volume>\n        </Mixer>\n        <DeviceChain>\n          <Devices />\n        </DeviceChain>\n      </DeviceChain>\n    </PreHearTrack>\n",
    );
}

fn push_als_sends_pre_and_scenes_xml(
    xml: &mut String,
    ids: &mut AlsIdAllocator,
    returns: &[AlsReturnBusSpec],
    locators: &[(f64, String)],
    bpm: f64,
) {
    xml.push_str("    <SendsPre>\n");
    for ret in returns {
        let sp_id = ids.alloc();
        xml.push_str("      <SendPreBool Id=\"");
        push_u32_str(xml, sp_id);
        xml.push_str("\" Value=\"");
        xml.push_str(if ret.is_pre_fader { "true" } else { "false" });
        xml.push_str("\" />\n");
    }
    xml.push_str("    </SendsPre>\n    <Scenes>\n");

    if locators.is_empty() {
        let scene_id = ids.alloc();
        push_single_scene_xml(xml, scene_id, "Scene 1", bpm);
    } else {
        for (_, name) in locators {
            let scene_id = ids.alloc();
            push_single_scene_xml(xml, scene_id, name, bpm);
        }
    }
    xml.push_str("    </Scenes>\n");
}

fn push_single_scene_xml(xml: &mut String, scene_id: usize, name: &str, bpm: f64) {
    xml.push_str("      <Scene Id=\"");
    push_u32_str(xml, scene_id);
    xml.push_str("\">\n        <FollowAction>\n          <FollowTime Value=\"4\" />\n          <IsLinked Value=\"true\" />\n          <LoopIterations Value=\"1\" />\n          <FollowActionA Value=\"4\" />\n          <FollowActionB Value=\"0\" />\n          <FollowChanceA Value=\"100\" />\n          <FollowChanceB Value=\"0\" />\n          <JumpIndexA Value=\"0\" />\n          <JumpIndexB Value=\"0\" />\n          <FollowActionEnabled Value=\"false\" />\n        </FollowAction>\n        <Name Value=\"");
    push_xml_escaped(xml, name);
    xml.push_str("\" />\n        <Annotation Value=\"\" />\n        <Color Value=\"-1\" />\n        <Tempo Value=\"");
    push_f64_fixed(xml, bpm, 2);
    xml.push_str(
        "\" />\n        <IsTempoEnabled Value=\"false\" />\n        <TimeSignatureId Value=\"",
    );
    push_u32_str(xml, ALS_DEFAULT_TIME_SIG_ID);
    xml.push_str("\" />\n        <IsTimeSignatureEnabled Value=\"false\" />\n        <LomId Value=\"0\" />\n      </Scene>\n");
}

fn collect_workspace_locators(
    workspace: &TonaWorkspace,
    full_graph: Option<&crate::types::CompiledGraph>,
    section_spans: &[super::als_clips::AlsSectionSpan],
) -> Vec<(f64, String)> {
    let mut locators: Vec<(f64, String)> = Vec::new();
    for sp in section_spans {
        if !locators
            .iter()
            .any(|(b, n)| n == &sp.name && (b - sp.start_beat).abs() < 1.0e-4)
        {
            locators.push((sp.start_beat, sp.name.clone()));
        }
    }
    let master_lens = crate::lens::extract_document_lens(&workspace.master_source);
    let mut accum_beat = 0.0_f64;
    for sec in &master_lens.sections {
        if !locators.iter().any(|(_, n)| n == &sec.name) {
            locators.push((accum_beat, sec.name.clone()));
        }
        accum_beat += sec.duration_beats;
    }
    for src in workspace.track_sources.values() {
        let t_lens = crate::lens::extract_document_lens(src);
        let mut t_beat = 0.0_f64;
        for sec in &t_lens.sections {
            if !locators.iter().any(|(_, n)| n == &sec.name) {
                locators.push((t_beat, sec.name.clone()));
            }
            t_beat += sec.duration_beats;
        }
    }
    if let Some(graph) = full_graph {
        let mut graph_secs: Vec<(String, f64)> = graph
            .sections
            .iter()
            .map(|(k, &(start, _dur))| {
                let clean = k.rsplit_once("__").map_or(k.as_str(), |(_, s)| s);
                (String::from(clean), start)
            })
            .collect();
        graph_secs.sort_by(|a, b| a.1.total_cmp(&b.1).then_with(|| a.0.cmp(&b.0)));
        for (sec_name, start_beat) in graph_secs {
            if !locators.iter().any(|(_, n)| *n == sec_name) {
                locators.push((start_beat, sec_name));
            }
        }
    }
    locators.sort_by(|a, b| a.0.total_cmp(&b.0));
    locators
}

/// Exports a [`TonaWorkspace`] to a complete schema-valid Ableton Live 12 Set XML document
/// (`.als`, `M40.4`) with globally unique monotonic `Id` attributes.
#[must_use]
pub fn export_workspace_to_ableton_als_xml(workspace: &TonaWorkspace) -> String {
    let bpm = workspace.manifest.metadata.bpm.max(MIN_MIDI_BPM);
    let full_graph = workspace
        .compile_full_workspace()
        .graph
        .or_else(|| crate::compile(&workspace.master_source).graph);
    let (ts_num, ts_den) = resolve_workspace_time_signature(workspace, full_graph.as_ref());
    let beats_per_bar = (f64::from(ts_num.max(1)) * (4.0 / f64::from(ts_den.max(1)))).max(0.25);
    let section_spans =
        extract_arrangement_section_spans(&workspace.master_source, beats_per_bar, bpm);
    let sections_end_beat = section_spans
        .iter()
        .map(|s| s.end_beat)
        .fold(0.0_f64, f64::max);
    let loop_length_beats = full_graph
        .as_ref()
        .map(|g| g.loop_length_beats)
        .filter(|b| b.is_finite() && *b > 0.0)
        .unwrap_or(DEFAULT_ARRANGEMENT_BEATS)
        .max(sections_end_beat);

    // Pre-reserve 0..track_count for top-level user tracks so track IDs are 0..N-1 and every
    // nested clip, warp marker, key track, device, send, scene, locator, and envelope gets a
    // strictly unique monotonic ID >= N with zero collisions across the entire XML document.
    let user_track_count = workspace.manifest.tracks.len();
    let mut ids = AlsIdAllocator::new(user_track_count);
    let returns = collect_return_busses(workspace);
    let return_bus_ids: Vec<String> = returns.iter().map(|r| r.id.clone()).collect();

    let mut body = String::with_capacity(16_384);
    body.push_str("    <Tracks>\n");

    for (track_id_num, track) in workspace.manifest.tracks.iter().enumerate() {
        let src = workspace
            .track_sources
            .get(&track.id)
            .map_or("", String::as_str);
        let is_audio_track = is_audio_clip_track_source(src)
            || has_audio_clip_rows_in_source(&workspace.master_source, &track.id);
        let (eff_vol_db, eff_pan, eff_muted, eff_soloed) =
            resolve_track_als_mix_state(workspace, track, src);
        let send_levels = resolve_track_send_levels(workspace, &track.id, src, &returns);
        let mixer_targets = MixerAutomationTargets::alloc_for_track(&mut ids, &return_bus_ids);
        let mut devices =
            collect_track_devices(workspace, &mut ids, &track.id, src, is_audio_track);
        let raw_envelopes = collect_automation_envelopes(workspace, &track.id, src, beats_per_bar);
        let bound_envelopes = bind_automation_envelopes_to_targets(
            &mut ids,
            &mixer_targets,
            &mut devices,
            &raw_envelopes,
        );
        let track_tag = if is_audio_track {
            "AudioTrack"
        } else {
            "MidiTrack"
        };

        body.push_str("      <");
        body.push_str(track_tag);
        body.push_str(" Id=\"");
        push_u32_str(&mut body, track_id_num);
        body.push_str(
            "\">\n        <LomId Value=\"0\" />\n        <Name>\n          <EffectiveName Value=\"",
        );
        push_xml_escaped(&mut body, &track.name);
        body.push_str("\" />\n          <UserName Value=\"");
        push_xml_escaped(&mut body, &track.name);
        body.push_str("\" />\n        </Name>\n        <Color Value=\"");
        push_u32_str(&mut body, track_id_num % 70);
        body.push_str("\" />\n        <TrackGroupId Value=\"-1\" />\n        <TrackUnfolded Value=\"true\" />\n        <DeviceChain>\n");
        push_als_automation_envelopes_xml(&mut body, &mut ids, &bound_envelopes, "          ");
        push_als_track_mixer_xml(
            &mut body,
            &mut ids,
            &TrackMixerParams {
                volume_db: eff_vol_db,
                pan: eff_pan,
                is_muted: eff_muted,
                is_soloed: eff_soloed,
                sends: &send_levels,
                targets: &mixer_targets,
            },
        );
        body.push_str(
            "          <MainSequencer>\n            <LomId Value=\"0\" />\n            <ClipSlotList />\n            <ClipTimeable>\n              <ArrangerAutomation>\n                <Events>\n",
        );

        if is_audio_track {
            let audio_clips = collect_track_audio_clips(
                workspace,
                &track.id,
                src,
                bpm,
                beats_per_bar,
                loop_length_beats,
            );
            for clip in &audio_clips {
                push_als_audio_clip_xml(&mut body, &mut ids, clip, bpm);
            }
        } else {
            let scheduled =
                collect_track_scheduled_notes(workspace, full_graph.as_ref(), &track.id);
            let midi_clips = build_track_midi_clips(
                &workspace.master_source,
                &track.id,
                &section_spans,
                &scheduled,
                beats_per_bar,
                bpm,
                loop_length_beats,
            );
            for clip in &midi_clips {
                push_als_midi_clip_xml(&mut body, &mut ids, clip);
            }
        }

        body.push_str(
            "                </Events>\n              </ArrangerAutomation>\n            </ClipTimeable>\n          </MainSequencer>\n",
        );
        push_als_devices_xml(&mut body, &mut ids, &devices, bpm, "          ");
        body.push_str("        </DeviceChain>\n      </");
        body.push_str(track_tag);
        body.push_str(">\n");
    }

    for ret in &returns {
        push_als_return_track_xml(&mut body, &mut ids, ret, &return_bus_ids, bpm);
    }
    body.push_str("    </Tracks>\n");

    push_als_master_and_prehear_xml(
        &mut body,
        &mut ids,
        workspace,
        bpm,
        (ts_num, ts_den),
        beats_per_bar,
    );

    let locators = collect_workspace_locators(workspace, full_graph.as_ref(), &section_spans);
    push_als_sends_pre_and_scenes_xml(&mut body, &mut ids, &returns, &locators, bpm);

    body.push_str("    <Transport>\n      <PhaseNudgeTempo Value=\"10\" />\n      <LoopOn Value=\"true\" />\n      <LoopStart Value=\"0\" />\n      <LoopLength Value=\"");
    push_f64_fixed(&mut body, loop_length_beats, 2);
    body.push_str("\" />\n      <LoopIsSongStart Value=\"false\" />\n      <CurrentTime Value=\"0\" />\n      <PunchIn Value=\"false\" />\n      <PunchOut Value=\"false\" />\n      <MetronomeTickDuration Value=\"0\" />\n      <DrawMode Value=\"false\" />\n    </Transport>\n    <Locators>\n      <Locators>\n");

    if locators.is_empty() {
        let loc_id = ids.alloc();
        body.push_str("        <Locator Id=\"");
        push_u32_str(&mut body, loc_id);
        body.push_str("\"><Time Value=\"0\" /><Name Value=\"Start\" /></Locator>\n");
    } else {
        for (beat_time, sec_name) in &locators {
            let loc_id = ids.alloc();
            body.push_str("        <Locator Id=\"");
            push_u32_str(&mut body, loc_id);
            body.push_str("\"><Time Value=\"");
            if beat_time.fract().abs() < 1.0e-6 && *beat_time >= 0.0 {
                push_u32_str(&mut body, beat_time.round() as usize);
            } else {
                push_f64_fixed(&mut body, *beat_time, 2);
            }
            body.push_str("\" /><Name Value=\"");
            push_xml_escaped(&mut body, sec_name);
            body.push_str("\" /></Locator>\n");
        }
    }
    body.push_str("      </Locators>\n    </Locators>\n  </LiveSet>\n</Ableton>\n");

    let mut xml = String::with_capacity(body.len() + 256);
    xml.push_str("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n");
    xml.push_str(
        "<Ableton MajorVersion=\"5\" MinorVersion=\"12.0_12049\" SchemaChangeCount=\"3\" Creator=\"Tona\" Revision=\"\">\n",
    );
    xml.push_str("  <LiveSet>\n    <NextPointeeId Value=\"");
    push_u32_str(&mut xml, ids.next_pointee_id());
    xml.push_str(
        "\" />\n    <OverwriteProtectionNumber Value=\"3072\" />\n    <LomId Value=\"0\" />\n    <LomIdView Value=\"0\" />\n",
    );
    xml.push_str(&body);
    xml
}
