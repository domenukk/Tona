//! Graph isolation, custom-prop detection, and pre-channel-strip stereo window rendering (`M40.2`).

use alloc::{
    collections::BTreeSet,
    format,
    string::{String, ToString},
    vec::Vec,
};

use audio_engine::offline_renderer::OfflineRenderMode;

use super::{
    BEAT_MATCH_EPS, DEFAULT_FALLBACK_BARS, DEFAULT_METER_BPB, MIN_BPM, MatchedSongRow,
    PARAM_UNITY_EPS, RENDER_BLOCK_FRAMES,
};
use crate::{
    ast::{SongClipProp, SongRow, Statement},
    evaluator::bounce::{
        compile_source_with_sample_keys, insert_sample_with_aliases, resolve_track_chain_tail_node,
    },
    lens::{
        extract_document_lens,
        mix::{TrackMixMutation, update_mix_row},
        workspace::{LensMeterMap, find_song_block_span},
    },
    runtime::{AudioRuntime, SampleBuffer},
    types::{
        ScheduledEvent,
        constants::{CURVE_STEP, EVENT_AUTOMATE, PARAM_GAIN, PARAM_MUTED, PARAM_PAN},
    },
};

fn is_master_or_mixer_sink(id_lower: &str, master_chain: &BTreeSet<String>) -> bool {
    crate::types::constants::is_master_sink_node(id_lower) || master_chain.contains(id_lower)
}

fn collect_master_chain_nodes_lower(graph: &crate::types::CompiledGraph) -> BTreeSet<String> {
    let mut chain = BTreeSet::new();
    for id in graph.nodes.keys() {
        let low = id.to_ascii_lowercase();
        if crate::types::constants::is_master_sink_node(&low) {
            chain.insert(low);
        }
    }
    let mut grew = true;
    while grew {
        grew = false;
        for c in &graph.connections {
            if !c.is_modulation && c.target_param.is_none() {
                let sl = c.source_id.to_ascii_lowercase();
                let tl = c.target_id.to_ascii_lowercase();
                if chain.contains(&sl) && chain.insert(tl) {
                    grew = true;
                }
            }
        }
    }
    chain
}

fn is_return_bus_id(id_lower: &str) -> bool {
    matches!(id_lower, "space" | "echo" | "dist" | "reverb" | "delay")
        || id_lower.starts_with("send_")
        || id_lower.starts_with("return_")
}

fn collect_downstream_track_chain(
    graph: &crate::types::CompiledGraph,
    seeds: &BTreeSet<String>,
    master_chain: &BTreeSet<String>,
) -> BTreeSet<String> {
    let mut owned = seeds.clone();
    for node_name in graph.nodes.keys() {
        let nl = node_name.to_ascii_lowercase();
        if seeds.iter().any(|r| {
            nl == *r
                || (nl.starts_with(&format!("{r}_"))
                    && !nl.contains("_send_")
                    && !nl.contains("_prefader_send_"))
        }) {
            owned.insert(nl);
        }
    }
    let mut frontier: Vec<String> = owned.iter().cloned().collect();
    while let Some(cur) = frontier.pop() {
        for c in &graph.connections {
            if c.is_modulation
                || c.target_param.is_some()
                || !c.source_id.eq_ignore_ascii_case(&cur)
            {
                continue;
            }
            let tl = c.target_id.to_ascii_lowercase();
            if is_master_or_mixer_sink(&tl, master_chain)
                || is_return_bus_id(&tl)
                || tl.contains("_send_")
                || tl.contains("_prefader_send_")
            {
                continue;
            }
            let is_shared_bus = graph
                .nodes
                .get(&c.target_id)
                .is_some_and(|cfg| cfg.params.contains_key("bus_members"));
            if !is_shared_bus && owned.insert(tl.clone()) {
                frontier.push(tl);
            }
        }
    }
    owned
}

