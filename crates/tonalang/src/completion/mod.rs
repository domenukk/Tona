use alloc::{
    format,
    string::{String, ToString},
    vec::Vec,
};

use crate::{theory::parse_note, types::CompletionItem};

/// Returns context-aware auto-completion items at a specific source position (line, col).
///
/// Supports:
/// 1. Sigil classification (`#`, `@`, `:`, `?`, `.`, `->`, `~>`, `%`)
/// 2. Receiver node typing (methods valid for Saw vs Drum vs Sample vs Bus vs Pattern)
/// 3. Music-aware root/scale pitch suggestions when editing note sequences
/// 4. In-scope bindings (let, preset, macro, section, instrument)
#[must_use]
pub fn get_completions_at(source: &str, line: usize, col: usize) -> Vec<CompletionItem> {
    let lines: Vec<&str> = source.lines().collect();
    let target_line_idx = if line == 0 { 0 } else { line.saturating_sub(1) };
    let line_str = lines.get(target_line_idx).copied().unwrap_or("");
    let prefix_col = crate::lens::floor_utf8_boundary(line_str, col);
    let line_prefix = &line_str[..prefix_col];
    let call_scan_prefix = build_multiline_call_prefix(&lines, target_line_idx, line_prefix);

    // 1. Sigil classification
    if let Some(tag_prefix) = extract_sigil_prefix(line_prefix, '#') {
        let tag_items = context_scope::scoped_hash_tag_completions(
            source,
            line,
            line_prefix,
            &call_scan_prefix,
        );
        return filter_completions(tag_items, &tag_prefix, Some('#'));
    }
    if let Some(vel_prefix) = extract_sigil_prefix(line_prefix, '@') {
        return filter_completions(get_velocity_completions(), &vel_prefix, Some('@'));
    }
    if let Some(cond_prefix) = extract_sigil_prefix(line_prefix, ':') {
        return filter_completions(get_colon_completions(), &cond_prefix, Some(':'));
    }
    if let Some(prob_prefix) = extract_sigil_prefix(line_prefix, '?') {
        let mut probs = get_probability_completions();
        probs.extend(
            get_colon_completions()
                .into_iter()
                .filter(|c| c.kind == "condition"),
        );
        return filter_completions(probs, &prob_prefix, Some('?'));
    }
    if let Some(poly_prefix) = extract_sigil_prefix(line_prefix, '%') {
        return filter_completions(get_polyrhythm_completions(), &poly_prefix, Some('%'));
    }
    if line_prefix.ends_with("->") || line_prefix.ends_with("~>") {
        let (root, scale) = extract_root_and_scale(source);
        return get_pitch_scale_completions(&root, &scale);
    }

    // 1b. Assignment right-hand side `name = ` -> canonical PascalCase constructors first
    if let Some(rhs) = value_position::parse_assignment_rhs(line_prefix) {
        return value_position::assignment_rhs_completions(source, &rhs);
    }

    // 2. Receiver dot method chaining: `receiver.method`, `Osc().method`, or `lead.lpf(1200).method`
    if let Some((receiver, method_prefix)) = extract_receiver_dot(line_prefix) {
        let receiver_type = infer_receiver_type(source, &receiver);
        let mut methods = get_receiver_method_completions(&receiver_type);
        append_dynamic_module_receiver_completions(source, &receiver, &receiver_type, &mut methods);
        if receiver_type != "param_target" {
            methods.retain(|item| !sanitize::is_removed_method_spelling(&item.label));
        }
        return filter_completions(methods, &method_prefix, None);
    }

    // 3. Inside bracket sequence `[...]` -> receiver-aware drum glyphs, sampler slices, or scale pitches
    if is_inside_brackets(line_prefix) {
        let word_prefix = extract_word_prefix(line_prefix);
        let (root, scale) = extract_root_and_scale(source);
        let bracket_recv = extract_bracket_receiver(line_prefix)
            .map_or_else(String::new, |r| infer_receiver_type(source, &r));
        let mut items = Vec::new();
        if bracket_recv == "drum" {
            items.extend(get_drum_bracket_completions());
        } else if bracket_recv == "sample" {
            items.extend(get_sample_bracket_completions());
        } else if bracket_recv == "synth" {
            items.extend(get_pitch_scale_completions(&root, &scale));
            items.extend(get_scale_degree_and_roman_completions());
            items.extend(get_melodic_bracket_utility_completions());
        } else {
            items.extend(get_pitch_scale_completions(&root, &scale));
            items.extend(get_scale_degree_and_roman_completions());
            items.extend(get_bracket_utility_completions());
        }
        return filter_completions(items, &word_prefix, None);
    }

    // 3b. Inside constructor or method call `(...)` (including multi-line calls)
    let word_prefix = extract_word_prefix(line_prefix);
    if let Some(call_name) = extract_enclosing_call_name(&call_scan_prefix) {
        let scan = mask_string_literals(&call_scan_prefix);
        let items =
            context_scope::scoped_call_argument_completions(source, &scan.masked, &call_name);
        return filter_completions(items, &word_prefix, None);
    }

    // 3c. Inside `song { ... }` or `mix { ... }` block
    if context_scope::is_cursor_inside_named_block(source, line, line_prefix, "song") {
        let items = context_scope::song_block_section_completions(source);
        return filter_completions(items, &word_prefix, None);
    }
    if context_scope::is_cursor_inside_named_block(source, line, line_prefix, "mix") {
        let items = context_scope::mix_block_completions(source, line_prefix);
        return filter_completions(items, &word_prefix, None);
    }

    // 4. In-scope bindings + keywords + modules + presets
    let mut items = Vec::new();
    collect_in_scope_bindings(source, &mut items);
    items.extend(get_all_completions());

    filter_completions(items, &word_prefix, None)
}

