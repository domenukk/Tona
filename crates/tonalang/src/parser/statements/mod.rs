//! Parser for statements and `song { }` timeline arrangement blocks (`SPEC.md` §13).

extern crate alloc;

use alloc::{
    format,
    string::{String, ToString},
    vec::Vec,
};

use hashbrown::HashMap;

use crate::{
    ast::{
        Expression, FollowTarget, LiveBlock, LiveRow, MixBlock, MixProp, MixRow, MixSend,
        SongAutomationLaneRow, SongAutomationPoint, SongAutomationValue, SongBlock,
        SongClipContent, SongClipProp, SongClipPropEntry, SongDuration, SongLoopRow, SongMarkerRow,
        SongRestRow, SongRow, SongSectionRow, SongTimeOffset, SongTimePos, SongTrackRow,
    },
    lexer::constants::{KW_ARRANGEMENT, KW_IMPORT, KW_LIVE, KW_PERFORM},
    parser::{CallArguments, Parser, UnwoundFxCall},
    types::{
        Diagnostic, DiagnosticCode, SourceLocation, Statement, TokenType,
        constants::{SEVERITY_ERROR, SEVERITY_WARNING},
    },
};

pub(super) type ClipPropsOutput = (
    Vec<SongClipPropEntry>,
    Option<SongDuration>,
    Option<SongDuration>,
);
pub(super) type AutomationValueOutput =
    (SongAutomationValue, Option<String>, Option<(usize, usize)>);

impl Parser {
    /// Returns true if the next tokens introduce a `mix { ... }` block (SPEC.md §10).
    #[must_use]
    pub(crate) fn is_mix_block_start(&self) -> bool {
        if self.is_at_end() {
            return false;
        }
        let tok = self.peek();
        tok.value.eq_ignore_ascii_case("mix") && self.peek_ahead(1).token_type == TokenType::LBrace
    }

    /// Parses an authoritative `mix { ... }` mixer block (`SPEC.md` §10).
    pub(crate) fn parse_mix_block(&mut self) -> Result<Statement, String> {
        let kw_tok = self.advance();
        let (block_start_loc, start_offset) = (kw_tok.start.clone(), kw_tok.start.offset);
        self.consume(&TokenType::LBrace, "Expected '{' after 'mix'")?;
        let mut rows = Vec::new();
        while !self.check(&TokenType::RBrace) && !self.is_at_end() {
            while self.match_token(&[TokenType::Semicolon]) {}
            if self.check(&TokenType::RBrace) || self.is_at_end() {
                break;
            }
            rows.push(self.parse_mix_row()?);
        }
        let rbrace = self.consume(&TokenType::RBrace, "Expected '}' to close mix block")?;
        Ok(Statement::Mix(MixBlock::new(
            rows,
            block_start_loc,
            Some((start_offset, rbrace.end.offset)),
        )))
    }

    fn emit_solo_in_mix_diag(&mut self) {
        let solo_tok = self.advance();
        let msg = "'solo' is not allowed inside 'mix { }'; solo is live session/audition state and must not be saved in mix blocks (SPEC.md §10).";
        let mut d = Diagnostic::new(
            msg,
            solo_tok.start.line,
            solo_tok.start.column,
            SEVERITY_ERROR,
        )
        .with_code(DiagnosticCode::SoloInMixBlock);
        d.help = Some("solo state is session-only; remove 'solo' from mix { }".into());
        self.diagnostics.push(d);
    }

