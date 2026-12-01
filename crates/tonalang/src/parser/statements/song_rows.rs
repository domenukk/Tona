//! Track rows, rest rows, automation lane rows, clip properties, and timeline position/duration
//! parsers for `song { }` arrangement blocks (`SPEC.md` §13).

use super::{
    AutomationValueOutput, ClipPropsOutput, Diagnostic, KW_IMPORT, Parser, SEVERITY_WARNING,
    SongAutomationLaneRow, SongAutomationPoint, SongAutomationValue, SongClipContent, SongClipProp,
    SongClipPropEntry, SongDuration, SongRestRow, SongRow, SongTimeOffset, SongTimePos,
    SongTrackRow, SourceLocation, String, ToString, TokenType, Vec, format,
};

impl Parser {
    /// Parses the remainder of an automation lane row after the first `<pos>:`.
    pub(super) fn parse_song_automation_lane_rest_of_row(
        &mut self,
        target: String,
        first_pos: SongTimePos,
        loc: SourceLocation,
        start_offset: usize,
    ) -> Result<SongRow, String> {
        let mut points = Vec::new();
        self.consume(
            &TokenType::Colon,
            "Expected ':' after position in automation lane",
        )?;
        let (val, curve, pt_span) =
            self.parse_automation_value_and_curve(first_pos.span.map_or(start_offset, |s| s.0))?;
        points.push(SongAutomationPoint {
            pos: first_pos,
            value: val,
            curve,
            span: pt_span,
        });

        while !self.is_at_end() && !self.check(&TokenType::RBrace) {
            if self.peek().token_type != TokenType::Number {
                break;
            }
            let mut la = 1;
            if self.peek_ahead(la).token_type == TokenType::Dot
                && self.peek_ahead(la + 1).token_type == TokenType::Number
            {
                la += 2;
            }
            if self.peek_ahead(la).token_type == TokenType::Plus
                && self.peek_ahead(la + 1).token_type == TokenType::Number
            {
                la += 2;
                if self.peek_ahead(la).token_type == TokenType::Dot {
                    la += 2;
                }
            }
            if self.peek_ahead(la).token_type != TokenType::Colon {
                break;
            }

            let pt_pos = self.parse_song_time_pos()?;
            let pt_start = pt_pos
                .span
                .map_or_else(|| self.peek().start.offset, |s| s.0);
            self.consume(
                &TokenType::Colon,
                "Expected ':' after position in automation lane",
            )?;
            let (pt_val, pt_curve, pt_span) = self.parse_automation_value_and_curve(pt_start)?;
            points.push(SongAutomationPoint {
                pos: pt_pos,
                value: pt_val,
                curve: pt_curve,
                span: pt_span,
            });
        }

        let end_offset = self.previous().end.offset;
        Ok(SongRow::Automation(SongAutomationLaneRow {
            target,
            points,
            loc,
            span: Some((start_offset, end_offset)),
        }))
    }

