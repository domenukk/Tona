//! Graph-derived instrument, device-chain, and section lens augmentation for multi-file
//! `use "..."` compositions whose instruments or movements are declared in imported `.tona` files.

use alloc::{
    format,
    string::{String, ToString},
    vec::Vec,
};

use hashbrown::HashSet;

use super::{
    ByteSpan,
    arrangement_and_fx::{ChainedEffectLens, InstrumentRoutingLens, SectionLens},
    devices::{ChainedDeviceLens, TrackDeviceChainLens},
    is_bus_module_type,
};
use crate::{
    audio_engine_bridge::resolve_canonical_module,
    types::{CompiledGraph, constants::is_terminal_node},
};

const MAX_IMPORTED_FX_CHAIN_HOPS: usize = 8;
const IMPORTED_USE_NEEDLE: &str = "use \"";

const fn synthetic_span() -> ByteSpan {
    ByteSpan {
        start_byte: 0,
        end_byte: 0,
        line: 0,
        column: 0,
    }
}

fn is_internal_or_bus_node(id: &str, module_type: &str) -> bool {
    is_terminal_node(id)
        || id.starts_with("__")
        || id.contains("__voice_gain_")
        || is_bus_module_type(module_type)
        || module_type.eq_ignore_ascii_case("MasterBus")
        || module_type.eq_ignore_ascii_case("Mixer")
        || module_type.eq_ignore_ascii_case("Output")
        || module_type.eq_ignore_ascii_case("Amplifier")
        || module_type.eq_ignore_ascii_case("Gain")
        || module_type.eq_ignore_ascii_case("Pan")
}

/// Walks downstream single-purpose insert FX nodes attached to an imported generator `track_id`.
fn trace_imported_insert_fx_chain(
    graph: &CompiledGraph,
    track_id: &str,
    event_targets: &HashSet<&str>,
) -> Vec<(String, String)> {
    let mut hops = Vec::new();
    let mut visited = HashSet::new();
    visited.insert(track_id);
    let mut current = track_id;

    for _ in 0..MAX_IMPORTED_FX_CHAIN_HOPS {
        let next_candidates: Vec<&str> = graph
            .connections
            .iter()
            .filter(|c| !c.is_modulation && c.source_id == current)
            .map(|c| c.target_id.as_str())
            .collect();
        if next_candidates.len() != 1 {
            break;
        }
        let next_id = next_candidates[0];
        if !visited.insert(next_id) || event_targets.contains(next_id) {
            break;
        }
        let Some(cfg) = graph.nodes.get(next_id) else {
            break;
        };
        let canonical = resolve_canonical_module(&cfg.module_type);
        if is_internal_or_bus_node(next_id, &canonical) {
            break;
        }
        // Only treat as an insert FX on this track when it has a single non-mod audio input.
        let audio_in_count = graph
            .connections
            .iter()
            .filter(|c| !c.is_modulation && c.target_id == next_id)
            .count();
        if audio_in_count != 1 {
            break;
        }
        hops.push((String::from(next_id), canonical));
        current = next_id;
    }
    hops
}

/// Supplements `sections` and `instruments` from `graph` when `source` imports external `.tona`
/// modules (`use "..."`) whose instruments or sections are not directly declared in `main.tona`.
pub(super) fn supplement_imported_sections_and_instruments(
    source: &str,
    graph: &CompiledGraph,
    sections: &mut Vec<SectionLens>,
    instruments: &mut Vec<InstrumentRoutingLens>,
) {
    if !source.contains(IMPORTED_USE_NEEDLE) {
        return;
    }

    let mut existing_insts: HashSet<String> = instruments
        .iter()
        .map(|i| i.instrument_id.to_ascii_lowercase())
        .collect();
    let event_targets: HashSet<&str> = graph.events.iter().map(|e| e.target_id.as_str()).collect();

    let mut ordered_targets: Vec<&str> = Vec::new();
    let mut seen_targets: HashSet<&str> = HashSet::new();
    for ev in &graph.events {
        let tid = ev.target_id.as_str();
        if seen_targets.insert(tid) {
            ordered_targets.push(tid);
        }
    }

    for tid in ordered_targets {
        if existing_insts.contains(&tid.to_ascii_lowercase()) {
            continue;
        }
        let Some(cfg) = graph.nodes.get(tid) else {
            continue;
        };
        let canonical = resolve_canonical_module(&cfg.module_type);
        if is_internal_or_bus_node(tid, &canonical) {
            continue;
        }
        let fx_hops = trace_imported_insert_fx_chain(graph, tid, &event_targets);
        let effects = fx_hops
            .into_iter()
            .map(|(fx_id, fx_mod)| ChainedEffectLens {
                effect_id: fx_id,
                module_type: fx_mod,
                hop_span: synthetic_span(),
            })
            .collect();
        existing_insts.insert(tid.to_ascii_lowercase());
        instruments.push(InstrumentRoutingLens {
            instrument_id: String::from(tid),
            module_type: canonical,
            declaration_span: synthetic_span(),
            pipe_span: None,
            effects,
        });
    }

    if sections.is_empty() && !graph.sections.is_empty() {
        let mut sorted_secs: Vec<(&String, (f64, f64))> = graph
            .sections
            .iter()
            .filter(|(_, (_, dur))| *dur > 0.0)
            .map(|(name, bounds)| (name, *bounds))
            .collect();
        sorted_secs.sort_by(|a, b| a.1.0.total_cmp(&b.1.0).then_with(|| a.0.cmp(b.0)));

        for (idx, (name, (start_beat, duration_beats))) in sorted_secs.into_iter().enumerate() {
            let end_beat = start_beat + duration_beats;
            let mut active = Vec::new();
            let mut seen_active = HashSet::new();
            for ev in &graph.events {
                if ev.time_in_beats >= start_beat - 1e-6
                    && ev.time_in_beats < end_beat - 1e-6
                    && seen_active.insert(ev.target_id.as_str())
                    && existing_insts.contains(&ev.target_id.to_ascii_lowercase())
                {
                    active.push(ev.target_id.clone());
                }
            }
            sections.push(SectionLens {
                section_index: idx,
                name: name.trim_start_matches('#').to_string(),
                start_beat,
                duration_beats,
                active_instruments: active,
                statement_span: synthetic_span(),
                duration_span: None,
            });
        }
    }
}