    /// Parses a single row inside a `mix { }` block.
    fn parse_mix_row(&mut self) -> Result<MixRow, String> {
        while !self.is_at_end() && self.peek().value.eq_ignore_ascii_case("solo") {
            let solo_line = self.peek().start.line;
            self.emit_solo_in_mix_diag();
            if self.is_at_end()
                || self.check(&TokenType::RBrace)
                || self.peek().start.line != solo_line
            {
                let prev = self.previous();
                return Ok(MixRow {
                    target: String::new(),
                    gain_db: None,
                    gain_span: None,
                    props: Vec::new(),
                    loc: prev.start,
                    span: None,
                });
            }
        }

        let target_tok =
            self.consume_identifier_like("Expected track, bus, or master identifier in mix block")?;
        let (mut target, row_line, row_start_offset, loc) = (
            target_tok.value.to_string(),
            target_tok.start.line,
            target_tok.start.offset,
            target_tok.start,
        );
        while !self.is_at_end() && self.peek().start.line == row_line && self.check(&TokenType::Dot)
        {
            let _dot = self.advance();
            let voice_tok = self
                .consume_identifier_like("Expected scoped kit voice name after '.' in mix block")?;
            target.push('.');
            target.push_str(&voice_tok.value);
        }
        if !self.is_at_end() && self.peek().start.line == row_line {
            self.match_token(&[TokenType::Colon]);
        }

        let (mut gain_db, mut gain_span, mut props) = (None, None, Vec::new());

        if !self.is_at_end()
            && self.peek().start.line == row_line
            && !self.check(&TokenType::RBrace)
            && !self.check(&TokenType::Semicolon)
        {
            let is_gain = self.check(&TokenType::Minus)
                || self.check(&TokenType::Plus)
                || (self.check(&TokenType::Number)
                    && self.peek_ahead(1).token_type != TokenType::Colon);
            if is_gain {
                let start_gain_offset = self.peek().start.offset;
                let (db, end_gain_offset) = self.parse_gain_db_value()?;
                gain_db = Some(db);
                gain_span = Some((start_gain_offset, end_gain_offset));
            }
        }

        while !self.is_at_end()
            && self.peek().start.line == row_line
            && !self.check(&TokenType::RBrace)
            && !self.check(&TokenType::Semicolon)
        {
            let tok = self.peek();
            if tok.value.eq_ignore_ascii_case("solo") {
                self.emit_solo_in_mix_diag();
                if !self.is_at_end()
                    && self.peek().start.line == row_line
                    && self.match_token(&[TokenType::Colon])
                    && !self.is_at_end()
                    && self.peek().start.line == row_line
                    && !self.check(&TokenType::RBrace)
                {
                    self.advance();
                }
                continue;
            }

            // 2. `mute` keyword
            if tok.value.eq_ignore_ascii_case("mute")
                && self.peek_ahead(1).token_type != TokenType::Colon
            {
                let mute_tok = self.advance();
                props.push(MixProp::Mute {
                    span: Some((mute_tok.start.offset, mute_tok.end.offset)),
                });
                continue;
            }

            // 3. `pan: <expr>` or `pan <expr>` (-1.0..=1.0)
            if tok.value.eq_ignore_ascii_case("pan")
                && matches!(
                    self.peek_ahead(1).token_type,
                    TokenType::Colon | TokenType::Minus | TokenType::Plus | TokenType::Number
                )
            {
                let pan_tok = self.advance();
                self.match_token(&[TokenType::Colon]);
                let sign = if self.match_token(&[TokenType::Minus]) {
                    -1.0
                } else {
                    self.match_token(&[TokenType::Plus]);
                    1.0
                };
                let num_tok = self.consume(
                    &TokenType::Number,
                    "Expected number between -1.0 and 1.0 for pan",
                )?;
                let raw_val = num_tok
                    .num_value
                    .unwrap_or_else(|| num_tok.value.parse::<f64>().unwrap_or(0.0));
                let pan_val = sign * raw_val;
                if !(-1.0..=1.0).contains(&pan_val) {
                    return Err(format!(
                        "pan value must be in range -1.0..1.0, got {pan_val} at line {}, col {}",
                        pan_tok.start.line, pan_tok.start.column
                    ));
                }
                props.push(MixProp::Pan {
                    value: pan_val,
                    span: Some((pan_tok.start.offset, num_tok.end.offset)),
                });
                continue;
            }

            // 4. `color: #tag`
            if tok.value.eq_ignore_ascii_case("color")
                && self.peek_ahead(1).token_type == TokenType::Colon
            {
                let col_tok = self.advance();
                self.consume(&TokenType::Colon, "Expected ':' after 'color'")?;
                let val_tok = self.advance();
                let tag = val_tok.value.trim_start_matches('#').to_string();
                props.push(MixProp::Color {
                    tag,
                    span: Some((col_tok.start.offset, val_tok.end.offset)),
                });
                continue;
            }

            // 5. Return bus send: `<ident>: <gain_expr>` (e.g. `space: -10.db`)
            if self.is_identifier_like() && self.peek_ahead(1).token_type == TokenType::Colon {
                let bus_tok = self.advance();
                let bus = bus_tok.value.to_string();
                self.consume(&TokenType::Colon, "Expected ':' after return bus name")?;
                let (send_db, send_end) = self.parse_gain_db_value()?;
                props.push(MixProp::Send(MixSend {
                    bus,
                    gain_db: send_db,
                    span: Some((bus_tok.start.offset, send_end)),
                }));
                continue;
            }

            return Err(format!(
                "Unexpected token in mix row: '{}' at line {}, col {}",
                self.peek().value,
                self.peek().start.line,
                self.peek().start.column
            ));
        }

        let row_end_offset = self.previous().end.offset;
        Ok(MixRow {
            target,
            gain_db,
            gain_span,
            props,
            loc,
            span: Some((row_start_offset, row_end_offset)),
        })
    }

