//! Fast-path [`TonaDocumentLens`] refresh when `bpm:` (same byte width), `mix { }`, and/or
//! trailing `song { }` changed relative to a cached lens, while all track declarations before
//! `mix { }` sit at identical byte offsets (`M40.8`, `M41.4`).

use alloc::{collections::VecDeque, string::String, sync::Arc, vec::Vec};

use super::{
    ByteSpan, TonaDocumentLens, extract_in_code_values, find_clean_tail_block_byte_start,
    find_single_mix_block_byte_span, get_mix_block_rows_with_ast,
};
use crate::{CompileResult, completion::get_semantic_tokens_with_tokens, lexer::Lexer};

#[must_use]
pub(super) fn try_incremental_decl_invariant_lens(
    cache: &VecDeque<(String, Arc<TonaDocumentLens>)>,
    new_source: &str,
    new_tail: usize,
    compile_res: &CompileResult,
) -> Option<TonaDocumentLens> {
    let graph = compile_res.graph.as_ref()?;
    let (new_ms, new_me) = find_single_mix_block_byte_span(new_source)?;
    let tail_slice = &new_source[new_tail..];
    if new_me > new_tail
        || tail_slice.contains("->")
        || new_source.contains("VideoOut")
        || new_source.contains("sidechain")
    {
        return None;
    }
    let new_first_nl = new_source.find('\n')?;
    if new_first_nl >= new_ms || !new_source[..new_first_nl].trim_start().starts_with("bpm") {
        return None;
    }

    let (prev_source, prev_lens) = cache.iter().rev().find(|(prev_source, prev_l)| {
        let Some(prev_tail) = find_clean_tail_block_byte_start(prev_source) else {
            return false;
        };
        let Some((old_ms, old_me)) = find_single_mix_block_byte_span(prev_source) else {
            return false;
        };
        let Some(old_first_nl) = prev_source.find('\n') else {
            return false;
        };
        prev_l.drum_racks.is_empty()
            && old_first_nl == new_first_nl
            && old_ms == new_ms
            && old_me <= prev_tail
            && prev_source[..old_first_nl].trim_start().starts_with("bpm")
            && prev_source.as_bytes().get(old_first_nl..old_ms)
                == new_source.as_bytes().get(new_first_nl..new_ms)
            && prev_source.as_bytes().get(old_me..prev_tail)
                == new_source.as_bytes().get(new_me..new_tail)
    })?;
    let (_, old_me) = find_single_mix_block_byte_span(prev_source)?;
    let mix_byte_delta = (new_me as isize) - (old_me as isize);
    let old_mix_lines = prev_source[new_ms..old_me]
        .bytes()
        .filter(|&b| b == b'\n')
        .count();
    let new_mix_lines = new_source[new_ms..new_me]
        .bytes()
        .filter(|&b| b == b'\n')
        .count();
    let mix_line_delta = (new_mix_lines as isize) - (old_mix_lines as isize);

    let shift_span_and_line = |sp: &mut ByteSpan| {
        if sp.start_byte >= old_me {
            sp.start_byte = (sp.start_byte as isize + mix_byte_delta).max(0) as usize;
            sp.end_byte = (sp.end_byte as isize + mix_byte_delta).max(0) as usize;
            sp.line = (sp.line as isize + mix_line_delta).max(1) as usize;
        }
    };
    let shift_opt_span = |opt: &mut Option<ByteSpan>| {
        if let Some(sp) = opt {
            shift_span_and_line(sp);
        }
    };

    let mut melodic_sequences = prev_lens.melodic_sequences.clone();
    for seq in &mut melodic_sequences {
        shift_span_and_line(&mut seq.array_span);
        shift_opt_span(&mut seq.expression_span);
    }
    let mut drum_patterns = prev_lens.drum_patterns.clone();
    for pat in &mut drum_patterns {
        shift_span_and_line(&mut pat.call_span);
    }
    let mut modulators = prev_lens.modulators.clone();
    for decl in &mut modulators.declarations {
        shift_span_and_line(&mut decl.span);
    }
    for route in &mut modulators.routes {
        shift_span_and_line(&mut route.span);
        shift_opt_span(&mut route.depth_span);
    }
    let mut modulation_routes = prev_lens.modulation_routes.clone();
    for route in &mut modulation_routes {
        shift_span_and_line(&mut route.span);
        shift_opt_span(&mut route.depth_span);
    }
    let mut track_modulators = prev_lens.track_modulators.clone();
    for tm in &mut track_modulators {
        shift_span_and_line(&mut tm.span);
    }
    let mut instruments = prev_lens.instruments.clone();
    for inst in &mut instruments {
        shift_span_and_line(&mut inst.declaration_span);
        shift_opt_span(&mut inst.pipe_span);
        for fx in &mut inst.effects {
            shift_span_and_line(&mut fx.hop_span);
        }
    }
    let mut device_chains = prev_lens.device_chains.clone();
    for chain in &mut device_chains {
        shift_span_and_line(&mut chain.base_span);
        shift_span_and_line(&mut chain.declaration_span);
        for dev in &mut chain.devices {
            if dev.leading_ws_start_byte >= old_me {
                dev.leading_ws_start_byte =
                    (dev.leading_ws_start_byte as isize + mix_byte_delta).max(0) as usize;
            }
            shift_span_and_line(&mut dev.span);
        }
    }
    let mut eq_lenses = prev_lens.eq_lenses.clone();
    for eq in &mut eq_lenses {
        shift_opt_span(&mut eq.call_span);
        for band in &mut eq.bands {
            shift_opt_span(&mut band.freq_span);
            shift_opt_span(&mut band.gain_span);
            shift_opt_span(&mut band.q_span);
            shift_opt_span(&mut band.shape_span);
        }
    }
    let mut filter_lenses = prev_lens.filter_lenses.clone();
    for flt in &mut filter_lenses {
        shift_opt_span(&mut flt.cutoff_span);
        shift_opt_span(&mut flt.resonance_span);
        shift_opt_span(&mut flt.call_span);
    }
    let mut adsr_lenses = prev_lens.adsr_lenses.clone();
    for adsr in &mut adsr_lenses {
        shift_opt_span(&mut adsr.attack_span);
        shift_opt_span(&mut adsr.decay_span);
        shift_opt_span(&mut adsr.sustain_span);
        shift_opt_span(&mut adsr.release_span);
        shift_opt_span(&mut adsr.call_span);
    }

    let mut full_lexer = Lexer::new(new_source);
    let full_tokens = match full_lexer.tokenize() {
        Ok(toks) => toks,
        Err(err) => {
            tracing::debug!(error = %err, "Decl-invariant lens lexer fallback");
            return None;
        }
    };
    let sections = super::super::arrangement_and_fx::extract_sections_and_routing_with_ast(
        new_source,
        &full_tokens,
        compile_res.ast.as_ref(),
    )
    .0;
    let semantic_tokens = get_semantic_tokens_with_tokens(new_source, &full_tokens);
    let in_code_values = extract_in_code_values(new_source, &full_tokens);
    let drum_racks = Vec::new();
    let mix_rows = get_mix_block_rows_with_ast(new_source, compile_res.ast.as_ref())
        .map_or_else(Vec::new, |(rows, _)| rows);
    let track_groups = crate::lens::extract_track_groups(new_source, compile_res.ast.as_ref());

    Some(TonaDocumentLens {
        bpm: graph.bpm,
        root: graph.root.clone(),
        scale: graph.scale.clone(),
        scale_pitches: prev_lens.scale_pitches.clone(),
        chromatic_pitches: prev_lens.chromatic_pitches.clone(),
        semantic_tokens,
        diagnostics: compile_res.diagnostics.clone(),
        in_code_values,
        melodic_sequences,
        drum_patterns,
        drum_racks,
        sections,
        instruments,
        device_chains,
        eq_lenses,
        filter_lenses,
        adsr_lenses,
        modulators,
        modulation_routes,
        track_modulators,
        mix_rows,
        track_groups,
        factory_presets: prev_lens.factory_presets.clone(),
        active_preset_args: prev_lens.active_preset_args.clone(),
        sidechain_routes: prev_lens.sidechain_routes.clone(),
        available_sidechain_sources: prev_lens.available_sidechain_sources.clone(),
        loop_region_beats: graph.loop_region_beats,
        loop_enabled: graph.loop_enabled,
        entry_beat: graph.entry_beat,
        markers: graph.markers.clone(),
        video_stage: prev_lens.video_stage.clone(),
    })
}