/// Synthesizes a read-accurate [`TrackDeviceChainLens`] for an imported instrument whose
/// declaration resides in a `use "..."` module rather than `main.tona`.
#[must_use]
pub(super) fn synthesize_imported_device_chain(
    inst: &InstrumentRoutingLens,
    graph: &CompiledGraph,
) -> TrackDeviceChainLens {
    let base_args = graph
        .nodes
        .get(&inst.instrument_id)
        .map_or_else(String::new, format_concise_node_params);
    let base_constructor = if base_args.is_empty() {
        format!("{}()", inst.module_type)
    } else {
        format!("{}({base_args})", inst.module_type)
    };
    let devices = inst
        .effects
        .iter()
        .enumerate()
        .map(|(slot_index, fx)| {
            let fx_args = graph
                .nodes
                .get(&fx.effect_id)
                .map_or_else(String::new, format_concise_node_params);
            let method_name = fx.module_type.clone();
            let full_call = format!(".{method_name}({fx_args})");
            ChainedDeviceLens {
                slot_index,
                method_name,
                args_text: fx_args,
                full_call,
                leading_whitespace: String::new(),
                leading_ws_start_byte: 0,
                is_bypassed: false,
                span: synthetic_span(),
            }
        })
        .collect();
    TrackDeviceChainLens {
        track_name: inst.instrument_id.clone(),
        base_constructor,
        base_span: synthetic_span(),
        declaration_span: synthetic_span(),
        is_multiline: false,
        devices,
    }
}

fn format_concise_node_params(cfg: &crate::types::AudioNodeConfig) -> String {
    const MAX_SHOWN_PARAMS: usize = 4;
    let mut keys: Vec<&String> = cfg.params.keys().filter(|k| !k.starts_with("__")).collect();
    keys.sort();
    let mut parts = Vec::new();
    for key in keys.into_iter().take(MAX_SHOWN_PARAMS) {
        if let Some(val) = cfg.params.get(key) {
            match val {
                serde_json::Value::Number(n) => {
                    parts.push(format!("{key}: {n}"));
                }
                serde_json::Value::Bool(b) => {
                    parts.push(format!("{key}: {b}"));
                }
                _ => {}
            }
        }
    }
    parts.join(", ")
}

#[cfg(test)]
mod tests {
    use alloc::collections::BTreeMap;

    use crate::lens::extract_document_lens_arc_with_virtual_files;

    #[test]
    fn imported_rack_song_populates_instruments_and_device_chains() {
        let mut files = BTreeMap::new();
        files.insert(
            String::from("lib/rack.tona"),
            String::from(
                "\
kick = Drum(#kick)
lead = Saw().lpf(cutoff: 2khz).reverb(room: 0.4, mix: 0.2)
kick > out
lead > out
",
            ),
        );
        let main_src = "\
bpm: 136
use \"lib/rack.tona\"
#intro 4bars {
    kick [x _ _ _]
    lead [D4 F4 A4 C5]
}
";
        let lens = extract_document_lens_arc_with_virtual_files(main_src, &files);
        assert!(
            lens.instruments.iter().any(|i| i.instrument_id == "kick"),
            "imported kick must appear in lens.instruments: {:?}",
            lens.instruments
        );
        assert!(
            lens.instruments.iter().any(|i| i.instrument_id == "lead"),
            "imported lead must appear in lens.instruments: {:?}",
            lens.instruments
        );
        assert!(
            lens.device_chains.iter().any(|c| c.track_name == "lead"),
            "imported lead must appear in lens.device_chains: {:?}",
            lens.device_chains
        );
    }
}
