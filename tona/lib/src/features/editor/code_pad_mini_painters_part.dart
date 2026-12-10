part of 'code_pad_painters.dart';

/// Compact end-of-line live stereo peak meter painted from `telemetry.trackPeaks[trackId]`.
final class CodePadEolMeterPainter extends CustomPainter {
  CodePadEolMeterPainter({
    required this.controller,
    required this.trackId,
    required this.accentColor,
    required this.trackBgColor,
    super.repaint,
  });

  final TonaStudioController controller;
  final String trackId;
  final Color accentColor;
  final Color trackBgColor;

  @override
  void paint(Canvas canvas, Size size) {
    final tele = controller.telemetryNotifier.value;
    final pair = tele.trackPeaks[trackId];
    final peakL =
        pair != null && pair.$1.isFinite ? pair.$1.clamp(0.0, 1.0) : 0.0;
    final peakR =
        pair != null && pair.$2.isFinite ? pair.$2.clamp(0.0, 1.0) : 0.0;
    final barH = (size.height - 5.0) * 0.5;
    if (barH <= 0.5) return;
    const topL = 1.5;
    final topR = topL + barH + 2.0;
    final bgPaint = Paint()..color = trackBgColor;
    final fgPaint = Paint()..color = accentColor.withValues(alpha: 0.88);
    const rad = Radius.circular(1.2);
    canvas
      ..drawRRect(
        RRect.fromRectAndRadius(
          Rect.fromLTWH(0.0, topL, size.width, barH),
          rad,
        ),
        bgPaint,
      )
      ..drawRRect(
        RRect.fromRectAndRadius(
          Rect.fromLTWH(0.0, topR, size.width, barH),
          rad,
        ),
        bgPaint,
      );
    if (peakL > 0.005) {
      canvas.drawRRect(
        RRect.fromRectAndRadius(
          Rect.fromLTWH(0.0, topL, math.max(2.0, size.width * peakL), barH),
          rad,
        ),
        fgPaint,
      );
    }
    if (peakR > 0.005) {
      canvas.drawRRect(
        RRect.fromRectAndRadius(
          Rect.fromLTWH(0.0, topR, math.max(2.0, size.width * peakR), barH),
          rad,
        ),
        fgPaint,
      );
    }
  }

  @override
  bool shouldRepaint(covariant CodePadEolMeterPainter oldDelegate) =>
      oldDelegate.controller != controller ||
      oldDelegate.trackId != trackId ||
      oldDelegate.accentColor != accentColor ||
      oldDelegate.trackBgColor != trackBgColor;
}

/// Compact EOL filter response sparkline reusing [EqEightFrequencyResponsePainter.computeCurveY].
final class CodePadMiniFilterPainter extends CustomPainter {
  const CodePadMiniFilterPainter({
    required this.filterLens,
    required this.accentColor,
  });

  final TrackFilterLens filterLens;
  final Color accentColor;

  @override
  void paint(Canvas canvas, Size size) {
    if (size.width <= 4.0 || size.height <= 4.0) return;
    const steps = 18;
    final path = Path();
    for (int i = 0; i <= steps; i++) {
      final xn = i / steps;
      final y = EqEightFrequencyResponsePainter.computeCurveY(
        xn,
        size,
        cutoffHz: filterLens.cutoffHz,
        resonance: filterLens.resonance,
        filterMode: filterLens.filterType,
      );
      if (i == 0) {
        path.moveTo(0.0, y);
      } else {
        path.lineTo(xn * size.width, y);
      }
    }
    final fill =
        Path.from(path)
          ..lineTo(size.width, size.height)
          ..lineTo(0.0, size.height)
          ..close();
    canvas
      ..drawPath(fill, Paint()..color = accentColor.withValues(alpha: 0.16))
      ..drawPath(
        path,
        Paint()
          ..color = accentColor.withValues(alpha: 0.85)
          ..strokeWidth = 1.2
          ..style = PaintingStyle.stroke,
      );
  }

