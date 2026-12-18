//! Live Arrangement Section Lens, Reordering, On-the-Fly FX Chain Mutator & 157-Module Catalog (`VS.1.4`).

use alloc::{
    format,
    string::{String, ToString},
    vec::Vec,
};

use hashbrown::HashMap;
use serde::{Deserialize, Serialize};

pub use super::devices::{ModuleCatalogEntry, ModuleParameterSpec, get_module_library_catalog};
use super::{
    ByteSpan, SurgicalEditResult, apply_surgical_replacement, devices::classify_module_category,
    values::format_clean_number,
};
use crate::{
    audio_engine_bridge::{is_known_audio_module, resolve_canonical_module},
    lexer::{Lexer, constants::SECTION_NAME_KEYWORDS},
    types::{Token, TokenType},
};

/// Direct-AST projection of an arrangement section (`section #drop(16.bars) { ... }`, `#intro 8.bars { ... }`, `loop(4.beats) { ... }`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SectionLens {
    /// 0-indexed section index in document order.
    pub section_index: usize,
    /// Section label (`"Intro"`, `"Drop"`, `"Loop 1"`).
    pub name: String,
    /// Cumulative start beat in the arrangement timeline.
    pub start_beat: f64,
    /// Duration of the section in beats.
    pub duration_beats: f64,
    /// Instrument IDs referenced inside the section body.
    pub active_instruments: Vec<String>,
    /// Exact byte span of the entire section statement (`section ... { ... }`).
    pub statement_span: ByteSpan,
    /// Optional byte span of the duration expression inside `(16.bars)` or `8.bars`.
    pub duration_span: Option<ByteSpan>,
}

/// A single effect node in an instrument's routing chain (`lead > chorus > delay` or `Saw().ladder().reverb()`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChainedEffectLens {
    /// Identifier or method name of the effect hop in the chain.
    pub effect_id: String,
    /// Resolved canonical DSP module type (`"Chorus"`, `"Delay"`, `"Reverb"`, etc.).
    pub module_type: String,
    /// Byte span of the `> effect_id` hop or `.effect(...)` method call in source.
    pub hop_span: ByteSpan,
}

/// Direct-AST projection of a declared instrument and its live signal routing chain.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InstrumentRoutingLens {
    /// Declared variable name (`"lead"`, `"kick"`, `"bass"`).
    pub instrument_id: String,
    /// Resolved canonical DSP module type (`"PolySynth"`, `"DrumMachine"`, etc.).
    pub module_type: String,
    /// Byte span of the declaration line/statement.
    pub declaration_span: ByteSpan,
    /// Byte span of the `instrument > ... > master` pipe statement, if present.
    pub pipe_span: Option<ByteSpan>,
    /// Ordered FX hops between the instrument and `master`/`out`.
    pub effects: Vec<ChainedEffectLens>,
}

fn is_chained_fx_method(name: &str) -> bool {
    if crate::evaluator::Evaluator::is_chain_stage_selector(name) {
        return true;
    }
    matches!(
        name.to_ascii_lowercase().as_str(),
        "punch"
            | "width"
            | "gain"
            | "telephone"
            | "underwater"
            | "radio"
            | "acid_squelch"
            | "sub_boost"
            | "air"
            | "dub"
            | "lofi"
            | "drive"
    )
}