    /// Returns true if the next tokens introduce a `live { ... }` or `perform { ... }` block (`SPEC.md` §16.1).
    #[must_use]
    pub(crate) fn is_live_block_start(&self) -> bool {
        if self.is_at_end() {
            return false;
        }
        let tok = self.peek();
        (tok.value.eq_ignore_ascii_case("live")
            || tok.value.eq_ignore_ascii_case("perform")
            || tok.value.eq_ignore_ascii_case(KW_LIVE)
            || tok.value.eq_ignore_ascii_case(KW_PERFORM))
            && self.peek_ahead(1).token_type == TokenType::LBrace
    }

    /// Parses an authoritative `live { ... }` live performance block (or deprecated alias `perform { ... }`).
    pub(crate) fn parse_live_block(&mut self) -> Result<Statement, String> {
        let kw_tok = self.advance();
        let (block_start_loc, start_offset) = (kw_tok.start.clone(), kw_tok.start.offset);
        let is_legacy = kw_tok.value.eq_ignore_ascii_case("perform")
            || kw_tok.value.eq_ignore_ascii_case(KW_PERFORM);
        if is_legacy {
            let mut d = Diagnostic::new(
                "RemovedSpelling: 'perform { }' is removed per SPEC.md Appendix B; use 'live { }' instead.",
                kw_tok.start.line,
                kw_tok.start.column,
                crate::types::constants::SEVERITY_ERROR,
            )
            .with_code(crate::types::DiagnosticCode::RemovedSpelling);
            d.help = Some("use 'live { }'".into());
            d.suggestion = Some("live".into());
            self.diagnostics.push(d);
        }
        self.consume(&TokenType::LBrace, "Expected '{' after live/perform block")?;
        let (mut launch_quantization, mut rows) = (None, Vec::new());
        while !self.check(&TokenType::RBrace) && !self.is_at_end() {
            while self.match_token(&[TokenType::Semicolon]) {}
            if self.check(&TokenType::RBrace) || self.is_at_end() {
                break;
            }
            if self.check(&TokenType::Ident)
                && self.peek().value.eq_ignore_ascii_case("launch")
                && self.peek_ahead(1).token_type == TokenType::Colon
            {
                self.advance();
                self.consume(&TokenType::Colon, "Expected ':' after 'launch'")?;
                launch_quantization = Some(self.parse_song_duration()?);
                while self.match_token(&[TokenType::Semicolon]) {}
                continue;
            }
            rows.push(self.parse_live_row()?);
            while self.match_token(&[TokenType::Semicolon]) {}
        }
        let end_tok = self.consume(&TokenType::RBrace, "Expected '}' after live block")?;
        Ok(Statement::Live(LiveBlock::new(
            launch_quantization,
            rows,
            is_legacy,
            block_start_loc,
            Some((start_offset, end_tok.end.offset)),
        )))
    }