/// Joins up to 12 preceding lines with `line_prefix` (stripping `//` line comments) so multi-line
/// constructor calls like `Drum(\n    #` or `Reverb(\n    mode: #` keep full call-context scoping.
fn build_multiline_call_prefix(
    lines: &[&str],
    target_line_idx: usize,
    line_prefix: &str,
) -> String {
    const MAX_LOOKBACK_LINES: usize = 12;
    let start_idx = target_line_idx.saturating_sub(MAX_LOOKBACK_LINES);
    let mut combined = String::new();
    for raw in lines.iter().take(target_line_idx).skip(start_idx) {
        let code = raw.split("//").next().unwrap_or("");
        combined.push_str(code);
        combined.push(' ');
    }
    combined.push_str(line_prefix);
    combined
}

pub(crate) fn extract_sigil_prefix(line_prefix: &str, sigil: char) -> Option<String> {
    let last_pos = line_prefix.rfind(sigil)?;
    if sigil == '#'
        && last_pos > 0
        && line_prefix[..last_pos]
            .chars()
            .next_back()
            .is_some_and(|c| c.is_ascii_alphanumeric() || c == '_')
    {
        return None;
    }
    let remainder = &line_prefix[last_pos + sigil.len_utf8()..];
    if remainder
        .chars()
        .all(|c| c.is_alphanumeric() || c == '_' || c == '/' || c == '%')
    {
        Some(remainder.to_string())
    } else {
        None
    }
}

struct MaskedLinePrefix {
    masked: String,
    in_unclosed_quote: bool,
}

/// Replaces interior bytes of `"..."` and `'...'` string literals with ASCII `' '` spaces while
/// preserving exact UTF-8 byte offsets and reporting whether `line_prefix` ends inside an unclosed quote.
fn mask_string_literals(line_prefix: &str) -> MaskedLinePrefix {
    const MASK_BYTE_CHAR: char = ' ';
    let mut masked = String::with_capacity(line_prefix.len());
    let mut active_quote: Option<char> = None;
    let mut escaped = false;

    for ch in line_prefix.chars() {
        if let Some(quote_char) = active_quote {
            if escaped {
                escaped = false;
                for _ in 0..ch.len_utf8() {
                    masked.push(MASK_BYTE_CHAR);
                }
            } else if ch == '\\' {
                escaped = true;
                masked.push(MASK_BYTE_CHAR);
            } else if ch == quote_char {
                active_quote = None;
                masked.push(ch);
            } else {
                for _ in 0..ch.len_utf8() {
                    masked.push(MASK_BYTE_CHAR);
                }
            }
        } else if ch == '"' || ch == '\'' {
            active_quote = Some(ch);
            escaped = false;
            masked.push(ch);
        } else {
            masked.push(ch);
        }
    }

    MaskedLinePrefix {
        masked,
        in_unclosed_quote: active_quote.is_some(),
    }
}

pub(crate) fn extract_receiver_dot(line_prefix: &str) -> Option<(String, String)> {
    let scan = mask_string_literals(line_prefix);
    if scan.in_unclosed_quote {
        return None;
    }
    let dot_pos = scan.masked.rfind('.')?;
    let mut before_dot = scan.masked[..dot_pos].trim_end();
    if let Some(hash_pos) = before_dot.rfind('#')
        && !before_dot[hash_pos + 1..].is_empty()
        && before_dot[hash_pos + 1..]
            .chars()
            .all(|c| c.is_ascii_digit())
    {
        before_dot = &before_dot[..hash_pos];
    }
    let after_dot = &scan.masked[dot_pos + 1..];
    if !after_dot.chars().all(|c| c.is_alphanumeric() || c == '_') {
        return None;
    }

    // Support chained constructor/method calls like `Osc().`, `PolySynth(waveform: #saw).`, or
    // `lead.lpf(1200).` by stepping backward across balanced `(...)` before reading the identifier.
    if before_dot.ends_with(')') {
        let mut depth = 0usize;
        let mut matched_open = None;
        for (idx, ch) in before_dot.char_indices().rev() {
            if ch == ')' {
                depth += 1;
            } else if ch == '(' {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    matched_open = Some(idx);
                    break;
                }
            }
        }
        let open_idx = matched_open?;
        before_dot = before_dot[..open_idx].trim_end();
    }

    // Find the identifier immediately before the dot (or before the call's `(`)
    let receiver = trailing_ident_slice(before_dot);
    if receiver.is_empty() {
        return None;
    }
    Some((receiver.to_string(), after_dot.to_string()))
}

#[inline]
fn trailing_ident_slice(text: &str) -> &str {
    let prefix_len = text
        .trim_end_matches(|c: char| c.is_alphanumeric() || c == '_')
        .len();
    &text[prefix_len..]
}

pub(crate) fn is_inside_brackets(line_prefix: &str) -> bool {
    let scan = mask_string_literals(line_prefix);
    if scan.in_unclosed_quote {
        return false;
    }
    let mut depth = 0usize;
    for c in scan.masked.chars() {
        if c == '[' {
            depth += 1;
        } else if c == ']' {
            depth = depth.saturating_sub(1);
        }
    }
    depth > 0
}

pub(crate) fn extract_word_prefix(line_prefix: &str) -> String {
    trailing_ident_slice(line_prefix).to_string()
}

pub(crate) fn extract_bracket_receiver(line_prefix: &str) -> Option<String> {
    let scan = mask_string_literals(line_prefix);
    if scan.in_unclosed_quote {
        return None;
    }
    let lbracket_pos = scan.masked.rfind('[')?;
    let mut before = scan.masked[..lbracket_pos].trim_end();
    if let Some(stripped) = before.strip_suffix('(') {
        before = stripped.trim_end();
    }
    if let Some(dot_pos) = before.rfind('.') {
        before = before[..dot_pos].trim_end();
    }
    let ident = trailing_ident_slice(before);
    if ident.is_empty() {
        None
    } else {
        Some(ident.to_string())
    }
}

