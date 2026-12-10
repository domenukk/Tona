part of 'arrangement_clip_painters.dart';

/// Typed instrument/module classification for arrangement clip rendering (`M37`).
enum ClipTrackModuleClass {
  unknown,
  drumInstrument,
  melodicOrPlugin,
  audioSampler;

  /// Classifies a track's canonical DSP module type without fragile substring guessing.
  static ClipTrackModuleClass fromModuleType(String? rawModuleType) {
    if (rawModuleType == null || rawModuleType.trim().isEmpty) {
      return ClipTrackModuleClass.unknown;
    }
    final norm = rawModuleType.trim().toLowerCase().replaceAll('_', '');
    return switch (norm) {
      'drum' ||
      'drummachine' ||
      'drumrack' ||
      'percussion' => ClipTrackModuleClass.drumInstrument,
      'audio' ||
      'sample' ||
      'sampler' ||
      'audioin' ||
      'looper' ||
      'voice' ||
      'vocal' ||
      'frozensampler' ||
      'frozentrack' => ClipTrackModuleClass.audioSampler,
      'clap' ||
      'claphost' ||
      'clapplugin' ||
      'sandboxedvst3' ||
      'vst3' ||
      'vst3plugin' ||
      'au' ||
      'polysynth' ||
      'fm' ||
      'fmsynth' ||
      'wavetable' ||
      'saw' ||
      'oscillator' ||
      'additive' ||
      'modalsynth' ||
      'granular' ||
      'bass' ||
      'sub' ||
      'synth' ||
      'resonator' => ClipTrackModuleClass.melodicOrPlugin,
      _ => ClipTrackModuleClass.unknown,
    };
  }
}

/// Visual rendering mode selected for an arrangement clip body.
enum ClipContentRenderMode { audioWaveform, realMidiNotes, stepPatternBlocks }

/// Waveform, MIDI step blocks, fade handles, and shaped automation curve painter.
class ArrangementClipWaveformAndCurvePainter extends CustomPainter {
  const ArrangementClipWaveformAndCurvePainter({
    required this.color,
    required this.clip,
    required this.showAutomationOverlay,
    this.paintBreakpointDots = false,
    this.isLightMode = false,
    this.notes,
    this.audioPeaks,
    this.waveformPyramid,
    this.pxPerBeat = 28.0,
    this.projectBpm = 120.0,
    this.trackModuleType,
    this.drumPatternSteps,
    this.playheadBeat = -1.0,
    this.isPlaying = false,
  });

  /// Counter of static waveform/MIDI/curve `paint()` calls for 60-FPS zero-churn verification (`M41.8b`).
  @visibleForTesting
  static int debugWaveformPaintCount = 0;

  /// Per-clip `paint()` counter keyed by `clip.clipId` (`M41.8b`).
  @visibleForTesting
  static final Map<String, int> debugWaveformPaintCountByClipId =
      <String, int>{};

  @visibleForTesting
  static void resetDebugPaintCounts() {
    debugWaveformPaintCount = 0;
    debugWaveformPaintCountByClipId.clear();
  }

  final Color color;
  final ArrangementClipBlock clip;
  final bool showAutomationOverlay;
  final bool paintBreakpointDots;
  final bool isLightMode;
  final List<NoteEntry>? notes;
  final List<double>? audioPeaks;
  final ClipWaveformPyramidData? waveformPyramid;
  final double pxPerBeat;
  final double projectBpm;
  final String? trackModuleType;
  final List<double>? drumPatternSteps;
  final double playheadBeat;
  final bool isPlaying;

  Color get activeCyanColor =>
      isLightMode ? const Color(0xFF0369A1) : AppConstants.accentCyan;

  Color get activeAmberColor =>
      isLightMode ? const Color(0xFFB45309) : AppConstants.accentAmber;

  Color get effectiveClipAccentColor {
    if (clip.isMuted) {
      return isLightMode ? const Color(0xFF64748B) : AppConstants.secondaryText;
    }
    if (isLightMode && color.computeLuminance() > 0.35) {
      return Color.lerp(color, const Color(0xFF0F172A), 0.38)!;
    }
    return color;
  }

  double _effectiveStepRefBeats(int stepCount) {
    if (drumPatternSteps != null && drumPatternSteps!.isNotEmpty) {
      return (stepCount >= 16 && stepCount % 16 == 0) ? stepCount * 0.25 : 4.0;
    }
    return clip.loopLengthBeats > 0.5 ? clip.loopLengthBeats : 4.0;
  }

  int? get activeSoundingSlotIndex {
    if (!isPlaying ||
        clip.isMuted ||
        playheadBeat < clip.startBeat ||
        playheadBeat >= clip.endBeat) {
      return null;
    }
    final steps = resolvedStepBlocks;
    if (steps.isEmpty) return null;
    final stepCount = steps.length;
    final refBeats = _effectiveStepRefBeats(stepCount);
    final stepDurBeats = refBeats / stepCount;
    final visibleSlots = math.max(
      1,
      (clip.lengthBeats / stepDurBeats).ceil().clamp(1, 64),
    );
    final relBeat = playheadBeat - clip.startBeat;
    return (relBeat / stepDurBeats).floor().clamp(0, visibleSlots - 1);
  }

  static double resolveAutomationX(double normDx, double width) {
    final inset = width >= 32.0 ? 8.0 : 0.0;
    final usableW = math.max(1.0, width - inset * 2.0);
    return (inset + normDx.clamp(0.0, 1.0) * usableW).clamp(0.0, width);
  }