    /// Parses an automation point value and optional curve tag (e.g. `400hz`, `-16db`, `132 #step`, `0.3`).
    pub(super) fn parse_automation_value_and_curve(
        &mut self,
        pt_start: usize,
    ) -> Result<AutomationValueOutput, String> {
        let (sign_str, sign_mult, val_start) = if self.check(&TokenType::Minus) {
            let s = self.advance();
            ("-", -1.0, s.start.offset)
        } else if self.check(&TokenType::Plus) {
            let s = self.advance();
            ("+", 1.0, s.start.offset)
        } else {
            ("", 1.0, self.peek().start.offset)
        };
        let val_tok = self.advance();
        let mut val_end = val_tok.end.offset;
        let mut raw = format!("{sign_str}{}", val_tok.value);
        if let Some(ref u) = val_tok.unit {
            raw.push_str(u.as_str());
        }
        let mut num = val_tok
            .num_value
            .or_else(|| match val_tok.value.parse::<f64>() {
                Ok(n) if n.is_finite() => Some(n),
                Ok(_) => None,
                Err(err) => {
                    tracing::trace!(token = %val_tok.value, error = %err, "Song automation token is symbolic");
                    None
                }
            })
            .map(|n| n * sign_mult)
            .or_else(|| {
                val_tok
                    .value
                    .eq_ignore_ascii_case("inf")
                    .then_some(if sign_mult < 0.0 { -120.0 } else { 120.0 })
            });
        let mut unit = val_tok.unit.as_ref().map(|u| u.to_string());
        if let (Some(base_num), Some(u_str)) = (num, unit.as_deref())
            && u_str.eq_ignore_ascii_case("khz")
        {
            num = Some(base_num * 1000.0);
        }
        let mut fraction = None;

        if self.check(&TokenType::Dot) && self.peek().start.line == val_tok.start.line {
            self.advance();
            let u_tok = self.advance();
            if let Some(base_num) = num {
                self.emit_removed_dot_unit_tok(base_num, &u_tok);
            }
            let u_str = u_tok.value.to_string();
            raw.push('.');
            raw.push_str(&u_str);
            unit = Some(u_str.clone());
            val_end = u_tok.end.offset;
            if let Some(base_num) = num
                && u_str.eq_ignore_ascii_case("khz")
            {
                num = Some(base_num * 1000.0);
            }
        } else if self.check(&TokenType::Slash) && self.peek().start.line == val_tok.start.line {
            self.advance();
            let denom_tok =
                self.consume(&TokenType::Number, "Expected denominator in time signature")?;
            raw.push('/');
            raw.push_str(&denom_tok.value);
            val_end = denom_tok.end.offset;
            if let (Ok(num_val), Ok(den_val)) =
                (val_tok.value.parse::<u32>(), denom_tok.value.parse::<u32>())
            {
                fraction = Some((num_val, den_val));
            }
        }

        let (curve, pt_end) =
            if self.check(&TokenType::SymbolTag) && self.peek().start.line == val_tok.start.line {
                let curve_tok = self.advance();
                (Some(curve_tok.value.to_string()), curve_tok.end.offset)
            } else {
                (None, val_end)
            };

        let val = SongAutomationValue {
            raw,
            num,
            unit,
            fraction,
            span: Some((val_start, val_end)),
        };

        Ok((val, curve, Some((pt_start, pt_end))))
    }

    /// Parses a track clip row or rest row.
    pub(super) fn parse_song_track_or_rest_row(
        &mut self,
        track: String,
        pos: SongTimePos,
        loc: SourceLocation,
        start_offset: usize,
        line: usize,
    ) -> Result<SongRow, String> {
        let content_tok = self.advance();
        let content_val = content_tok.value.as_str();

        // 1. Rest row: `<track> <pos> _ [dur: D]`
        if content_val == "_" || content_val == "." {
            let (_props, dur, _) = self.parse_clip_properties(line)?;
            let end_offset = self.previous().end.offset;
            return Ok(SongRow::Rest(SongRestRow {
                track,
                pos,
                dur,
                loc,
                span: Some((start_offset, end_offset)),
            }));
        }

        // 2. Track clip row: `<track> <pos> content [props]`
        let content = if content_tok.token_type == TokenType::SymbolTag {
            SongClipContent::SectionRef(content_tok.value.to_string())
        } else if content_tok.token_type == TokenType::String {
            SongClipContent::AudioFile(content_tok.value.to_string())
        } else {
            SongClipContent::PatternOrFn(content_tok.value.to_string())
        };

        let (props, _, _) = self.parse_clip_properties(line)?;
        let end_offset = self.previous().end.offset;

        Ok(SongRow::Track(SongTrackRow {
            track,
            pos,
            content,
            props,
            loc,
            span: Some((start_offset, end_offset)),
        }))
    }