fn collect_upstream_nodes(
    connections: &[crate::types::AudioConnection],
    seeds: &BTreeSet<String>,
    master_chain: &BTreeSet<String>,
) -> BTreeSet<String> {
    let mut visited = seeds.clone();
    let mut frontier: Vec<String> = seeds.iter().cloned().collect();
    while let Some(cur) = frontier.pop() {
        for c in connections {
            if !c.is_modulation
                && c.target_param.is_none()
                && c.target_id.eq_ignore_ascii_case(&cur)
            {
                let src = c.source_id.to_ascii_lowercase();
                if !is_master_or_mixer_sink(&src, master_chain) && visited.insert(src.clone()) {
                    frontier.push(src);
                }
            }
        }
    }
    visited
}

/// Collects every node upstream of a modulation or parameter-target connection into `targets`
/// (including multi-hop sidechain FX chains such as `kick -> kick_eq -> bass_duck.sidechain`) so
/// isolated stem renders preserve sidechain trigger events and unmuted sidechain audio without
/// routing those sidechain sources into the master mix.
fn collect_transitive_modulation_sources(
    connections: &[crate::types::AudioConnection],
    targets: &BTreeSet<String>,
    master_chain: &BTreeSet<String>,
) -> BTreeSet<String> {
    let mut mod_seeds = BTreeSet::new();
    for c in connections {
        if (c.is_modulation || c.target_param.is_some())
            && targets.contains(&c.target_id.to_ascii_lowercase())
        {
            let src = c.source_id.to_ascii_lowercase();
            if !is_master_or_mixer_sink(&src, master_chain) {
                mod_seeds.insert(src);
            }
        }
    }
    if mod_seeds.is_empty() {
        return mod_seeds;
    }
    let mut visited = mod_seeds.clone();
    let mut frontier: Vec<String> = mod_seeds.into_iter().collect();
    while let Some(cur) = frontier.pop() {
        for c in connections {
            if c.target_id.eq_ignore_ascii_case(&cur) {
                let src = c.source_id.to_ascii_lowercase();
                if !is_master_or_mixer_sink(&src, master_chain) && visited.insert(src.clone()) {
                    frontier.push(src);
                }
            }
        }
    }
    visited
}

fn silence_unowned_generators(
    graph: &mut crate::types::CompiledGraph,
    allowed_nodes: &BTreeSet<String>,
    mod_upstream: &BTreeSet<String>,
) {
    let mut silenced = BTreeSet::new();
    for (name, cfg) in &mut graph.nodes {
        let low = name.to_ascii_lowercase();
        let canon = crate::audio_engine_bridge::resolve_canonical_module(&cfg.module_type);
        let is_gen = crate::evaluator::routing_graph::is_generator_module(&cfg.module_type)
            || crate::evaluator::routing_graph::is_generator_module(&canon);
        if is_gen && !allowed_nodes.contains(&low) && !mod_upstream.contains(&low) {
            cfg.params
                .insert(String::from(PARAM_MUTED), serde_json::Value::Bool(true));
            cfg.params
                .insert(String::from(PARAM_GAIN), serde_json::Value::from(0.0_f64));
            cfg.params
                .insert(String::from("volume"), serde_json::Value::from(0.0_f64));
            silenced.insert(low);
        }
    }
    if !silenced.is_empty() {
        graph.connections.retain(|c| {
            c.is_modulation
                || c.target_param.is_some()
                || !silenced.contains(&c.source_id.to_ascii_lowercase())
        });
    }
}

/// Drops nodes and dangling connections unreachable from `allowed_nodes` or master/mixer sinks
/// (preserving transitive upstream audio and modulation/sidechain sources of every retained node)
/// so isolated stem renders never instantiate or tick muted sibling instruments/FX chains.
fn prune_unreachable_nodes(
    graph: &mut crate::types::CompiledGraph,
    allowed_nodes: &BTreeSet<String>,
    master_chain: &BTreeSet<String>,
) {
    let mut keep: BTreeSet<String> = allowed_nodes.clone();
    for name in graph.nodes.keys() {
        let low = name.to_ascii_lowercase();
        if is_master_or_mixer_sink(&low, master_chain) {
            keep.insert(low);
        }
    }
    let mut frontier: Vec<String> = keep.iter().cloned().collect();
    while let Some(cur) = frontier.pop() {
        for c in &graph.connections {
            if c.target_id.eq_ignore_ascii_case(&cur) {
                let src = c.source_id.to_ascii_lowercase();
                if keep.insert(src.clone()) {
                    frontier.push(src);
                }
            }
        }
    }
    graph
        .nodes
        .retain(|name, _| keep.contains(&name.to_ascii_lowercase()));
    graph.connections.retain(|c| {
        let sl = c.source_id.to_ascii_lowercase();
        let tl = c.target_id.to_ascii_lowercase();
        (keep.contains(&sl) || is_master_or_mixer_sink(&sl, master_chain))
            && (keep.contains(&tl) || is_master_or_mixer_sink(&tl, master_chain))
    });
}

