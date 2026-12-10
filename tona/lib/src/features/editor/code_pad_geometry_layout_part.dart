part of 'code_pad_geometry.dart';

Rect? _primaryBoxForRange(TextPainter tp, int start, int end) {
  final merged = _allBoxesForRange(tp, start, end);
  return merged.isEmpty ? null : merged.first;
}

List<Rect> _allBoxesForRange(TextPainter tp, int start, int end) {
  if (end <= start) return const <Rect>[];
  final boxes = tp.getBoxesForSelection(
    TextSelection(baseOffset: start, extentOffset: end),
  );
  if (boxes.isEmpty) return const <Rect>[];
  final merged = <Rect>[];
  for (final box in boxes) {
    final r = box.toRect();
    if (r.width <= 0.0 || r.height <= 0.0) continue;
    if (merged.isNotEmpty && (merged.last.top - r.top).abs() < 2.0) {
      merged[merged.length - 1] = merged.last.expandToInclude(r);
    } else {
      merged.add(r);
    }
  }
  return merged;
}

int _resolveBraceBlockEndLine(List<String> lines, int startLineIndex) {
  int depth = 0;
  bool opened = false;
  for (int i = startLineIndex; i < lines.length; i++) {
    final raw = lines[i];
    final commentPos = raw.indexOf('//');
    final code = commentPos >= 0 ? raw.substring(0, commentPos) : raw;
    for (int c = 0; c < code.length; c++) {
      final cu = code.codeUnitAt(c);
      if (cu == 0x7B) {
        depth++;
        opened = true;
      } else if (cu == 0x7D) {
        depth--;
        if (opened && depth <= 0) {
          return i + 1;
        }
      }
    }
  }
  return lines.length;
}