fn find_enclosing_open_paren_masked(masked: &str) -> Option<usize> {
    let mut depth = 0i32;
    for (idx, ch) in masked.char_indices().rev() {
        match ch {
            ')' => depth += 1,
            '(' => {
                if depth == 0 {
                    return Some(idx);
                }
                depth -= 1;
            }
            _ => {}
        }
    }
    None
}

pub(crate) fn extract_enclosing_call_name(line_prefix: &str) -> Option<String> {
    let scan = mask_string_literals(line_prefix);
    if scan.in_unclosed_quote {
        return None;
    }
    let open_idx = find_enclosing_open_paren_masked(&scan.masked)?;
    let before = scan.masked[..open_idx].trim_end();
    let name = trailing_ident_slice(before);
    if name.is_empty() {
        None
    } else {
        Some(name.to_string())
    }
}

fn insert_named_arg_key(segment: &str, used: &mut hashbrown::HashSet<String>) {
    if let Some((k, _)) = segment.split_once(':') {
        let key = k.trim();
        if !key.is_empty() && key.chars().all(|c| c.is_alphanumeric() || c == '_') {
            used.insert(key.to_string());
        }
    }
}

pub(crate) fn extract_already_supplied_named_args(line_prefix: &str) -> hashbrown::HashSet<String> {
    let mut used = hashbrown::HashSet::new();
    let scan = mask_string_literals(line_prefix);
    if scan.in_unclosed_quote {
        return used;
    }
    if let Some(open_idx) = find_enclosing_open_paren_masked(&scan.masked) {
        let inside = &scan.masked[open_idx + 1..];
        let mut depth = 0i32;
        let mut seg_start = 0usize;
        for (i, ch) in inside.char_indices() {
            match ch {
                '(' | '[' | '{' => depth += 1,
                ')' | ']' | '}' => depth = (depth - 1).max(0),
                ',' if depth == 0 => {
                    insert_named_arg_key(&inside[seg_start..i], &mut used);
                    seg_start = i + 1;
                }
                _ => {}
            }
        }
        insert_named_arg_key(&inside[seg_start..], &mut used);
    }
    used
}

pub(crate) fn extract_root_and_scale(source: &str) -> (String, String) {
    let mut root = "C".to_string();
    let mut scale = "minor".to_string();

    for line in source.lines() {
        let trimmed = line.trim();
        if let Some(rest) = trimmed
            .strip_prefix("root:")
            .or_else(|| trimmed.strip_prefix("root ="))
            .or_else(|| trimmed.strip_prefix("root "))
        {
            let val = rest
                .split_whitespace()
                .next()
                .unwrap_or("")
                .trim_matches(|c| c == '"' || c == '\'' || c == ',');
            if !val.is_empty() && parse_note(val).is_some() {
                root = val.to_string();
            }
        }
        if let Some(rest) = trimmed
            .strip_prefix("scale:")
            .or_else(|| trimmed.strip_prefix("scale ="))
            .or_else(|| trimmed.strip_prefix("scale "))
        {
            let val = rest
                .split_whitespace()
                .next()
                .unwrap_or("")
                .trim_start_matches('#')
                .trim_matches(|c| c == '"' || c == '\'' || c == ',');
            if !val.is_empty() {
                scale = val.to_string();
            }
        }
    }
    (root, scale)
}