/// Isolates a return bus stem or single track stem in `graph`, silencing eventless generators too (`M40.2`).
pub fn isolate_stem_target_in_graph(
    graph: &mut crate::types::CompiledGraph,
    clean: &str,
    stem_idents: &[String],
) {
    let master_chain = collect_master_chain_nodes_lower(graph);
    let clean_low = clean.to_ascii_lowercase();
    let fx_prefix = format!("{clean_low}_fx_");
    let send_sources: Vec<String> = graph
        .connections
        .iter()
        .filter_map(|c| {
            let tgt_low = c.target_id.to_ascii_lowercase();
            let matches_bus = tgt_low == clean_low || tgt_low.starts_with(&fx_prefix);
            (!c.is_modulation && c.target_param.is_none() && matches_bus)
                .then(|| {
                    c.source_id
                        .split_once("_send_")
                        .or_else(|| c.source_id.split_once("_prefader_send_"))
                        .map(|(s, _)| s.to_ascii_lowercase())
                })
                .flatten()
        })
        .collect();
    let is_return_bus = !send_sources.is_empty()
        && graph
            .nodes
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(clean))
            .is_none_or(|(_, cfg)| {
                let canon = crate::audio_engine_bridge::resolve_canonical_module(&cfg.module_type);
                !crate::evaluator::routing_graph::is_generator_module(&cfg.module_type)
                    && !crate::evaluator::routing_graph::is_generator_module(&canon)
            });
    if is_return_bus {
        let bus_prefix = format!("{clean_low}_");
        let mut chain = BTreeSet::from([clean_low.clone()]);
        let mut frontier: Vec<String> = chain.iter().cloned().collect();
        while let Some(cur) = frontier.pop() {
            for c in &graph.connections {
                let tl = c.target_id.to_ascii_lowercase();
                if !c.is_modulation
                    && c.target_param.is_none()
                    && c.source_id.eq_ignore_ascii_case(&cur)
                    && !is_master_or_mixer_sink(&tl, &master_chain)
                    && chain.insert(tl.clone())
                {
                    frontier.push(tl);
                }
            }
        }
        let allowed_upstream = collect_upstream_nodes(&graph.connections, &chain, &master_chain);
        let mod_upstream = collect_transitive_modulation_sources(
            &graph.connections,
            &allowed_upstream,
            &master_chain,
        );
        graph.events.retain(|e| {
            let tl = e.target_id.to_ascii_lowercase();
            (is_master_or_mixer_sink(&tl, &master_chain) && e.event_type == EVENT_AUTOMATE)
                || tl == clean_low
                || tl.starts_with(&bus_prefix)
                || allowed_upstream.contains(&tl)
                || mod_upstream.contains(&tl)
                || send_sources
                    .iter()
                    .any(|s| tl == *s || tl.starts_with(&format!("{s}_")))
        });
        graph.connections.retain(|c| {
            let tl = c.target_id.to_ascii_lowercase();
            c.is_modulation
                || c.target_param.is_some()
                || !is_master_or_mixer_sink(&tl, &master_chain)
                || is_master_or_mixer_sink(&c.source_id.to_ascii_lowercase(), &master_chain)
                || chain.contains(&c.source_id.to_ascii_lowercase())
        });
        silence_unowned_generators(graph, &allowed_upstream, &mod_upstream);
        prune_unreachable_nodes(graph, &allowed_upstream, &master_chain);
        return;
    }

    let mut target_roots = BTreeSet::from([clean_low.clone()]);
    target_roots.insert(
        crate::evaluator::routing_graph::find_root_generator(
            clean,
            &graph.nodes,
            &graph.connections,
        )
        .to_ascii_lowercase(),
    );
    for s in stem_idents {
        let sl = s.to_ascii_lowercase();
        if !sl.is_empty() {
            target_roots.insert(sl);
            target_roots.insert(
                crate::evaluator::routing_graph::find_root_generator(
                    s,
                    &graph.nodes,
                    &graph.connections,
                )
                .to_ascii_lowercase(),
            );
        }
    }

    let frozen_roots: Vec<String> = target_roots
        .iter()
        .map(|r| format!("{}{r}", crate::workspace::freeze::FROZEN_NODE_PREFIX))
        .filter(|fid| graph.nodes.keys().any(|k| k.eq_ignore_ascii_case(fid)))
        .collect();
    target_roots.extend(frozen_roots);

    let owned_nodes = collect_downstream_track_chain(graph, &target_roots, &master_chain);
    let is_bus_target = graph
        .nodes
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case(clean))
        .is_some_and(|(_, cfg)| cfg.params.contains_key("bus_members"));
    let allowed = if is_bus_target {
        collect_upstream_nodes(&graph.connections, &owned_nodes, &master_chain)
    } else {
        owned_nodes
    };

    let mod_upstream =
        collect_transitive_modulation_sources(&graph.connections, &allowed, &master_chain);
    graph.events.retain(|e| {
        let tl = e.target_id.to_ascii_lowercase();
        (is_master_or_mixer_sink(&tl, &master_chain) && e.event_type == EVENT_AUTOMATE)
            || allowed.contains(&tl)
            || mod_upstream.contains(&tl)
            || mod_upstream
                .iter()
                .any(|m| tl.starts_with(&format!("{m}_")))
            || target_roots.iter().any(|r| {
                tl == *r || tl.starts_with(&format!("{r}_")) || r.starts_with(&format!("{tl}_"))
            })
    });
    graph.connections.retain(|c| {
        if c.is_modulation || c.target_param.is_some() {
            return true;
        }
        let sl = c.source_id.to_ascii_lowercase();
        let tl = c.target_id.to_ascii_lowercase();
        if is_master_or_mixer_sink(&tl, &master_chain) {
            return allowed.contains(&sl) || is_master_or_mixer_sink(&sl, &master_chain);
        }
        (allowed.contains(&sl) && allowed.contains(&tl))
            || (mod_upstream.contains(&sl) && mod_upstream.contains(&tl))
    });
    silence_unowned_generators(graph, &allowed, &mod_upstream);
    prune_unreachable_nodes(graph, &allowed, &master_chain);
}