  @override
  bool shouldRepaint(covariant CodePadMiniFilterPainter oldDelegate) =>
      oldDelegate.filterLens.cutoffHz != filterLens.cutoffHz ||
      oldDelegate.filterLens.resonance != filterLens.resonance ||
      oldDelegate.filterLens.filterType != filterLens.filterType ||
      oldDelegate.accentColor != accentColor;
}

/// Compact EOL 4-band parametric EQ response curve derived from [TrackEqLens.bands].
final class CodePadMiniEqPainter extends CustomPainter {
  const CodePadMiniEqPainter({required this.eqLens, required this.accentColor});

  final TrackEqLens eqLens;
  final Color accentColor;

  @override
  void paint(Canvas canvas, Size size) {
    if (size.width <= 4.0 || size.height <= 4.0) return;
    final midY = size.height * 0.5;
    const steps = 20;
    final path = Path();
    for (int i = 0; i <= steps; i++) {
      final xn = i / steps;
      double totalDb = 0.0;
      for (final b in eqLens.bands) {
        final bn = EqEightFrequencyResponsePainter.resolveCutoffNorm(b.freqHz);
        final width = (0.18 / math.max(0.3, b.q)).clamp(0.04, 0.35);
        final dist = (xn - bn) / width;
        totalDb += b.gainDb * math.exp(-dist * dist);
      }
      final y = (midY - (totalDb.clamp(-12.0, 12.0) / 12.0) * (midY - 1.5))
          .clamp(1.5, size.height - 1.5);
      if (i == 0) {
        path.moveTo(0.0, y);
      } else {
        path.lineTo(xn * size.width, y);
      }
    }
    canvas
      ..drawLine(
        Offset(0.0, midY),
        Offset(size.width, midY),
        Paint()
          ..color = accentColor.withValues(alpha: 0.20)
          ..strokeWidth = 0.6,
      )
      ..drawPath(
        path,
        Paint()
          ..color = accentColor.withValues(alpha: 0.85)
          ..strokeWidth = 1.2
          ..style = PaintingStyle.stroke,
      );
  }

  @override
  bool shouldRepaint(covariant CodePadMiniEqPainter oldDelegate) =>
      oldDelegate.eqLens != eqLens || oldDelegate.accentColor != accentColor;
}

/// Compact EOL ADSR envelope sparkline derived from [TrackAdsrLens].
final class CodePadMiniAdsrPainter extends CustomPainter {
  const CodePadMiniAdsrPainter({
    required this.adsrLens,
    required this.accentColor,
  });

  final TrackAdsrLens adsrLens;
  final Color accentColor;

  @override
  void paint(Canvas canvas, Size size) {
    final w = size.width;
    final h = size.height;
    if (w <= 4.0 || h <= 4.0) return;
    final a = (adsrLens.attackMs / 1000.0).clamp(0.001, 4.0);
    final d = (adsrLens.decayMs / 1000.0).clamp(0.01, 4.0);
    final s = adsrLens.sustain.clamp(0.0, 1.0);
    final r = (adsrLens.releaseMs / 1000.0).clamp(0.01, 6.0);
    final total = a + d + r + 0.35;
    final ax = ((a / total) * w).clamp(2.0, w * 0.34);
    final dx = (ax + (d / total) * w).clamp(ax + 2.0, w * 0.66);
    final sx = (w - (r / total) * w).clamp(dx + 3.0, w - 2.0);
    final sy = (h - 1.5 - s * (h - 3.5)).clamp(2.0, h - 1.5);
    final path =
        Path()
          ..moveTo(0.0, h - 1.5)
          ..lineTo(ax, 2.0)
          ..lineTo(dx, sy)
          ..lineTo(sx, sy)
          ..lineTo(w, h - 1.5);
    final fill = Path.from(path)..close();
    canvas
      ..drawPath(fill, Paint()..color = accentColor.withValues(alpha: 0.16))
      ..drawPath(
        path,
        Paint()
          ..color = accentColor.withValues(alpha: 0.85)
          ..strokeWidth = 1.2
          ..style = PaintingStyle.stroke,
      );
  }