fn extract_chained_fx_methods_in_range(
    tokens: &[Token],
    start_idx: usize,
    end_idx: usize,
) -> Vec<ChainedEffectLens> {
    let mut fx = Vec::new();
    let mut idx = start_idx;
    if tokens
        .get(idx)
        .is_some_and(|t| t.token_type == TokenType::LParen)
        && let Some(rparen) = find_matching_delim(tokens, idx, TokenType::LParen, TokenType::RParen)
    {
        idx = rparen + 1;
    } else if tokens
        .get(idx)
        .is_some_and(|t| t.token_type == TokenType::LBrace)
        && let Some(rbrace) = find_matching_delim(tokens, idx, TokenType::LBrace, TokenType::RBrace)
    {
        idx = rbrace + 1;
    }
    while idx <= end_idx && idx < tokens.len() {
        if tokens[idx].token_type == TokenType::Dot
            && idx > 0
            && tokens[idx - 1].token_type != TokenType::Number
            && let Some(m_tok) = tokens.get(idx + 1)
            && !matches!(
                m_tok.value.to_ascii_lowercase().as_str(),
                "ms" | "s"
                    | "hz"
                    | "khz"
                    | "db"
                    | "st"
                    | "cents"
                    | "bars"
                    | "bar"
                    | "beats"
                    | "beat"
                    | "bt"
            )
            && is_chained_fx_method(&m_tok.value)
        {
            let dot_start = tokens[idx].start.clone();
            let call_end_idx = if tokens
                .get(idx + 2)
                .is_some_and(|t| t.token_type == TokenType::LParen)
                && let Some(rparen) =
                    find_matching_delim(tokens, idx + 2, TokenType::LParen, TokenType::RParen)
            {
                rparen
            } else {
                idx + 1
            };
            let end_byte = tokens[call_end_idx].end.offset;
            let canonical_mod = resolve_canonical_module(&m_tok.value);
            fx.push(ChainedEffectLens {
                effect_id: m_tok.value.to_string(),
                module_type: canonical_mod,
                hop_span: ByteSpan {
                    start_byte: dot_start.offset,
                    end_byte,
                    line: dot_start.line,
                    column: dot_start.column,
                },
            });
            idx = call_end_idx + 1;
            continue;
        }
        if tokens[idx].token_type == TokenType::Pipe
            && let Some(dest_tok) = tokens.get(idx + 1)
        {
            let pipe_start = tokens[idx].start.clone();
            let hop_id = dest_tok.value.to_string();
            let mut hop_end_idx = idx + 1;
            let is_sidechain_port = tokens
                .get(idx + 2)
                .is_some_and(|t| t.token_type == TokenType::Dot)
                && tokens.get(idx + 3).is_some_and(|t| {
                    matches!(t.value.to_ascii_lowercase().as_str(), "sidechain" | "sc")
                });
            if is_sidechain_port {
                hop_end_idx = idx + 3;
            } else if tokens
                .get(idx + 2)
                .is_some_and(|t| t.token_type == TokenType::LParen)
                && let Some(rparen) =
                    find_matching_delim(tokens, idx + 2, TokenType::LParen, TokenType::RParen)
            {
                hop_end_idx = rparen;
            } else if tokens
                .get(idx + 2)
                .is_some_and(|t| t.token_type == TokenType::LBrace)
                && let Some(rbrace) =
                    find_matching_delim(tokens, idx + 2, TokenType::LBrace, TokenType::RBrace)
            {
                hop_end_idx = rbrace;
            }
            if !is_sidechain_port && !matches!(hop_id.as_str(), "master" | "out" | "dac") {
                let canonical_mod = resolve_canonical_module(&hop_id);
                fx.push(ChainedEffectLens {
                    effect_id: hop_id,
                    module_type: canonical_mod,
                    hop_span: ByteSpan {
                        start_byte: pipe_start.offset,
                        end_byte: tokens[hop_end_idx].end.offset,
                        line: pipe_start.line,
                        column: pipe_start.column,
                    },
                });
            }
            idx = hop_end_idx + 1;
            continue;
        }
        idx += 1;
    }
    fx
}

pub(super) const KEYWORD_PRESET: &str = "preset";

#[must_use]
const fn is_audio_ctor_token(tok: &Token) -> bool {
    matches!(
        tok.token_type,
        TokenType::Ident
            | TokenType::Synth
            | TokenType::Sample
            | TokenType::Effect
            | TokenType::Filter
    )
}

#[must_use]
fn is_bare_audio_module_name(raw_mod: &str) -> bool {
    is_known_audio_module(raw_mod)
        || crate::stdlib::is_stdlib_instrument_preset(raw_mod)
        || matches!(
            raw_mod.to_ascii_lowercase().as_str(),
            "drum"
                | "drummachine"
                | "drumkit"
                | "drum_kit"
                | "drumrack"
                | "drum_rack"
                | "saw"
                | "pulse"
                | "sine"
                | "triangle"
                | "sample"
                | "sampler"
                | "audio"
                | "audioclip"
                | "multisample"
                | "soundfont"
                | "sfz"
                | "rompler"
                | "granular"
                | "looper"
                | "livelooper"
                | "synth"
                | "polysynth"
                | "wavetable"
                | "tine_piano"
                | "tinepiano"
                | "electric_piano"
                | "electricpiano"
                | "reed_piano"
                | "reedpiano"
                | "epiano"
                | "fm"
                | "noise"
                | "bus"
                | "layer"
                | "sub"
                | "clap"
                | "vst3"
                | "clapplugin"
                | "vst3plugin"
                | "clap_plugin"
                | "vst3_plugin"
                | "plugin"
                | "external_plugin"
                | "voice"
                | "tts"
                | "ferris_voice"
                | "vocal"
                | "videoout"
                | "video_out"
        )
}

