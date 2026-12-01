part of 'adaptive_studio_viewport.dart';

extension _CompactMixAndFxBodeExt on _CompactMixAndFxViewState {
  String? _resolveMobileAutomationTrack(String? selTrack) {
    final raw =
        (selTrack != null && selTrack.trim().isNotEmpty)
            ? selTrack.trim()
            : (controller.selectedInstrumentId ??
                controller.selectedArrangementTrackId ??
                '');
    final clean = raw.trim();
    return clean.isEmpty ? null : clean;
  }

  Widget _buildMobileBodePad({
    required String? selTrack,
    required StudioThemeData studioTheme,
    required bool isLightMode,
  }) {
    return LayoutBuilder(
      builder: (BuildContext context, BoxConstraints bodeBox) {
        void applyBodeTouch(Offset local, {required bool commit}) {
          final w = bodeBox.maxWidth <= 0 ? 1.0 : bodeBox.maxWidth;
          final h = bodeBox.maxHeight <= 0 ? 1.0 : bodeBox.maxHeight;
          final nx = (local.dx / w).clamp(0.0, 1.0);
          final ny = (1.0 - local.dy / h).clamp(0.0, 1.0);
          final hz = (20.0 * math.pow(1000.0, nx)).toDouble().clamp(
            20.0,
            20000.0,
          );
          final res = (0.1 + ny * 0.9).clamp(0.1, 1.0);
          _liveBodeDragNotifier.value = (hz, res);
          final targetTrack =
              controller.selectedInstrumentId ??
              controller.selectedArrangementTrackId;
          final autoTrack = _resolveMobileAutomationTrack(
            targetTrack ?? selTrack,
          );
          if (autoTrack != null) {
            controller.recordLiveAutomationSample('$autoTrack.cutoff', hz);
            controller.recordLiveAutomationSample('$autoTrack.res', res);
          }
          if (commit) {
            _liveBodeDragNotifier.value = null;
            controller.updateActiveTrackFilterCutoffHz(
              hz,
              trackId: targetTrack,
            );
            controller.updateActiveDeviceResonance(res, trackId: targetTrack);
            if (autoTrack != null) {
              controller.releaseLiveAutomationTouch('$autoTrack.cutoff');
              controller.releaseLiveAutomationTouch('$autoTrack.res');
            }
          } else {
            controller.updateActiveTrackFilterCutoffHzLive(
              hz,
              trackId: targetTrack,
            );
            controller.updateActiveDeviceResonanceLive(
              res,
              trackId: targetTrack,
            );
          }
        }

        return TonaZeroLatencyTap(
          gestureKey: const Key('mobile_mix_bode_pad'),
          behavior: HitTestBehavior.opaque,
          onPanStart:
              (DragStartDetails d) =>
                  applyBodeTouch(d.localPosition, commit: false),
          onPanUpdate:
              (DragUpdateDetails d) =>
                  applyBodeTouch(d.localPosition, commit: false),
          onPanEnd: (_) {
            final dragged = _liveBodeDragNotifier.value;
            _liveBodeDragNotifier.value = null;
            final hz =
                dragged?.$1 ??
                (controller.cutoffLensForTrack(selTrack)?.frequencyHzValue ??
                    controller.activeCutoffLens?.frequencyHzValue ??
                    controller.activeTrackFilterCutoffHz);
            final res =
                dragged?.$2 ??
                (controller.activeResonanceLens?.numericValue ??
                    controller.activeDeviceResonance);
            controller.updateActiveTrackFilterCutoffHz(hz, trackId: selTrack);
            controller.updateActiveDeviceResonance(res, trackId: selTrack);
            final autoTrack = _resolveMobileAutomationTrack(selTrack);
            if (autoTrack != null) {
              controller.releaseLiveAutomationTouch('$autoTrack.cutoff');
              controller.releaseLiveAutomationTouch('$autoTrack.res');
            }
          },
          onPanCancel: () => _liveBodeDragNotifier.value = null,
          onTapUp:
              (TapUpDetails d) => applyBodeTouch(d.localPosition, commit: true),
          onDoubleTap: () {
            _liveBodeDragNotifier.value = null;
            controller.setFilterCutoff(1000.0, trackId: selTrack);
            controller.setFilterResonance(0.30, trackId: selTrack);
          },
          child: ValueListenableBuilder<(double, double)?>(
            valueListenable: _liveBodeDragNotifier,
            builder: (BuildContext context, (double, double)? livePair, _) {
              final StudioThemeScope? scope = StudioThemeScope.maybeOf(context);
              final StudioThemeData? scopeMgrTheme = scope?.themeManager?.theme;
              final StudioThemeData effectiveTheme =
                  (scopeMgrTheme != null &&
                          (scopeMgrTheme.mode == StudioThemeMode.abletonLight ||
                              scopeMgrTheme.background.computeLuminance() >
                                  0.45))
                      ? scopeMgrTheme
                      : studioTheme;
              final bool effectiveLight =
                  isLightMode ||
                  effectiveTheme.mode == StudioThemeMode.abletonLight ||
                  effectiveTheme.background.computeLuminance() > 0.45;
              final curHz = (livePair?.$1 ??
                      controller
                          .cutoffLensForTrack(selTrack)
                          ?.frequencyHzValue ??
                      controller.activeCutoffLens?.frequencyHzValue ??
                      controller.activeTrackFilterCutoffHz)
                  .clamp(20.0, 20000.0);
              final curRes = (livePair?.$2 ??
                      controller.activeResonanceLens?.numericValue ??
                      controller.activeDeviceResonance)
                  .clamp(0.0, 1.0);
              return Container(
                key: const Key('mobile_mix_bode_card'),
                clipBehavior: Clip.antiAlias,
                decoration: BoxDecoration(
                  color:
                      effectiveLight
                          ? effectiveTheme.card
                          : const Color(0xFF070A10),
                  borderRadius: BorderRadius.circular(5.0),
                  border: Border.all(
                    color:
                        effectiveLight
                            ? effectiveTheme.divider
                            : const Color(0xFF263248),
                    width: 0.8,
                  ),
                ),
                child: CustomPaint(
                  painter: MobileFilterBodeCurvePainter(
                    cutoffHz: curHz,
                    resonance: curRes,
                    isLightMode: effectiveLight,
                  ),
                  child: const SizedBox.expand(),
                ),
              );
            },
          ),
        );
      },
    );
  }