    /// Parses trailing clip properties on a row (`from:`, `dur:`, `loop:`, `gain:`, `fade_in:`, `fade_out:`, `mute`, etc.).
    pub(super) fn parse_clip_properties(&mut self, line: usize) -> Result<ClipPropsOutput, String> {
        let mut props = Vec::new();
        let mut explicit_dur = None;
        let mut explicit_morph = None;

        while !self.is_at_end() && !self.check(&TokenType::RBrace) && self.peek().start.line == line
        {
            let tok = self.peek();

            // Boolean flags: `mute`, `reverse`, `loop`
            if (tok.token_type == TokenType::Ident || tok.token_type == TokenType::Loop)
                && self.peek_ahead(1).token_type != TokenType::Colon
            {
                let prop_opt = if tok.value.eq_ignore_ascii_case("mute") {
                    Some(SongClipProp::Mute)
                } else if tok.value.eq_ignore_ascii_case("reverse") {
                    Some(SongClipProp::Reverse)
                } else if tok.value.eq_ignore_ascii_case("loop") {
                    Some(SongClipProp::Loop(SongDuration::new(
                        4.0,
                        String::from("bars"),
                    )))
                } else {
                    None
                };
                if let Some(prop) = prop_opt {
                    let b_tok = self.advance();
                    props.push(SongClipPropEntry {
                        prop,
                        span: Some((b_tok.start.offset, b_tok.end.offset)),
                    });
                    continue;
                }
            }

            // Positional duration: `4.bars`, `16.beats`
            if tok.token_type == TokenType::Number {
                let prop_start = tok.start.offset;
                let d = self.parse_song_duration()?;
                let prop_end = d.span.map_or_else(|| self.previous().end.offset, |s| s.1);
                explicit_dur = Some(d.clone());
                props.push(SongClipPropEntry {
                    prop: SongClipProp::Dur(d),
                    span: Some((prop_start, prop_end)),
                });
                continue;
            }

            // Named property: `<ident>:`
            if (self.is_identifier_like() || tok.token_type == TokenType::Bpm)
                && self.peek_ahead(1).token_type == TokenType::Colon
            {
                let key_tok = self.advance();
                let prop_start = key_tok.start.offset;
                self.advance(); // consume Colon

                let key = key_tok.value.to_ascii_lowercase();
                match key.as_str() {
                    "dur" => {
                        let d = self.parse_song_duration()?;
                        let prop_end = d.span.map_or_else(|| self.previous().end.offset, |s| s.1);
                        explicit_dur = Some(d.clone());
                        props.push(SongClipPropEntry {
                            prop: SongClipProp::Dur(d),
                            span: Some((prop_start, prop_end)),
                        });
                    }
                    "from" => {
                        let d = self.parse_song_duration()?;
                        let prop_end = d.span.map_or_else(|| self.previous().end.offset, |s| s.1);
                        props.push(SongClipPropEntry {
                            prop: SongClipProp::From(d),
                            span: Some((prop_start, prop_end)),
                        });
                    }
                    "loop" => {
                        let d = self.parse_song_duration()?;
                        let prop_end = d.span.map_or_else(|| self.previous().end.offset, |s| s.1);
                        props.push(SongClipPropEntry {
                            prop: SongClipProp::Loop(d),
                            span: Some((prop_start, prop_end)),
                        });
                    }
                    "morph" => {
                        let d = self.parse_song_duration()?;
                        let prop_end = d.span.map_or_else(|| self.previous().end.offset, |s| s.1);
                        explicit_morph = Some(d.clone());
                        props.push(SongClipPropEntry {
                            prop: SongClipProp::Morph(d),
                            span: Some((prop_start, prop_end)),
                        });
                    }
                    "gain" => {
                        let (db, prop_end) = self.parse_gain_db_value()?;
                        props.push(SongClipPropEntry {
                            prop: SongClipProp::GainDb(db),
                            span: Some((prop_start, prop_end)),
                        });
                    }
                    "fade_in" => {
                        let d = self.parse_song_duration()?;
                        let (curve, prop_end) = if self.check(&TokenType::SymbolTag)
                            && self.peek().start.line == line
                        {
                            let c_tok = self.advance();
                            (Some(c_tok.value.to_string()), c_tok.end.offset)
                        } else {
                            (
                                None,
                                d.span.map_or_else(|| self.previous().end.offset, |s| s.1),
                            )
                        };
                        props.push(SongClipPropEntry {
                            prop: SongClipProp::FadeIn { dur: d, curve },
                            span: Some((prop_start, prop_end)),
                        });
                    }
                    "fade_out" => {
                        let d = self.parse_song_duration()?;
                        let (curve, prop_end) = if self.check(&TokenType::SymbolTag)
                            && self.peek().start.line == line
                        {
                            let c_tok = self.advance();
                            (Some(c_tok.value.to_string()), c_tok.end.offset)
                        } else {
                            (
                                None,
                                d.span.map_or_else(|| self.previous().end.offset, |s| s.1),
                            )
                        };
                        props.push(SongClipPropEntry {
                            prop: SongClipProp::FadeOut { dur: d, curve },
                            span: Some((prop_start, prop_end)),
                        });
                    }
                    "name" => {
                        let s_tok =
                            self.consume(&TokenType::String, "Expected string for clip name")?;
                        props.push(SongClipPropEntry {
                            prop: SongClipProp::Name(s_tok.value.to_string()),
                            span: Some((prop_start, s_tok.end.offset)),
                        });
                    }
                    "color" => {
                        let c_tok = self.advance();
                        props.push(SongClipPropEntry {
                            prop: SongClipProp::Color(c_tok.value.to_string()),
                            span: Some((prop_start, c_tok.end.offset)),
                        });
                    }
                    "warp" => {
                        let w_tok = self.advance();
                        props.push(SongClipPropEntry {
                            prop: SongClipProp::Warp(w_tok.value.to_string()),
                            span: Some((prop_start, w_tok.end.offset)),
                        });
                    }
                    "bpm" => {
                        let b_tok = self.consume(&TokenType::Number, "Expected number for bpm")?;
                        let b_val = b_tok
                            .num_value
                            .unwrap_or_else(|| b_tok.value.parse::<f64>().unwrap_or(120.0));
                        props.push(SongClipPropEntry {
                            prop: SongClipProp::Bpm(b_val),
                            span: Some((prop_start, b_tok.end.offset)),
                        });
                    }
                    "pitch" => {
                        let mut pitch_str = String::new();
                        let sign_mult = if self.match_token(&[TokenType::Minus]) {
                            pitch_str.push('-');
                            -1.0
                        } else if self.match_token(&[TokenType::Plus]) {
                            pitch_str.push('+');
                            1.0
                        } else {
                            1.0
                        };
                        let num_or_note = self.advance();
                        pitch_str.push_str(&num_or_note.value);
                        if let Some(ref u) = num_or_note.unit {
                            pitch_str.push_str(u.as_str());
                        }
                        let p_end = if num_or_note.unit.is_none()
                            && self.check(&TokenType::Dot)
                            && self.peek().start.line == line
                        {
                            self.advance();
                            let u_tok = self.advance();
                            if let Some(n) = num_or_note.num_value {
                                self.emit_removed_dot_unit_tok(sign_mult * n, &u_tok);
                            }
                            pitch_str.push('.');
                            pitch_str.push_str(&u_tok.value);
                            u_tok.end.offset
                        } else {
                            num_or_note.end.offset
                        };
                        props.push(SongClipPropEntry {
                            prop: SongClipProp::Pitch(pitch_str),
                            span: Some((prop_start, p_end)),
                        });
                    }
                    other => {
                        let val_tok = self.advance();
                        props.push(SongClipPropEntry {
                            prop: SongClipProp::Custom {
                                key: other.to_string(),
                                val: val_tok.value.to_string(),
                            },
                            span: Some((prop_start, val_tok.end.offset)),
                        });
                    }
                }
                continue;
            }

            // If we encounter an unexpected token on the line, break so the outer loop handles it
            break;
        }

        Ok((props, explicit_dur, explicit_morph))
    }