  @override
  void paint(Canvas canvas, Size size) {
    debugWaveformPaintCount++;
    debugWaveformPaintCountByClipId[clip.clipId] =
        (debugWaveformPaintCountByClipId[clip.clipId] ?? 0) + 1;
    if (size.width <= 2.0 || size.height <= 2.0) return;
    final inkColor = isLightMode ? const Color(0xFF0F172A) : Colors.white;

    // 1. Polymetric loop repeat notches (only when loop is enabled)
    if (clip.loopEnabled &&
        clip.loopLengthBeats > 0.5 &&
        clip.lengthBeats > clip.loopLengthBeats) {
      final notchPaint =
          Paint()
            ..color = inkColor.withValues(alpha: 0.28)
            ..strokeWidth = 0.8;
      double beat = clip.loopLengthBeats;
      while (beat < clip.lengthBeats - 0.1) {
        final nx = (beat / clip.lengthBeats) * size.width;
        canvas.drawLine(Offset(nx, 0.0), Offset(nx, size.height), notchPaint);
        beat += clip.loopLengthBeats;
      }
    }

    // 2. Real audio waveform peaks vs real MIDI/drum note renderings
    final effectiveNotes = notes ?? clip.notes;
    switch (resolveRenderMode()) {
      case ClipContentRenderMode.audioWaveform:
        _paintAudioWaveformPeaks(canvas, size);
      case ClipContentRenderMode.realMidiNotes:
        if (effectiveNotes != null && effectiveNotes.isNotEmpty) {
          _paintRealMidiNotes(canvas, size, effectiveNotes);
        } else {
          _paintStepBlocks(canvas, size);
        }
      case ClipContentRenderMode.stepPatternBlocks:
        _paintStepBlocks(canvas, size);
    }

    // 2b. Live in-clip playhead cursor when this clip is actively sounding
    if (isPlaying &&
        !clip.isMuted &&
        clip.lengthBeats > 0.0 &&
        playheadBeat >= clip.startBeat &&
        playheadBeat < clip.endBeat) {
      final relBeat = playheadBeat - clip.startBeat;
      final px = ((relBeat / clip.lengthBeats).clamp(0.0, 1.0) * size.width)
          .clamp(0.5, size.width - 0.5);
      final playheadPaint =
          Paint()
            ..color = activeCyanColor
            ..strokeWidth = 1.5;
      canvas.drawLine(Offset(px, 0.0), Offset(px, size.height), playheadPaint);
    }

    // 3. Fade-In / Fade-Out curve-matched envelope strokes
    if (clip.fadeInBeats > 0.0 || clip.fadeOutBeats > 0.0) {
      final fadePaint =
          Paint()
            ..color = inkColor.withValues(alpha: 0.62)
            ..strokeWidth = 1.1
            ..style = PaintingStyle.stroke;
      final maxFadeW = math.max(0.5, size.width);
      final minFadeW = math.min(2.0, maxFadeW);
      final safeLen = math.max(1e-6, clip.lengthBeats);
      if (clip.fadeInBeats > 0.0) {
        final fw = ((clip.fadeInBeats / safeLen) * size.width).clamp(
          minFadeW,
          maxFadeW,
        );
        _paintShapedFadeCurve(
          canvas,
          startX: 0.0,
          endX: fw,
          height: size.height,
          isFadeIn: true,
          curve: clip.fadeInCurve ?? clip.curveShape,
          paint: fadePaint,
        );
      }
      if (clip.fadeOutBeats > 0.0) {
        final fw = ((clip.fadeOutBeats / safeLen) * size.width).clamp(
          minFadeW,
          maxFadeW,
        );
        _paintShapedFadeCurve(
          canvas,
          startX: size.width - fw,
          endX: size.width,
          height: size.height,
          isFadeIn: false,
          curve: clip.fadeOutCurve ?? clip.curveShape,
          paint: fadePaint,
        );
      }
    }

    // 4. Multi-segment shaped automation curve (only rendered when non-flat or explicitly edited)
    final pts = clip.automationPoints;
    final isFlatBaseline =
        pts.length <= 2 &&
        pts.every((Offset pt) => (pt.dy - pts.first.dy).abs() < 1e-4);
    final hasNonFlatAutomation = !isFlatBaseline && pts.length >= 2;
    if (showAutomationOverlay && hasNonFlatAutomation) {
      final autoPaint =
          Paint()
            ..color = activeAmberColor.withValues(alpha: 0.52)
            ..strokeWidth = 1.1
            ..style = PaintingStyle.stroke;
      final path = Path();
      for (int i = 0; i < pts.length; i++) {
        final px = resolveAutomationX(pts[i].dx, size.width);
        final py = ((1.0 - pts[i].dy) * (size.height - 4.0) + 2.0).clamp(
          1.0,
          size.height - 1.0,
        );
        if (i == 0) {
          path.moveTo(px, py);
        } else {
          final prevX = resolveAutomationX(pts[i - 1].dx, size.width);
          final prevY = ((1.0 - pts[i - 1].dy) * (size.height - 4.0) + 2.0)
              .clamp(1.0, size.height - 1.0);
          final tensionOffset = -clip.curveTension * (size.height * 0.28);
          switch (clip.curveShape) {
            case AutomationCurveShape.sCurve:
            case AutomationCurveShape.sineLfo:
              final midX = (prevX + px) * 0.5;
              path.cubicTo(
                midX,
                (prevY + tensionOffset).clamp(1.0, size.height - 1.0),
                midX,
                (py + tensionOffset).clamp(1.0, size.height - 1.0),
                px,
                py,
              );
            case AutomationCurveShape.exponential:
              path.quadraticBezierTo(
                prevX + (px - prevX) * 0.75,
                (prevY + tensionOffset).clamp(1.0, size.height - 1.0),
                px,
                py,
              );
            case AutomationCurveShape.logarithmic:
              path.quadraticBezierTo(
                prevX + (px - prevX) * 0.25,
                (py + tensionOffset).clamp(1.0, size.height - 1.0),
                px,
                py,
              );
            case AutomationCurveShape.stepHold:
              path
                ..lineTo(px, prevY)
                ..lineTo(px, py);
            case AutomationCurveShape.linear:
              if (clip.curveTension.abs() > 0.02) {
                path.quadraticBezierTo(
                  (prevX + px) * 0.5,
                  ((prevY + py) * 0.5 + tensionOffset).clamp(
                    1.0,
                    size.height - 1.0,
                  ),
                  px,
                  py,
                );
              } else {
                path.lineTo(px, py);
              }
          }
        }
      }
      canvas.drawPath(path, autoPaint);
      if (paintBreakpointDots) {
        final dotFill =
            Paint()
              ..color = activeAmberColor
              ..style = PaintingStyle.fill;
        final dotStroke =
            Paint()
              ..color = isLightMode ? Colors.white : Colors.black
              ..strokeWidth = 1.1
              ..style = PaintingStyle.stroke;
        for (final pt in pts) {
          final c = Offset(
            resolveAutomationX(pt.dx, size.width),
            ((1.0 - pt.dy) * (size.height - 4.0) + 2.0).clamp(
              3.0,
              math.max(3.0, size.height - 3.0),
            ),
          );
          canvas.drawCircle(c, 4.5, dotFill);
          canvas.drawCircle(c, 4.5, dotStroke);
        }
      }
    }
  }