    fn parse_live_row(&mut self) -> Result<LiveRow, String> {
        let tag_tok = if self.check(&TokenType::SymbolTag) || self.check(&TokenType::Ident) {
            self.advance()
        } else {
            return Err(format!(
                "Expected section tag (e.g. #intro) in live block at line {}, col {}",
                self.peek().start.line,
                self.peek().start.column,
            ));
        };

        let start_offset = tag_tok.start.offset;
        let loc = tag_tok.start.clone();
        let section = tag_tok
            .value
            .strip_prefix('#')
            .unwrap_or(&tag_tok.value)
            .to_string();

        let mut repeats = 1u32;
        let line = tag_tok.start.line;

        // Check for `xN` repeat suffix on the same line
        if !self.is_at_end()
            && self.peek().start.line == line
            && self.check(&TokenType::Ident)
            && (self.peek().value.starts_with('x') || self.peek().value.starts_with('X'))
        {
            if self.peek().value.len() > 1 {
                let next_repeats = match self.peek().value[1..].parse::<u32>() {
                    Ok(n) => Some(n),
                    Err(err) => {
                        tracing::trace!(token = %self.peek().value, error = %err, "Identifier starting with x is not a repeat suffix");
                        None
                    }
                };
                if let Some(n) = next_repeats {
                    self.advance();
                    repeats = n;
                }
            } else if self.peek_ahead(1).token_type == TokenType::Number {
                self.advance(); // consume `x`
                let num_tok = self.advance();
                match num_tok.value.parse::<u32>() {
                    Ok(n) => repeats = n,
                    Err(err) => {
                        tracing::debug!(raw = %num_tok.value, error = %err, "Invalid live repeat count");
                    }
                }
            }
        }

        // Consume `then`
        let then_tok = self.advance();
        if !then_tok.value.eq_ignore_ascii_case("then") {
            return Err(format!(
                "Expected 'then' after section in live block at line {}, col {} (got '{}')",
                then_tok.start.line, then_tok.start.column, then_tok.value,
            ));
        }

        // Target: SectionTag | "next" | "stop" | "back"
        let target_tok = self.advance();
        let end_offset = target_tok.end.offset;
        let then = if target_tok.token_type == TokenType::SymbolTag {
            let clean = target_tok
                .value
                .strip_prefix('#')
                .unwrap_or(&target_tok.value)
                .to_string();
            FollowTarget::Section(clean)
        } else if target_tok.value.eq_ignore_ascii_case("next") {
            FollowTarget::Next
        } else if target_tok.value.eq_ignore_ascii_case("stop") {
            FollowTarget::Stop
        } else if target_tok.value.eq_ignore_ascii_case("back") {
            FollowTarget::Back
        } else {
            let clean = target_tok
                .value
                .strip_prefix('#')
                .unwrap_or(&target_tok.value)
                .to_string();
            FollowTarget::Section(clean)
        };

        Ok(LiveRow::new(
            section,
            repeats,
            then,
            loc,
            Some((start_offset, end_offset)),
        ))
    }

    /// Returns true if the next tokens introduce a `song { ... }` or legacy `arrangement { ... }` block.
    #[must_use]
    pub(crate) fn is_song_block_start(&self) -> bool {
        if self.is_at_end() {
            return false;
        }
        let tok = self.peek();
        (tok.value.eq_ignore_ascii_case("song")
            || tok.value.eq_ignore_ascii_case(KW_ARRANGEMENT)
            || tok.token_type == TokenType::Section)
            && self.peek_ahead(1).token_type == TokenType::LBrace
    }

    /// Parses an authoritative `song { ... }` block (or deprecated alias `arrangement { ... }`).
    pub(crate) fn parse_song_block(&mut self) -> Result<Statement, String> {
        let kw_tok = self.advance(); // consume `song` or `arrangement`
        let block_start_loc = kw_tok.start.clone();
        let start_offset = kw_tok.start.offset;

        if kw_tok.value.eq_ignore_ascii_case(KW_ARRANGEMENT) {
            let mut d = Diagnostic::new(
                "RemovedSpelling: 'arrangement { }' is removed per SPEC.md Appendix B; use 'song { }' instead.",
                kw_tok.start.line,
                kw_tok.start.column,
                crate::types::constants::SEVERITY_ERROR,
            )
            .with_code(crate::types::DiagnosticCode::RemovedSpelling);
            d.help = Some("use 'song { }'".into());
            d.suggestion = Some("song".into());
            self.diagnostics.push(d);
        }

        self.consume(&TokenType::LBrace, "Expected '{' after 'song'")?;

        let mut rows = Vec::new();

        while !self.check(&TokenType::RBrace) && !self.is_at_end() {
            // Skip any semicolons
            while self.match_token(&[TokenType::Semicolon]) {}

            if self.check(&TokenType::RBrace) || self.is_at_end() {
                break;
            }

            let row = self.parse_song_row()?;
            rows.push(row);
        }

        let rbrace = self.consume(&TokenType::RBrace, "Expected '}' to close song block")?;
        let end_offset = rbrace.end.offset;

        let block = SongBlock::new(rows, block_start_loc, Some((start_offset, end_offset)));
        Ok(Statement::Song(block))
    }