    /// Parses a gain value in dB (e.g. `-2db`, `0db`, `-3`).
    pub(super) fn parse_gain_db_value(&mut self) -> Result<(f64, usize), String> {
        let sign = if self.match_token(&[TokenType::Minus]) {
            -1.0
        } else {
            self.match_token(&[TokenType::Plus]);
            1.0
        };

        let num_tok = self.consume(&TokenType::Number, "Expected number for gain in dB")?;
        let base_num = num_tok
            .num_value
            .unwrap_or_else(|| num_tok.value.parse::<f64>().unwrap_or(0.0));
        if let Some(ref unit_str) = num_tok.unit
            && !unit_str.eq_ignore_ascii_case("db")
        {
            return Err(format!(
                "Clip 'gain:' in 'song {{ }}' expects decibels ('db'), got unit '{unit_str}' at line {}, col {}",
                num_tok.start.line, num_tok.start.column
            ));
        }

        let end_offset = if self.check(&TokenType::Dot)
            && self.peek().start.line == num_tok.start.line
        {
            self.advance();
            let u_tok = self.advance();
            self.emit_removed_dot_unit_tok(sign * base_num, &u_tok);
            if !u_tok.value.eq_ignore_ascii_case("db") {
                return Err(format!(
                    "Clip 'gain:' in 'song {{ }}' expects decibels ('db'), got unit '{}' at line {}, col {}",
                    u_tok.value, u_tok.start.line, u_tok.start.column
                ));
            }
            u_tok.end.offset
        } else {
            num_tok.end.offset
        };

        Ok((sign * base_num, end_offset))
    }

