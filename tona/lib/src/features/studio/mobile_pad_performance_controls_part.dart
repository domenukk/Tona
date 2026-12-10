part of 'mobile_pad_performance_view.dart';

extension _MobilePadPerformanceControlsPart on _MobilePadPerformanceViewState {
  Widget _buildMacroPerformanceKnobRow() {
    final ctrl = widget.controller;
    return ListenableBuilder(
      listenable: Listenable.merge(<Listenable?>[
        ctrl,
        ctrl?.themeManager,
        StudioThemeScope.maybeOf(context)?.themeManager,
      ]),
      builder: (BuildContext context, _) {
        final selTrack =
            ctrl?.selectedInstrumentId ?? ctrl?.selectedArrangementTrackId;
        final rawRes = ctrl?.activeDeviceResonance ?? 0.5;
        final normRes =
            rawRes <= 1.0
                ? rawRes.clamp(0.0, 1.0)
                : ((rawRes - 0.1) / (10.0 - 0.1)).clamp(0.0, 1.0);
        final rawCut = (ctrl?.cutoffLensForTrack(selTrack)?.frequencyHzValue ??
                ctrl?.activeCutoffLens?.frequencyHzValue ??
                ctrl?.activeTrackFilterCutoffHz ??
                2000.0)
            .clamp(20.0, 20000.0);
        final normCut = (math.log(rawCut / 20.0) / math.log(1000.0)).clamp(
          0.0,
          1.0,
        );
        return Container(
          key: const Key('mobile_macro_knob_row'),
          padding: const EdgeInsets.symmetric(horizontal: 8, vertical: 4),
          decoration: BoxDecoration(
            color: Colors.transparent,
            borderRadius: BorderRadius.circular(5.0),
            border: Border.all(color: Colors.transparent, width: 0.8),
          ),
          child: Row(
            mainAxisAlignment: MainAxisAlignment.spaceAround,
            children: <Widget>[
              _buildMacroKnob(
                key: const Key('mobile_macro_knob_cutoff'),
                label: 'Cutoff',
                valueText: MobilePadPerformanceView.formatCutoffReadout(rawCut),
                normValue: normCut,
                accentColor: AppConstants.accentCyan,
                onReset: () {
                  if (ctrl == null) return;
                  ctrl.updateActiveTrackFilterCutoffHz(
                    1000.0,
                    trackId: selTrack,
                  );
                  _refreshPadState(() {});
                },
                onDelta: (double dy) {
                  if (ctrl == null) return;
                  final curCutHz = (ctrl
                              .cutoffLensForTrack(selTrack)
                              ?.frequencyHzValue ??
                          ctrl.activeCutoffLens?.frequencyHzValue ??
                          ctrl.activeTrackFilterCutoffHz)
                      .clamp(20.0, 20000.0);
                  final curNorm = (math.log(curCutHz / 20.0) / math.log(1000.0))
                      .clamp(0.0, 1.0);
                  final nextNorm = (curNorm - dy * 0.006).clamp(0.0, 1.0);
                  final next = 20.0 * math.pow(1000.0, nextNorm).toDouble();
                  ctrl.updateActiveTrackFilterCutoffHz(next, trackId: selTrack);
                  _refreshPadState(() {});
                },
              ),
              _buildMacroKnob(
                key: const Key('mobile_macro_knob_resonance'),
                label: 'Res',
                valueText: '${(normRes * 100).round()}%',
                normValue: normRes,
                accentColor: AppConstants.accentAmber,
                onReset: () {
                  if (ctrl == null) return;
                  ctrl.updateActiveDeviceResonance(0.50, trackId: selTrack);
                  _refreshPadState(() {});
                },
                onDelta: (double dy) {
                  if (ctrl == null) return;
                  final current = ctrl.activeDeviceResonance;
                  final next =
                      current <= 1.0
                          ? (current - dy * 0.01).clamp(0.0, 1.0)
                          : (current - dy * 0.05).clamp(0.1, 10.0);
                  ctrl.updateActiveDeviceResonance(next, trackId: selTrack);
                  _refreshPadState(() {});
                },
              ),
              _buildMacroKnob(
                key: const Key('mobile_macro_knob_drive'),
                label: 'Drive',
                valueText:
                    '${((ctrl?.activeDeviceDrive ?? 0.0) * 100).round()}%',
                normValue: (ctrl?.activeDeviceDrive ?? 0.0).clamp(0.0, 1.0),
                accentColor: AppConstants.accentRose,
                onReset: () {
                  if (ctrl == null) return;
                  ctrl.updateActiveDeviceDrive(0.0, trackId: selTrack);
                  _refreshPadState(() {});
                },
                onDelta: (double dy) {
                  if (ctrl == null) return;
                  final current = ctrl.activeDeviceDrive;
                  final next = (current - dy * 0.01).clamp(0.0, 1.0);
                  ctrl.updateActiveDeviceDrive(next, trackId: selTrack);
                  _refreshPadState(() {});
                },
              ),
              _buildMacroKnob(
                key: const Key('mobile_macro_knob_mix'),
                label: 'Mix',
                valueText:
                    '${((ctrl?.activeDeviceReverbMix ?? 0.2) * 100).round()}%',
                normValue: (ctrl?.activeDeviceReverbMix ?? 0.2).clamp(0.0, 1.0),
                accentColor: AppConstants.accentLavender,
                onReset: () {
                  if (ctrl == null) return;
                  ctrl.updateActiveDeviceReverbMix(0.20, trackId: selTrack);
                  _refreshPadState(() {});
                },
                onDelta: (double dy) {
                  if (ctrl == null) return;
                  final current = ctrl.activeDeviceReverbMix;
                  final next = (current - dy * 0.01).clamp(0.0, 1.0);
                  ctrl.updateActiveDeviceReverbMix(next, trackId: selTrack);
                  _refreshPadState(() {});
                },
              ),
            ],
          ),
        );
      },
    );
  }