  /// Real audio peaks resolved from [audioPeaks] or [clip.audioPeaks] without step-velocity or 1-bar fallback.
  List<double> get resolvedAudioPeaks {
    final raw = audioPeaks ?? clip.audioPeaks;
    if (raw == null || raw.isEmpty) return const <double>[];
    if (raw.length == 1 && !clip.label.toLowerCase().endsWith('.wav')) {
      return const <double>[];
    }
    return raw;
  }

  /// Real step blocks resolved from [drumPatternSteps], bracketed step notation in [clip.label], or [clip.previewSteps].
  List<double> get resolvedStepBlocks {
    if (drumPatternSteps != null && drumPatternSteps!.isNotEmpty) {
      return drumPatternSteps!;
    }
    final labelSteps = _parseStepsFromClipLabel(clip.label, clip.trackId);
    if (labelSteps.isNotEmpty) {
      return labelSteps;
    }
    if (clip.previewSteps.length > 1) {
      return clip.previewSteps;
    }
    if (clip.previewSteps.length == 1 &&
        clip.audioPeaks == null &&
        audioPeaks == null) {
      return clip.previewSteps;
    }
    return const <double>[];
  }

  static bool _isPluginInstrumentIdentifier(String trackId, String label) {
    final combined = '${trackId.toLowerCase()} ${label.toLowerCase()}';
    return combined.contains('clap_instrument') ||
        combined.contains('clap_plugin') ||
        combined.contains('clapplugin') ||
        combined.contains('tonarack_clap') ||
        combined.contains('.clap') ||
        combined.contains('vst3') ||
        combined.contains('.vst') ||
        combined.contains('plugin_instrument');
  }

  /// Resolves the typed [ClipContentRenderMode] for this clip without misclassifying `Clap` plugins or `[1.0]` peaks.
  ClipContentRenderMode resolveRenderMode() {
    final effectiveNotes = notes ?? clip.notes;
    if (effectiveNotes != null && effectiveNotes.isNotEmpty) {
      return ClipContentRenderMode.realMidiNotes;
    }
    final modClass = ClipTrackModuleClass.fromModuleType(trackModuleType);
    if (modClass == ClipTrackModuleClass.melodicOrPlugin ||
        _isPluginInstrumentIdentifier(clip.trackId, clip.label)) {
      return ClipContentRenderMode.stepPatternBlocks;
    }
    final labelSteps = _parseStepsFromClipLabel(clip.label, clip.trackId);
    if (labelSteps.isNotEmpty ||
        (drumPatternSteps != null && drumPatternSteps!.isNotEmpty)) {
      return ClipContentRenderMode.stepPatternBlocks;
    }
    if (modClass == ClipTrackModuleClass.audioSampler) {
      return ClipContentRenderMode.audioWaveform;
    }
    if (modClass == ClipTrackModuleClass.drumInstrument) {
      if (resolvedStepBlocks.isNotEmpty) {
        return ClipContentRenderMode.stepPatternBlocks;
      }
      if (resolvedAudioPeaks.isNotEmpty) {
        return ClipContentRenderMode.audioWaveform;
      }
      return ClipContentRenderMode.stepPatternBlocks;
    }
    if (clip.isAudioClip) {
      if (resolvedAudioPeaks.isEmpty && resolvedStepBlocks.isNotEmpty) {
        return ClipContentRenderMode.stepPatternBlocks;
      }
      return ClipContentRenderMode.audioWaveform;
    }
    if (resolvedStepBlocks.isNotEmpty) {
      return ClipContentRenderMode.stepPatternBlocks;
    }
    if (resolvedAudioPeaks.isNotEmpty) {
      return ClipContentRenderMode.audioWaveform;
    }
    return ClipContentRenderMode.stepPatternBlocks;
  }