#[must_use]
fn canonical_decl_module_name(raw_mod: &str, user_presets: &HashMap<String, String>) -> String {
    if let Some(resolved) = user_presets.get(raw_mod) {
        return resolved.clone();
    }
    match raw_mod.to_ascii_lowercase().as_str() {
        "clap" | "clapplugin" | "clap_plugin" | "clap_host" => "Clap".to_string(),
        "vst3" | "vst" | "vst3plugin" | "vst3_plugin" | "sandboxedvst3" | "sandboxed_vst3"
        | "plugin" | "external_plugin" => "SandboxedVst3".to_string(),
        "audio" | "audioclip" | "multisample" | "soundfont" | "sfz" | "rompler" => {
            "Sampler".to_string()
        }
        "looper" | "livelooper" => "LiveLooper".to_string(),
        _ => resolve_canonical_module(raw_mod),
    }
}

/// Extracts all [`SectionLens`] and [`InstrumentRoutingLens`] items from `.tona` source and tokens.
#[must_use]
pub fn extract_sections_and_routing(
    source: &str,
    tokens: &[Token],
) -> (Vec<SectionLens>, Vec<InstrumentRoutingLens>) {
    extract_sections_and_routing_with_ast(source, tokens, None)
}

/// Extracts all [`SectionLens`] and [`InstrumentRoutingLens`] items, reusing a pre-parsed AST when available (`M40.8`).
#[must_use]
pub fn extract_sections_and_routing_with_ast(
    source: &str,
    tokens: &[Token],
    ast: Option<&crate::types::Program>,
) -> (Vec<SectionLens>, Vec<InstrumentRoutingLens>) {
    let mut sections: Vec<SectionLens> = Vec::new();
    let mut instruments: Vec<InstrumentRoutingLens> = Vec::new();
    let mut decl_modules: HashMap<String, String> = HashMap::new();
    let mut user_presets: HashMap<String, String> = HashMap::new();
    let mut cumulative_beat = 0.0f64;

    // Pass 1: Extract instrument and effect declarations (`let`/`synth`/`effect`, bare `name = Module(...)`, and `drums { ... }`)
    let mut i = 0usize;
    while i < tokens.len() {
        let tok = &tokens[i];
        if tok.token_type == TokenType::Eof {
            break;
        }

        // Skip reusable `preset Name[(params)] = ...` templates so they never surface as live tracks,
        // while registering instrument preset names so instances (`bass = HardBass()`) are extracted.
        if tok.token_type == TokenType::Ident
            && tok.value.as_str() == KEYWORD_PRESET
            && let Some(preset_name_tok) = tokens.get(i + 1)
            && preset_name_tok.token_type == TokenType::Ident
        {
            let assign_idx = if tokens
                .get(i + 2)
                .is_some_and(|t| t.token_type == TokenType::LParen)
            {
                find_matching_delim(tokens, i + 2, TokenType::LParen, TokenType::RParen)
                    .map(|rparen| rparen + 1)
            } else {
                Some(i + 2)
            };
            if let Some(eq_idx) = assign_idx
                && tokens
                    .get(eq_idx)
                    .is_some_and(|t| t.token_type == TokenType::Assign)
                && let Some(rhs_tok) = tokens.get(eq_idx + 1)
            {
                if is_audio_ctor_token(rhs_tok)
                    && (is_bare_audio_module_name(&rhs_tok.value)
                        || user_presets.contains_key(rhs_tok.value.as_str()))
                {
                    let resolved = canonical_decl_module_name(&rhs_tok.value, &user_presets);
                    user_presets.insert(preset_name_tok.value.to_string(), resolved);
                }
                i = find_statement_end_idx(tokens, eq_idx + 1) + 1;
                continue;
            }
        }

        // `drums { kick punch: 0.85; snare snap: 0.40; hat #hat_closed }`
        if tok.token_type == TokenType::Ident
            && matches!(tok.value.as_str(), "drums" | "drumkit")
            && tokens.get(i + 1).is_some_and(|t| {
                t.token_type == TokenType::LBrace || t.token_type == TokenType::SymbolTag
            })
        {
            let mut brace_idx = i + 1;
            if tokens
                .get(brace_idx)
                .is_some_and(|t| t.token_type == TokenType::SymbolTag)
            {
                brace_idx += 1;
            }
            if tokens
                .get(brace_idx)
                .is_some_and(|t| t.token_type == TokenType::LBrace)
                && let Some(rbrace) =
                    find_matching_delim(tokens, brace_idx, TokenType::LBrace, TokenType::RBrace)
            {
                let mut d_idx = brace_idx + 1;
                while d_idx < rbrace {
                    let d_tok = &tokens[d_idx];
                    if d_tok.token_type == TokenType::Ident
                        && tokens
                            .get(d_idx + 1)
                            .is_none_or(|n| n.token_type != TokenType::Colon)
                        && (d_idx == brace_idx + 1
                            || tokens[d_idx - 1].token_type == TokenType::Semicolon
                            || tokens[d_idx].start.line > tokens[d_idx - 1].start.line)
                    {
                        let voice_name = d_tok.value.to_string();
                        decl_modules.insert(voice_name.clone(), "DrumMachine".to_string());
                        instruments.push(InstrumentRoutingLens {
                            instrument_id: voice_name,
                            module_type: "DrumMachine".to_string(),
                            declaration_span: ByteSpan {
                                start_byte: d_tok.start.offset,
                                end_byte: d_tok.end.offset,
                                line: d_tok.start.line,
                                column: d_tok.start.column,
                            },
                            pipe_span: None,
                            effects: Vec::new(),
                        });
                    }
                    d_idx += 1;
                }
                i = rbrace + 1;
                continue;
            }
        }

        // Standard keyword declaration (`let`, `synth`, `effect`, `filter`, `sample`, `mod`, `plugin`)
        let is_kw_decl = matches!(
            tok.token_type,
            TokenType::Synth
                | TokenType::Effect
                | TokenType::Filter
                | TokenType::Sample
                | TokenType::Mod
                | TokenType::Plugin
                | TokenType::Let
                | TokenType::Const
        ) && tokens
            .get(i + 1)
            .is_some_and(|n| n.token_type == TokenType::Ident || n.token_type == TokenType::Note)
            && tokens
                .get(i + 2)
                .is_some_and(|s| matches!(s.token_type, TokenType::Colon | TokenType::Assign))
            && tokens
                .get(i + 3)
                .is_some_and(|m| m.token_type != TokenType::LBracket);

        // Bare binding declaration (`kick = Drum(#kick)`, `acid = Saw(cutoff: 800.hz)`, `synth = PolySynth { ... }`)
        let is_bare_decl = matches!(
            tok.token_type,
            TokenType::Ident
                | TokenType::Synth
                | TokenType::Sample
                | TokenType::Effect
                | TokenType::Filter
                | TokenType::Mod
                | TokenType::Plugin
        ) && (i == 0
            || (tokens[i - 1].token_type != TokenType::Dot
                && !(tokens[i - 1].token_type == TokenType::Ident
                    && tokens[i - 1].value.as_str() == KEYWORD_PRESET)))
            && tokens
                .get(i + 1)
                .is_some_and(|s| s.token_type == TokenType::Assign)
            && tokens.get(i + 2).is_some_and(|m| {
                is_audio_ctor_token(m)
                    && (is_bare_audio_module_name(&m.value)
                        || user_presets.contains_key(m.value.as_str()))
            });

        if is_kw_decl || is_bare_decl {
            let (name_idx, mod_idx) = if is_kw_decl {
                (i + 1, i + 3)
            } else {
                (i, i + 2)
            };
            let (name_tok, mod_tok) = (&tokens[name_idx], &tokens[mod_idx]);
            let (var_name, raw_mod) = (name_tok.value.to_string(), mod_tok.value.to_string());
            let canonical_mod = canonical_decl_module_name(&raw_mod, &user_presets);
            let stmt_end_idx = find_statement_end_idx(tokens, mod_idx);
            let end_byte = tokens
                .get(stmt_end_idx)
                .map_or(mod_tok.end.offset, |t| t.end.offset);

            decl_modules.insert(var_name.clone(), canonical_mod.clone());

            let is_effect_decl = ((is_kw_decl
                && (tok.token_type == TokenType::Effect || tok.token_type == TokenType::Filter))
                || is_effect_module_category(&canonical_mod))
                && !matches!(
                    raw_mod.to_ascii_lowercase().as_str(),
                    "bus" | "layer" | "looper" | "livelooper" | "videoout" | "video_out"
                );

            if !is_effect_decl || (is_kw_decl && tok.token_type == TokenType::Synth) {
                let chained_fx =
                    extract_chained_fx_methods_in_range(tokens, mod_idx + 1, stmt_end_idx);
                instruments.push(InstrumentRoutingLens {
                    instrument_id: var_name,
                    module_type: canonical_mod,
                    declaration_span: ByteSpan {
                        start_byte: tok.start.offset,
                        end_byte,
                        line: tok.start.line,
                        column: tok.start.column,
                    },
                    pipe_span: None,
                    effects: chained_fx,
                });
            }
            i = stmt_end_idx + 1;
            continue;
        }
        i += 1;
    }

    // Pass 2: Extract pipe chains (`lead > chorus > delay > master`) and attach to instruments
    i = 0;
    while i < tokens.len() {
        let tok = &tokens[i];
        if tok.token_type == TokenType::Eof {
            break;
        }
        if matches!(
            tok.token_type,
            TokenType::Ident
                | TokenType::Synth
                | TokenType::Sample
                | TokenType::Effect
                | TokenType::Filter
                | TokenType::Mod
                | TokenType::Plugin
        ) && tokens
            .get(i + 1)
            .is_some_and(|t| t.token_type == TokenType::Pipe)
        {
            let src_name = tok.value.to_string();
            let start_byte = tok.start.offset;
            let start_line = tok.start.line;
            let start_col = tok.start.column;

            let mut hops = Vec::new();
            let mut cursor = i + 1;
            let mut end_byte = tok.end.offset;

            let mut is_sidechain_chain = false;
            while cursor < tokens.len() && tokens[cursor].token_type == TokenType::Pipe {
                let pipe_tok = &tokens[cursor];
                if let Some(dest_tok) = tokens.get(cursor + 1) {
                    let hop_id = dest_tok.value.to_string();
                    let mut hop_end_idx = cursor + 1;
                    let is_sidechain_port = tokens
                        .get(cursor + 2)
                        .is_some_and(|t| t.token_type == TokenType::Dot)
                        && tokens.get(cursor + 3).is_some_and(|t| {
                            matches!(t.value.to_ascii_lowercase().as_str(), "sidechain" | "sc")
                        });
                    if is_sidechain_port {
                        hop_end_idx = cursor + 3;
                        is_sidechain_chain = true;
                    } else if tokens
                        .get(cursor + 2)
                        .is_some_and(|t| t.token_type == TokenType::LParen)
                        && let Some(rparen) = find_matching_delim(
                            tokens,
                            cursor + 2,
                            TokenType::LParen,
                            TokenType::RParen,
                        )
                    {
                        hop_end_idx = rparen;
                    } else if tokens
                        .get(cursor + 2)
                        .is_some_and(|t| t.token_type == TokenType::LBrace)
                        && let Some(rbrace) = find_matching_delim(
                            tokens,
                            cursor + 2,
                            TokenType::LBrace,
                            TokenType::RBrace,
                        )
                    {
                        hop_end_idx = rbrace;
                    }
                    let hop_end_byte = tokens[hop_end_idx].end.offset;
                    end_byte = hop_end_byte;
                    if !is_sidechain_port && !matches!(hop_id.as_str(), "master" | "out" | "dac") {
                        let mod_type = decl_modules
                            .get(hop_id.as_str())
                            .cloned()
                            .unwrap_or_else(|| resolve_canonical_module(&hop_id));
                        hops.push(ChainedEffectLens {
                            effect_id: hop_id,
                            module_type: mod_type,
                            hop_span: ByteSpan {
                                start_byte: pipe_tok.start.offset,
                                end_byte: hop_end_byte,
                                line: pipe_tok.start.line,
                                column: pipe_tok.start.column,
                            },
                        });
                    }
                    cursor = hop_end_idx + 1;
                } else {
                    break;
                }
            }

            if tokens
                .get(cursor)
                .is_some_and(|t| t.token_type == TokenType::Semicolon)
            {
                end_byte = tokens[cursor].end.offset;
                cursor += 1;
            }

            let pipe_span = ByteSpan {
                start_byte,
                end_byte,
                line: start_line,
                column: start_col,
            };

            if let Some(inst) = instruments
                .iter_mut()
                .find(|inst| inst.instrument_id == src_name)
            {
                if !is_sidechain_chain || inst.pipe_span.is_none() {
                    inst.pipe_span = Some(pipe_span);
                }
                for hop in hops {
                    if !inst.effects.iter().any(|e| e.effect_id == hop.effect_id) {
                        inst.effects.push(hop);
                    }
                }
            } else if !decl_modules
                .get(src_name.as_str())
                .is_some_and(|m| is_effect_module_category(m))
            {
                let mod_type = decl_modules
                    .get(src_name.as_str())
                    .cloned()
                    .unwrap_or_else(|| resolve_canonical_module(&src_name));
                instruments.push(InstrumentRoutingLens {
                    instrument_id: src_name,
                    module_type: mod_type,
                    declaration_span: pipe_span.clone(),
                    pipe_span: Some(pipe_span),
                    effects: hops,
                });
            }

            i = cursor;
            continue;
        }
        i += 1;
    }

    let beats_per_bar = extract_meter_beats_per_bar(source);
    extract_sections_from_tokens(
        source,
        tokens,
        0,
        &mut cumulative_beat,
        beats_per_bar,
        &mut sections,
    );
    enrich_sections_active_instruments_with_ast(ast, source, &mut sections, &instruments);
    (sections, instruments)
}