pub(crate) fn infer_receiver_type(source: &str, receiver: &str) -> String {
    if !receiver.is_empty() && receiver.chars().all(|c| c.is_ascii_digit() || c == '.') {
        return "number_unit".to_string();
    }
    let lower_rec = receiver.to_ascii_lowercase();
    for line in source.lines() {
        let trimmed = line.trim();
        let let_pattern = format!("let {receiver}");
        let synth_pattern = format!("synth {receiver}");
        let drum_pattern = format!("drum {receiver}");
        let effect_pattern = format!("effect {receiver}");
        let bare_eq_space = format!("{receiver} =");
        let bare_eq_tight = format!("{receiver}=");
        let bare_colon = format!("{receiver}:");

        if trimmed.starts_with(&let_pattern)
            || trimmed.starts_with(&synth_pattern)
            || trimmed.starts_with(&drum_pattern)
            || trimmed.starts_with(&effect_pattern)
            || trimmed.starts_with(&bare_eq_space)
            || trimmed.starts_with(&bare_eq_tight)
            || trimmed.starts_with(&bare_colon)
        {
            let lower_line = trimmed.to_ascii_lowercase();
            let rhs_lower = lower_line
                .split_once('=')
                .map_or(lower_line.as_str(), |(_, rhs)| rhs)
                .trim_start();
            if rhs_lower.starts_with("sample(")
                || rhs_lower.starts_with("sampler(")
                || rhs_lower.starts_with("samplechop(")
                || rhs_lower.starts_with("audio(")
            {
                return "sample".to_string();
            }
            if rhs_lower.starts_with("bus(")
                || rhs_lower.starts_with("bus ")
                || rhs_lower.starts_with("mixer(")
                || rhs_lower.starts_with("reverb(")
                || rhs_lower.starts_with("delay(")
            {
                return "bus".to_string();
            }
            if rhs_lower.starts_with("drum(")
                || rhs_lower.starts_with("drummachine(")
                || rhs_lower.starts_with("drumrack(")
            {
                return "drum".to_string();
            }
            if lower_line.contains("layer(")
                || lower_line.contains("saw")
                || lower_line.contains("sine")
                || lower_line.contains("square")
                || lower_line.contains("pulse")
                || lower_line.contains("triangle")
                || lower_line.contains("synth")
                || lower_line.contains("tine_piano")
                || lower_line.contains("tinepiano")
                || lower_line.contains("wavetable")
                || lower_line.contains("fm(")
            {
                return "synth".to_string();
            }
            if lower_line.contains("sampler") || lower_line.contains("sample(") {
                return "sample".to_string();
            }
            if lower_line.contains("drum")
                || lower_line.contains("kick")
                || lower_line.contains("snare")
                || lower_line.contains("hat")
            {
                return "drum".to_string();
            }
            if lower_line.contains("bus(")
                || lower_line.contains("bus ")
                || lower_line.contains("reverb")
                || lower_line.contains("delay")
                || lower_line.contains("mixer")
            {
                return "bus".to_string();
            }
            if lower_line.contains('[') {
                return "pattern".to_string();
            }
        }
    }

    match lower_rec.as_str() {
        "saw" | "supersaw" | "synth" | "polysynth" | "sine" | "square" | "triangle" | "lead"
        | "bass" | "sub" | "keys" | "pad" | "acid" | "pluck" | "brass" | "reese" | "tine_piano"
        | "reed_piano" | "subbass" | "layer" | "chords" | "arp" => "synth".to_string(),
        "drum" | "drummachine" | "drumrack" | "kick" | "snare" | "hats" | "clap" | "perc"
        | "hat_c" | "hat_o" | "tom" | "crash" | "ride" | "cowbell" | "rim" | "shaker" => {
            "drum".to_string()
        }
        "sample" | "sampler" | "loop" | "break" | "brk" | "amen" | "audio" | "vox" => {
            "sample".to_string()
        }
        "bus" | "mixer" | "masterbus" | "space" | "echo" | "dist" | "master" | "verb" | "drums"
        | "drum_bus" | "synths" => "bus".to_string(),
        "eq" => "fx_eq".to_string(),
        "ladder" | "lpf" | "hpf" | "bpf" | "svf" | "filter" => "fx_filter".to_string(),
        "compress" | "comp" | "compressor" => "fx_comp".to_string(),
        "reverb" | "delay" | "chorus" | "phaser" | "flanger" => "fx_time".to_string(),
        "cutoff" | "cut" | "res" | "resonance" | "gain" | "volume" | "pan" | "drive" | "mix"
        | "decay" | "pitch" | "low_gain" | "mid_gain" | "high_gain" | "thresh" | "threshold" => {
            "param_target".to_string()
        }
        _ => "generic".to_string(),
    }
}