  Widget _buildMobileMixKnobsRow({required String? selTrack}) {
    return LayoutBuilder(
      builder: (BuildContext context, BoxConstraints knobRowBox) {
        final StudioThemeData studioTheme = _resolveMobileViewportTheme(
          context,
          controller,
        );
        final bool isLightMode =
            studioTheme.mode == StudioThemeMode.abletonLight ||
            studioTheme.background.computeLuminance() > 0.45;
        final isTightKnobRow =
            knobRowBox.maxHeight.isFinite && knobRowBox.maxHeight < 72.0;
        final knobSize =
            isTightKnobRow
                ? (knobRowBox.maxHeight - 6.0).clamp(18.0, 32.0)
                : 38.0;
        final cutHz = (controller
                    .cutoffLensForTrack(selTrack)
                    ?.frequencyHzValue ??
                controller.activeCutoffLens?.frequencyHzValue ??
                controller.activeTrackFilterCutoffHz)
            .clamp(20.0, 20000.0);
        double denormCut(double v) =>
            (20.0 * math.pow(1000.0, v.clamp(0.0, 1.0))).toDouble();
        final resVal =
            controller.activeResonanceLens?.numericValue ??
            controller.activeDeviceResonance;
        final cutoffBinding = _resolveRotaryKnobTrackBinding(
          controller,
          trackId: selTrack,
          parameterId: 'cutoff',
        );
        final resBinding = _resolveRotaryKnobTrackBinding(
          controller,
          trackId: selTrack,
          parameterId: 'res',
        );
        final driveBinding = _resolveRotaryKnobTrackBinding(
          controller,
          trackId: selTrack,
          parameterId: 'drive',
        );
        final reverbBinding = _resolveRotaryKnobTrackBinding(
          controller,
          trackId: selTrack,
          parameterId: 'mix',
        );
        final autoTrack = _resolveMobileAutomationTrack(selTrack);
        final baseDrive = controller.activeDeviceDrive.clamp(0.0, 1.0);
        final baseReverbMix = controller.activeDeviceReverbMix.clamp(0.0, 1.0);
        return Row(
          mainAxisAlignment: MainAxisAlignment.spaceEvenly,
          children: <Widget>[
            KeyedSubtree(
              key: const Key('mobile_track_slider_0'),
              child: TonaRotaryKnob(
                key: const Key('mobile_mix_knob_cutoff'),
                paramId: cutoffBinding.paramId,
                peerGhostValue: cutoffBinding.peerGhostValue,
                peerGhostColor: cutoffBinding.peerGhostColor,
                peerGhostName: cutoffBinding.peerGhostName,
                label: 'Cutoff',
                normalizedValue: (math.log(cutHz / 20.0) / math.log(1000.0))
                    .clamp(0.0, 1.0),
                formattedValue: MobilePadPerformanceView.formatCutoffReadout(
                  cutHz,
                ),
                formatDragValue:
                    (double v) => MobilePadPerformanceView.formatCutoffReadout(
                      denormCut(v),
                    ),
                accentColor:
                    isLightMode
                        ? const Color(0xFF0369A1)
                        : AppConstants.accentCyan,
                size: knobSize,
                horizontalCompact: isTightKnobRow,
                onResetToDefault:
                    () => controller.setFilterCutoff(1000.0, trackId: selTrack),
                onChanged: (double v) {
                  final hz = denormCut(v);
                  controller.updateActiveTrackFilterCutoffHzLive(
                    hz,
                    trackId: selTrack,
                  );
                  if (autoTrack != null) {
                    controller.recordLiveAutomationSample(
                      '$autoTrack.cutoff',
                      hz,
                    );
                  }
                },
                onChangeEnd: (double v) {
                  final hz = denormCut(v);
                  controller.updateActiveTrackFilterCutoffHz(
                    hz,
                    trackId: selTrack,
                  );
                  if (autoTrack != null) {
                    controller.releaseLiveAutomationTouch(
                      '$autoTrack.cutoff',
                      fallbackBaselineValue: cutHz,
                    );
                  }
                },
              ),
            ),
            TonaRotaryKnob(
              key: const Key('mobile_mix_knob_resonance'),
              paramId: resBinding.paramId,
              peerGhostValue: resBinding.peerGhostValue,
              peerGhostColor: resBinding.peerGhostColor,
              peerGhostName: resBinding.peerGhostName,
              label: 'Res',
              normalizedValue:
                  resVal <= 1.0
                      ? resVal.clamp(0.0, 1.0)
                      : ((resVal - 0.1) / 9.9).clamp(0.0, 1.0),
              formattedValue:
                  resVal <= 1.0
                      ? '${(resVal * 100).round()}%'
                      : resVal.toStringAsFixed(2),
              formatDragValue:
                  (double v) =>
                      resVal <= 1.0
                          ? '${(v * 100).round()}%'
                          : (0.1 + v * 9.9).toStringAsFixed(2),
              accentColor:
                  isLightMode
                      ? const Color(0xFFB45309)
                      : AppConstants.accentAmber,
              size: knobSize,
              horizontalCompact: isTightKnobRow,
              onResetToDefault:
                  () => controller.setFilterResonance(0.30, trackId: selTrack),
              onChanged: (double v) {
                final nextRes = resVal <= 1.0 ? v : (0.1 + v * 9.9);
                controller.updateActiveDeviceResonanceLive(
                  nextRes,
                  trackId: selTrack,
                );
                if (autoTrack != null) {
                  controller.recordLiveAutomationSample(
                    '$autoTrack.res',
                    nextRes,
                  );
                }
              },
              onChangeEnd: (double v) {
                final nextRes = resVal <= 1.0 ? v : (0.1 + v * 9.9);
                controller.updateActiveDeviceResonance(
                  nextRes,
                  trackId: selTrack,
                );
                if (autoTrack != null) {
                  controller.releaseLiveAutomationTouch(
                    '$autoTrack.res',
                    fallbackBaselineValue: resVal,
                  );
                }
              },
            ),
            TonaRotaryKnob(
              key: const Key('mobile_mix_knob_drive'),
              paramId: driveBinding.paramId,
              peerGhostValue: driveBinding.peerGhostValue,
              peerGhostColor: driveBinding.peerGhostColor,
              peerGhostName: driveBinding.peerGhostName,
              label: 'Drive',
              normalizedValue: baseDrive,
              formattedValue: '${(baseDrive * 100).round()}%',
              formatDragValue: (double v) => '${(v * 100).round()}%',
              accentColor:
                  (baseDrive * 100).round() == 0
                      ? studioTheme.secondaryText
                      : (isLightMode
                          ? const Color(0xFFBE123C)
                          : AppConstants.accentRose),
              size: knobSize,
              horizontalCompact: isTightKnobRow,
              onResetToDefault:
                  () => controller.setSynthDrive(0.0, trackId: selTrack),
              onChanged: (double v) {
                controller.updateActiveDeviceDriveLive(v, trackId: selTrack);
                if (autoTrack != null) {
                  controller.recordLiveAutomationSample('$autoTrack.drive', v);
                }
              },
              onChangeEnd: (double v) {
                controller.updateActiveDeviceDrive(v, trackId: selTrack);
                if (autoTrack != null) {
                  controller.releaseLiveAutomationTouch(
                    '$autoTrack.drive',
                    fallbackBaselineValue: baseDrive,
                  );
                }
              },
            ),
            TonaRotaryKnob(
              key: const Key('mobile_mix_knob_reverb'),
              paramId: reverbBinding.paramId,
              peerGhostValue: reverbBinding.peerGhostValue,
              peerGhostColor: reverbBinding.peerGhostColor,
              peerGhostName: reverbBinding.peerGhostName,
              label: 'Mix',
              normalizedValue: baseReverbMix,
              formattedValue: '${(baseReverbMix * 100).round()}%',
              formatDragValue: (double v) => '${(v * 100).round()}%',
              accentColor:
                  (baseReverbMix * 100).round() == 0
                      ? studioTheme.secondaryText
                      : (isLightMode
                          ? const Color(0xFF6D28D9)
                          : AppConstants.accentLavender),
              size: knobSize,
              horizontalCompact: isTightKnobRow,
              onResetToDefault:
                  () => controller.setReverbMix(0.20, trackId: selTrack),
              onChanged: (double v) {
                controller.updateActiveDeviceReverbMixLive(
                  v,
                  trackId: selTrack,
                );
                if (autoTrack != null) {
                  controller.recordLiveAutomationSample('$autoTrack.mix', v);
                }
              },
              onChangeEnd: (double v) {
                controller.updateActiveDeviceReverbMix(v, trackId: selTrack);
                if (autoTrack != null) {
                  controller.releaseLiveAutomationTouch(
                    '$autoTrack.mix',
                    fallbackBaselineValue: baseReverbMix,
                  );
                }
              },
            ),
          ],
        );
      },
    );
  }
}