/// Extracts appended [`SectionLens`] blocks from a tail token slice starting at `(base_section_index, initial_cumulative_beat)` (`M40.8`).
#[must_use]
pub(crate) fn extract_appended_sections_with_ast(
    source: &str,
    tokens: &[Token],
    ast: Option<&crate::types::Program>,
    instruments: &[InstrumentRoutingLens],
    base_section_index: usize,
    initial_cumulative_beat: f64,
) -> Vec<SectionLens> {
    let mut sections = Vec::new();
    let mut cumulative_beat = initial_cumulative_beat;
    let beats_per_bar = extract_meter_beats_per_bar(source);
    extract_sections_from_tokens(
        source,
        tokens,
        base_section_index,
        &mut cumulative_beat,
        beats_per_bar,
        &mut sections,
    );
    enrich_sections_active_instruments_with_ast(ast, source, &mut sections, instruments);
    sections
}

fn extract_sections_from_tokens(
    source: &str,
    tokens: &[Token],
    base_section_index: usize,
    cumulative_beat: &mut f64,
    beats_per_bar: f64,
    sections: &mut Vec<SectionLens>,
) {
    // Pass 3: Extract arrangement sections (`section`, `#drop 16.bars { ... }`, `intro`, `drop`, `loop`)
    let mut i = 0usize;
    while i < tokens.len() {
        let tok = &tokens[i];
        if tok.token_type == TokenType::Eof {
            break;
        }

        if tok.token_type == TokenType::Ident
            && matches!(
                tok.value.to_ascii_lowercase().as_str(),
                "song" | "arrangement" | "perform" | "mix"
            )
            && tokens
                .get(i + 1)
                .is_some_and(|n| n.token_type == TokenType::LBrace)
            && let Some(rbrace) =
                find_matching_delim(tokens, i + 1, TokenType::LBrace, TokenType::RBrace)
        {
            i = rbrace + 1;
            continue;
        }

        let is_section_kw = is_section_declaration_keyword(tok)
            || (tok.token_type == TokenType::SymbolTag
                && tokens.get(i + 1).is_some_and(|next| {
                    matches!(
                        next.token_type,
                        TokenType::LParen | TokenType::LBrace | TokenType::Number
                    ) && next.start.line == tok.start.line
                }));

        if is_section_kw
            && let Some((section_lens, next_idx)) = parse_section_block(
                source,
                tokens,
                i,
                base_section_index + sections.len(),
                cumulative_beat,
                beats_per_bar,
            )
        {
            // SPEC §12: `#drop { ... }` without a length adds parts to a section defined earlier
            // (e.g. in multi-file joined workspaces) rather than creating a second timeline section.
            let is_part_extension = section_lens.duration_span.is_none()
                && sections
                    .iter()
                    .any(|s: &SectionLens| s.name.eq_ignore_ascii_case(&section_lens.name));
            if is_part_extension {
                *cumulative_beat -= section_lens.duration_beats;
                if let Some(existing) = sections
                    .iter_mut()
                    .find(|s: &&mut SectionLens| s.name.eq_ignore_ascii_case(&section_lens.name))
                {
                    for inst_id in section_lens.active_instruments {
                        if !existing
                            .active_instruments
                            .iter()
                            .any(|x| x.eq_ignore_ascii_case(&inst_id))
                        {
                            existing.active_instruments.push(inst_id);
                        }
                    }
                }
            } else {
                sections.push(section_lens);
            }
            i = next_idx;
            continue;
        }
        i += 1;
    }
}