  /// Evaluates normalized fade envelope gain (`0..1`) matching `#smooth` (equal-power), `#lin`, `#exp`, or `#log`.
  static double evaluateFadeEnvelopeGain(
    double normalizedPos,
    AutomationCurveShape? curve,
  ) {
    final t = normalizedPos.clamp(0.0, 1.0);
    return switch (curve) {
      AutomationCurveShape.linear => t,
      AutomationCurveShape.exponential => t * t,
      AutomationCurveShape.logarithmic => math.sqrt(t),
      _ => math.sin(t * math.pi * 0.5),
    };
  }

  /// Computes live clip amplitude scaling (`gainDb` + `fadeInBeats`/`fadeOutBeats` curves) at [clipBeatPos].
  static double evaluateClipAmplitudeEnvelope(
    ArrangementClipBlock clip,
    double clipBeatPos,
  ) {
    final gainScale = math
        .pow(10.0, clip.gainDb / 20.0)
        .toDouble()
        .clamp(0.05, 4.0);
    double env = 1.0;
    final len = math.max(0.001, clip.lengthBeats);
    final fi = clip.fadeInBeats.clamp(0.0, len);
    final fo = clip.fadeOutBeats.clamp(0.0, len);
    if (fi > 1e-4 && clipBeatPos < fi) {
      env *= evaluateFadeEnvelopeGain(
        clipBeatPos / fi,
        clip.fadeInCurve ?? clip.curveShape,
      );
    }
    if (fo > 1e-4 && clipBeatPos > len - fo) {
      env *= evaluateFadeEnvelopeGain(
        (len - clipBeatPos) / fo,
        clip.fadeOutCurve ?? clip.curveShape,
      );
    }
    return gainScale * env;
  }

  /// Resolves the exact source audio beat at [clipBeatPos] honoring `from:`, `loop:`, and `reverse`.
  ///
  /// One-shot audio clips (`!clip.loopEnabled`) NEVER modulo-wrap past [sourceDurationBeats];
  /// positions beyond the source bounds return `null` (silence).
  static double? resolveSourceBeatForClipOffset(
    ArrangementClipBlock clip,
    double clipBeatPos, {
    required double sourceDurationBeats,
  }) {
    if (sourceDurationBeats <= 1e-4 || clipBeatPos < 0.0) return null;
    final fromBeat = math.max(0.0, clip.slipOffsetBeats);
    if (clip.loopEnabled) {
      final loopLen =
          clip.loopLengthBeats > 1e-4
              ? clip.loopLengthBeats
              : math.max(0.25, sourceDurationBeats);
      double inLoop = clipBeatPos % loopLen;
      if (inLoop < 0.0) inLoop += loopLen;
      if (clip.isReversed) {
        inLoop = loopLen - inLoop;
      }
      final src = fromBeat + inLoop;
      if (src < 0.0 || src >= sourceDurationBeats) return null;
      return src;
    }
    if (clip.isReversed) {
      final windowEnd = math.min(
        sourceDurationBeats,
        fromBeat + clip.lengthBeats,
      );
      final span = windowEnd - fromBeat;
      if (span <= 1e-4 || clipBeatPos > span) return null;
      final src = windowEnd - clipBeatPos;
      if (src < 0.0 || src >= sourceDurationBeats) return null;
      return src;
    }
    final src = fromBeat + clipBeatPos;
    if (src < 0.0 || src >= sourceDurationBeats) return null;
    return src;
  }

  /// Resolves the active [ClipWaveformPyramidData] (direct, clip-attached, or cached by filename).
  ClipWaveformPyramidData? get resolvedWaveformPyramid {
    final direct = waveformPyramid ?? clip.waveformPyramid;
    if (direct != null && !direct.isEmpty) return direct;
    return ClipWaveformPyramidCache.lookup(clip.samplePath) ??
        ClipWaveformPyramidCache.lookup(clip.sampleDisplayName) ??
        ClipWaveformPyramidCache.lookup(clip.label);
  }

  /// Computes zoom-LOD signed stereo waveform columns ready to paint across [width] logical px.
  List<SignedStereoPeakBucket> computeRenderedWaveformColumns(double width) {
    final pyramid = resolvedWaveformPyramid;
    if (pyramid == null || pyramid.isEmpty || width <= 2.0) {
      return const <SignedStereoPeakBucket>[];
    }
    final safeBpm =
        (clip.clipBpm != null &&
                clip.clipBpm! >= 20.0 &&
                clip.warpMode == ArrangementClipWarpMode.off)
            ? clip.clipBpm!
            : (projectBpm > 20.0 ? projectBpm : 120.0);
    final samplesPerPixel =
        (pyramid.sampleRate * (60.0 / safeBpm)) / math.max(1.0, pxPerBeat);
    final lodBuckets = pyramid.selectBucketsForZoom(
      samplesPerPixel: samplesPerPixel,
    );
    if (lodBuckets.isEmpty) return const <SignedStereoPeakBucket>[];
    final sourceDurationBeats = math.max(
      0.01,
      clip.sourceDurationBeats ??
          (pyramid.durationSeconds > 0.0
              ? pyramid.durationSeconds * (safeBpm / 60.0)
              : clip.lengthBeats),
    );
    final colCount = (width / 1.5).round().clamp(4, 384);
    final out = List<SignedStereoPeakBucket>.filled(
      colCount,
      const SignedStereoPeakBucket(minL: 0.0, maxL: 0.0, minR: 0.0, maxR: 0.0),
    );
    for (int i = 0; i < colCount; i++) {
      final clipBeatPos = ((i + 0.5) / colCount) * clip.lengthBeats;
      final srcBeat = resolveSourceBeatForClipOffset(
        clip,
        clipBeatPos,
        sourceDurationBeats: sourceDurationBeats,
      );
      if (srcBeat == null) continue;
      final frac = (srcBeat / sourceDurationBeats).clamp(0.0, 0.999999);
      final idx = (frac * lodBuckets.length).floor().clamp(
        0,
        lodBuckets.length - 1,
      );
      final b = lodBuckets[idx];
      final env = evaluateClipAmplitudeEnvelope(clip, clipBeatPos);
      out[i] = SignedStereoPeakBucket(
        minL: (b.minL * env).clamp(-1.0, 1.0),
        maxL: (b.maxL * env).clamp(-1.0, 1.0),
        minR: (b.minR * env).clamp(-1.0, 1.0),
        maxR: (b.maxR * env).clamp(-1.0, 1.0),
      );
    }
    return out;
  }