    /// Parses a single row inside a `song { }` block.
    fn parse_song_row(&mut self) -> Result<SongRow, String> {
        let tok = self.peek();

        // 1. Marker or entry row: `marker <pos> "Label"` or `entry <pos>`
        if tok.value.eq_ignore_ascii_case("marker") || tok.value.eq_ignore_ascii_case("entry") {
            return self.parse_song_marker_row();
        }

        // 2. Loop row: `loop <start>..<end> [off]`
        if tok.token_type == TokenType::Loop
            || (tok.token_type == TokenType::Ident && tok.value.eq_ignore_ascii_case("loop"))
        {
            return self.parse_song_loop_row();
        }

        // 3. Section row with position: e.g. `49 #chorus` or `1..5 #chorus`
        if tok.token_type == TokenType::Number {
            return self.parse_song_positioned_section_row();
        }

        // 4. Section row without position: e.g. `#intro`, `#verse x2`, `#break dur: 4.bars`
        if tok.token_type == TokenType::SymbolTag {
            return self.parse_song_section_row(None);
        }

        // 5. Track row, rest row, or automation lane starting with identifier/target path
        if self.is_identifier_like() || tok.token_type == TokenType::Bpm {
            return self.parse_song_track_rest_or_lane_row();
        }

        let bad_tok = self.peek();
        Err(format!(
            "Unexpected token '{}' in song block at line {}, col {}",
            bad_tok.value, bad_tok.start.line, bad_tok.start.column
        ))
    }

    /// Parses `marker <pos> "Label"` or `entry <pos>`.
    fn parse_song_marker_row(&mut self) -> Result<SongRow, String> {
        let marker_tok = self.advance();
        let is_entry = marker_tok.value.eq_ignore_ascii_case("entry");
        let start_offset = marker_tok.start.offset;
        let loc = marker_tok.start;
        let pos = self.parse_song_time_pos()?;
        let label = if self.check(&TokenType::String) {
            self.advance().value.to_string()
        } else if is_entry {
            String::from("entry")
        } else {
            let peek_tok = self.peek();
            return Err(format!(
                "Expected string label for marker at line {}, col {} (got '{}')",
                peek_tok.start.line, peek_tok.start.column, peek_tok.value
            ));
        };
        let end_offset = self.previous().end.offset;
        Ok(SongRow::Marker(SongMarkerRow {
            pos,
            label,
            loc,
            span: Some((start_offset, end_offset)),
        }))
    }

    /// Parses `loop <start>..<end> [off]`.
    fn parse_song_loop_row(&mut self) -> Result<SongRow, String> {
        let loop_tok = self.advance();
        let start_offset = loop_tok.start.offset;
        let loc = loop_tok.start.clone();

        let start = self.parse_song_time_pos()?;
        self.consume(&TokenType::DotDot, "Expected '..' in loop range")?;
        let end = self.parse_song_time_pos()?;

        let enabled = if self.check(&TokenType::Ident)
            && self.peek().value.eq_ignore_ascii_case("off")
            && self.peek().start.line == loop_tok.start.line
        {
            self.advance();
            false
        } else {
            true
        };

        let end_offset = self.previous().end.offset;

        Ok(SongRow::Loop(SongLoopRow {
            start,
            end,
            enabled,
            loc,
            span: Some((start_offset, end_offset)),
        }))
    }

    /// Parses a section row starting with a numeric position: `49 #chorus [xN] [props]` or `1..5 #chorus`.
    fn parse_song_positioned_section_row(&mut self) -> Result<SongRow, String> {
        let pos = self.parse_song_time_pos()?;
        self.match_token(&[TokenType::Colon]);
        let range_end = if self.match_token(&[TokenType::DotDot]) {
            Some(self.parse_song_time_pos()?)
        } else {
            None
        };
        let mut row = self.parse_song_section_row(Some(pos.clone()))?;
        if let (Some(end_pos), SongRow::Section(sec)) = (range_end, &mut row)
            && sec.dur.is_none()
        {
            let dur_bars = ((end_pos.to_beats(4.0) - pos.to_beats(4.0)) / 4.0).max(0.25);
            sec.dur = Some(SongDuration::new(dur_bars, String::from("bars")));
        }
        Ok(row)
    }