pub(crate) fn get_receiver_method_completions(receiver_type: &str) -> Vec<CompletionItem> {
    let mut items = Vec::new();
    match receiver_type {
        "synth" => {
            let methods = [
                (
                    "notes",
                    "Play melodic pitch sequence with auto-spread or step duration",
                ),
                ("play", "Universal pattern playback / note triggering"),
                ("melody", "Sequence notes in musical scale"),
                ("arp", "Arpeggiate chords with specified mode and rate"),
                ("riff", "Perform an algorithmic musical riff"),
                ("cutoff", "Set filter cutoff frequency in Hz/kHz"),
                ("decay", "Set amplifier envelope decay time"),
                ("gain", "Set output gain level (dB or ratio)"),
                ("duck", "Sidechain compress against a rhythmic drum voice"),
                ("send", "Send signal to an auxiliary effects bus"),
                ("volume", "Set voice volume (0.0 to 1.0)"),
                ("pan", "Set stereo pan position (-1.0 to 1.0)"),
                (
                    "ladder",
                    "Add 4-pole 24dB/oct resonant ladder low-pass filter",
                ),
                ("svf", "Add state-variable 12dB/oct multimode filter"),
                ("lpf", "Add low-pass filter"),
                ("hpf", "Add high-pass filter"),
                ("adsr", "Configure 4-stage ADSR envelope"),
                ("filter_env", "Set filter envelope modulation amount"),
                ("chorus", "Add stereo chorus modulation effect"),
                ("phaser", "Add multi-stage sweeping phaser effect"),
                ("flanger", "Add resonant flanger effect"),
                ("delay", "Add feedback delay effect"),
                ("ping_pong", "Add stereo ping-pong bouncing delay"),
                ("reverb", "Add algorithmic room/hall reverberation"),
                ("tape", "Add vintage analog tape saturation and flutter"),
                ("saturate", "Apply warm harmonic tube saturation"),
                ("distortion", "Apply hard overdrive distortion"),
                ("width", "Enhance stereo width / spatial dimension"),
                ("compress", "Apply dynamic range compression / glue"),
                ("limit", "Apply peak ceiling limiter"),
                ("eq", "Apply 3-band / parametric equalizer"),
                ("humanize", "Apply micro-timing and velocity humanization"),
                ("swing", "Apply groove swing ratio"),
            ];
            for (label, detail) in methods {
                items.push(CompletionItem {
                    label: label.to_string(),
                    kind: "method".to_string(),
                    detail: Some(detail.to_string()),
                });
            }
            append_dynamic_chain_fx_methods(&mut items);
        }
        "drum" => {
            let methods = [
                ("play", "Trigger step sequencer drum pattern"),
                ("step", "Schedule step-sequenced rhythmic hits"),
                ("pattern", "Assign rhythmic glyph pattern"),
                (
                    "four",
                    "Four-on-the-floor kick pattern [x . . . x . . . x . . . x . . .]",
                ),
                (
                    "2_4",
                    "Standard backbeat on beats 2 and 4 [. . x . . . x .]",
                ),
                ("8", "Straight 8th notes pattern [x x x x x x x x]"),
                ("16", "Straight 16th notes pattern [x*16]"),
                ("off", "Offbeat pattern [. x . x . x . x]"),
                ("fill", "Trigger a dynamic fill pattern"),
                ("stutter", "Rapid rhythmic buffer stutter effect"),
                ("tape_stop", "Vintage analog tape spin-down brake effect"),
                ("pitch", "Tune drum voice fundamental pitch"),
                ("decay", "Set drum envelope decay time"),
                ("punch", "Adjust transient attack punch"),
                ("snap", "Adjust snare wire/clap snap intensity"),
                ("drive", "Add aggressive saturation drive to drum hit"),
                ("tape", "Add tape saturation to drum transients"),
                ("reverb", "Send drum signal to reverb space"),
                ("delay", "Send drum signal to echo delay"),
                ("duck", "Sidechain duck this voice against a trigger"),
                ("send", "Send signal to auxiliary effect bus"),
                ("mute", "Mute voice live"),
                ("solo", "Solo voice live"),
                ("gain", "Adjust drum output gain"),
                ("volume", "Set voice volume"),
                ("pan", "Set stereo pan position"),
            ];
            for (label, detail) in methods {
                items.push(CompletionItem {
                    label: label.to_string(),
                    kind: "method".to_string(),
                    detail: Some(detail.to_string()),
                });
            }
            append_dynamic_chain_fx_methods(&mut items);
        }
        "sample" => {
            let methods = [
                ("play", "Trigger audio sample playback or slice sequence"),
                ("slice", "Trigger specific sample slice by index"),
                ("chop", "Slice audio sample into N equal transients"),
                ("slices", "Map slice sequence across pattern steps"),
                ("pitch", "Transpose sample playback pitch in semitones"),
                ("speed", "Adjust sample playback speed / time stretch"),
                ("reverse", "Play sample backwards"),
                ("tape", "Apply tape flutter and saturation to sample"),
                ("ladder", "Filter sample through resonant ladder filter"),
                ("reverb", "Send sample to reverb space"),
                ("delay", "Send sample to delay line"),
                ("duck", "Sidechain compress sample against kick"),
                ("send", "Send sample to auxiliary bus"),
                ("gain", "Adjust sample gain level"),
                ("volume", "Set sample volume"),
                ("pan", "Set sample stereo panning"),
            ];
            for (label, detail) in methods {
                items.push(CompletionItem {
                    label: label.to_string(),
                    kind: "method".to_string(),
                    detail: Some(detail.to_string()),
                });
            }
            append_dynamic_chain_fx_methods(&mut items);
        }
        "bus" => {
            let methods = [
                ("compress", "Apply dynamic range compressor"),
                ("multiband", "Apply 3-band crossover compressor"),
                ("limit", "Apply brickwall ceiling peak limiter"),
                ("eq", "Apply parametric equalizer"),
                ("tape", "Apply master bus analog tape warmth"),
                ("gain", "Adjust bus master level"),
                ("width", "Adjust stereo image width"),
                ("mono_maker", "Sum low frequencies below threshold to mono"),
                ("reverb", "Adjust reverb send / room parameters"),
                ("delay", "Adjust delay send / feedback parameters"),
                ("freeze", "Infinite sustain ambient reverb freeze"),
                ("duck", "Sidechain duck bus against kick"),
                ("volume", "Set bus master level"),
                ("pan", "Set bus stereo balance"),
            ];
            for (label, detail) in methods {
                items.push(CompletionItem {
                    label: label.to_string(),
                    kind: "method".to_string(),
                    detail: Some(detail.to_string()),
                });
            }
            append_dynamic_chain_fx_methods(&mut items);
        }
        "pattern" => {
            let methods = [
                ("fast", "Speed up pattern by factor N"),
                ("slow", "Slow down pattern by factor N"),
                ("reverse", "Reverse pattern step sequence"),
                ("rotate", "Rotate pattern steps left or right by N"),
                ("every", "Apply transformation every N repetitions"),
                ("mask", "Mask pattern steps with a boolean gate"),
                ("filter", "Filter pattern elements by predicate"),
                ("interleave", "Interleave with another pattern sequence"),
                ("take", "Take the first N steps of the pattern"),
                ("drop", "Drop the first N steps of the pattern"),
                ("slice", "Extract sub-slice of pattern steps"),
                ("quantize", "Quantize pattern timing grid"),
                ("swing", "Apply groove swing to pattern"),
                ("humanize", "Apply micro-timing jitter"),
                ("invert", "Invert melodic intervals"),
                ("voice_lead", "Apply minimal-motion voice leading"),
                ("arp", "Convert pattern chords to arpeggios"),
                ("play", "Play pattern through target instrument"),
                ("notes", "Schedule pattern as melodic note sequence"),
            ];
            for (label, detail) in methods {
                items.push(CompletionItem {
                    label: label.to_string(),
                    kind: "method".to_string(),
                    detail: Some(detail.to_string()),
                });
            }
        }
        "number_unit" => {
            let units = [
                ("hz", "Frequency in Hertz (e.g. 820.hz)"),
                ("khz", "Frequency in Kilohertz (e.g. 1.6.khz)"),
                ("ms", "Time duration in milliseconds (e.g. 220.ms)"),
                ("s", "Time duration in seconds (e.g. 2.4.s)"),
                ("db", "Amplitude / threshold in decibels (e.g. -16.db)"),
                ("bars", "Musical duration in 4-beat bars (e.g. 16.bars)"),
                ("bar", "Single bar duration (e.g. 1.bar)"),
                ("beats", "Musical duration in beats (e.g. 4.beats)"),
                ("beat", "Single beat duration (e.g. 1.beat)"),
                ("cents", "Pitch detune in cents (e.g. 14.cents)"),
                (
                    "semitones",
                    "Pitch interval in semitones (e.g. 7.semitones)",
                ),
                ("st", "Pitch interval shorthand in semitones"),
                ("octaves", "Pitch interval in octaves"),
            ];
            for (label, detail) in units {
                items.push(CompletionItem {
                    label: label.to_string(),
                    kind: "unit".to_string(),
                    detail: Some(detail.to_string()),
                });
            }
        }
        "fx_eq" => {
            for (label, detail) in [
                ("low_gain", "Low-shelf EQ gain in dB (e.g. -5.db)"),
                ("mid_gain", "Mid-band parametric peak gain in dB"),
                ("high_gain", "High-shelf EQ gain in dB (e.g. 4.db)"),
                ("low_freq", "Low-shelf crossover frequency in Hz"),
                ("high_freq", "High-shelf crossover frequency in Hz"),
                ("lfo", "Modulate EQ parameter with an inline LFO"),
                ("sweep", "Automate EQ parameter between two values"),
            ] {
                items.push(CompletionItem {
                    label: label.to_string(),
                    kind: "parameter".to_string(),
                    detail: Some(detail.to_string()),
                });
            }
        }
        "fx_filter" => {
            for (label, detail) in [
                ("cutoff", "Filter cutoff frequency in Hz/kHz"),
                ("res", "Filter resonance Q (0.0 to 1.0)"),
                ("drive", "Filter input saturation drive"),
                ("sweep", "Sweep filter cutoff over musical duration"),
            ] {
                items.push(CompletionItem {
                    label: label.to_string(),
                    kind: "parameter".to_string(),
                    detail: Some(detail.to_string()),
                });
            }
            for (label, detail) in [
                ("lpf", "Chain another low-pass filter"),
                ("hpf", "Chain a high-pass filter"),
                ("gain", "Set output gain level (e.g. .gain(-6db))"),
                ("reverb", "Chain stereo reverb effect"),
                ("delay", "Chain tempo-synced stereo delay effect"),
                ("chorus", "Chain stereo chorus modulation"),
                ("comp", "Chain dynamics compressor"),
            ] {
                items.push(CompletionItem {
                    label: label.to_string(),
                    kind: "method".to_string(),
                    detail: Some(detail.to_string()),
                });
            }
            append_dynamic_chain_fx_methods(&mut items);
        }
        "fx_comp" => {
            for (label, detail) in [
                ("thresh", "Compressor threshold in dB (e.g. -16.db)"),
                ("ratio", "Compression ratio (e.g. 4.0)"),
                ("attack", "Attack time in ms"),
                ("release", "Release time in ms"),
                ("makeup", "Makeup gain in dB"),
            ] {
                items.push(CompletionItem {
                    label: label.to_string(),
                    kind: "parameter".to_string(),
                    detail: Some(detail.to_string()),
                });
            }
        }
        "fx_time" => {
            for (label, detail) in [
                ("mix", "Wet/dry effect balance (0.0 to 1.0)"),
                ("decay", "Reverb decay RT60 time in seconds"),
                ("size", "Reverb room size (0.0 to 1.0)"),
                ("time", "Delay time in beats or ms"),
                ("feedback", "Delay regeneration feedback (0.0 to 0.95)"),
                ("rate", "Modulation rate in Hz"),
                ("depth", "Modulation depth (0.0 to 1.0)"),
                ("lfo", "Modulate time-effect parameter with an inline LFO"),
            ] {
                items.push(CompletionItem {
                    label: label.to_string(),
                    kind: "parameter".to_string(),
                    detail: Some(detail.to_string()),
                });
            }
        }
        "param_target" => {
            for (label, detail) in [
                (
                    "lfo",
                    "Attach inline LFO modulation (e.g. .lfo(rate: 0.5.hz, depth: 600.hz))",
                ),
                (
                    "sweep",
                    "Schedule parameter sweep (e.g. .sweep(200.hz, 4.khz, 8.bars))",
                ),
                ("ramp", "Schedule linear parameter ramp"),
                ("fade_in", "Fade parameter in over duration"),
                ("fade_out", "Fade parameter out over duration"),
            ] {
                items.push(CompletionItem {
                    label: label.to_string(),
                    kind: "method".to_string(),
                    detail: Some(detail.to_string()),
                });
            }
        }
        _ => {
            let methods = [
                ("lpf", "Add low-pass filter (e.g. .lpf(1400hz, res: 0.3))"),
                ("hpf", "Add high-pass filter (e.g. .hpf(80hz))"),
                ("gain", "Set output gain level (e.g. .gain(-6db))"),
                ("reverb", "Add stereo reverb effect"),
                ("delay", "Add tempo-synced stereo delay effect"),
                ("chorus", "Add stereo chorus modulation"),
                ("comp", "Add dynamics compressor"),
                ("eq", "Add parametric equalizer"),
                ("drive", "Add overdrive saturation"),
                ("tape", "Add analog tape warmth saturation"),
                ("duck", "Sidechain duck against trigger"),
                ("limiter", "Add peak limiter"),
                ("cutoff", "Modulate filter cutoff frequency"),
            ];
            for (label, detail) in methods {
                items.push(CompletionItem {
                    label: label.to_string(),
                    kind: "method".to_string(),
                    detail: Some(detail.to_string()),
                });
            }
            append_dynamic_chain_fx_methods(&mut items);
        }
    }
    items
}