  void _paintShapedFadeCurve(
    Canvas canvas, {
    required double startX,
    required double endX,
    required double height,
    required bool isFadeIn,
    required AutomationCurveShape curve,
    required Paint paint,
  }) {
    const steps = 12;
    final path = Path();
    for (int i = 0; i <= steps; i++) {
      final u = i / steps;
      final x = startX + (endX - startX) * u;
      final gain = evaluateFadeEnvelopeGain(isFadeIn ? u : (1.0 - u), curve);
      final y = (1.0 - gain) * height;
      if (i == 0) {
        path.moveTo(x, y);
      } else {
        path.lineTo(x, y);
      }
    }
    canvas.drawPath(path, paint);
  }

  void _paintSignedChannelEnvelope(
    Canvas canvas, {
    required List<SignedStereoPeakBucket> columns,
    required bool rightChannel,
    required double width,
    required double topY,
    required double channelH,
    required Paint fillPaint,
    required Paint strokePaint,
  }) {
    final midY = topY + channelH * 0.5;
    final halfH = channelH * 0.46;
    final dx = width / columns.length;
    for (int i = 0; i < columns.length; i++) {
      final b = columns[i];
      final minV = rightChannel ? b.minR : b.minL;
      final maxV = rightChannel ? b.maxR : b.maxL;
      if (minV == 0.0 && maxV == 0.0) continue;
      final topPx = midY - maxV * halfH;
      final botPx = midY - minV * halfH;
      final y0 = math.min(topPx, botPx);
      final y1 = math.max(math.max(topPx, botPx), y0 + 1.0);
      final x = i * dx + dx * 0.5;
      canvas.drawRect(
        Rect.fromLTRB(x - dx * 0.42, y0, x + dx * 0.42, y1),
        fillPaint,
      );
      canvas.drawLine(Offset(x, y0), Offset(x, y1), strokePaint);
    }
  }

  void _paintAudioWaveformPeaks(Canvas canvas, Size size) {
    final effectiveColor = effectiveClipAccentColor;
    final strokePaint =
        Paint()
          ..color = effectiveColor.withValues(alpha: clip.isMuted ? 0.28 : 0.88)
          ..strokeWidth = 1.2
          ..strokeCap = StrokeCap.round;
    final fillPaint =
        Paint()
          ..color = effectiveColor.withValues(alpha: clip.isMuted ? 0.08 : 0.26)
          ..style = PaintingStyle.fill;
    final pyramid = resolvedWaveformPyramid;
    final columns = computeRenderedWaveformColumns(size.width);
    if (pyramid != null && columns.isNotEmpty) {
      if (pyramid.isStereo && size.height >= 26.0) {
        final halfH = size.height * 0.5;
        _paintSignedChannelEnvelope(
          canvas,
          columns: columns,
          rightChannel: false,
          width: size.width,
          topY: 0.0,
          channelH: halfH,
          fillPaint: fillPaint,
          strokePaint: strokePaint,
        );
        _paintSignedChannelEnvelope(
          canvas,
          columns: columns,
          rightChannel: true,
          width: size.width,
          topY: halfH,
          channelH: halfH,
          fillPaint: fillPaint,
          strokePaint: strokePaint,
        );
        final divPaint =
            Paint()
              ..color = effectiveColor.withValues(alpha: 0.18)
              ..strokeWidth = 0.6;
        canvas.drawLine(
          Offset(0.0, halfH),
          Offset(size.width, halfH),
          divPaint,
        );
      } else {
        _paintSignedChannelEnvelope(
          canvas,
          columns: columns,
          rightChannel: false,
          width: size.width,
          topY: 0.0,
          channelH: size.height,
          fillPaint: fillPaint,
          strokePaint: strokePaint,
        );
      }
      _paintWarpGridCueIfEnabled(canvas, size, effectiveColor);
      return;
    }

    final peaks = resolvedAudioPeaks;
    final midY = size.height * 0.52;
    if (peaks.isEmpty) {
      // Honest pending/unloaded waveform baseline (never fabricated 8-bin peaks).
      final pendingPaint =
          Paint()
            ..color = effectiveColor.withValues(
              alpha: clip.isMuted ? 0.20 : 0.45,
            )
            ..strokeWidth = 1.0;
      canvas.drawLine(
        Offset(0.0, midY),
        Offset(size.width, midY),
        pendingPaint,
      );
      return;
    }
    final barCount = math.max(4, (size.width / 3.2).round().clamp(4, 128));
    final dx = size.width / barCount;
    final srcDur = math.max(0.25, clip.sourceDurationBeats ?? clip.lengthBeats);
    for (int i = 0; i < barCount; i++) {
      final clipBeatPos = ((i + 0.5) / barCount) * clip.lengthBeats;
      final srcBeat = resolveSourceBeatForClipOffset(
        clip,
        clipBeatPos,
        sourceDurationBeats: srcDur,
      );
      if (srcBeat == null) continue;
      final normPos = (srcBeat / srcDur).clamp(0.0, 0.999999);
      final peakIndex = (normPos * peaks.length).floor().clamp(
        0,
        peaks.length - 1,
      );
      final env = evaluateClipAmplitudeEnvelope(clip, clipBeatPos);
      final peakAmp = (peaks[peakIndex].abs() * env).clamp(0.0, 1.0);
      if (peakAmp <= 1e-3) continue;
      final halfH = (peakAmp * size.height * 0.44).clamp(
        1.0,
        size.height * 0.46,
      );
      final x = i * dx + dx * 0.5;
      canvas.drawRect(
        Rect.fromLTRB(x - dx * 0.35, midY - halfH, x + dx * 0.35, midY + halfH),
        fillPaint,
      );
      canvas.drawLine(
        Offset(x, midY - halfH),
        Offset(x, midY + halfH),
        strokePaint,
      );
    }
    _paintWarpGridCueIfEnabled(canvas, size, effectiveColor);
  }