  @override
  bool shouldRepaint(covariant CodePadMiniAdsrPainter oldDelegate) =>
      oldDelegate.adsrLens != adsrLens ||
      oldDelegate.accentColor != accentColor;
}

/// Compact EOL drum pattern mini strip with live sweeping playhead.
final class CodePadMiniDrumStripPainter extends CustomPainter {
  CodePadMiniDrumStripPainter({
    required this.pattern,
    required this.sections,
    required this.controller,
    required this.accentColor,
    required this.inactiveColor,
    super.repaint,
  });

  final DrumPatternLens pattern;
  final List<CodePadSectionRange> sections;
  final TonaStudioController controller;
  final Color accentColor;
  final Color inactiveColor;

  @override
  void paint(Canvas canvas, Size size) {
    final steps = pattern.steps;
    if (steps.isEmpty || size.width <= 4.0) return;
    final cellW = size.width / steps.length;
    for (int i = 0; i < steps.length; i++) {
      final cell = steps[i];
      final isOn = cell.state != DrumStepState.off;
      final hFactor =
          isOn ? (0.35 + cell.velocity.clamp(0.0, 1.0) * 0.60) : 0.22;
      final barH = math.max(2.0, (size.height - 2.0) * hFactor);
      canvas.drawRRect(
        RRect.fromRectAndRadius(
          Rect.fromLTWH(
            i * cellW + 0.5,
            size.height - barH - 1.0,
            math.max(1.2, cellW - 1.0),
            barH,
          ),
          const Radius.circular(1.0),
        ),
        Paint()
          ..color =
              isOn
                  ? accentColor.withValues(alpha: 0.86)
                  : inactiveColor.withValues(alpha: i % 4 == 0 ? 0.45 : 0.26),
      );
    }

    final tele = controller.telemetryNotifier.value;
    final ctx = resolveCodePadActiveBeatContext(
      sections: sections,
      telemetry: tele,
      controllerIsPlaying: controller.isPlaying,
      controllerBeat: controller.transport.playheadBeat,
    );
    final patSec = pattern.sectionName.replaceFirst('#', '').toLowerCase();
    final activeSec = ctx.activeSection?.cleanName.toLowerCase();
    if ((ctx.isPlaying || ctx.songBeat > 1e-4) &&
        (activeSec == null || patSec == 'global' || patSec == activeSec)) {
      final useQuarter = steps.length == 4 || steps.length == 8;
      final totalBeats = steps.length * (useQuarter ? 1.0 : 0.25);
      final norm = ((ctx.sectionLocalBeat % totalBeats) / totalBeats).clamp(
        0.0,
        1.0,
      );
      final px = norm * size.width;
      canvas.drawLine(
        Offset(px, 0.0),
        Offset(px, size.height),
        Paint()
          ..color = accentColor.withValues(alpha: ctx.isPlaying ? 0.95 : 0.55)
          ..strokeWidth = 1.4,
      );
    }
  }

  @override
  bool shouldRepaint(covariant CodePadMiniDrumStripPainter oldDelegate) =>
      oldDelegate.pattern != pattern ||
      !identical(oldDelegate.sections, sections) ||
      oldDelegate.controller != controller ||
      oldDelegate.accentColor != accentColor ||
      oldDelegate.inactiveColor != inactiveColor;
}

/// Compact EOL melodic piano-roll contour sparkline with live sweeping playhead.
final class CodePadMiniMelodyRollPainter extends CustomPainter {
  CodePadMiniMelodyRollPainter({
    required this.sequence,
    required this.sections,
    required this.controller,
    required this.accentColor,
    required this.bgColor,
    super.repaint,
  });

  final MelodicSequenceLens sequence;
  final List<CodePadSectionRange> sections;
  final TonaStudioController controller;
  final Color accentColor;
  final Color bgColor;