pub(crate) fn get_enum_symbol_completions() -> Vec<CompletionItem> {
    let symbols = [
        // Scales
        ("#minor", "scale", "Natural minor (Aeolian) scale"),
        ("#major", "scale", "Major (Ionian) scale"),
        ("#phrygian", "scale", "Dark Phrygian techno mode"),
        ("#dorian", "scale", "Dorian minor scale with raised 6th"),
        ("#lydian", "scale", "Lydian bright mode with #4"),
        ("#mixolydian", "scale", "Mixolydian dominant scale"),
        ("#locrian", "scale", "Locrian diminished mode"),
        (
            "#harmonic_minor",
            "scale",
            "Harmonic minor scale with leading tone",
        ),
        ("#melodic_minor", "scale", "Melodic minor ascending scale"),
        (
            "#pentatonic_major",
            "scale",
            "5-note major pentatonic scale",
        ),
        (
            "#pentatonic_minor",
            "scale",
            "5-note minor pentatonic scale",
        ),
        ("#blues", "scale", "6-note blues scale with blue note"),
        // Kits
        (
            "#techno",
            "kit",
            "Punchy club drums + resonant acid line kit",
        ),
        (
            "#trap",
            "kit",
            "Booming sub + snappy snare + ratchet hats kit",
        ),
        (
            "#dnb",
            "kit",
            "Fast punch drums + reese bass + air shimmer kit",
        ),
        (
            "#house",
            "kit",
            "Club house kick + offbeat open hats + warm keys kit",
        ),
        (
            "#synthwave",
            "kit",
            "80s gated reverb snare + analog brass kit",
        ),
        (
            "#ambient",
            "kit",
            "Shimmer reverb + tape delay + soft felt pads kit",
        ),
        (
            "#cyber_electro",
            "kit",
            "Punchy electro drums + saw lead + stereo echo kit",
        ),
        (
            "#lofi",
            "kit",
            "Lo-fi hip-hop soft sampler drums + warm sub kit",
        ),
        ("#warehouse", "kit", "Dark warehouse techno kit alias"),
        ("#club_techno", "kit", "Club techno kit alias"),
        ("#peak_time", "kit", "Peak-time techno kit alias"),
        ("#sub_trap", "kit", "Sub-bass trap kit alias"),
        ("#hiphop_trap", "kit", "Hip-hop trap kit alias"),
        ("#jungle", "kit", "Drum & Bass jungle kit alias"),
        ("#drum_and_bass", "kit", "Drum & Bass kit alias"),
        ("#deep_house", "kit", "Deep house kit alias"),
        ("#retrowave", "kit", "Retrowave synth kit alias"),
        ("#cinematic", "kit", "Cinematic ambient kit alias"),
        ("#cyber", "kit", "Cyber electro kit alias"),
        ("#electro", "kit", "Electro kit alias"),
        ("#lofi_hiphop", "kit", "Lo-fi hip-hop kit alias"),
        ("#boombap", "kit", "Boom-bap kit alias"),
        ("#chillhop", "kit", "Chillhop kit alias"),
        // Drum Types
        ("#kick", "drum_type", "Bass drum / kick pad (MIDI 36)"),
        ("#snare", "drum_type", "Snare drum pad (MIDI 38)"),
        ("#clap", "drum_type", "Handclap pad (MIDI 39)"),
        ("#hat_closed", "drum_type", "Closed hi-hat pad (MIDI 42)"),
        ("#hats", "drum_type", "Closed hi-hat voice alias (MIDI 42)"),
        ("#hat_c", "drum_type", "Closed hi-hat shorthand (MIDI 42)"),
        ("#hat_open", "drum_type", "Open hi-hat pad (MIDI 46)"),
        ("#hats_o", "drum_type", "Open hi-hat voice alias (MIDI 46)"),
        ("#hat_o", "drum_type", "Open hi-hat shorthand (MIDI 46)"),
        ("#tom", "drum_type", "Tom pad (MIDI 41/43/45)"),
        ("#crash", "drum_type", "Crash cymbal pad (MIDI 49)"),
        ("#ride", "drum_type", "Ride cymbal pad (MIDI 51)"),
        ("#cowbell", "drum_type", "Cowbell percussion pad (MIDI 56)"),
        ("#perc", "drum_type", "Auxiliary percussion pad (MIDI 41)"),
        ("#rim", "drum_type", "Rimshot percussion pad (MIDI 41)"),
        ("#shaker", "drum_type", "Shaker percussion pad (MIDI 42)"),
        // Waveforms
        (
            "#saw",
            "waveform",
            "Sawtooth waveform (rich in all harmonics)",
        ),
        ("#sine", "waveform", "Pure sine waveform (fundamental only)"),
        (
            "#square",
            "waveform",
            "Square / pulse waveform (odd harmonics)",
        ),
        (
            "#triangle",
            "waveform",
            "Triangle waveform (mellow odd harmonics)",
        ),
        ("#pulse", "waveform", "Narrow pulse waveform"),
        ("#noise", "waveform", "White noise source"),
        // Curves
        ("#lin", "curve", "Linear interpolation curve"),
        ("#exp", "curve", "Exponential curve (natural musical decay)"),
        ("#smooth", "curve", "S-curve smooth cosine interpolation"),
        ("#step", "curve", "Instant step change"),
        // Sections
        ("#intro", "section", "Introduction section"),
        ("#verse", "section", "Verse section"),
        ("#chorus", "section", "Chorus / main theme section"),
        ("#drop", "section", "Energy drop / climax section"),
        ("#bridge", "section", "Bridge transition section"),
        ("#breakdown", "section", "Atmospheric breakdown section"),
        ("#build", "section", "Tension build-up section"),
        ("#outro", "section", "Outro / resolution section"),
        // Transitions
        (
            "#riser",
            "transition",
            "Pitch and noise riser sweep into drop",
        ),
        (
            "#wash_out",
            "transition",
            "High-pass and reverb wash-out transition",
        ),
        ("#snare_roll", "transition", "Accelerating snare roll build"),
        (
            "#filter_sweep",
            "transition",
            "Resonant low-pass filter sweep",
        ),
        (
            "#tape_stop",
            "transition",
            "Spin-down vinyl / tape stop brake",
        ),
        ("#noise_sweep", "transition", "White noise sweep swoosh"),
        (
            "#drop_gap",
            "transition",
            "Dramatic silence gap before drop",
        ),
        ("#crossfade", "transition", "Smooth energy crossfade"),
    ];

    let mut items: Vec<CompletionItem> = symbols
        .into_iter()
        .map(|(label, kind, detail)| CompletionItem {
            label: label.to_string(),
            kind: kind.to_string(),
            detail: Some(detail.to_string()),
        })
        .collect();
    append_dynamic_enum_symbol_completions(&mut items);
    items
}