  void _paintWarpGridCueIfEnabled(Canvas canvas, Size size, Color accent) {
    if (!clip.isAudioClip ||
        clip.warpMode == ArrangementClipWarpMode.off ||
        clip.lengthBeats <= 0.0) {
      return;
    }
    final tickPaint =
        Paint()
          ..color = accent.withValues(alpha: 0.35)
          ..strokeWidth = 0.8;
    final beatStep = pxPerBeat < 16.0 ? 4.0 : 1.0;
    for (double b = beatStep; b < clip.lengthBeats - 0.05; b += beatStep) {
      final x = (b / clip.lengthBeats) * size.width;
      canvas.drawLine(
        Offset(x, size.height - 3.5),
        Offset(x, size.height),
        tickPaint,
      );
    }
  }

  static double _resolveMidiLoopCycleBeats(
    ArrangementClipBlock clip,
    List<NoteEntry> noteList,
    double clipLen,
  ) {
    if (!clip.loopEnabled) return clipLen;
    if (clip.loopLengthBeats > 0.25 && clip.loopLengthBeats < clipLen - 0.05) {
      return clip.loopLengthBeats;
    }
    double maxNoteEnd = 0.0;
    for (final n in noteList) {
      final end = n.start.value + n.duration.value;
      if (end > maxNoteEnd) maxNoteEnd = end;
    }
    if (maxNoteEnd <= 0.25 || maxNoteEnd > clipLen * 0.501) {
      return clipLen;
    }
    if (maxNoteEnd <= 1.01) return 1.0;
    if (maxNoteEnd <= 2.01) return 2.0;
    if (maxNoteEnd <= 4.01) return 4.0;
    if (maxNoteEnd <= 8.01) return 8.0;
    return clipLen;
  }

  void _paintRealMidiNotes(Canvas canvas, Size size, List<NoteEntry> noteList) {
    int minPitch = 127;
    int maxPitch = 0;
    for (final n in noteList) {
      if (n.pitch < minPitch) minPitch = n.pitch;
      if (n.pitch > maxPitch) maxPitch = n.pitch;
    }
    if (minPitch >= maxPitch) {
      minPitch = math.max(0, minPitch - 6);
      maxPitch = math.min(127, maxPitch + 6);
    }
    final clipLen = clip.lengthBeats > 0.0 ? clip.lengthBeats : 4.0;
    final cycleBeats = _resolveMidiLoopCycleBeats(clip, noteList, clipLen);
    final availH = math.max(10.0, size.height - 8.0);
    final pitchSpan = math.max(1, maxPitch - minPitch);
    final effectiveColor = effectiveClipAccentColor;
    final hInset = size.width >= 32.0 ? 4.0 : 0.0;
    final usableW = math.max(4.0, size.width - hInset * 2.0);
    final inkColor = isLightMode ? const Color(0xFF0F172A) : Colors.white;

    if (cycleBeats < clipLen - 0.05) {
      final tickPaint =
          Paint()
            ..color = inkColor.withValues(alpha: 0.14)
            ..strokeWidth = 0.8;
      for (double b = cycleBeats; b < clipLen - 0.05; b += cycleBeats) {
        final tx = hInset + (b / clipLen) * usableW;
        canvas.drawLine(
          Offset(tx, 2.0),
          Offset(tx, size.height - 2.0),
          tickPaint,
        );
      }
    }

    final int maxCycles =
        cycleBeats < clipLen - 0.05
            ? (clipLen / cycleBeats).ceil().clamp(1, 32)
            : 1;
    for (int cycle = 0; cycle < maxCycles; cycle++) {
      final cycleOffset = cycle * cycleBeats;
      for (final note in noteList) {
        final noteStart = cycleOffset + note.start.value - clip.slipOffsetBeats;
        final noteDur = note.duration.value;
        if (noteStart + noteDur <= 0.0 || noteStart >= clipLen) continue;
        final visibleEnd = math.min(clipLen, noteStart + noteDur);
        final visibleStart = noteStart.clamp(0.0, clipLen);
        final x = hInset + (visibleStart / clipLen) * usableW;
        final w = math.max(
          2.5,
          ((visibleEnd - visibleStart) / clipLen) * usableW - 1.0,
        );
        final pitchNorm = ((note.pitch - minPitch) / pitchSpan).clamp(0.0, 1.0);
        final y = (1.0 - pitchNorm) * (availH - 4.0) + 2.0;
        final velNorm = (note.velocity / 127.0).clamp(0.35, 1.0);
        final notePaint =
            Paint()
              ..color = effectiveColor.withValues(
                alpha: clip.isMuted ? 0.25 : velNorm * 0.9,
              )
              ..style = PaintingStyle.fill;
        canvas.drawRRect(
          RRect.fromRectAndRadius(
            Rect.fromLTWH(x, y, w, 3.2),
            const Radius.circular(1.5),
          ),
          notePaint,
        );
      }
    }
  }