fn is_section_declaration_keyword(tok: &Token) -> bool {
    tok.token_type == TokenType::Section
        || tok.token_type == TokenType::Loop
        || SECTION_NAME_KEYWORDS
            .iter()
            .any(|kw| kw.eq_ignore_ascii_case(&tok.value))
        || matches!(
            tok.value.to_ascii_lowercase().as_str(),
            "sect" | "part" | "scene" | "block"
        )
}

fn parse_section_block(
    _source: &str,
    tokens: &[Token],
    start_idx: usize,
    section_index: usize,
    cumulative_beat: &mut f64,
    beats_per_bar: f64,
) -> Option<(SectionLens, usize)> {
    let kw_tok = &tokens[start_idx];
    let mut cursor = start_idx + 1;
    let mut name = if kw_tok.token_type == TokenType::SymbolTag {
        kw_tok.value.trim_start_matches('#').to_string()
    } else if SECTION_NAME_KEYWORDS
        .iter()
        .any(|kw| kw.eq_ignore_ascii_case(&kw_tok.value))
    {
        kw_tok.value.to_string()
    } else if kw_tok.token_type == TokenType::Loop {
        format!("Loop {}", section_index + 1)
    } else {
        format!("Section {}", section_index + 1)
    };

    // Optional explicit name token (`section "Drop"` or `section #drop`)
    if kw_tok.token_type != TokenType::SymbolTag
        && let Some(next_tok) = tokens.get(cursor)
        && next_tok.start.line == kw_tok.start.line
        && matches!(
            next_tok.token_type,
            TokenType::String | TokenType::SymbolTag | TokenType::Ident
        )
        && !SECTION_NAME_KEYWORDS
            .iter()
            .any(|kw| kw.eq_ignore_ascii_case(&kw_tok.value))
        && kw_tok.token_type != TokenType::Loop
    {
        name = next_tok.value.trim_start_matches('#').to_string();
        cursor += 1;
    }

    let default_beats = 4.0 * beats_per_bar;
    let mut duration_beats = default_beats;
    let mut duration_span = None;

    // Optional `(16.bars)` or paren-less `16.bars` header
    if tokens
        .get(cursor)
        .is_some_and(|t| t.token_type == TokenType::LParen)
        && let Some(rparen_idx) =
            find_matching_delim(tokens, cursor, TokenType::LParen, TokenType::RParen)
    {
        let inner = &tokens[cursor + 1..rparen_idx];
        if !inner.is_empty() {
            let first = &inner[0];
            let last = &inner[inner.len() - 1];
            duration_span = Some(ByteSpan {
                start_byte: first.start.offset,
                end_byte: last.end.offset,
                line: first.start.line,
                column: first.start.column,
            });
            duration_beats =
                parse_duration_tokens_in_beats(inner, beats_per_bar).unwrap_or(default_beats);
        }
        cursor = rparen_idx + 1;
    } else if tokens
        .get(cursor)
        .is_some_and(|t| t.token_type != TokenType::LBrace)
    {
        let header_start = cursor;
        while cursor < tokens.len()
            && tokens[cursor].token_type != TokenType::LBrace
            && tokens[cursor].token_type != TokenType::Eof
            && tokens[cursor].start.line == kw_tok.start.line
        {
            if matches!(
                tokens[cursor].token_type,
                TokenType::Colon | TokenType::DotDot
            ) {
                return None;
            }
            cursor += 1;
        }
        let inner = &tokens[header_start..cursor];
        if !inner.is_empty() {
            let first = &inner[0];
            let last = &inner[inner.len() - 1];
            duration_span = Some(ByteSpan {
                start_byte: first.start.offset,
                end_byte: last.end.offset,
                line: first.start.line,
                column: first.start.column,
            });
            duration_beats =
                parse_duration_tokens_in_beats(inner, beats_per_bar).unwrap_or(default_beats);
        }
    }

    if tokens.get(cursor)?.token_type != TokenType::LBrace {
        return None;
    }
    let rbrace_idx = find_matching_delim(tokens, cursor, TokenType::LBrace, TokenType::RBrace)?;
    let body_tokens = &tokens[cursor + 1..rbrace_idx];

    let mut active_instruments = Vec::new();
    let mut bracket_depth = 0usize;
    for idx in 0..body_tokens.len() {
        match body_tokens[idx].token_type {
            TokenType::LBracket => {
                bracket_depth += 1;
                continue;
            }
            TokenType::RBracket => {
                bracket_depth = bracket_depth.saturating_sub(1);
                continue;
            }
            _ => {}
        }
        if bracket_depth > 0 || idx + 1 >= body_tokens.len() {
            continue;
        }
        let cur = &body_tokens[idx];
        let next = &body_tokens[idx + 1];
        let is_dot_call = next.token_type == TokenType::Dot && cur.token_type == TokenType::Ident;
        let is_bare_pattern = next.token_type == TokenType::LBracket
            && cur.token_type == TokenType::Ident
            && next.start.line == cur.start.line;
        if is_dot_call || is_bare_pattern {
            let recv = &cur.value;
            if !matches!(
                recv.as_str(),
                "bars"
                    | "bar"
                    | "beats"
                    | "beat"
                    | "hz"
                    | "khz"
                    | "ms"
                    | "db"
                    | "transition"
                    | "arrange"
            ) && !active_instruments.iter().any(|x| x == recv.as_str())
            {
                active_instruments.push(recv.to_string());
            }
        }
    }

    let start_beat = *cumulative_beat;
    *cumulative_beat += duration_beats;

    let end_tok = &tokens[rbrace_idx];
    Some((
        SectionLens {
            section_index,
            name,
            start_beat,
            duration_beats,
            active_instruments,
            statement_span: ByteSpan {
                start_byte: kw_tok.start.offset,
                end_byte: end_tok.end.offset,
                line: kw_tok.start.line,
                column: kw_tok.start.column,
            },
            duration_span,
        },
        rbrace_idx + 1,
    ))
}