/// Returns `true` when any `song { }` row on `ident` uses `warp_markers:`, `crossfade:`, or `pan:`.
#[must_use]
pub fn track_rows_have_custom_render_props(
    source: &str,
    ident: &str,
    bpb: f64,
    window_beats: (f64, f64),
) -> bool {
    let Ok(prog) = crate::parse_script(source) else {
        return false;
    };
    let Some(sb) = prog.body.iter().find_map(|s| match s {
        Statement::Song(b) => Some(b),
        _ => None,
    }) else {
        return false;
    };
    let bpm = extract_document_lens(source).bpm.max(MIN_BPM);
    let safe_bpb = if bpb > 0.0 { bpb } else { DEFAULT_METER_BPB };
    let meter = LensMeterMap::from_rows(&sb.rows, safe_bpb);
    let mut row_spans: Vec<(f64, f64)> = Vec::new();
    for row in &sb.rows {
        let SongRow::Track(trk) = row else {
            continue;
        };
        if !trk.track.eq_ignore_ascii_case(ident) {
            continue;
        }
        let start = meter.pos_to_beats(&trk.pos).max(0.0);
        let row_bpb = meter.bpb_at_beat(start);
        let dur = trk.dur().map_or(DEFAULT_FALLBACK_BARS * row_bpb, |d| {
            d.to_beats_with_bpm(row_bpb, bpm)
        });
        let end = start + dur.max(0.0);
        if end <= window_beats.0 + BEAT_MATCH_EPS || start >= window_beats.1 - BEAT_MATCH_EPS {
            continue;
        }
        row_spans.push((start, end));
        for entry in &trk.props {
            let SongClipProp::Custom { key, val } = &entry.prop else {
                continue;
            };
            let trimmed = val.trim().trim_matches('"').trim_matches('\'').trim();
            if (key.eq_ignore_ascii_case("warp_markers")
                || key.eq_ignore_ascii_case("markers")
                || key.eq_ignore_ascii_case("crossfade")
                || key.eq_ignore_ascii_case("xfade"))
                && !trimmed.is_empty()
            {
                return true;
            }
            if key.eq_ignore_ascii_case(PARAM_PAN) {
                let non_zero = match trimmed.parse::<f64>() {
                    Ok(p) => p.abs() > PARAM_UNITY_EPS,
                    Err(err) => {
                        tracing::debug!(val = %trimmed, error = %err, "Non-numeric clip pan");
                        !trimmed.is_empty()
                    }
                };
                if non_zero {
                    return true;
                }
            }
        }
    }
    row_spans.sort_by(|a, b| a.0.total_cmp(&b.0));
    row_spans
        .windows(2)
        .any(|w| w[1].0 < w[0].1 - BEAT_MATCH_EPS)
}