    /// Parses a section row: `[pos] #section [xN] [dur: D] [morph: D]`.
    fn parse_song_section_row(&mut self, pos: Option<SongTimePos>) -> Result<SongRow, String> {
        let tag_tok = self.consume(&TokenType::SymbolTag, "Expected section tag (e.g. #intro)")?;
        let start_offset = pos
            .as_ref()
            .and_then(|p| p.span.map(|s| s.0))
            .unwrap_or(tag_tok.start.offset);
        let loc = pos.as_ref().map_or_else(
            || tag_tok.start.clone(),
            |_| SourceLocation {
                line: tag_tok.start.line,
                column: tag_tok.start.column,
                offset: start_offset,
            },
        );
        let section_name = tag_tok
            .value
            .strip_prefix('#')
            .unwrap_or(&tag_tok.value)
            .to_string();
        let (mut repeats, line) = (1u32, tag_tok.start.line);

        if !self.is_at_end()
            && self.peek().start.line == line
            && self.check(&TokenType::Ident)
            && (self.peek().value.starts_with('x') || self.peek().value.starts_with('X'))
            && let Ok(n) = self.peek().value[1..].parse::<u32>()
        {
            self.advance();
            repeats = n;
        }

        let (props, dur, morph) = self.parse_clip_properties(line)?;
        let end_offset = self.previous().end.offset;
        Ok(SongRow::Section(SongSectionRow {
            pos,
            section_name,
            repeats,
            dur,
            morph,
            props,
            loc,
            span: Some((start_offset, end_offset)),
        }))
    }

    /// Parses either a track row, a rest row, or an automation lane row.
    fn parse_song_track_rest_or_lane_row(&mut self) -> Result<SongRow, String> {
        let first_tok = self.advance();
        let (line, start_offset, loc) = (
            first_tok.start.line,
            first_tok.start.offset,
            first_tok.start.clone(),
        );
        let mut target = first_tok.value.to_string();
        while self.check(&TokenType::Dot) && self.peek().start.line == line {
            self.advance();
            let seg = self.advance();
            target.push('.');
            target.push_str(&seg.value);
        }
        let pos = self.parse_song_time_pos()?;
        if self.check(&TokenType::Colon) && self.peek().start.line == line {
            return self.parse_song_automation_lane_rest_of_row(target, pos, loc, start_offset);
        }
        self.parse_song_track_or_rest_row(target, pos, loc, start_offset, line)
    }

    /// Returns `true` when the remaining tokens on `start_line` form a 2-value ramp tail (`<from> -> <to> ...`).
    #[must_use]
    pub(crate) fn has_same_line_ramp_ahead(&self, start_line: usize) -> bool {
        if self.is_at_end() || self.peek().start.line != start_line {
            return false;
        }
        if matches!(
            self.peek().token_type,
            TokenType::Semicolon
                | TokenType::LBrace
                | TokenType::RBrace
                | TokenType::Pipe
                | TokenType::PipeRev
                | TokenType::SumPipe
                | TokenType::Arrow
                | TokenType::Assign
                | TokenType::Colon
        ) {
            return false;
        }
        let mut idx = 0usize;
        let mut nest = 0usize;
        while let Some(tok) = self.tokens.get(self.current + idx) {
            if tok.start.line != start_line {
                break;
            }
            match tok.token_type {
                TokenType::LParen | TokenType::LBracket => nest += 1,
                TokenType::RParen | TokenType::RBracket => {
                    if nest == 0 {
                        break;
                    }
                    nest -= 1;
                }
                TokenType::LBrace | TokenType::RBrace | TokenType::Semicolon | TokenType::Eof
                    if nest == 0 =>
                {
                    break;
                }
                TokenType::Arrow if nest == 0 => return idx > 0,
                _ => {}
            }
            idx += 1;
        }
        false
    }