fn parse_duration_tokens_in_beats(inner: &[Token], beats_per_bar: f64) -> Option<f64> {
    for (idx, tok) in inner.iter().enumerate() {
        if let Some(num) = tok.num_value {
            let mut unit = tok.unit.as_deref();
            if unit.is_none()
                && inner
                    .get(idx + 1)
                    .is_some_and(|t| t.token_type == TokenType::Dot)
                && let Some(u_tok) = inner.get(idx + 2)
            {
                unit = Some(u_tok.value.as_str());
            }
            let mult = match unit.unwrap_or("beats") {
                "bar" | "bars" => beats_per_bar,
                _ => 1.0,
            };
            return Some((num * mult).max(1.0));
        }
    }
    None
}

fn find_matching_delim(
    tokens: &[Token],
    open_idx: usize,
    open_type: TokenType,
    close_type: TokenType,
) -> Option<usize> {
    let mut depth = 1usize;
    let mut idx = open_idx + 1;
    while idx < tokens.len() {
        if tokens[idx].token_type == open_type {
            depth += 1;
        } else if tokens[idx].token_type == close_type {
            depth -= 1;
            if depth == 0 {
                return Some(idx);
            }
        } else if tokens[idx].token_type == TokenType::Eof {
            break;
        }
        idx += 1;
    }
    None
}