class MobileFilterBodeCurvePainter extends CustomPainter {
  const MobileFilterBodeCurvePainter({
    required this.cutoffHz,
    required this.resonance,
    this.isLightMode = false,
    this.filterMode = 'lpf',
    this.gainDb = 0.0,
  });
  final double cutoffHz, resonance, gainDb;
  final String filterMode;
  final bool isLightMode;

  Color get effectiveBackgroundColor =>
      isLightMode ? Colors.transparent : const Color(0xFF070A10);

  Color get effectiveGridColor =>
      isLightMode ? const Color(0xFFCBD5E1) : const Color(0xFF1E2638);

  Color get effectiveCurveColor =>
      isLightMode ? const Color(0xFF0369A1) : AppConstants.accentCyan;

  Color get effectiveHandleColor =>
      isLightMode ? const Color(0xFFB45309) : AppConstants.accentAmber;

  Color get effectiveInnerDotColor => isLightMode ? Colors.white : Colors.black;

  static double computeCurveY({
    required double t,
    required double normCutoff,
    required double resonance,
    required double height,
    String filterMode = 'lpf',
  }) {
    final norm = filterMode
        .toLowerCase()
        .replaceAll('_', '')
        .replaceAll('-', '');
    final passbandY = height * 0.52;
    final resClamped = resonance.clamp(0.0, 1.0);
    if (norm.contains('hpf') || norm.contains('highpass')) {
      final ratio = math.max(0.02, normCutoff) / math.max(0.005, t);
      final hpAtten = 1.0 / (1.0 + math.pow(ratio, 4.0));
      final bump =
          (0.4 + resClamped * 0.8) *
          math.exp(-math.pow((t - normCutoff) / 0.08, 2.0));
      final mag = (hpAtten + bump).clamp(0.0, 2.0);
      final rawY =
          mag >= 1.0
              ? passbandY - (mag - 1.0) * (height * 0.36)
              : passbandY + (1.0 - mag) * (height - 6.0 - passbandY);
      return rawY.clamp(6.0, math.max(6.0, height - 4.0));
    }
    if (norm.contains('notch')) {
      final width = (0.14 - resClamped * 0.08).clamp(0.03, 0.18);
      final dip = math.exp(-math.pow((t - normCutoff) / width, 2.0));
      return (passbandY + dip * (height - 8.0 - passbandY)).clamp(
        6.0,
        math.max(6.0, height - 4.0),
      );
    }
    if (norm.contains('bell') || norm.contains('peak')) {
      final width = (0.16 - resClamped * 0.09).clamp(0.03, 0.20);
      final bell = math.exp(-math.pow((t - normCutoff) / width, 2.0));
      return (passbandY - bell * (resClamped * 0.65 + 0.15) * (height * 0.38))
          .clamp(6.0, math.max(6.0, height - 4.0));
    }
    if (norm.contains('lowshelf')) {
      final w = 1.0 / (1.0 + math.exp((t - normCutoff) * 14.0));
      return (passbandY - w * (resClamped - 0.3) * (height * 0.42)).clamp(
        6.0,
        math.max(6.0, height - 4.0),
      );
    }
    if (norm.contains('highshelf')) {
      final w = 1.0 / (1.0 + math.exp(-(t - normCutoff) * 14.0));
      return (passbandY - w * (resClamped - 0.3) * (height * 0.42)).clamp(
        6.0,
        math.max(6.0, height - 4.0),
      );
    }
    final ratio = t / math.max(0.02, normCutoff);
    final lpAtten = 1.0 / (1.0 + math.pow(ratio, 6.0));
    final resBump =
        (0.5 + resClamped) *
        math.exp(-math.pow((t - normCutoff) / 0.08, 2.0)) *
        math.pow(ratio, 1.5);
    final mag = (lpAtten + resBump).clamp(0.0, 2.0);
    final rawY =
        mag >= 1.0
            ? passbandY - (mag - 1.0) * (height * 0.36)
            : passbandY + (1.0 - mag) * (height - 6.0 - passbandY);
    return rawY.clamp(6.0, math.max(6.0, height - 4.0));
  }