pub(crate) fn get_velocity_completions() -> Vec<CompletionItem> {
    let velocities = [
        ("@1", "Accented hit (velocity 1.0)"),
        ("@2", "Ghost hit (velocity 0.35)"),
        ("@0.8", "Default normal hit (velocity 0.8)"),
        ("@1.0", "Full maximum velocity (1.0)"),
        ("@0.9", "High velocity (0.9)"),
        ("@0.7", "Medium-high velocity (0.7)"),
        ("@0.5", "Half velocity (0.5)"),
        ("@0.35", "Ghost note velocity (0.35)"),
        ("@100%", "100% velocity"),
        ("@80%", "80% velocity"),
        ("@50%", "50% velocity"),
        ("@35%", "35% ghost velocity"),
    ];
    velocities
        .into_iter()
        .map(|(l, d)| CompletionItem {
            label: l.to_string(),
            kind: "velocity".to_string(),
            detail: Some(d.to_string()),
        })
        .collect()
}

pub(crate) fn get_colon_completions() -> Vec<CompletionItem> {
    let colons = [
        // Conditions (SPEC.md §5.2 ?cond)
        (
            "?1st",
            "condition",
            "Conditional step: trigger only on the 1st repetition",
        ),
        (
            "?2nd",
            "condition",
            "Conditional step: trigger on the 2nd repetition",
        ),
        (
            "?3rd",
            "condition",
            "Conditional step: trigger on the 3rd repetition",
        ),
        (
            "?4th",
            "condition",
            "Conditional step: trigger on the 4th repetition",
        ),
        (
            "?last",
            "condition",
            "Conditional step: trigger on the last repetition",
        ),
        (
            "?not_1st",
            "condition",
            "Conditional step: trigger on all repetitions except 1st",
        ),
        (
            "?odd",
            "condition",
            "Conditional step: trigger on odd repetitions (1, 3, 5, ...)",
        ),
        (
            "?even",
            "condition",
            "Conditional step: trigger on even repetitions (2, 4, 6, ...)",
        ),
        (
            "?fill",
            "condition",
            "Conditional step: trigger during fill repetitions (every 4th)",
        ),
        (
            "?2of4",
            "condition",
            "Conditional step: trigger on bar/loop 2 of every 4",
        ),
        // Durations
        (":1/16", "duration", "Sixteenth note duration (0.25 beats)"),
        (":1/8", "duration", "Eighth note duration (0.5 beats)"),
        (":1/4", "duration", "Quarter note duration (1.0 beat)"),
        (":1/2", "duration", "Half note duration (2.0 beats)"),
        (":1", "duration", "1 beat duration"),
        (":2", "duration", "2 beats duration"),
        (":4", "duration", "4 beats (1 bar) duration"),
        (":1.bar", "duration", "1 full bar duration (4 beats)"),
        (":2.bars", "duration", "2 full bars duration (8 beats)"),
        (":4.bars", "duration", "4 full bars duration (16 beats)"),
        (":250.ms", "duration", "250 milliseconds duration"),
        (":100.ms", "duration", "100 milliseconds duration"),
        (":50.ms", "duration", "50 milliseconds duration"),
        (":3t", "duration", "Triplet division (3 in the space of 2)"),
        // Named parameter prefixes
        ("dur:", "parameter", "Step or loop duration parameter"),
        ("step:", "parameter", "Step subdivision interval"),
        ("gain:", "parameter", "Output gain level"),
        ("cutoff:", "parameter", "Filter cutoff frequency"),
        ("res:", "parameter", "Filter resonance amount"),
        ("decay:", "parameter", "Envelope decay time"),
        ("attack:", "parameter", "Envelope attack time"),
        ("release:", "parameter", "Envelope release time"),
        ("mix:", "parameter", "Wet/dry effect mix balance"),
        ("room:", "parameter", "Reverb room size"),
        ("time:", "parameter", "Delay time in beats or ms"),
        ("feedback:", "parameter", "Delay feedback regeneration"),
        ("drive:", "parameter", "Saturation overdrive level"),
        ("pan:", "parameter", "Stereo pan position"),
        ("width:", "parameter", "Stereo width enhancement"),
        ("root:", "parameter", "Global root note pitch"),
        ("scale:", "parameter", "Global scale mode"),
        ("bpm:", "parameter", "Song tempo in BPM"),
        ("kit:", "parameter", "Genre production kit"),
    ];

    let mut items: Vec<CompletionItem> = colons
        .into_iter()
        .map(|(l, k, d)| CompletionItem {
            label: l.to_string(),
            kind: k.to_string(),
            detail: Some(d.to_string()),
        })
        .collect();
    append_dynamic_colon_param_completions(&mut items);
    items
}

pub(crate) mod brackets_and_scales;
pub(crate) mod catalog;
mod context_scope;
pub(crate) mod hover_and_tokens;
pub mod sanitize;
pub(crate) mod stdlib_items;
mod value_position;

pub use self::{
    brackets_and_scales::*, catalog::*, hover_and_tokens::*, sanitize::*, stdlib_items::*,
};