  void _paintStepBlocks(Canvas canvas, Size size) {
    final steps = resolvedStepBlocks;
    if (steps.isEmpty) return;
    final effectiveColor = effectiveClipAccentColor;
    final outlineColor = isLightMode ? const Color(0xFF0F172A) : Colors.white;
    final noteFillPaint =
        Paint()
          ..color = effectiveColor.withValues(alpha: clip.isMuted ? 0.25 : 0.90)
          ..style = PaintingStyle.fill;
    final noteBorderPaint =
        Paint()
          ..color = outlineColor.withValues(alpha: clip.isMuted ? 0.15 : 0.45)
          ..strokeWidth = 0.7
          ..style = PaintingStyle.stroke;
    final stepCount = steps.length;
    final refBeats = _effectiveStepRefBeats(stepCount);
    final stepDurBeats = refBeats / stepCount;
    final visibleSlots = math.max(
      1,
      (clip.lengthBeats / stepDurBeats).ceil().clamp(1, 64),
    );
    final hInset = size.width >= 32.0 ? 4.0 : 0.0;
    final usableW = math.max(4.0, size.width - hInset * 2.0);
    final stepW = usableW / visibleSlots;
    final barW = math.max(2.5, stepW - 2.0);
    final availH = math.max(8.0, size.height - 6.0);
    final startStepOffset = (clip.slipOffsetBeats / stepDurBeats).floor();
    final activeSlot = activeSoundingSlotIndex;
    final activeFillPaint =
        Paint()
          ..color = const Color(0xFFFFFFFF)
          ..style = PaintingStyle.fill;
    final activeBorderPaint =
        Paint()
          ..color = activeCyanColor
          ..strokeWidth = 2.0
          ..style = PaintingStyle.stroke;
    for (int i = 0; i < visibleSlots; i++) {
      final stepIdx =
          ((i + startStepOffset) % stepCount + stepCount) % stepCount;
      final raw = steps[stepIdx];
      if (raw <= 0.0) continue; // rest step
      final yNorm = raw.clamp(0.08, 0.92);
      final y = (1.0 - yNorm) * (availH - 4.5) + 2.0;
      final isSlotActive = activeSlot != null && i == activeSlot;
      final rrect = RRect.fromRectAndRadius(
        Rect.fromLTWH(
          hInset + i * stepW + 1.0,
          isSlotActive ? math.max(1.0, y - 0.8) : y,
          barW,
          isSlotActive ? 5.6 : 4.2,
        ),
        const Radius.circular(1.5),
      );
      canvas.drawRRect(rrect, isSlotActive ? activeFillPaint : noteFillPaint);
      canvas.drawRRect(
        rrect,
        isSlotActive ? activeBorderPaint : noteBorderPaint,
      );
    }
  }

  static List<String> _splitWhitespace(String input) {
    final tokens = <String>[];
    int start = -1;
    for (int i = 0; i < input.length; i++) {
      final cu = input.codeUnitAt(i);
      if (cu == 0x20 || cu == 0x09 || cu == 0x0A || cu == 0x0D) {
        if (start >= 0) {
          tokens.add(input.substring(start, i));
          start = -1;
        }
      } else if (start < 0) {
        start = i;
      }
    }
    if (start >= 0) tokens.add(input.substring(start));
    return tokens;
  }

  static int? _tryParsePitchMidi(String rawTok) {
    String tok = rawTok;
    for (int i = 0; i < tok.length; i++) {
      final cu = tok.codeUnitAt(i);
      if (cu == 0x40 || cu == 0x3A || cu == 0x3F) {
        tok = tok.substring(0, i);
        break;
      }
    }
    if (tok.length < 2) return null;
    final c0 = tok.codeUnitAt(0);
    final upper0 = (c0 >= 0x61 && c0 <= 0x7A) ? (c0 - 0x20) : c0;
    const pitchBaseByNote = <int, int>{
      0x43: 0,
      0x44: 2,
      0x45: 4,
      0x46: 5,
      0x47: 7,
      0x41: 9,
      0x42: 11,
    };
    final base = pitchBaseByNote[upper0];
    if (base == null) return null;
    int idx = 1;
    int acc = 0;
    if (idx < tok.length &&
        (tok.codeUnitAt(idx) == 0x23 || tok.codeUnitAt(idx) == 0x62)) {
      acc = tok.codeUnitAt(idx) == 0x23 ? 1 : -1;
      idx++;
    }
    if (idx >= tok.length) return null;
    final digitStart = idx;
    if (tok.codeUnitAt(idx) == 0x2D) idx++;
    final numStart = idx;
    while (idx < tok.length &&
        tok.codeUnitAt(idx) >= 0x30 &&
        tok.codeUnitAt(idx) <= 0x39) {
      idx++;
    }
    if (idx > numStart && idx == tok.length) {
      final oct = int.tryParse(tok.substring(digitStart, idx)) ?? 3;
      if (oct >= -1 && oct <= 8) {
        return ((oct + 1) * 12 + base + acc).clamp(12, 108);
      }
    }
    final q0 = tok.codeUnitAt(digitStart);
    final isChordSuffix =
        q0 == 0x6D || // 'm' (min, maj)
        q0 == 0x4D || // 'M' (Maj)
        q0 == 0x64 || // 'd' (dim)
        q0 == 0x61 || // 'a' (aug, add)
        q0 == 0x73 || // 's' (sus)
        q0 == 0x2B || // '+'
        (q0 >= 0x35 && q0 <= 0x39); // '5'..'9' (7, 9, 6, 5)
    if (isChordSuffix) {
      return ((4 + 1) * 12 + base + acc).clamp(12, 108);
    }
    return null;
  }