  Widget _buildMacroKnob({
    required Key key,
    required String label,
    required String valueText,
    required double normValue,
    required Color accentColor,
    required void Function(double dy) onDelta,
    VoidCallback? onReset,
  }) {
    final isLightMode =
        _studioTheme.mode == StudioThemeMode.abletonLight ||
        _studioTheme.background.computeLuminance() > 0.45;
    final isZero = normValue <= 0.005;
    final effectiveAccent =
        isZero
            ? _studioTheme.secondaryText
            : ((isLightMode && accentColor.computeLuminance() > 0.30)
                ? Color.lerp(accentColor, const Color(0xFF0F172A), 0.48)!
                : accentColor);
    return GestureDetector(
      key: key,
      behavior: HitTestBehavior.opaque,
      onDoubleTap: onReset,
      onVerticalDragUpdate: (DragUpdateDetails d) => onDelta(d.delta.dy),
      child: SizedBox(
        width: 84.0,
        height: 44.0,
        child: Padding(
          padding: const EdgeInsets.symmetric(horizontal: 2.0, vertical: 2.0),
          child: Row(
            mainAxisSize: MainAxisSize.min,
            children: <Widget>[
              SizedBox(
                width: 20.0,
                height: 20.0,
                child: CustomPaint(
                  painter: _MiniMacroArcGaugePainter(
                    normValue: normValue,
                    accentColor: effectiveAccent,
                    trackColor: _studioTheme.divider,
                    needleColor:
                        isZero
                            ? _studioTheme.secondaryText
                            : _studioTheme.primaryText,
                    isLightMode: isLightMode,
                  ),
                ),
              ),
              const SizedBox(width: 4.0),
              Expanded(
                child: Column(
                  mainAxisSize: MainAxisSize.min,
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: <Widget>[
                    Container(
                      key: Key(
                        'mobile_macro_label_badge_${label.toLowerCase()}',
                      ),
                      height: 14.0,
                      padding: const EdgeInsets.symmetric(horizontal: 2.0),
                      decoration: BoxDecoration(
                        color: Colors.transparent,
                        borderRadius: BorderRadius.circular(5.0),
                        border: Border.all(
                          color: Colors.transparent,
                          width: 0.8,
                        ),
                      ),
                      child: Align(
                        alignment: Alignment.centerLeft,
                        child: Text(
                          label,
                          maxLines: 1,
                          softWrap: false,
                          overflow: TextOverflow.clip,
                          style: TextStyle(
                            fontFamily: AppConstants.monoFontFamily,
                            fontSize: 10.0,
                            height: 1.0,
                            fontWeight: FontWeight.w700,
                            fontFeatures: const <FontFeature>[
                              FontFeature.tabularFigures(),
                            ],
                            color: _studioTheme.secondaryText,
                          ),
                        ),
                      ),
                    ),
                    const SizedBox(height: 1.0),
                    SizedBox(
                      width: 48.0,
                      height: 16.0,
                      child: Container(
                        key: Key(
                          'mobile_macro_value_badge_${label.toLowerCase()}',
                        ),
                        alignment: Alignment.centerLeft,
                        padding: const EdgeInsets.symmetric(horizontal: 2.0),
                        decoration: BoxDecoration(
                          color: Colors.transparent,
                          borderRadius: BorderRadius.circular(5.0),
                          border: Border.all(
                            color: Colors.transparent,
                            width: 0.8,
                          ),
                        ),
                        child: Text(
                          valueText,
                          maxLines: 1,
                          softWrap: false,
                          overflow: TextOverflow.clip,
                          style: TextStyle(
                            fontFamily: AppConstants.monoFontFamily,
                            fontSize: 10.0,
                            height: 1.0,
                            fontWeight: FontWeight.w800,
                            fontFeatures: const <FontFeature>[
                              FontFeature.tabularFigures(),
                            ],
                            color: effectiveAccent,
                          ),
                        ),
                      ),
                    ),
                  ],
                ),
              ),
            ],
          ),
        ),
      ),
    );
  }