  @override
  void paint(Canvas canvas, Size size) {
    final bgRect = Offset.zero & size;
    if (!isLightMode) {
      canvas.drawRRect(
        RRect.fromRectAndRadius(bgRect, const Radius.circular(5.0)),
        Paint()..color = effectiveBackgroundColor,
      );
    }
    final gridPaint =
        Paint()
          ..color = effectiveGridColor
          ..strokeWidth = 0.7;
    for (int i = 1; i < 4; i++) {
      canvas.drawLine(
        Offset(0, size.height * (i / 4.0)),
        Offset(size.width, size.height * (i / 4.0)),
        gridPaint,
      );
      canvas.drawLine(
        Offset(size.width * (i / 4.0), 0),
        Offset(size.width * (i / 4.0), size.height),
        gridPaint,
      );
    }
    final normCutoff = (math.log(cutoffHz.clamp(20.0, 20000.0) / 20.0) /
            math.log(1000.0))
        .clamp(0.05, 0.95);
    final cutoffX = normCutoff * size.width;
    final peakY = computeCurveY(
      t: normCutoff,
      normCutoff: normCutoff,
      resonance: resonance,
      height: size.height,
      filterMode: filterMode,
    );
    final samples = <double>[for (int i = 0; i <= 64; i++) i / 64.0, normCutoff]
      ..sort();
    final path =
        Path()..moveTo(
          0,
          computeCurveY(
            t: 0.0,
            normCutoff: normCutoff,
            resonance: resonance,
            height: size.height,
            filterMode: filterMode,
          ),
        );
    for (int i = 1; i < samples.length; i++) {
      final t = samples[i];
      path.lineTo(
        t * size.width,
        computeCurveY(
          t: t,
          normCutoff: normCutoff,
          resonance: resonance,
          height: size.height,
          filterMode: filterMode,
        ),
      );
    }
    final fillPath =
        Path.from(path)
          ..lineTo(size.width, size.height)
          ..lineTo(0, size.height)
          ..close();
    final curveColor = effectiveCurveColor;
    final handleColor = effectiveHandleColor;
    canvas.drawPath(
      fillPath,
      Paint()
        ..shader = LinearGradient(
          begin: Alignment.topCenter,
          end: Alignment.bottomCenter,
          colors:
              isLightMode
                  ? const <Color>[Color(0x380369A1), Color(0x050369A1)]
                  : const <Color>[Color(0x4400E5FF), Color(0x0500E5FF)],
        ).createShader(bgRect),
    );
    canvas.drawPath(
      path,
      Paint()
        ..color = curveColor
        ..style = PaintingStyle.stroke
        ..strokeWidth = 2.0,
    );
    canvas.drawCircle(
      Offset(cutoffX, peakY),
      5.0,
      Paint()..color = handleColor,
    );
    canvas.drawCircle(
      Offset(cutoffX, peakY),
      2.2,
      Paint()..color = effectiveInnerDotColor,
    );
  }

  @override
  bool shouldRepaint(covariant MobileFilterBodeCurvePainter oldDelegate) =>
      oldDelegate.cutoffHz != cutoffHz ||
      oldDelegate.resonance != resonance ||
      oldDelegate.filterMode != filterMode ||
      oldDelegate.gainDb != gainDb ||
      oldDelegate.isLightMode != isLightMode;
}