  static double? _tryParseDrumStepToken(String rawTok) {
    String tok = rawTok;
    for (int i = 0; i < tok.length; i++) {
      final cu = tok.codeUnitAt(i);
      if (cu == 0x40 || cu == 0x3A || cu == 0x3F) {
        tok = tok.substring(0, i);
        break;
      }
    }
    if (tok == 'X' ||
        tok == '^' ||
        tok.startsWith('x*') ||
        tok.startsWith('X*')) {
      return 0.90;
    }
    if (tok == 'x') return 0.76;
    if (tok == 'o' || tok == '~') return 0.42;
    return null;
  }

  List<double> _parseStepsFromClipLabel(String label, String trackId) {
    final openIdx = label.indexOf('[');
    final closeIdx = openIdx >= 0 ? label.indexOf(']', openIdx + 1) : -1;
    if (openIdx >= 0 && closeIdx > openIdx + 1) {
      final inner = label.substring(openIdx + 1, closeIdx).trim();
      final tokens = _splitWhitespace(inner);
      if (tokens.isNotEmpty) {
        final hasDrumTokens = tokens.any(
          (t) => _tryParseDrumStepToken(t) != null,
        );
        final hasPitchTokens = tokens.any((t) => _tryParsePitchMidi(t) != null);
        if (hasDrumTokens && !hasPitchTokens) {
          return tokens
              .map((tok) {
                if (tok == '.' || tok == '_' || tok == '-') return 0.0;
                return _tryParseDrumStepToken(tok) ?? 0.76;
              })
              .toList(growable: false);
        }
        if (!hasPitchTokens) {
          return const <double>[];
        }
        final midiValues = <int?>[];
        int minMidi = 127;
        int maxMidi = 0;
        for (final tok in tokens) {
          if (tok == '.' || tok == '_' || tok == '-') {
            midiValues.add(null);
            continue;
          }
          final midi = _tryParsePitchMidi(tok);
          if (midi != null) {
            midiValues.add(midi);
            if (midi < minMidi) minMidi = midi;
            if (midi > maxMidi) maxMidi = midi;
          } else {
            midiValues.add(60);
          }
        }
        if (maxMidi == minMidi && minMidi <= 108) {
          final constNorm = ((minMidi - 24) / 60.0).clamp(0.22, 0.85);
          return midiValues
              .map((m) => m == null ? 0.0 : constNorm)
              .toList(growable: false);
        }
        final span = math.max(8, maxMidi - minMidi + 4);
        final baseMidi = math.max(0, minMidi - 2);
        return midiValues
            .map(
              (m) =>
                  m == null ? 0.0 : ((m - baseMidi) / span).clamp(0.15, 0.90),
            )
            .toList(growable: false);
      }
    }
    return const <double>[];
  }

  static bool _sameRenderedClip(
    ArrangementClipBlock a,
    ArrangementClipBlock b,
  ) {
    if (identical(a, b)) return true;
    return a.clipId == b.clipId &&
        a.trackId == b.trackId &&
        a.label == b.label &&
        a.startBeat == b.startBeat &&
        a.lengthBeats == b.lengthBeats &&
        a.durationBeats == b.durationBeats &&
        a.loopLengthBeats == b.loopLengthBeats &&
        a.loopEnabled == b.loopEnabled &&
        a.isAudioClip == b.isAudioClip &&
        a.isMuted == b.isMuted &&
        a.isReversed == b.isReversed &&
        a.fadeInBeats == b.fadeInBeats &&
        a.fadeOutBeats == b.fadeOutBeats &&
        a.fadeInCurve == b.fadeInCurve &&
        a.fadeOutCurve == b.fadeOutCurve &&
        a.gainDb == b.gainDb &&
        a.slipOffsetBeats == b.slipOffsetBeats &&
        a.curveShape == b.curveShape &&
        a.curveTension == b.curveTension &&
        a.warpMode == b.warpMode &&
        a.clipBpm == b.clipBpm &&
        a.pitchSemitones == b.pitchSemitones &&
        a.samplePath == b.samplePath &&
        a.sampleDisplayName == b.sampleDisplayName &&
        a.sourceDurationBeats == b.sourceDurationBeats &&
        identical(a.waveformPyramid, b.waveformPyramid) &&
        listEquals(a.automationPoints, b.automationPoints) &&
        listEquals(a.previewSteps, b.previewSteps) &&
        listEquals(a.notes, b.notes) &&
        listEquals(a.audioPeaks, b.audioPeaks);
  }

  @override
  bool shouldRepaint(
    covariant ArrangementClipWaveformAndCurvePainter oldDelegate,
  ) {
    return oldDelegate.color != color ||
        !_sameRenderedClip(oldDelegate.clip, clip) ||
        oldDelegate.showAutomationOverlay != showAutomationOverlay ||
        oldDelegate.paintBreakpointDots != paintBreakpointDots ||
        oldDelegate.isLightMode != isLightMode ||
        !listEquals(oldDelegate.notes, notes) ||
        !listEquals(oldDelegate.audioPeaks, audioPeaks) ||
        !identical(oldDelegate.waveformPyramid, waveformPyramid) ||
        oldDelegate.pxPerBeat != pxPerBeat ||
        oldDelegate.projectBpm != projectBpm ||
        oldDelegate.trackModuleType != trackModuleType ||
        !listEquals(oldDelegate.drumPatternSteps, drumPatternSteps) ||
        oldDelegate.playheadBeat != playheadBeat ||
        oldDelegate.isPlaying != isPlaying;
  }
}