fn find_statement_end_idx(tokens: &[Token], start_idx: usize) -> usize {
    let mut idx = start_idx;
    while idx < tokens.len() {
        match tokens[idx].token_type {
            TokenType::LBrace => {
                if let Some(close) =
                    find_matching_delim(tokens, idx, TokenType::LBrace, TokenType::RBrace)
                {
                    idx = close;
                }
            }
            TokenType::LParen => {
                if let Some(close) =
                    find_matching_delim(tokens, idx, TokenType::LParen, TokenType::RParen)
                {
                    idx = close;
                }
            }
            TokenType::LBracket => {
                if let Some(close) =
                    find_matching_delim(tokens, idx, TokenType::LBracket, TokenType::RBracket)
                {
                    idx = close;
                }
            }
            TokenType::Semicolon => return idx,
            _ => {}
        }
        if idx + 1 >= tokens.len() || tokens[idx + 1].token_type == TokenType::Eof {
            return idx;
        }
        if tokens[idx + 1].start.line > tokens[idx].end.line
            && !matches!(tokens[idx + 1].token_type, TokenType::Dot | TokenType::Pipe)
            && tokens[idx].token_type != TokenType::Pipe
        {
            return idx;
        }
        idx += 1;
    }
    start_idx
}

fn is_effect_module_category(canonical_mod: &str) -> bool {
    !matches!(canonical_mod, "Clap" | "SandboxedVst3")
        && matches!(
            classify_module_category(canonical_mod),
            "Filter" | "Effect" | "Dynamics" | "Mastering" | "Modulator" | "Utility"
        )
}

pub mod section_activity;
pub use self::section_activity::{
    enrich_sections_active_instruments_from_ast, enrich_sections_active_instruments_with_ast,
    extract_meter_beats_per_bar, is_bus_module_type,
};
mod mutations;
pub use self::mutations::*;
pub mod chain_mutations;
pub use chain_mutations::{
    bake_punch_in_fx, insert_effect_into_chain, remove_effect_from_chain,
    spawn_instrument_in_script,
};

#[cfg(test)]
mod tests;