  @override
  void paint(Canvas canvas, Size size) {
    final steps = sequence.steps;
    if (steps.isEmpty || size.width <= 4.0) return;
    canvas.drawRRect(
      RRect.fromRectAndRadius(Offset.zero & size, const Radius.circular(2.5)),
      Paint()..color = bgColor,
    );
    int minMidi = 127;
    int maxMidi = 0;
    double totalStepUnits = 0.0;
    for (final st in steps) {
      totalStepUnits += math.max(0.25, st.durationSteps);
      for (final p in st.pitches) {
        if (p.midi < minMidi) minMidi = p.midi;
        if (p.midi > maxMidi) maxMidi = p.midi;
      }
    }
    if (totalStepUnits <= 0.0) return;
    final midiSpan = math.max(12, maxMidi - minMidi);
    double cursor = 0.0;
    for (final st in steps) {
      final dur = math.max(0.25, st.durationSteps);
      if (!st.isRest && st.pitches.isNotEmpty) {
        final x = (cursor / totalStepUnits) * size.width;
        final w = math.max(2.0, (dur / totalStepUnits) * size.width - 1.0);
        for (final p in st.pitches) {
          final normY =
              maxMidi >= minMidi ? (p.midi - minMidi) / midiSpan : 0.5;
          final y = (size.height - 3.0 - normY * (size.height - 5.0)).clamp(
            1.0,
            size.height - 3.0,
          );
          canvas.drawRRect(
            RRect.fromRectAndRadius(
              Rect.fromLTWH(x, y, w, 2.2),
              const Radius.circular(0.8),
            ),
            Paint()
              ..color = accentColor.withValues(
                alpha: 0.45 + st.velocity.clamp(0.0, 1.0) * 0.50,
              ),
          );
        }
      }
      cursor += dur;
    }

    final tele = controller.telemetryNotifier.value;
    final ctx = resolveCodePadActiveBeatContext(
      sections: sections,
      telemetry: tele,
      controllerIsPlaying: controller.isPlaying,
      controllerBeat: controller.transport.playheadBeat,
    );
    final seqSec = sequence.sectionName.replaceFirst('#', '').toLowerCase();
    final activeSec = ctx.activeSection?.cleanName.toLowerCase();
    if ((ctx.isPlaying || ctx.songBeat > 1e-4) &&
        (activeSec == null || seqSec == 'global' || seqSec == activeSec)) {
      final stepDur =
          sequence.stepDurationBeats > 0.0 ? sequence.stepDurationBeats : 0.25;
      final totalBeats = math.max(0.25, totalStepUnits * stepDur);
      final norm = ((ctx.sectionLocalBeat % totalBeats) / totalBeats).clamp(
        0.0,
        1.0,
      );
      final px = norm * size.width;
      canvas.drawLine(
        Offset(px, 0.0),
        Offset(px, size.height),
        Paint()
          ..color = accentColor.withValues(alpha: ctx.isPlaying ? 0.95 : 0.55)
          ..strokeWidth = 1.4,
      );
    }
  }

  @override
  bool shouldRepaint(covariant CodePadMiniMelodyRollPainter oldDelegate) =>
      oldDelegate.sequence != sequence ||
      !identical(oldDelegate.sections, sections) ||
      oldDelegate.controller != controller ||
      oldDelegate.accentColor != accentColor ||
      oldDelegate.bgColor != bgColor;
}

/// Normalizes an FFT spectrum bin from either negative dB scale (`-90..0 dB`,
/// e.g. WebAudio `AnalyserNode.getFloatFrequencyData`) or linear magnitude (`0..1`).
double normalizeCodePadSpectrumBin(double raw, {required bool isDbScale}) {
  if (!raw.isFinite) return 0.0;
  if (isDbScale) {
    final floor = CodePadConstants.spectrumDbFloor;
    return ((raw - floor) / -floor).clamp(0.0, 1.0);
  }
  return raw.clamp(0.0, 1.0);
}

List<double> _pickFirstNonEmptyDoubleList(
  List<double> a,
  List<double> b, [
  List<double> c = const <double>[],
  List<double> d = const <double>[],
]) {
  if (a.isNotEmpty) return a;
  if (b.isNotEmpty) return b;
  if (c.isNotEmpty) return c;
  return d;
}