    /// Parses same-line positional and named arguments for paren-less method calls and bare `track [pattern]` statements.
    pub(crate) fn parse_same_line_trailing_args(
        &mut self,
        start_line: usize,
    ) -> Result<CallArguments, String> {
        self.call_depth += 1;
        let res = (|| -> Result<CallArguments, String> {
            let mut trailing_args = Vec::new();
            let mut trailing_named = HashMap::new();
            let mut cur_line = start_line;
            while !self.is_at_end()
                && self.peek().start.line == cur_line
                && !matches!(
                    self.peek().token_type,
                    TokenType::Semicolon
                        | TokenType::RBrace
                        | TokenType::Pipe
                        | TokenType::PipeRev
                        | TokenType::SumPipe
                        | TokenType::Assign
                )
            {
                self.match_token(&[TokenType::Comma]);
                if self.check(&TokenType::LParen)
                    && self.peek_ahead(2).token_type == TokenType::Colon
                {
                    let (p_args, p_named) = self.parse_call_arguments()?;
                    trailing_args.extend(p_args);
                    if let Some(na) = p_named {
                        trailing_named.extend(na);
                    }
                } else if self.is_identifier_like()
                    && self.peek_ahead(1).token_type == TokenType::Colon
                {
                    let k = self.advance().value;
                    self.consume(&TokenType::Colon, "Expected ':' after named argument")?;
                    let v = self.parse_expression()?;
                    trailing_named.insert(k.to_string(), v);
                } else {
                    trailing_args.push(self.parse_expression()?);
                }
                cur_line = self.previous().end.line;
            }
            let named_opt = if trailing_named.is_empty() {
                None
            } else {
                Some(trailing_named)
            };
            Ok((trailing_args, named_opt))
        })();
        self.call_depth -= 1;
        res
    }

    /// Unwinds trailing node-level FX / dynamics method calls (e.g. `.ladder(800.hz)`, `.tape(0.3)`, `.nudge(15.ms)`)
    /// from the outer end of a paren-less pattern argument so they apply to the instrument node rather than the array.
    pub(crate) fn unwind_node_fx_from_pattern_arg(
        arg: &mut Expression,
        unwound: &mut Vec<UnwoundFxCall>,
    ) {
        let mut stack = Vec::new();
        while let Expression::MethodCall {
            object,
            method,
            args,
            named_args,
            loc,
        } = arg
        {
            if is_pattern_array_transform_method(method) {
                break;
            }
            let m_clone = method.clone();
            let a_clone = args.clone();
            let na_clone = named_args.clone();
            let l_clone = loc.clone();
            let inner = (**object).clone();
            *arg = inner;
            stack.push((m_clone, a_clone, na_clone, l_clone));
        }
        stack.reverse();
        unwound.extend(stack);
    }
}

/// Returns `true` if `method` is a pattern/array transformation method (SPEC §0.5 & §4)
/// rather than a DSP node effect or track performance method.
fn is_pattern_array_transform_method(method: &str) -> bool {
    matches!(
        method.to_ascii_lowercase().as_str(),
        "fast"
            | "slow"
            | "speed"
            | "repeat"
            | "rep"
            | "times"
            | "reverse"
            | "rev"
            | "retrograde"
            | "rotate"
            | "every"
            | "mask"
            | "filter"
            | "map"
            | "map_velocity"
            | "interleave"
            | "append"
            | "stack"
            | "slice"
            | "slice_range"
            | "take"
            | "drop"
            | "quantize"
            | "swing"
            | "humanize"
            | "invert"
            | "inv"
            | "drop2"
            | "voice_lead"
            | "vel"
            | "vels"
            | "velocity"
            | "velocities"
            | "accent"
            | "accents"
            | "gate"
            | "gates"
            | "cutoff"
            | "cutoffs"
            | "cut"
            | "legato"
            | "staccato"
            | "palindrome"
            | "linger"
            | "drunk"
            | "mutate"
            | "transpose"
            | "octave"
            | "up"
            | "down"
            | "shuffle"
            | "sometimes"
            | "often"
            | "rarely"
            | "degrade"
            | "degrade_by"
            | "drop_rests"
            | "clamp"
            | "harmonize"
            | "strum"
            | "harp"
            | "comp"
            | "voicing"
            | "slop"
            | "intervals"
            | "jux"
            | "alternate"
            | "ratchet"
            | "phrase"
    )
}

mod song_rows;