    /// Strongly-typed parser for 1-based bar and bar.beat positions (`1`, `17`, `17.3`, `17 + 2beats`).
    pub(crate) fn parse_song_time_pos(&mut self) -> Result<SongTimePos, String> {
        let tok = self.peek();
        if tok.token_type != TokenType::Number {
            return Err(format!(
                "Expected numeric timeline position at line {}, col {} (got '{}')",
                tok.start.line, tok.start.column, tok.value
            ));
        }

        let num_tok = self.advance();
        let start_offset = num_tok.start.offset;
        let initial_end_offset = num_tok.end.offset;

        let raw = num_tok.value.as_str();
        let (bar, mut beat) = if let Some(dot_idx) = raw.find('.') {
            let (bar_part, beat_part) = (&raw[..dot_idx], &raw[dot_idx + 1..]);
            let bar = bar_part.parse::<u32>().map_err(|e| {
                format!(
                    "Invalid bar number '{bar_part}' at line {}: {e}",
                    num_tok.start.line
                )
            })?;
            let beat = beat_part.parse::<u32>().map_err(|e| {
                format!(
                    "Invalid beat number '{beat_part}' at line {}: {e}",
                    num_tok.start.line
                )
            })?;
            (bar, Some(beat))
        } else {
            let bar = raw.parse::<u32>().map_err(|e| {
                format!(
                    "Invalid bar number '{raw}' at line {}: {e}",
                    num_tok.start.line
                )
            })?;
            (bar, None)
        };

        let mid_end_offset = if beat.is_none()
            && self.check(&TokenType::Dot)
            && self.peek().start.line == num_tok.start.line
            && self.peek_ahead(1).token_type == TokenType::Number
            && self.peek_ahead(1).start.line == num_tok.start.line
            && self.peek_ahead(2).token_type != TokenType::Dot
        {
            self.advance();
            let b_tok = self.advance();
            beat = match b_tok.value.parse::<u32>() {
                Ok(b) => Some(b),
                Err(err) => {
                    tracing::trace!(token = %b_tok.value, error = %err, "Beat sub-position failed u32 parse");
                    None
                }
            };
            b_tok.end.offset
        } else {
            initial_end_offset
        };

        let (offset, end_offset) =
            if self.check(&TokenType::Plus) && self.peek().start.line == num_tok.start.line {
                self.advance();
                let off_num_tok = self.consume(
                    &TokenType::Number,
                    "Expected number after '+' in position offset",
                )?;
                let off_val = off_num_tok
                    .num_value
                    .unwrap_or_else(|| off_num_tok.value.parse::<f64>().unwrap_or(0.0));
                let off_start = off_num_tok.start.offset;
                let (unit, off_end) = if let Some(u) = &off_num_tok.unit {
                    (u.to_string(), off_num_tok.end.offset)
                } else if self.check(&TokenType::Dot)
                    && self.peek().start.line == off_num_tok.start.line
                {
                    self.advance();
                    let unit_tok = self.advance();
                    self.emit_removed_dot_unit_tok(off_val, &unit_tok);
                    (unit_tok.value.to_string(), unit_tok.end.offset)
                } else {
                    (String::from("beats"), off_num_tok.end.offset)
                };
                (
                    Some(SongTimeOffset {
                        value: off_val,
                        unit,
                        span: Some((off_start, off_end)),
                    }),
                    off_end,
                )
            } else {
                (None, mid_end_offset)
            };

        Ok(SongTimePos {
            bar,
            beat,
            offset,
            span: Some((start_offset, end_offset)),
        })
    }

    /// Strongly-typed duration parser (e.g. `8bars`, `1beat`, `10ms`).
    pub(crate) fn parse_song_duration(&mut self) -> Result<SongDuration, String> {
        let num_tok = self.consume(&TokenType::Number, "Expected duration number")?;
        let start = num_tok.start.offset;
        let val = num_tok
            .num_value
            .unwrap_or_else(|| num_tok.value.parse::<f64>().unwrap_or(0.0));
        let (unit, end) = if let Some(u) = &num_tok.unit {
            (u.to_string(), num_tok.end.offset)
        } else if self.check(&TokenType::Dot) {
            self.advance();
            let u_tok = self.advance();
            self.emit_removed_dot_unit_tok(val, &u_tok);
            (u_tok.value.to_string(), u_tok.end.offset)
        } else if val == 0.0 {
            (String::new(), num_tok.end.offset)
        } else {
            (String::from("bars"), num_tok.end.offset)
        };
        Ok(SongDuration {
            value: val,
            unit,
            span: Some((start, end)),
        })
    }

    /// Emits a deprecation warning when legacy `import` syntax is used instead of canonical `use "path.tona"`.
    pub(crate) fn check_legacy_import_deprecation(&mut self, tok: &crate::types::Token) {
        if tok.value.eq_ignore_ascii_case(KW_IMPORT) {
            self.diagnostics.push(Diagnostic::new(
                "'import' syntax is deprecated per SPEC.md §17; use 'use \"path.tona\"' instead",
                tok.start.line,
                tok.start.column,
                SEVERITY_WARNING,
            ));
        }
    }
}