/// Real-time Master Oscilloscope / FFT Spectrum painter (strictly telemetry-backed; flat line when silent).
final class CodePadMasterScopePainter extends CustomPainter {
  CodePadMasterScopePainter({
    required this.controller,
    required this.kind,
    required this.accentColor,
    required this.mutedColor,
    super.repaint,
  });

  final TonaStudioController controller;
  final CodePadMasterVizKind kind;
  final Color accentColor;
  final Color mutedColor;

  @override
  void paint(Canvas canvas, Size size) {
    if (size.width <= 4.0 || size.height <= 4.0) return;
    final tele = controller.telemetryNotifier.value;
    final fallback = controller.telemetry;
    final midY = size.height * 0.5;
    if (kind == CodePadMasterVizKind.spectrum) {
      final bins = _pickFirstNonEmptyDoubleList(
        tele.spectrumBins,
        fallback.spectrumBins,
      );
      if (bins.isEmpty) {
        canvas.drawLine(
          Offset(0.0, size.height - 2.0),
          Offset(size.width, size.height - 2.0),
          Paint()
            ..color = mutedColor.withValues(alpha: 0.30)
            ..strokeWidth = 1.0,
        );
        return;
      }
      final isDbScale = bins.any((double v) => v.isFinite && v < 0.0);
      final barCount = math.min(28, bins.length);
      final dx = size.width / barCount;
      final paint = Paint()..color = accentColor.withValues(alpha: 0.85);
      for (int i = 0; i < barCount; i++) {
        // Mild log-warped frequency index so sub/low-mid/high energy spreads naturally.
        final frac = barCount <= 1 ? 0.0 : i / (barCount - 1);
        final warped = math.pow(frac, 1.45).toDouble();
        final idx = (warped * (bins.length - 1)).round().clamp(
          0,
          bins.length - 1,
        );
        final v = normalizeCodePadSpectrumBin(bins[idx], isDbScale: isDbScale);
        final h = math.max(1.2, v * (size.height - 2.0));
        canvas.drawRRect(
          RRect.fromRectAndRadius(
            Rect.fromLTWH(
              i * dx + 0.5,
              size.height - h,
              math.max(1.0, dx - 1.0),
              h,
            ),
            const Radius.circular(0.8),
          ),
          paint,
        );
      }
      return;
    }

    final samples = _pickFirstNonEmptyDoubleList(
      tele.scopeSamples,
      tele.scopeSamplesL,
      fallback.scopeSamples,
      fallback.scopeSamplesL,
    );
    if (samples.isEmpty) {
      canvas.drawLine(
        Offset(0.0, midY),
        Offset(size.width, midY),
        Paint()
          ..color = mutedColor.withValues(alpha: 0.32)
          ..strokeWidth = 1.0,
      );
      return;
    }
    final path = Path();
    final n = samples.length;
    for (int i = 0; i < n; i++) {
      final px = (n == 1 ? 0.5 : i / (n - 1)) * size.width;
      final s = samples[i].isFinite ? samples[i].clamp(-1.0, 1.0) : 0.0;
      final py = (midY - s * (size.height * 0.44)).clamp(
        1.0,
        size.height - 1.0,
      );
      if (i == 0) {
        path.moveTo(px, py);
      } else {
        path.lineTo(px, py);
      }
    }
    canvas.drawPath(
      path,
      Paint()
        ..color = accentColor.withValues(alpha: 0.90)
        ..strokeWidth = 1.25
        ..style = PaintingStyle.stroke,
    );
  }

  @override
  bool shouldRepaint(covariant CodePadMasterScopePainter oldDelegate) =>
      oldDelegate.controller != controller ||
      oldDelegate.kind != kind ||
      oldDelegate.accentColor != accentColor ||
      oldDelegate.mutedColor != mutedColor;
}

/// Proportional `#section` timeline & live playhead needle painted inside [CodePadTransportPlayheadStrip].
final class CodePadSectionTimelinePainter extends CustomPainter {
  CodePadSectionTimelinePainter({
    required this.sections,
    required this.controller,
    required this.activeAccent,
    required this.surfaceColor,
    required this.dividerColor,
    required this.labelColor,
    required this.hairlineOnly,
    super.repaint,
  });