/// Computes exact glyph-aligned interactive tokens, pattern playhead boxes, section bounds,
/// and non-overlapping end-of-line inline visualizer anchors using a single [TextPainter] pass.
CodePadGeometrySnapshot computeCodePadGeometry({
  required TextSpan textSpan,
  required String source,
  required List<String> lines,
  required TonaDocumentLens lens,
  required Map<String, Color> stripColorsById,
  required TextStyle style,
  required StrutStyle strutStyle,
  required TextScaler textScaler,
  required double maxTextWidth,
  required double caretMargin,
  required bool wordWrap,
  required bool isLightMode,
  required bool isMainFileSynced,
}) {
  if (source.isEmpty) return CodePadGeometrySnapshot.empty;

  final probe = TextPainter(
    text: TextSpan(text: 'M', style: style),
    strutStyle: strutStyle,
    textDirection: TextDirection.ltr,
    textScaler: textScaler,
  )..layout();
  final probeMetrics = probe.computeLineMetrics();
  final singleRowH =
      probeMetrics.isNotEmpty ? probeMetrics.first.height : probe.height;
  final monoCharW =
      probe.width > 0.5 ? probe.width : (style.fontSize ?? 13.5) * 0.6;
  probe.dispose();

  final layoutWidth =
      (wordWrap && (maxTextWidth - caretMargin) > 20.0)
          ? (maxTextWidth - caretMargin)
          : double.infinity;

  final tp = TextPainter(
    text: textSpan,
    strutStyle: strutStyle,
    textDirection: TextDirection.ltr,
    textScaler: textScaler,
  )..layout(maxWidth: layoutWidth);

  try {
    final lineStarts = <int>[0];
    for (int i = 0; i < source.length; i++) {
      if (source.codeUnitAt(i) == 0x0A) lineStarts.add(i + 1);
    }

    final logicalCount = math.max(lines.length, lineStarts.length);
    final lineTopYs = List<double>.filled(logicalCount, 0.0);
    final lineHeights = List<double>.filled(logicalCount, singleRowH);
    final lastRowTopYs = List<double>.filled(logicalCount, 0.0);
    final lastRowHeights = List<double>.filled(logicalCount, singleRowH);
    final lastRowRightXs = List<double>.filled(logicalCount, 0.0);

    final metrics = tp.computeLineMetrics();
    int logicalIdx = 0;
    double accumTop = 0.0;
    double accumH = 0.0;
    double curLastRowTop = 0.0;
    double curLastRowH = singleRowH;
    double curLastRowRight = 0.0;
    int subRows = 0;
    for (final m in metrics) {
      if (logicalIdx >= logicalCount) break;
      final rowH = m.height > 0.0 ? m.height : singleRowH;
      if (subRows == 0) {
        lineTopYs[logicalIdx] = accumTop;
      }
      curLastRowTop = accumTop + accumH;
      curLastRowH = rowH;
      curLastRowRight = m.left + m.width;
      accumH += rowH;
      subRows += 1;
      if (m.hardBreak) {
        lineHeights[logicalIdx] = accumH;
        lastRowTopYs[logicalIdx] = curLastRowTop;
        lastRowHeights[logicalIdx] = curLastRowH;
        lastRowRightXs[logicalIdx] = curLastRowRight;
        accumTop += accumH;
        logicalIdx += 1;
        accumH = 0.0;
        curLastRowTop = accumTop;
        curLastRowH = singleRowH;
        curLastRowRight = 0.0;
        subRows = 0;
      }
    }
    if (subRows > 0 && logicalIdx < logicalCount) {
      lineHeights[logicalIdx] = accumH;
      lastRowTopYs[logicalIdx] = curLastRowTop;
      lastRowHeights[logicalIdx] = curLastRowH;
      lastRowRightXs[logicalIdx] = curLastRowRight;
      accumTop += accumH;
      logicalIdx += 1;
    }
    while (logicalIdx < logicalCount) {
      lineTopYs[logicalIdx] = accumTop;
      lineHeights[logicalIdx] = singleRowH;
      lastRowTopYs[logicalIdx] = accumTop;
      lastRowHeights[logicalIdx] = singleRowH;
      lastRowRightXs[logicalIdx] = 0.0;
      accumTop += singleRowH;
      logicalIdx += 1;
    }

    if (!isMainFileSynced) {
      return CodePadGeometrySnapshot(
        source: source,
        singleRowHeight: singleRowH,
        monoCharWidth: monoCharW,
        lineStartUtf16: List<int>.unmodifiable(lineStarts),
        lineTopYs: List<double>.unmodifiable(lineTopYs),
        lineHeights: List<double>.unmodifiable(lineHeights),
        tokens: const <CodePadInteractiveToken>[],
        patterns: const <CodePadPatternSpanRect>[],
        sections: const <CodePadSectionRange>[],
        gauges: const <CodePadLineGauge>[],
        indexedSpans: const <CodePadIndexedSpanRect>[],
      );
    }

    final tokens = <CodePadInteractiveToken>[];
    final patterns = <CodePadPatternSpanRect>[];
    final sections = <CodePadSectionRange>[];
    final gauges = <CodePadLineGauge>[];
    final indexedSpans = <CodePadIndexedSpanRect>[];
    final nextGaugeXByLine = <int, double>{};

    double reserveGaugeX(int lineIdx, double width) {
      final base =
          nextGaugeXByLine[lineIdx] ??
          (lastRowRightXs[lineIdx] + CodePadConstants.eolGaugeGapPx);
      nextGaugeXByLine[lineIdx] = base + width + 6.0;
      return base;
    }

    // 1. Section ranges and clickable `#section` headers
    final sectionAccent = adaptCodePadAccent(
      AppConstants.statusGreen,
      isLightMode: isLightMode,
    );
    for (final sec in lens.sections) {
      final clean = sec.name.trim().replaceFirst('#', '');
      if (clean.isEmpty) continue;
      final startLine = sec.statementSpan.line.clamp(1, logicalCount);
      final startIdx = startLine - 1;
      final endLine = _resolveBraceBlockEndLine(
        lines,
        startIdx,
      ).clamp(startLine, logicalCount);
      final topY = lineTopYs[startIdx];
      final bottomY = lineTopYs[endLine - 1] + lineHeights[endLine - 1];
      sections.add(
        CodePadSectionRange(
          cleanName: clean,
          startLine: startLine,
          endLine: endLine,
          startBeat: sec.startBeat,
          durationBeats: math.max(_kDefaultSectionMinBeats, sec.durationBeats),
          topY: topY,
          bottomY: bottomY,
        ),
      );
      final lineStart = lineStarts[startIdx];
      final lineText = startIdx < lines.length ? lines[startIdx] : '';
      final tagPos = lineText.toLowerCase().indexOf('#${clean.toLowerCase()}');
      if (tagPos >= 0) {
        final uStart = lineStart + tagPos;
        final uEnd = uStart + clean.length + 1;
        final rect = _primaryBoxForRange(tp, uStart, uEnd);
        if (rect != null) {
          tokens.add(
            CodePadSectionHeaderToken(
              tokenKey: 'code_pad_sec_${clean}_$startLine',
              utf16Start: uStart,
              utf16End: uEnd,
              contentRect: rect,
              accentColor: sectionAccent,
              sectionName: clean,
              startBeat: sec.startBeat,
            ),
          );
        }
      }
    }

    // 2. Rust `InCodeValueLens` (numeric literals, #tags, root/note literals)
    for (int i = 0; i < lens.inCodeValues.length; i++) {
      final v = lens.inCodeValues[i];
      if (v.span.endByte <= v.span.startByte) continue;
      final uStart = utf8ByteToUtf16Offset(source, v.span.startByte);
      final uEnd = utf8ByteToUtf16Offset(source, v.span.endByte);
      if (uEnd <= uStart || uEnd > source.length) continue;
      final rect = _primaryBoxForRange(tp, uStart, uEnd);
      if (rect == null || rect.width <= 0.5) continue;
      final accent = resolveCodePadOwnerAccent(
        v.ownerId,
        stripColorsById,
        isLightMode: isLightMode,
      );
      switch (v.kind) {
        case InCodeTokenKind.numberUnit:
          tokens.add(
            CodePadNumericToken(
              tokenKey: 'code_pad_num_${v.ownerId}_${v.paramName}_$i',
              utf16Start: uStart,
              utf16End: uEnd,
              contentRect: rect,
              accentColor: accent,
              lens: v,
            ),
          );
        case InCodeTokenKind.symbolTag:
          tokens.add(
            CodePadTagToken(
              tokenKey: 'code_pad_tag_${v.ownerId}_${v.paramName}_$i',
              utf16Start: uStart,
              utf16End: uEnd,
              contentRect: rect,
              accentColor: adaptCodePadAccent(
                AppConstants.accentTeal,
                isLightMode: isLightMode,
              ),
              lens: v,
            ),
          );
        case InCodeTokenKind.noteChord:
          tokens.add(
            CodePadNoteToken(
              tokenKey: 'code_pad_note_val_${v.ownerId}_${v.paramName}_$i',
              utf16Start: uStart,
              utf16End: uEnd,
              contentRect: rect,
              accentColor: accent,
              noteLabel: v.rawText,
              trackId: v.ownerId,
              pitches: const <PianoRollPitch>[],
              isRest: false,
              velocity: CodePadConstants.defaultAuditionVelocity,
              valueLens: v,
            ),
          );
      }
    }

    // 3. Drum patterns (`DrumPatternLens`): tappable step glyphs + playhead rect + EOL mini strip
    for (final pat in lens.drumPatterns) {
      final accent = resolveCodePadOwnerAccent(
        pat.instrumentId,
        stripColorsById,
        isLightMode: isLightMode,
      );
      final lineIdx = (pat.callSpan.line - 1).clamp(0, logicalCount - 1);
      final callStart = utf8ByteToUtf16Offset(source, pat.callSpan.startByte);
      final lineEnd =
          lineIdx + 1 < lineStarts.length
              ? lineStarts[lineIdx + 1] - 1
              : source.length;
      final searchLimit = math
          .max(lineEnd, utf8ByteToUtf16Offset(source, pat.callSpan.endByte))
          .clamp(callStart, source.length);
      final openIdx = source.indexOf('[', callStart);
      if (openIdx >= 0 && openIdx < searchLimit) {
        final closeIdx = TonaCodeMap.findCloseBracket(
          source,
          openIdx,
          source.length,
        );
        if (closeIdx != null && closeIdx > openIdx + 1) {
          final stepCount = math.max(
            _kDefaultMinPatternSteps,
            pat.steps.length,
          );
          final useQuarter = stepCount == 4 || stepCount == 8;
          final stepBeats =
              (useQuarter
                  ? _kDefaultQuarterStepWeight
                  : _kDefaultSixteenthStepWeight) /
              _kSixteenthsPerBeat;
          final stepRects = <CodePadStepGlyphRect>[];
          // Euclidean shorthand `[x(3, 8)]` does not contain 1:1 literal step glyphs;
          // leave stepRects empty so the playhead sweeps cleanly across the bracket and
          // numeric hitboxes inside `x(hits, steps)` remain unobstructed.
          if (!pat.isEuclidean) {
            final rawRanges = TonaCodeMap.scanBracketStepRanges(
                  source,
                  openIdx,
                  closeIdx,
                )
                .where((BracketStepTokenRange r) => !r.isTie)
                .toList(growable: false);
            final pairCount = math.min(rawRanges.length, pat.steps.length);
            for (int s = 0; s < pairCount; s++) {
              final rr = rawRanges[s];
              final cell = pat.steps[s];
              final r = _primaryBoxForRange(tp, rr.utf16Start, rr.utf16End);
              if (r == null) continue;
              stepRects.add(
                CodePadStepGlyphRect(
                  stepIndex: cell.stepIndex,
                  utf16Start: rr.utf16Start,
                  utf16End: rr.utf16End,
                  rect: r,
                  startBeatInPattern: s * stepBeats,
                  durationBeats: stepBeats,
                ),
              );
              indexedSpans.add(
                CodePadIndexedSpanRect(
                  utf16Start: rr.utf16Start,
                  utf16End: rr.utf16End,
                  rect: r,
                  accentColor: accent,
                ),
              );
              tokens.add(
                CodePadDrumStepToken(
                  tokenKey:
                      'code_pad_drum_${pat.patternIndex}_${cell.stepIndex}',
                  utf16Start: rr.utf16Start,
                  utf16End: rr.utf16End,
                  contentRect: r,
                  accentColor: accent,
                  pattern: pat,
                  stepIndex: cell.stepIndex,
                  cell: cell,
                ),
              );
            }
          }
          final bracketRects = _allBoxesForRange(tp, openIdx, closeIdx + 1);
          if (bracketRects.isNotEmpty) {
            patterns.add(
              CodePadPatternSpanRect(
                trackId: pat.instrumentId,
                sectionName: pat.sectionName.replaceFirst('#', ''),
                bracketRects: bracketRects,
                stepRects: stepRects,
                totalBeats: math.max(0.25, stepCount * stepBeats),
                accentColor: accent,
                isDrum: true,
              ),
            );
          }
        }
      }
      if (pat.steps.isNotEmpty) {
        final w = (pat.steps.length * 5.2).clamp(
          CodePadConstants.eolDrumMinWidthPx,
          CodePadConstants.eolDrumMaxWidthPx,
        );
        final x = reserveGaugeX(lineIdx, w);
        final euclidTag =
            pat.isEuclidean
                ? ' (${pat.euclideanHits}/${pat.euclideanSteps})'
                : '';
        gauges.add(
          CodePadDrumMiniStripGauge(
            vizId: 'drum_${pat.patternIndex}',
            logicalLineIndex: lineIdx,
            lineTopY: lastRowTopYs[lineIdx],
            lineHeight: lastRowHeights[lineIdx],
            textRightX: x,
            width: w,
            trackId: pat.instrumentId,
            accentColor: accent,
            tooltip:
                '${pat.instrumentId}$euclidTag · click to expand step strip',
            pattern: pat,
          ),
        );
      }
    }

    // 4. Melodic sequences (`MelodicSequenceLens`): audition/transpose tokens + playhead + EOL mini roll
    for (final seq in lens.melodicSequences) {
      final accent = resolveCodePadOwnerAccent(
        seq.instrumentId,
        stripColorsById,
        isLightMode: isLightMode,
      );
      final lineIdx = (seq.arraySpan.line - 1).clamp(0, logicalCount - 1);
      final arrStart = utf8ByteToUtf16Offset(source, seq.arraySpan.startByte);
      final openIdx =
          (arrStart < source.length && source.codeUnitAt(arrStart) == 0x5B)
              ? arrStart
              : source.indexOf('[', arrStart);
      if (openIdx >= 0 && openIdx < source.length) {
        final closeIdx = TonaCodeMap.findCloseBracket(
          source,
          openIdx,
          source.length,
        );
        if (closeIdx != null && closeIdx > openIdx + 1) {
          final rawRanges = TonaCodeMap.scanBracketStepRanges(
            source,
            openIdx,
            closeIdx,
          );
          final stepDur =
              seq.stepDurationBeats > 0.0 ? seq.stepDurationBeats : 0.25;
          final stepRects = <CodePadStepGlyphRect>[];
          double beatCursor = 0.0;
          int rawCursor = 0;
          for (int s = 0; s < seq.steps.length; s++) {
            final step = seq.steps[s];
            final durBeats = math.max(0.0625, step.durationSteps * stepDur);
            if (rawCursor < rawRanges.length) {
              final rr = rawRanges[rawCursor];
              rawCursor += 1;
              final r = _primaryBoxForRange(tp, rr.utf16Start, rr.utf16End);
              if (r != null) {
                stepRects.add(
                  CodePadStepGlyphRect(
                    stepIndex: step.stepIndex,
                    utf16Start: rr.utf16Start,
                    utf16End: rr.utf16End,
                    rect: r,
                    startBeatInPattern: beatCursor,
                    durationBeats: durBeats,
                  ),
                );
                indexedSpans.add(
                  CodePadIndexedSpanRect(
                    utf16Start: rr.utf16Start,
                    utf16End: rr.utf16End,
                    rect: r,
                    accentColor: accent,
                  ),
                );
                if (!step.isTie) {
                  final rawLabel = source.substring(rr.utf16Start, rr.utf16End);
                  tokens.add(
                    CodePadNoteToken(
                      tokenKey:
                          'code_pad_mel_${seq.sequenceIndex}_${step.stepIndex}',
                      utf16Start: rr.utf16Start,
                      utf16End: rr.utf16End,
                      contentRect: r,
                      accentColor: accent,
                      noteLabel: step.chordSymbol ?? rawLabel,
                      trackId: seq.instrumentId,
                      pitches: step.pitches,
                      isRest: step.isRest,
                      velocity: step.velocity,
                      sequence: seq,
                      stepIndex: step.stepIndex,
                      step: step,
                    ),
                  );
                }
              }
            }
            beatCursor += durBeats;
          }
          final bracketRects = _allBoxesForRange(tp, openIdx, closeIdx + 1);
          if (bracketRects.isNotEmpty) {
            patterns.add(
              CodePadPatternSpanRect(
                trackId: seq.instrumentId,
                sectionName: seq.sectionName.replaceFirst('#', ''),
                bracketRects: bracketRects,
                stepRects: stepRects,
                totalBeats: math.max(0.25, beatCursor),
                accentColor: accent,
                isDrum: false,
              ),
            );
          }
        }
      }
      if (seq.steps.isNotEmpty) {
        final x = reserveGaugeX(lineIdx, CodePadConstants.eolMelodyWidthPx);
        gauges.add(
          CodePadMelodyMiniRollGauge(
            vizId: 'mel_${seq.sequenceIndex}',
            logicalLineIndex: lineIdx,
            lineTopY: lastRowTopYs[lineIdx],
            lineHeight: lastRowHeights[lineIdx],
            textRightX: x,
            trackId: seq.instrumentId,
            accentColor: accent,
            tooltip: '${seq.instrumentId} · click to expand mini piano roll',
            sequence: seq,
          ),
        );
      }
    }

    // 5. Track declarations: index identifier spans + compact live stereo peak meters
    final meteredLines = <int>{};
    for (final inst in lens.instruments) {
      if (inst.instrumentId.isEmpty) continue;
      final lineIdx = (inst.declarationSpan.line - 1).clamp(
        0,
        logicalCount - 1,
      );
      final accent = resolveCodePadOwnerAccent(
        inst.instrumentId,
        stripColorsById,
        isLightMode: isLightMode,
      );
      final lineText = lineIdx < lines.length ? lines[lineIdx] : '';
      final idCol = lineText.indexOf(inst.instrumentId);
      if (idCol >= 0) {
        final uStart = lineStarts[lineIdx] + idCol;
        final uEnd = uStart + inst.instrumentId.length;
        final r = _primaryBoxForRange(tp, uStart, uEnd);
        if (r != null) {
          indexedSpans.add(
            CodePadIndexedSpanRect(
              utf16Start: uStart,
              utf16End: uEnd,
              rect: r,
              accentColor: accent,
            ),
          );
        }
      }
      if (meteredLines.add(lineIdx)) {
        final x = reserveGaugeX(lineIdx, CodePadConstants.eolMeterWidthPx);
        gauges.add(
          CodePadTrackMeterGauge(
            vizId: 'scope_master',
            logicalLineIndex: lineIdx,
            lineTopY: lastRowTopYs[lineIdx],
            lineHeight: lastRowHeights[lineIdx],
            textRightX: x,
            trackId: inst.instrumentId,
            accentColor: accent,
            tooltip: '${inst.instrumentId} live level · click for scope strip',
          ),
        );
      }
    }

    // 6. Filter / EQ / ADSR compact EOL curve gauges
    for (final flt in lens.filterLenses) {
      if (!flt.exists) continue;
      final span = flt.callSpan ?? flt.cutoffSpan;
      if (span == null || span.line < 1) continue;
      final lineIdx = (span.line - 1).clamp(0, logicalCount - 1);
      final accent = resolveCodePadOwnerAccent(
        flt.trackId,
        stripColorsById,
        isLightMode: isLightMode,
      );
      final x = reserveGaugeX(lineIdx, CodePadConstants.eolFilterWidthPx);
      gauges.add(
        CodePadFilterCurveGauge(
          vizId: 'filter_${flt.trackId}',
          logicalLineIndex: lineIdx,
          lineTopY: lastRowTopYs[lineIdx],
          lineHeight: lastRowHeights[lineIdx],
          textRightX: x,
          trackId: flt.trackId,
          accentColor: accent,
          tooltip:
              '${flt.trackId} ${flt.filterType.toUpperCase()} (${flt.cutoffHz.round()} Hz) · click to drag curve',
          filterLens: flt,
        ),
      );
    }

    for (final eq in lens.eqLenses) {
      if (!eq.exists || eq.bands.isEmpty) continue;
      final span = eq.callSpan;
      if (span == null || span.line < 1) continue;
      final lineIdx = (span.line - 1).clamp(0, logicalCount - 1);
      final accent = adaptCodePadAccent(
        const Color(0xFF66BB6A),
        isLightMode: isLightMode,
      );
      final x = reserveGaugeX(lineIdx, CodePadConstants.eolEqWidthPx);
      gauges.add(
        CodePadEqCurveGauge(
          vizId: 'eq_${eq.trackId}',
          logicalLineIndex: lineIdx,
          lineTopY: lastRowTopYs[lineIdx],
          lineHeight: lastRowHeights[lineIdx],
          textRightX: x,
          trackId: eq.trackId,
          accentColor: accent,
          tooltip: '${eq.trackId} parametric EQ curve',
          eqLens: eq,
        ),
      );
    }

    for (final adsr in lens.adsrLenses) {
      if (!adsr.exists) continue;
      final span = adsr.callSpan ?? adsr.attackSpan;
      if (span == null || span.line < 1) continue;
      final lineIdx = (span.line - 1).clamp(0, logicalCount - 1);
      final accent = adaptCodePadAccent(
        AppConstants.accentAmber,
        isLightMode: isLightMode,
      );
      final x = reserveGaugeX(lineIdx, CodePadConstants.eolAdsrWidthPx);
      gauges.add(
        CodePadAdsrCurveGauge(
          vizId: 'adsr_${adsr.trackId}',
          logicalLineIndex: lineIdx,
          lineTopY: lastRowTopYs[lineIdx],
          lineHeight: lastRowHeights[lineIdx],
          textRightX: x,
          trackId: adsr.trackId,
          accentColor: accent,
          tooltip:
              '${adsr.trackId} ADSR (${adsr.attackMs.round()}/${adsr.decayMs.round()}/${(adsr.sustain * 100).round()}%/${adsr.releaseMs.round()})',
          adsrLens: adsr,
        ),
      );
    }

    // Sort hitboxes lowest specificity first so narrower/higher-priority tokens sit on top in a Stack.
    tokens.sort((CodePadInteractiveToken a, CodePadInteractiveToken b) {
      final cmpRank = a.specificityRank.compareTo(b.specificityRank);
      if (cmpRank != 0) return cmpRank;
      return b.spanLength.compareTo(a.spanLength);
    });

    return CodePadGeometrySnapshot(
      source: source,
      singleRowHeight: singleRowH,
      monoCharWidth: monoCharW,
      lineStartUtf16: List<int>.unmodifiable(lineStarts),
      lineTopYs: List<double>.unmodifiable(lineTopYs),
      lineHeights: List<double>.unmodifiable(lineHeights),
      tokens: List<CodePadInteractiveToken>.unmodifiable(tokens),
      patterns: List<CodePadPatternSpanRect>.unmodifiable(patterns),
      sections: List<CodePadSectionRange>.unmodifiable(sections),
      gauges: List<CodePadLineGauge>.unmodifiable(gauges),
      indexedSpans: List<CodePadIndexedSpanRect>.unmodifiable(indexedSpans),
    );
  } finally {
    tp.dispose();
  }
}