/// Computes the arrangement end beat directly from a parsed `song { }` block (honoring `xN` repeats).
#[must_use]
pub fn estimate_ast_song_end_beats(
    sb: &crate::ast::SongBlock,
    lens: &crate::lens::TonaDocumentLens,
    default_bpb: f64,
    bpm: f64,
) -> f64 {
    let meter = LensMeterMap::from_rows(&sb.rows, default_bpb);
    let mut cursor = 0.0_f64;
    let mut max_end = 0.0_f64;
    for row in &sb.rows {
        match row {
            SongRow::Section(sec) => {
                let start = sec
                    .pos
                    .as_ref()
                    .map_or(cursor, |p| meter.pos_to_beats(p).max(0.0));
                let row_bpb = meter.bpb_at_beat(start);
                let clean = sec.section_name.trim_start_matches(['#', ':']);
                let base_dur = sec
                    .dur
                    .as_ref()
                    .map(|d| d.to_beats_with_bpm(row_bpb, bpm))
                    .or_else(|| {
                        lens.sections
                            .iter()
                            .find(|s| {
                                s.name
                                    .trim_start_matches(['#', ':'])
                                    .eq_ignore_ascii_case(clean)
                            })
                            .map(|s| s.duration_beats)
                    })
                    .unwrap_or(DEFAULT_FALLBACK_BARS * row_bpb);
                let end = start + f64::from(sec.repeats.max(1)) * base_dur.max(0.0);
                cursor = end;
                max_end = max_end.max(end);
            }
            SongRow::Track(trk) => {
                let start = meter.pos_to_beats(&trk.pos).max(0.0);
                let row_bpb = meter.bpb_at_beat(start);
                let dur = trk.dur().map_or(DEFAULT_FALLBACK_BARS * row_bpb, |d| {
                    d.to_beats_with_bpm(row_bpb, bpm)
                });
                max_end = max_end.max(start + dur.max(0.0));
            }
            _ => {}
        }
    }
    max_end
}

fn unmute_track_for_pre_strip_render(source: &str, ident: &str) -> String {
    let Ok(prog) = crate::parse_script(source) else {
        return String::from(source);
    };
    let is_muted = prog.body.iter().any(|stmt| {
        matches!(stmt, Statement::Mix(mb) if mb.rows.iter().any(|r| r.target.eq_ignore_ascii_case(ident) && r.is_muted()))
    });
    if !is_muted {
        return String::from(source);
    }
    let mutation = TrackMixMutation {
        muted: Some(false),
        ..TrackMixMutation::default()
    };
    update_mix_row(source, ident, &mutation).unwrap_or_else(|err| {
        tracing::debug!(track = %ident, error = %err, "Pre-strip unmute skipped; keeping source");
        String::from(source)
    })
}