  final List<CodePadSectionRange> sections;
  final TonaStudioController controller;
  final Color activeAccent;
  final Color surfaceColor;
  final Color dividerColor;
  final Color labelColor;
  final bool hairlineOnly;

  @override
  void paint(Canvas canvas, Size size) {
    if (size.width <= 2.0 || size.height <= 1.0) return;
    final tele = controller.telemetryNotifier.value;
    final ctx = resolveCodePadActiveBeatContext(
      sections: sections,
      telemetry: tele,
      controllerIsPlaying: controller.isPlaying,
      controllerBeat: controller.transport.playheadBeat,
    );
    final total = math.max(1.0, ctx.totalSongBeats);
    final normPlay = (ctx.wrappedBeat / total).clamp(0.0, 1.0);

    canvas.drawRRect(
      RRect.fromRectAndRadius(
        Offset.zero & size,
        Radius.circular(hairlineOnly ? 0.0 : 4.0),
      ),
      Paint()..color = surfaceColor,
    );

    if (hairlineOnly) {
      if (ctx.isPlaying || ctx.songBeat > 1e-4) {
        canvas.drawRect(
          Rect.fromLTWH(0.0, 0.0, size.width * normPlay, size.height),
          Paint()
            ..color = activeAccent.withValues(
              alpha: ctx.isPlaying ? 0.82 : 0.45,
            ),
        );
      }
      return;
    }

    for (int i = 0; i < sections.length; i++) {
      final sec = sections[i];
      final x0 = (sec.startBeat / total) * size.width;
      final x1 = ((sec.startBeat + sec.durationBeats) / total) * size.width;
      final segW = math.max(2.0, x1 - x0);
      final isActive = ctx.activeSection?.cleanName == sec.cleanName;
      if (isActive) {
        canvas.drawRRect(
          RRect.fromRectAndRadius(
            Rect.fromLTWH(x0, 0.0, segW, size.height),
            const Radius.circular(3.5),
          ),
          Paint()
            ..color = activeAccent.withValues(
              alpha: ctx.isPlaying ? 0.16 : 0.10,
            ),
        );
      }
      if (i > 0) {
        canvas.drawLine(
          Offset(x0, 2.0),
          Offset(x0, size.height - 2.0),
          Paint()
            ..color = dividerColor
            ..strokeWidth = 0.8,
        );
      }
      if (segW >= 42.0) {
        final tp = TextPainter(
          text: TextSpan(
            text: '#${sec.cleanName}',
            style: TextStyle(
              fontFamily: AppConstants.monoFontFamily,
              fontSize: 10.0,
              height: 1.0,
              fontWeight: isActive ? FontWeight.w700 : FontWeight.w500,
              color: isActive ? activeAccent : labelColor,
              fontFeatures: const <FontFeature>[FontFeature.tabularFigures()],
            ),
          ),
          maxLines: 1,
          ellipsis: '…',
          textDirection: TextDirection.ltr,
        )..layout(maxWidth: segW - 10.0);
        tp
          ..paint(canvas, Offset(x0 + 5.0, (size.height - tp.height) * 0.5))
          ..dispose();
      }
    }

    // Playhead cursor line
    final px = (normPlay * size.width).clamp(1.0, size.width - 1.0);
    canvas.drawLine(
      Offset(px, 0.0),
      Offset(px, size.height),
      Paint()
        ..color = activeAccent.withValues(alpha: ctx.isPlaying ? 0.96 : 0.65)
        ..strokeWidth = 1.8,
    );
  }

  @override
  bool shouldRepaint(covariant CodePadSectionTimelinePainter oldDelegate) =>
      !identical(oldDelegate.sections, sections) ||
      oldDelegate.controller != controller ||
      oldDelegate.activeAccent != activeAccent ||
      oldDelegate.surfaceColor != surfaceColor ||
      oldDelegate.dividerColor != dividerColor ||
      oldDelegate.labelColor != labelColor ||
      oldDelegate.hairlineOnly != hairlineOnly;
}