  Widget _buildAuroraThumbMixerStrip() {
    final ctrl = widget.controller;
    return ListenableBuilder(
      listenable: Listenable.merge(<Listenable?>[
        ctrl,
        ctrl?.telemetryNotifier,
        ctrl?.themeManager,
        StudioThemeScope.maybeOf(context)?.themeManager,
      ]),
      builder: (BuildContext context, Widget? _) {
        final videoTrackIds = <String>{
          if (ctrl != null)
            for (final inst in ctrl.lens.instruments)
              if (inst.moduleType.toLowerCase().contains('video') ||
                  inst.instrumentId.toLowerCase() == 'stage')
                inst.instrumentId.toLowerCase(),
          'stage',
        };
        final strips = (ctrl?.arrangementTrackStrips ??
                const <ArrangementTrackStrip>[])
            .where(
              (ArrangementTrackStrip s) =>
                  !videoTrackIds.contains(s.trackId.toLowerCase()) &&
                  !videoTrackIds.contains(s.name.toLowerCase()),
            )
            .toList(growable: false);
        double thumbDbToNorm(double db) {
          final clamped = db.clamp(-36.0, 6.0);
          if (clamped <= 0.0) {
            return (0.06 + ((clamped + 36.0) / 36.0) * 0.62).clamp(0.06, 0.68);
          }
          return (0.68 + (clamped / 6.0) * 0.32).clamp(0.68, 1.0);
        }

        double thumbNormToDb(double norm) {
          final n = norm.clamp(0.0, 1.0);
          if (n <= 0.68) {
            final t = ((n - 0.06) / 0.62).clamp(0.0, 1.0);
            return (-36.0 + t * 36.0).clamp(-36.0, 0.0);
          }
          final t = ((n - 0.68) / 0.32).clamp(0.0, 1.0);
          return (t * 6.0).clamp(0.0, 6.0);
        }

        final channels =
            strips.isNotEmpty
                ? strips
                    .map((ArrangementTrackStrip s) {
                      final normLevel =
                          s.isMuted ? 0.04 : thumbDbToNorm(s.volumeDb);
                      return (
                        trackId: s.trackId,
                        name: s.name,
                        level: normLevel,
                        color: s.isMuted ? AppConstants.mutedText : s.color,
                        db: s.isMuted ? 'Mute' : s.volumeDb.toStringAsFixed(1),
                      );
                    })
                    .toList(growable: false)
                : (ctrl != null && ctrl.lens.instruments.isNotEmpty
                    ? ctrl.lens.instruments
                        .map(
                          (inst) => (
                            trackId: inst.instrumentId,
                            name: inst.instrumentId,
                            level: 0.68,
                            color: AppConstants.accentCyan,
                            db: '0.0',
                          ),
                        )
                        .toList(growable: false)
                    : const <
                      ({
                        String trackId,
                        String name,
                        double level,
                        Color color,
                        String db,
                      })
                    >[]);
        final notifierTele = ctrl?.telemetryNotifier.value;
        final baseTele = ctrl?.telemetry;
        final rawPeakL = math.max(
          notifierTele?.peakL ?? 0.0,
          baseTele?.peakL ?? 0.0,
        );
        final rawPeakR = math.max(
          notifierTele?.peakR ?? 0.0,
          baseTele?.peakR ?? 0.0,
        );
        final rmsL = math.max(notifierTele?.rmsL ?? 0.0, baseTele?.rmsL ?? 0.0);
        final rmsR = math.max(notifierTele?.rmsR ?? 0.0, baseTele?.rmsR ?? 0.0);
        final rawLufs =
            (notifierTele != null && notifierTele.integratedLufs > -69.0)
                ? notifierTele.integratedLufs
                : (baseTele?.integratedLufs ?? -70.0);
        final currentBeat = math.max(
          notifierTele?.currentBeat ?? 0.0,
          baseTele?.currentBeat ?? 0.0,
        );
        final lufsFallbackPeak =
            rawLufs > -69.0 ? ((rawLufs + 60.0) / 60.0).clamp(0.08, 0.95) : 0.0;
        final effPeakL = rawPeakL >= 0.05 ? rawPeakL : lufsFallbackPeak;
        final effPeakR = rawPeakR >= 0.05 ? rawPeakR : lufsFallbackPeak;
        final hasSignal =
            effPeakL > 0.0001 ||
            effPeakR > 0.0001 ||
            rmsL > 0.0001 ||
            rmsR > 0.0001;
        final isPlaying =
            (ctrl?.isPlaying ?? false) ||
            (notifierTele?.isRunning ?? false) ||
            (baseTele?.isRunning ?? false) ||
            (hasSignal &&
                (currentBeat > 0.0 || !identical(notifierTele, baseTele)));
        double linearPeakToMeterFill(double linPeak) {
          if (linPeak <= 0.0001) return 0.0;
          final dbfs = 20.0 * math.log(linPeak) / math.ln10;
          return ((dbfs + 48.0) / 48.0).clamp(0.06, 1.0);
        }

        final peakL = !isPlaying ? 0.0 : effPeakL.clamp(0.0, 1.0);
        final peakR = !isPlaying ? 0.0 : effPeakR.clamp(0.0, 1.0);
        final meterFillL = !isPlaying ? 0.0 : linearPeakToMeterFill(peakL);
        final meterFillR = !isPlaying ? 0.0 : linearPeakToMeterFill(peakR);
        final masterDb = ctrl?.masterVolumeDb ?? 0.0;
        final meanSq = 0.5 * (rmsL * rmsL + rmsR * rmsR);
        final peakSq = 0.25 * (peakL * peakL + peakR * peakR);
        final pwr = meanSq > 1e-9 ? meanSq : peakSq;
        final lufs =
            rawLufs > -69.0
                ? rawLufs
                : (pwr > 1e-9
                    ? (-0.691 + 10.0 * math.log(pwr) / math.ln10).clamp(
                      -70.0,
                      0.0,
                    )
                    : -70.0);
        final String masterReadout =
            masterDb != 0.0
                ? '${masterDb > 0 ? "+" : ""}${masterDb.toStringAsFixed(1)} dB'
                : (lufs <= -69.0
                    ? AppConstants.idleLufsReadout
                    : '${lufs.toStringAsFixed(1)} LUFS');
        final isLightMode =
            _studioTheme.mode == StudioThemeMode.abletonLight ||
            _studioTheme.background.computeLuminance() > 0.45;

        const double thumbMixerStripHeight = 102.0;
        const double thumbLabelTouchHeight = 32.0;
        const double thumbFaderVisualWidth = 15.0;
        const double thumbFaderMinTouchWidth = 36.0;
        return Container(
          key: const Key('mobile_thumb_mixer_strip'),
          height: thumbMixerStripHeight,
          padding: const EdgeInsets.symmetric(horizontal: 8, vertical: 5),
          decoration: BoxDecoration(
            color: Colors.transparent,
            borderRadius: BorderRadius.circular(5.0),
            border: Border.all(color: Colors.transparent, width: 0.8),
          ),
          child: Row(
            children: <Widget>[
              Expanded(
                child: ClipRect(
                  child: LayoutBuilder(
                    builder: (BuildContext context, BoxConstraints stripBox) {
                      final availW =
                          stripBox.maxWidth > 0 ? stripBox.maxWidth : 280.0;
                      final colDenom = math.max(
                        1,
                        math.min(channels.length, 6),
                      );
                      final colW = math.max(46.0, availW / colDenom);
                      String compactThumbName(String raw, double width) {
                        final maxPlain = width < 50.0 ? 7 : 10;
                        final hasSep = raw.contains('_') || raw.contains(' ');
                        if (width >= 56.0 ||
                            raw.length <= maxPlain ||
                            !hasSep) {
                          return raw;
                        }
                        final parts =
                            raw.contains('_') ? raw.split('_') : raw.split(' ');
                        final maxPfx = width < 50.0 ? 3 : 4;
                        final maxSfx = width < 50.0 ? 3 : 4;
                        final pfx =
                            parts.first.length > maxPfx
                                ? parts.first.substring(0, maxPfx)
                                : parts.first;
                        final sfx =
                            parts.last.length > maxSfx
                                ? parts.last.substring(0, maxSfx)
                                : parts.last;
                        return '${pfx}_$sfx';
                      }

                      return SingleChildScrollView(
                        key: const Key('mobile_thumb_mixer_scroll'),
                        scrollDirection: Axis.horizontal,
                        child: Row(
                          children: <Widget>[
                            for (final ch in channels)
                              () {
                                final isSelectedCh =
                                    ctrl != null &&
                                    (ctrl.selectedInstrumentId == ch.trackId ||
                                        (ctrl.selectedInstrumentId == null &&
                                            ctrl.selectedArrangementTrackId ==
                                                ch.trackId));
                                final effectiveChColor =
                                    (isLightMode &&
                                            ch.color.computeLuminance() > 0.22)
                                        ? Color.lerp(
                                          ch.color,
                                          const Color(0xFF0F172A),
                                          0.58,
                                        )!
                                        : ch.color;
                                final pillLabelColor =
                                    isSelectedCh
                                        ? effectiveChColor
                                        : _studioTheme.secondaryText;
                                return SizedBox(
                                  width: colW,
                                  child: Padding(
                                    padding: const EdgeInsets.symmetric(
                                      horizontal: 1,
                                    ),
                                    child: Column(
                                      children: <Widget>[
                                        InkWell(
                                          key: Key(
                                            'mobile_thumb_mute_${ch.trackId}',
                                          ),
                                          onTap:
                                              ctrl == null
                                                  ? null
                                                  : _bindTapWithDoubleTap(
                                                    'thumb_mute_${ch.trackId}',
                                                    onTap: () {
                                                      if (ctrl.selectedInstrumentId !=
                                                          ch.trackId) {
                                                        ctrl.selectInstrument(
                                                          ch.trackId,
                                                        );
                                                      } else {
                                                        ctrl.toggleTrackMute(
                                                          ch.trackId,
                                                        );
                                                      }
                                                      _refreshPadState(() {});
                                                    },
                                                    onDoubleTap: () {
                                                      ctrl.updateTrackVolume(
                                                        ch.trackId,
                                                        0.0,
                                                      );
                                                      _refreshPadState(() {});
                                                    },
                                                  ),
                                          borderRadius: BorderRadius.circular(
                                            5.0,
                                          ),
                                          child: Container(
                                            key: Key(
                                              'mobile_thumb_label_badge_${ch.trackId}',
                                            ),
                                            constraints: const BoxConstraints(
                                              minWidth: 40.0,
                                              minHeight: thumbLabelTouchHeight,
                                            ),
                                            height: thumbLabelTouchHeight,
                                            padding: const EdgeInsets.symmetric(
                                              horizontal: 5.0,
                                            ),
                                            decoration: BoxDecoration(
                                              color:
                                                  isSelectedCh
                                                      ? _studioTheme
                                                          .interactiveSurface
                                                      : Colors.transparent,
                                              borderRadius:
                                                  BorderRadius.circular(5.0),
                                              border:
                                                  isSelectedCh
                                                      ? Border.all(
                                                        color: effectiveChColor
                                                            .withValues(
                                                              alpha: 0.45,
                                                            ),
                                                        width: 0.8,
                                                      )
                                                      : null,
                                            ),
                                            child: Center(
                                              widthFactor: 1.0,
                                              child: Text(
                                                compactThumbName(ch.name, colW),
                                                key: Key(
                                                  'mobile_thumb_label_${ch.trackId}',
                                                ),
                                                maxLines: 1,
                                                softWrap: false,
                                                overflow: TextOverflow.clip,
                                                textHeightBehavior:
                                                    const TextHeightBehavior(
                                                      applyHeightToFirstAscent:
                                                          false,
                                                      applyHeightToLastDescent:
                                                          false,
                                                    ),
                                                style: TextStyle(
                                                  fontFamily:
                                                      AppConstants
                                                          .monoFontFamily,
                                                  fontSize: 10.0,
                                                  height: 1.0,
                                                  letterSpacing:
                                                      ch.name.length >= 10
                                                          ? -1.10
                                                          : (ch.name.length > 8
                                                              ? -0.90
                                                              : (ch.name.length >=
                                                                      6
                                                                  ? -0.60
                                                                  : -0.25)),
                                                  fontWeight: FontWeight.w800,
                                                  fontFeatures: const <
                                                    FontFeature
                                                  >[
                                                    FontFeature.tabularFigures(),
                                                  ],
                                                  color: pillLabelColor,
                                                ),
                                              ),
                                            ),
                                          ),
                                        ),
                                        const SizedBox(height: 2),
                                        Expanded(
                                          child: LayoutBuilder(
                                            builder: (
                                              BuildContext context,
                                              BoxConstraints faderBox,
                                            ) {
                                              final h =
                                                  faderBox.maxHeight > 0
                                                      ? faderBox.maxHeight
                                                      : 44.0;
                                              void applyThumbDrag(
                                                double localDy,
                                              ) {
                                                if (ctrl == null) return;
                                                final norm = (1.0 -
                                                        (localDy / h))
                                                    .clamp(0.0, 1.0);
                                                final db = thumbNormToDb(norm);
                                                ctrl.updateTrackVolume(
                                                  ch.trackId,
                                                  db,
                                                );
                                                _refreshPadState(() {});
                                              }

                                              final unityFromBottom =
                                                  (h - 1.6) * 0.68;

                                              return TonaZeroLatencyTap(
                                                gestureKey: Key(
                                                  'mobile_thumb_fader_${ch.trackId}',
                                                ),
                                                behavior:
                                                    HitTestBehavior.opaque,
                                                onDoubleTap:
                                                    ctrl == null
                                                        ? null
                                                        : () {
                                                          ctrl.updateTrackVolume(
                                                            ch.trackId,
                                                            0.0,
                                                          );
                                                          _refreshPadState(
                                                            () {},
                                                          );
                                                        },
                                                onTapDown:
                                                    (TapDownDetails d) =>
                                                        applyThumbDrag(
                                                          d.localPosition.dy,
                                                        ),
                                                onVerticalDragUpdate:
                                                    (DragUpdateDetails d) =>
                                                        applyThumbDrag(
                                                          d.localPosition.dy,
                                                        ),
                                                child: SizedBox(
                                                  width: math.max(
                                                    thumbFaderMinTouchWidth,
                                                    colW - 2.0,
                                                  ),
                                                  child: Center(
                                                    child: Container(
                                                      width:
                                                          thumbFaderVisualWidth,
                                                      clipBehavior:
                                                          Clip.hardEdge,
                                                      decoration: BoxDecoration(
                                                        color:
                                                            _studioTheme
                                                                .surface,
                                                        borderRadius:
                                                            BorderRadius.circular(
                                                              5.0,
                                                            ),
                                                        border: Border.all(
                                                          color:
                                                              effectiveChColor
                                                                  .withValues(
                                                                    alpha: 0.42,
                                                                  ),
                                                          width: 0.8,
                                                        ),
                                                      ),
                                                      child: Stack(
                                                        alignment:
                                                            Alignment
                                                                .bottomCenter,
                                                        children: <Widget>[
                                                          Positioned(
                                                            left: 1.5,
                                                            right: 1.5,
                                                            bottom:
                                                                unityFromBottom,
                                                            child: Container(
                                                              height: 1.0,
                                                              color: _studioTheme
                                                                  .secondaryText
                                                                  .withValues(
                                                                    alpha: 0.38,
                                                                  ),
                                                            ),
                                                          ),
                                                          FractionallySizedBox(
                                                            heightFactor:
                                                                ch.level,
                                                            widthFactor: 1.0,
                                                            child: Container(
                                                              decoration: BoxDecoration(
                                                                color: effectiveChColor.withValues(
                                                                  alpha:
                                                                      isLightMode
                                                                          ? 0.42
                                                                          : 0.38,
                                                                ),
                                                                border: Border(
                                                                  top: BorderSide(
                                                                    color:
                                                                        effectiveChColor,
                                                                    width: 2.2,
                                                                  ),
                                                                ),
                                                              ),
                                                            ),
                                                          ),
                                                        ],
                                                      ),
                                                    ),
                                                  ),
                                                ),
                                              );
                                            },
                                          ),
                                        ),
                                        const SizedBox(height: 2),
                                        GestureDetector(
                                          behavior: HitTestBehavior.opaque,
                                          onDoubleTap:
                                              ctrl == null
                                                  ? null
                                                  : () {
                                                    ctrl.updateTrackVolume(
                                                      ch.trackId,
                                                      0.0,
                                                    );
                                                    _refreshPadState(() {});
                                                  },
                                          child: Container(
                                            key: Key(
                                              'mobile_thumb_db_badge_${ch.trackId}',
                                            ),
                                            height: 16.0,
                                            padding: const EdgeInsets.symmetric(
                                              horizontal: 5.0,
                                            ),
                                            decoration: BoxDecoration(
                                              color: Colors.transparent,
                                              borderRadius:
                                                  BorderRadius.circular(5.0),
                                              border: Border.all(
                                                color: Colors.transparent,
                                                width: 0.8,
                                              ),
                                            ),
                                            child: Center(
                                              widthFactor: 1.0,
                                              child: Text(
                                                ch.db,
                                                maxLines: 1,
                                                overflow: TextOverflow.clip,
                                                style: TextStyle(
                                                  fontFamily:
                                                      AppConstants
                                                          .monoFontFamily,
                                                  fontSize: 10.0,
                                                  height: 1.0,
                                                  fontFeatures: const <
                                                    FontFeature
                                                  >[
                                                    FontFeature.tabularFigures(),
                                                  ],
                                                  color:
                                                      _studioTheme
                                                          .secondaryText,
                                                ),
                                              ),
                                            ),
                                          ),
                                        ),
                                      ],
                                    ),
                                  ),
                                );
                              }(),
                          ],
                        ),
                      );
                    },
                  ),
                ),
              ),
              Container(
                width: 0.8,
                margin: const EdgeInsets.symmetric(horizontal: 4),
                color: _studioTheme.divider,
              ),
              GestureDetector(
                key: const Key('mobile_thumb_master_fader'),
                behavior: HitTestBehavior.opaque,
                onDoubleTap:
                    ctrl == null
                        ? null
                        : () {
                          ctrl.setMasterVolumeDb(0.0);
                          _refreshPadState(() {});
                        },
                onVerticalDragUpdate:
                    ctrl == null
                        ? null
                        : (DragUpdateDetails d) {
                          ctrl.setMasterVolumeDb(
                            (ctrl.masterVolumeDb - d.delta.dy * 0.4).clamp(
                              -36.0,
                              6.0,
                            ),
                          );
                          _refreshPadState(() {});
                        },
                child: Column(
                  mainAxisAlignment: MainAxisAlignment.spaceBetween,
                  children: <Widget>[
                    Container(
                      key: const Key('mobile_thumb_master_label_badge'),
                      height: 15.0,
                      padding: const EdgeInsets.symmetric(horizontal: 4.0),
                      decoration: BoxDecoration(
                        color: Colors.transparent,
                        borderRadius: BorderRadius.circular(5.0),
                        border: Border.all(
                          color: Colors.transparent,
                          width: 0.8,
                        ),
                      ),
                      child: Center(
                        widthFactor: 1.0,
                        child: Text(
                          'Mst',
                          style: TextStyle(
                            fontFamily: AppConstants.monoFontFamily,
                            fontSize: 10.0,
                            height: 1.0,
                            fontWeight: FontWeight.w800,
                            fontFeatures: const <FontFeature>[
                              FontFeature.tabularFigures(),
                            ],
                            color: _studioTheme.secondaryText,
                          ),
                        ),
                      ),
                    ),
                    Expanded(
                      child: Padding(
                        padding: const EdgeInsets.symmetric(vertical: 2),
                        child: Row(
                          mainAxisSize: MainAxisSize.min,
                          children: <Widget>[
                            _buildMiniLedBar(meterFillL, 'L'),
                            const SizedBox(width: 2.5),
                            _buildMiniLedBar(meterFillR, 'R'),
                          ],
                        ),
                      ),
                    ),
                    KeyedSubtree(
                      key: const Key('mobile_master_lufs_badge'),
                      child: GestureDetector(
                        behavior: HitTestBehavior.opaque,
                        onDoubleTap:
                            ctrl == null
                                ? null
                                : () {
                                  ctrl.setMasterVolumeDb(0.0);
                                  _refreshPadState(() {});
                                },
                        child: SizedBox(
                          width: 62.0,
                          height: 16.0,
                          child: Container(
                            key: const Key('mobile_thumb_master_readout_badge'),
                            alignment: Alignment.center,
                            padding: const EdgeInsets.symmetric(
                              horizontal: 2.0,
                            ),
                            decoration: BoxDecoration(
                              color: Colors.transparent,
                              borderRadius: BorderRadius.circular(5.0),
                              border: Border.all(
                                color: Colors.transparent,
                                width: 0.8,
                              ),
                            ),
                            child: Text(
                              masterReadout,
                              key: const Key(
                                'mobile_thumb_master_readout_text',
                              ),
                              maxLines: 1,
                              softWrap: false,
                              overflow: TextOverflow.clip,
                              style: TextStyle(
                                fontFamily: AppConstants.monoFontFamily,
                                fontSize: 10.0,
                                height: 1.0,
                                letterSpacing: -0.50,
                                fontFeatures: const <FontFeature>[
                                  FontFeature.tabularFigures(),
                                ],
                                color:
                                    masterDb == 0.0 && lufs <= -69.0
                                        ? _studioTheme.secondaryText
                                        : (isLightMode
                                            ? const Color(0xFF0F766E)
                                            : AppConstants.accentTeal),
                              ),
                            ),
                          ),
                        ),
                      ),
                    ),
                  ],
                ),
              ),
            ],
          ),
        );
      },
    );
  }