fn build_unity_audio_decl_for_consolidate(
    orig_source: &str,
    ident: &str,
    sample_keys: &[String],
) -> String {
    let compiled = compile_source_with_sample_keys(orig_source, None, sample_keys);
    let mut args = Vec::new();
    if let Some(ref graph) = compiled.graph {
        let root_id = crate::evaluator::routing_graph::find_root_generator(
            ident,
            &graph.nodes,
            &graph.connections,
        );
        if let Some(cfg) = graph.nodes.get(&root_id).or_else(|| graph.nodes.get(ident)) {
            if let Some(w) = cfg.params.get("warp").and_then(serde_json::Value::as_str) {
                let tag = w.trim().trim_start_matches(['#', ':']);
                if !tag.is_empty() {
                    args.push(format!("warp: #{tag}"));
                }
            }
            if let Some(b) = cfg
                .params
                .get("bpm")
                .or_else(|| cfg.params.get("source_bpm"))
                .and_then(serde_json::Value::as_f64)
                .filter(|v| v.is_finite() && *v >= MIN_BPM)
            {
                args.push(format!("bpm: {b}"));
            }
            if cfg
                .params
                .get("reverse")
                .and_then(serde_json::Value::as_bool)
                == Some(true)
            {
                args.push(String::from("reverse: true"));
            }
        }
    }
    format!("{ident} = Audio({})", args.join(", "))
}

/// Builds a clip-only `.tona` source for consolidating selected clips on an `Audio()` track (no FX/strip).
pub(super) fn build_pre_fx_audio_consolidate_source(
    working_base: &str,
    ident: &str,
    selected: &[MatchedSongRow],
    sample_keys: &[String],
) -> String {
    let mut out = String::from("automix: off\n");
    for line in working_base.lines() {
        let t = line.trim();
        let low = t.to_ascii_lowercase();
        if low.starts_with("bpm:")
            || low.starts_with("tempo:")
            || low.starts_with("meter:")
            || low.starts_with("time_signature:")
            || low.starts_with("time_sig:")
        {
            out.push_str(t);
            out.push('\n');
        }
    }
    let decl = build_unity_audio_decl_for_consolidate(working_base, ident, sample_keys);
    out.push_str(&decl);
    out.push_str("\n\nsong {\n");
    if let Some((ss, se)) = find_song_block_span(working_base) {
        for line in working_base[ss..se].lines() {
            let trimmed = line.trim();
            if trimmed.starts_with("meter ") && trimmed.contains(':') {
                out.push_str("    ");
                out.push_str(trimmed);
                out.push('\n');
            }
        }
    }
    for row in selected {
        out.push_str("    ");
        out.push_str(row.raw_line.trim());
        out.push('\n');
    }
    out.push_str("}\n");
    out
}

fn make_step_pan_event(target_id: &str, beat: f64, pan: f64) -> ScheduledEvent {
    let params = hashbrown::HashMap::from([
        (
            String::from("parameter"),
            serde_json::Value::String(String::from(PARAM_PAN)),
        ),
        (String::from("from"), serde_json::Value::from(pan)),
        (String::from("to"), serde_json::Value::from(pan)),
        (
            String::from("curve"),
            serde_json::Value::String(String::from(CURVE_STEP)),
        ),
    ]);
    ScheduledEvent {
        time_in_beats: beat.max(0.0),
        target_id: target_id.to_string(),
        event_type: String::from(EVENT_AUTOMATE),
        params,
        source_spans: Vec::new(),
    }
}

fn inject_clip_pan_automations(
    graph: &mut crate::types::CompiledGraph,
    target_id: &str,
    selected: &[MatchedSongRow],
) {
    if !selected.iter().any(|r| r.clip_pan.is_some()) {
        return;
    }
    let root_id = crate::evaluator::routing_graph::find_root_generator(
        target_id,
        &graph.nodes,
        &graph.connections,
    );
    let mut sorted: Vec<&MatchedSongRow> = selected.iter().collect();
    sorted.sort_by(|a, b| a.start_beat.total_cmp(&b.start_beat));
    for (idx, row) in sorted.iter().enumerate() {
        let pan = row.clip_pan.unwrap_or(0.0).clamp(-1.0, 1.0);
        graph
            .events
            .push(make_step_pan_event(&root_id, row.start_beat, pan));
        let next_covers = sorted
            .get(idx + 1)
            .is_some_and(|n| (n.start_beat - row.end_beat).abs() <= BEAT_MATCH_EPS);
        if !next_covers && pan.abs() > PARAM_UNITY_EPS {
            graph
                .events
                .push(make_step_pan_event(&root_id, row.end_beat, 0.0));
        }
    }
}

fn strip_graph_mix_ext_annotations(graph: &mut crate::types::CompiledGraph) {
    for cfg in graph.nodes.values_mut() {
        cfg.params
            .remove(crate::runtime::mixer_ext::META_MIX_INVERT_PHASE);
        cfg.params
            .remove(crate::runtime::mixer_ext::META_MIX_STEREO_WIDTH);
        cfg.params
            .remove(crate::runtime::mixer_ext::META_MIX_PRE_FADER_SENDS);
    }
}

/// Renders `track_id` over `window` post-insert-FX and strictly pre-channel-strip (`M40.2`).
pub(super) fn render_pre_strip_window_stereo(
    render_source: &str,
    track_id: &str,
    window: (f64, f64),
    sample_rate: u32,
    samples: &[(String, SampleBuffer)],
    clip_pan_rows: &[MatchedSongRow],
) -> Result<(Vec<f32>, Vec<f32>, f64), String> {
    let (start_beat, duration_beats) = window;
    let unmuted_src = unmute_track_for_pre_strip_render(render_source, track_id);
    let sample_keys: Vec<String> = samples.iter().map(|(k, _)| k.clone()).collect();
    let compiled = compile_source_with_sample_keys(&unmuted_src, None, &sample_keys);
    if let Some(err) = compiled
        .diagnostics
        .iter()
        .find(|d| d.severity == crate::types::constants::SEVERITY_ERROR)
    {
        return Err(format!(
            "Render compile error at {}:{}: {}",
            err.line, err.column, err.message
        ));
    }
    let mut graph = compiled
        .graph
        .ok_or_else(|| String::from("Render produced no compiled audio graph"))?;
    let bpm = graph.bpm.max(MIN_BPM);
    let total_frames = ((duration_beats * (60.0 / bpm)) * f64::from(sample_rate)).round() as usize;
    if total_frames == 0 {
        return Err(String::from("Render window spans 0 audio frames"));
    }
    strip_graph_mix_ext_annotations(&mut graph);
    isolate_stem_target_in_graph(&mut graph, track_id, &[]);
    inject_clip_pan_automations(&mut graph, track_id, clip_pan_rows);

    let mut runtime = AudioRuntime::new(sample_rate as f32);
    for (name, buf) in samples {
        insert_sample_with_aliases(
            &mut |k, b| {
                runtime.sample_bank.insert(k, b);
            },
            name,
            buf,
        );
    }
    runtime.load_graph(graph, false);
    let tap_id = resolve_track_chain_tail_node(&runtime, track_id)
        .ok_or_else(|| format!("Track '{track_id}' has no pre-strip DSP node in compiled graph"))?;
    runtime.context.render_mode = OfflineRenderMode::BounceInPlace(tap_id);
    if let Err(err) = runtime.context.command_sender().send(
        audio_engine::commands::AudioCommand::SetMasterOutput(Some(tap_id)),
    ) {
        tracing::warn!(error = ?err, "Failed setting pre-strip tap node as output");
    }
    let tap_rx = runtime.context.command_sender().receiver();
    runtime.context.state.process_incoming_commands(&tap_rx);
    if start_beat > 1.0e-6 {
        crate::ffi_offline_render::prepare_offline_runtime_window(
            &mut runtime,
            start_beat,
            duration_beats,
        );
    } else {
        runtime.stop();
        runtime.seek_to_beat(0.0);
    }
    runtime.is_running = true;

    let mut left = Vec::with_capacity(total_frames);
    let mut right = Vec::with_capacity(total_frames);
    let mut rendered = 0usize;
    while rendered < total_frames {
        let chunk = RENDER_BLOCK_FRAMES.min(total_frames - rendered);
        let (blk_l, blk_r) = runtime.process_block(chunk);
        left.extend_from_slice(&blk_l[..chunk]);
        right.extend_from_slice(&blk_r[..chunk]);
        rendered += chunk;
    }
    Ok((left, right, bpm))
}