  Widget _buildMiniLedBar(double fill, String channel) {
    final isLightMode =
        _studioTheme.mode == StudioThemeMode.abletonLight ||
        _studioTheme.background.computeLuminance() > 0.45;
    return Container(
      key: Key('mobile_thumb_master_led_$channel'),
      width: 6.5,
      decoration: BoxDecoration(
        color: isLightMode ? _studioTheme.card : _studioTheme.surface,
        borderRadius: BorderRadius.circular(2.5),
        border: Border.all(
          color: _studioTheme.divider.withValues(alpha: 0.75),
          width: 0.8,
        ),
      ),
      alignment: Alignment.bottomCenter,
      child: FractionallySizedBox(
        heightFactor: fill,
        widthFactor: 1.0,
        child: Container(
          key: Key('mobile_thumb_master_led_fill_$channel'),
          decoration: BoxDecoration(
            borderRadius: BorderRadius.circular(1.8),
            gradient: LinearGradient(
              begin: Alignment.bottomCenter,
              end: Alignment.topCenter,
              colors: <Color>[
                _studioTheme.meterGreen,
                _studioTheme.meterYellow,
                if (fill > 0.86)
                  AppConstants.accentCoral
                else
                  _studioTheme.meterYellow,
              ],
            ),
          ),
        ),
      ),
    );
  }
}
