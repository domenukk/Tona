part of 'center_primary_workspace.dart';

const double _kCompactReturnStripWidthThreshold = 90.0;
const double _kCompactReturnActionGap = 3.0;
const double _kStandardReturnActionGap = 4.0;
const double _kCompactReturnSafeHorizontalPadding = 3.0;
const double _kStandardReturnSafeHorizontalPadding = 5.0;

/// Computes live stereo VU meter peak levels `(left, right)` in `[0.0, 4.0]` for a mixer channel [strip]
/// from authentic per-track telemetry (`telemetry.trackPeaks[strip.trackId]`), preserving `> 0 dBFS`
/// peaks for Clip LED triggering, live stopped auditioning (`peak > 1e-4`), and solo-safe Return/Group buses (`M41.2`).
(double, double) resolveLiveMixerStripPeakLevels({
  required ArrangementTrackStrip strip,
  required bool anySoloed,
  required RuntimeTelemetryFrame telemetry,
  bool isSoloSafeBus = false,
  bool? isEffectivelyAudible,
}) {
  if (strip.isMuted || strip.volumeDb <= -59.5) {
    return (0.0, 0.0);
  }
  if (isEffectivelyAudible != null) {
    if (!isEffectivelyAudible) {
      return (0.0, 0.0);
    }
  } else {
    final idLow = strip.trackId.trim().toLowerCase();
    final autoSoloSafe =
        isSoloSafeBus ||
        const <String>{
          'send_1',
          'send_2',
          'return_a',
          'return_b',
          'reverb_bus',
          'delay_bus',
        }.contains(idLow) ||
        idLow.startsWith('return_') ||
        idLow.startsWith('bus_') ||
        idLow.endsWith('_bus');
    if (anySoloed && !strip.isSoloed && !autoSoloSafe) {
      return (0.0, 0.0);
    }
  }
  final trackPeak = telemetry.trackPeaks[strip.trackId];
  final rawL =
      strip.peakLevelL > 0.001 ? strip.peakLevelL : (trackPeak?.$1 ?? 0.0);
  final rawR =
      strip.peakLevelR > 0.001 ? strip.peakLevelR : (trackPeak?.$2 ?? 0.0);
  if (!telemetry.isRunning && rawL <= 1e-4 && rawR <= 1e-4) {
    return (0.0, 0.0);
  }
  return (rawL.clamp(0.0, 4.0), rawR.clamp(0.0, 4.0));
}

/// Linear amplitude to dBFS helper clamped to `[-60.0, +12.0]` (`M40.5`, `M41.2`).
double mixerLinearPeakToDb(double linearPeak) {
  if (!linearPeak.isFinite || linearPeak <= 1e-4) return -60.0;
  return (20.0 * math.log(linearPeak) / math.ln10).clamp(-60.0, 12.0);
}

/// Formats a dBFS peak-hold value into a fixed tabular label (`-inf`, `-12.4`, `+0.0`).
String formatMixerPeakHoldDb(double db) {
  if (!db.isFinite || db <= -59.5) return '-inf';
  return db >= 0.0 ? '+${db.toStringAsFixed(1)}' : db.toStringAsFixed(1);
}

/// Resolves live compressor/limiter gain reduction (`>= 0.0` dB) belonging ONLY to [trackKey]
/// from `telemetry.compressorGrDb`. Returns `null` when unavailable (never fakes GR).
double? resolveMixerCompressorGrDb(
  RuntimeTelemetryFrame telemetry,
  String trackKey,
) {
  if (telemetry.compressorGrDb.isEmpty) return null;
  final norm = trackKey.trim().toLowerCase();
  if (norm.isEmpty) return null;
  double? maxGr;
  for (final MapEntry<String, double> entry
      in telemetry.compressorGrDb.entries) {
    final k = entry.key.trim().toLowerCase();
    final matches =
        k == norm ||
        k.startsWith('$norm:') ||
        k.startsWith('$norm.') ||
        k.startsWith('${norm}_') ||
        (norm == 'master' && (k.contains('limiter') || k.contains('master')));
    if (!matches) continue;
    final val = entry.value.abs();
    if (val.isFinite && (maxGr == null || val > maxGr)) {
      maxGr = val;
    }
  }
  return maxGr;
}

/// Decays momentary / short-term LUFS smoothly toward `-70.0 LUFS` silence floor when stopped.
double computeDecayingLufsStep({
  required double rawLufs,
  required double previousLufs,
  required bool isPlaying,
  required double peakLinear,
  double decayStepDb = 3.5,
}) {
  const double floorDb = -70.0;
  if (isPlaying && rawLufs > floorDb + 0.5) {
    return rawLufs.clamp(floorDb, 6.0);
  }
  if (!isPlaying && peakLinear >= 1e-3 && rawLufs > floorDb + 0.5) {
    return rawLufs.clamp(floorDb, 6.0);
  }
  if (previousLufs <= floorDb + 0.5) return floorDb;
  return (previousLufs - decayStepDb).clamp(floorDb, 6.0);
}

final class _MixerPeakHoldStore {
  static const double _kSineCrestRatio = 0.7071067811865476;
  final Map<String, double> peakDbById = <String, double>{};
  final Set<String> clippedById = <String>{};
  final Map<String, (double, double)> rmsById = <String, (double, double)>{};
  final Map<String, TactileLogFaderEntryController> dbEntryById =
      <String, TactileLogFaderEntryController>{};
  double lastMomentaryLufs = -70.0;
  double lastShortTermLufs = -70.0;
  RuntimeTelemetryFrame? resetLufsFrame;
  final ValueNotifier<int> tick = ValueNotifier<int>(0);

  TactileLogFaderEntryController dbEntryControllerFor(String id) =>
      dbEntryById[id] ??= TactileLogFaderEntryController();

  double recordLinearPeak(String id, double peakL, double peakR) {
    final peak = math.max(peakL, peakR);
    if (peak > 1.0) {
      clippedById.add(id);
    }
    final currentDb = mixerLinearPeakToDb(peak);
    final held = peakDbById[id] ?? -60.0;
    if (currentDb > held) {
      peakDbById[id] = currentDb;
      return currentDb;
    }
    return held;
  }

  (double, double) recordBallisticRms(String id, double peakL, double peakR) {
    final prev = rmsById[id] ?? const (0.0, 0.0);
    double stepChannel(double prevRms, double peak) {
      if (!peak.isFinite || peak <= 1e-4) {
        final decayed = prevRms * 0.72;
        return decayed <= 1e-4 ? 0.0 : decayed;
      }
      final instRms = peak * _kSineCrestRatio;
      if (prevRms <= 1e-4) {
        return instRms;
      }
      final integrated = math.sqrt(
        prevRms * prevRms * 0.78 + instRms * instRms * 0.22,
      );
      return math.min(peak, integrated);
    }

    final next = (stepChannel(prev.$1, peakL), stepChannel(prev.$2, peakR));
    rmsById[id] = next;
    return next;
  }

  bool isClipped(String id) => clippedById.contains(id);

  void resetPeak(String id) {
    peakDbById[id] = -60.0;
    clippedById.remove(id);
    tick.value++;
  }

  void resetAllPeaks() {
    peakDbById.clear();
    clippedById.clear();
    tick.value++;
  }

  void resetLufs(RuntimeTelemetryFrame frame) {
    lastMomentaryLufs = -70.0;
    lastShortTermLufs = -70.0;
    resetLufsFrame = frame;
    tick.value++;
  }
}

final Expando<_MixerPeakHoldStore> _mixerPeakHoldByState =
    Expando<_MixerPeakHoldStore>('mixerPeakHoldStore');

final Expando<ValueNotifier<double?>> _masterFaderDragDbByState =
    Expando<ValueNotifier<double?>>('masterFaderDragDb');
final Expando<ValueNotifier<double?>> _masterLimiterDragDbByState =
    Expando<ValueNotifier<double?>>('masterLimiterDragDb');
final Expando<Map<String, ValueNotifier<double?>>> _returnPanDragByState =
    Expando<Map<String, ValueNotifier<double?>>>('returnPanDragByBus');

extension _CenterPrimaryWorkspaceMixerMasterDragExt
    on _CenterPrimaryWorkspaceState {
  _MixerPeakHoldStore get _mixerPeakHold =>
      _mixerPeakHoldByState[this] ??= _MixerPeakHoldStore();
  ValueNotifier<double?> get _masterFaderDragDb =>
      _masterFaderDragDbByState[this] ??= ValueNotifier<double?>(null);
  ValueNotifier<double?> get _masterLimiterDragDb =>
      _masterLimiterDragDbByState[this] ??= ValueNotifier<double?>(null);
  ValueNotifier<double?> _returnPanDragFor(String busId) {
    final map =
        _returnPanDragByState[this] ??= <String, ValueNotifier<double?>>{};
    return map[busId] ??= ValueNotifier<double?>(null);
  }
}

BoxDecoration _mixerTransparentDeco() => BoxDecoration(
  color: Colors.transparent,
  borderRadius: BorderRadius.circular(5.0),
  border: Border.all(color: Colors.transparent, width: 0.8),
);

Widget _mixerClearBadge({
  Key? key,
  required double height,
  required Widget child,
  EdgeInsetsGeometry padding = const EdgeInsets.symmetric(horizontal: 6.0),
  BoxConstraints? constraints,
}) => Container(
  key: key,
  height: height,
  constraints: constraints,
  padding: padding,
  decoration: _mixerTransparentDeco(),
  child: Center(widthFactor: 1.0, child: child),
);

TextStyle _mixerMonoStyle(
  Color color, {
  double fontSize = 10.0,
  FontWeight fontWeight = FontWeight.w700,
  double letterSpacing = 0.0,
}) => TextStyle(
  fontFamily: AppConstants.monoFontFamily,
  fontSize: fontSize,
  height: 1.0,
  letterSpacing: letterSpacing,
  fontWeight: fontWeight,
  fontFeatures: const <FontFeature>[FontFeature.tabularFigures()],
  color: color,
);

extension _CenterPrimaryWorkspaceMixerPart on _CenterPrimaryWorkspaceState {
  bool _isMixerLightTheme(StudioThemeData t) =>
      t.mode == StudioThemeMode.abletonLight ||
      t.background.computeLuminance() > 0.45;

  Widget _buildMixerDbScaleColumn(
    StudioThemeData studioTheme, {
    required Key key,
    double maxDb = 6.0,
  }) {
    return SizedBox(
      key: key,
      width: 22.0,
      child: Padding(
        padding: const EdgeInsets.only(top: 13.8, bottom: 4.8),
        child: LayoutBuilder(
          builder: (BuildContext context, BoxConstraints box) {
            final h = box.maxHeight.isFinite ? box.maxHeight : 140.0;
            final accepted = TactileLogFader.resolveVisibleScaleTicks(
              heightPx: h,
              maxDb: maxDb,
            );
            if (accepted.isEmpty) return const SizedBox.shrink();
            return Stack(
              clipBehavior: Clip.none,
              children: <Widget>[
                for (final (double db, double top) in accepted)
                  Positioned(
                    right: 1.0,
                    top: top + 2.0,
                    child: Text(
                      db > 0 ? '+${db.round()}' : '${db.round()}',
                      style: TextStyle(
                        fontFamily: AppConstants.uiFontFamily,
                        fontSize: 10.0,
                        height: 1.0,
                        fontWeight:
                            db == 0.0 ? FontWeight.w700 : FontWeight.w500,
                        fontFeatures: const <FontFeature>[
                          FontFeature.tabularFigures(),
                        ],
                        color:
                            db == 0.0
                                ? studioTheme.primaryText.withValues(
                                  alpha: 0.78,
                                )
                                : studioTheme.mutedText,
                      ),
                    ),
                  ),
              ],
            );
          },
        ),
      ),
    );
  }

  Widget _buildPeakHoldAndGrRow({
    required String stripKey,
    required double peakHoldDb,
    required double? grDb,
    required StudioThemeData studioTheme,
  }) {
    final isClip = _mixerPeakHold.isClipped(stripKey) || peakHoldDb > 0.0;
    final hasGr = grDb != null && grDb >= 0.1;
    final activeCoral =
        _isMixerLightTheme(studioTheme)
            ? const Color(0xFFB91C1C)
            : AppConstants.accentCoral;
    final grColor =
        _isMixerLightTheme(studioTheme)
            ? const Color(0xFFB45309)
            : AppConstants.accentAmber;
    return Row(
      mainAxisSize: MainAxisSize.min,
      mainAxisAlignment: MainAxisAlignment.center,
      children: <Widget>[
        Flexible(
          child: Tooltip(
            message: 'Peak Hold dBFS (tap to reset · Alt+Click resets all)',
            child: TonaZeroLatencyTap(
              gestureKey: Key('mixer_peak_hold_$stripKey'),
              behavior: HitTestBehavior.opaque,
              onTap: () {
                if (HardwareKeyboard.instance.isAltPressed) {
                  _mixerPeakHold.resetAllPeaks();
                } else {
                  _mixerPeakHold.resetPeak(stripKey);
                }
              },
              onDoubleTap: () {
                if (HardwareKeyboard.instance.isAltPressed) {
                  _mixerPeakHold.resetAllPeaks();
                } else {
                  _mixerPeakHold.resetPeak(stripKey);
                }
              },
              child: Container(
                height: 15.0,
                padding: const EdgeInsets.symmetric(horizontal: 2.5),
                decoration: BoxDecoration(
                  color:
                      isClip
                          ? activeCoral.withValues(alpha: 0.22)
                          : Colors.transparent,
                  borderRadius: BorderRadius.circular(5.0),
                ),
                child: Center(
                  widthFactor: 1.0,
                  child: Text(
                    formatMixerPeakHoldDb(peakHoldDb),
                    maxLines: 1,
                    softWrap: false,
                    overflow: TextOverflow.clip,
                    style: _mixerMonoStyle(
                      isClip ? activeCoral : studioTheme.secondaryText,
                      fontSize: 10.0,
                      fontWeight: isClip ? FontWeight.w800 : FontWeight.w600,
                    ),
                  ),
                ),
              ),
            ),
          ),
        ),
        if (hasGr) ...<Widget>[
          const SizedBox(width: 2.0),
          Flexible(
            child: Tooltip(
              message:
                  'Compressor / Limiter Gain Reduction (${grDb.toStringAsFixed(1)} dB)',
              child: Container(
                key: Key('mixer_comp_gr_$stripKey'),
                height: 15.0,
                padding: const EdgeInsets.symmetric(horizontal: 2.5),
                decoration: BoxDecoration(
                  color: grColor.withValues(alpha: 0.14),
                  borderRadius: BorderRadius.circular(5.0),
                ),
                child: Center(
                  widthFactor: 1.0,
                  child: Text(
                    '-${grDb.toStringAsFixed(1)}',
                    maxLines: 1,
                    softWrap: false,
                    overflow: TextOverflow.clip,
                    style: _mixerMonoStyle(
                      grColor,
                      fontSize: 10.0,
                      fontWeight: FontWeight.w700,
                    ),
                  ),
                ),
              ),
            ),
          ),
        ],
      ],
    );
  }

  Widget _buildMasterPhaseCorrelationBar(
    RuntimeTelemetryFrame tele,
    StudioThemeData studioTheme,
  ) {
    final r =
        tele.phaseCorrelation.isFinite
            ? tele.phaseCorrelation.clamp(-1.0, 1.0)
            : 1.0;
    final isLight = _isMixerLightTheme(studioTheme);
    final barColor =
        r >= 0.0
            ? (isLight ? const Color(0xFF15803D) : AppConstants.statusGreen)
            : (isLight ? const Color(0xFFB91C1C) : AppConstants.accentCoral);
    return Tooltip(
      message:
          'Master Stereo Phase Correlation (r = ${r >= 0 ? '+' : ''}${r.toStringAsFixed(2)})',
      child: SizedBox(
        key: const Key('mixer_master_phase_correlation'),
        height: 20.0,
        child: Column(
          mainAxisAlignment: MainAxisAlignment.center,
          children: <Widget>[
            Row(
              mainAxisAlignment: MainAxisAlignment.spaceBetween,
              children: <Widget>[
                Text(
                  '-1',
                  style: _mixerMonoStyle(studioTheme.mutedText, fontSize: 10.0),
                ),
                Flexible(
                  child: Text(
                    '${r >= 0 ? '+' : ''}${r.toStringAsFixed(2)}',
                    key: const Key('mixer_master_phase_corr_label'),
                    maxLines: 1,
                    softWrap: false,
                    overflow: TextOverflow.clip,
                    style: _mixerMonoStyle(barColor, fontSize: 10.0),
                  ),
                ),
                Text(
                  '+1',
                  style: _mixerMonoStyle(studioTheme.mutedText, fontSize: 10.0),
                ),
              ],
            ),
            const SizedBox(height: 2.0),
            SizedBox(
              height: 3.5,
              width: double.infinity,
              child: LayoutBuilder(
                builder: (BuildContext context, BoxConstraints box) {
                  final w = box.maxWidth.isFinite ? box.maxWidth : 64.0;
                  final mid = w * 0.5;
                  final segW = (r.abs() * mid).clamp(1.0, mid);
                  final left = r < 0.0 ? (mid - segW) : mid;
                  return Stack(
                    children: <Widget>[
                      Positioned.fill(
                        child: ColoredBox(
                          color: studioTheme.divider.withValues(alpha: 0.55),
                        ),
                      ),
                      Positioned(
                        left: left,
                        top: 0.0,
                        bottom: 0.0,
                        width: segW,
                        child: ColoredBox(color: barColor),
                      ),
                      Positioned(
                        left: (mid - 0.5).clamp(0.0, w),
                        top: 0.0,
                        bottom: 0.0,
                        width: 1.0,
                        child: ColoredBox(color: studioTheme.secondaryText),
                      ),
                    ],
                  );
                },
              ),
            ),
          ],
        ),
      ),
    );
  }

  Widget _buildMixWorkspace(BuildContext context, StudioThemeData studioTheme) {
    return ListenableBuilder(
      listenable: widget.controller.mixer,
      builder:
          (BuildContext context, _) =>
              _buildMixWorkspaceContent(context, studioTheme),
    );
  }

  Widget _buildMixWorkspaceContent(
    BuildContext context,
    StudioThemeData studioTheme,
  ) {
    final strips = widget.controller
        .visibleOrderedTrackStrips()
        .where((ArrangementTrackStrip s) {
          if (widget.controller.mixer.isInternalReturnBus(s.trackId)) {
            return false;
          }
          final inst =
              widget.controller.lens.instruments
                  .where((i) => i.instrumentId == s.trackId)
                  .firstOrNull;
          final modType = (inst?.moduleType ?? '').toLowerCase();
          if (_kNonAudioMixerModuleTypes.contains(modType)) return false;
          final devs = widget.controller.devicesForTrack(s.trackId);
          if (devs.length == 1 &&
              _kNonAudioMixerModuleTypes.contains(devs.first.toLowerCase())) {
            return false;
          }
          return true;
        })
        .toList(growable: false);

    return InPlaceArrangementMixer(
      tracks: strips,
      isVisible: true,
      onVolumeChanged: widget.controller.updateTrackVolumeLive,
      onVolumeDragEnd: widget.controller.updateTrackVolume,
      onPanChanged: widget.controller.updateTrackPan,
      onToggleMute: widget.controller.toggleTrackMute,
      onToggleSolo: widget.controller.toggleTrackSolo,
      onToggleArm: widget.controller.toggleTrackArm,
      child: Container(
        key: const Key('center_primary_mixer_console'),
        color: studioTheme.background,
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: <Widget>[
            _buildMixerConsoleHeader(studioTheme),
            Expanded(
              child: LayoutBuilder(
                builder: (BuildContext context, BoxConstraints box) {
                  final availW = box.maxWidth.isFinite ? box.maxWidth : 1000.0;
                  final needsCompactConsole =
                      availW < 1180.0 ||
                      (strips.length * 116.0 + 334.0 > availW);
                  final masterW = needsCompactConsole ? 104.0 : 120.0;
                  final returnW = needsCompactConsole ? 84.0 : 98.0;
                  final minStripW = needsCompactConsole ? 96.0 : 116.0;
                  const masterSeparatorGap = 6.0;
                  final scrollViewportW = math.max(
                    120.0,
                    availW - masterW - masterSeparatorGap - 0.8,
                  );
                  final trackCount = math.max(1, strips.length);
                  final fitsAllAndBothReturns =
                      strips.length * minStripW + 0.8 + returnW * 2.0 <=
                      scrollViewportW + 0.5;
                  final fitsAllAndReturnA =
                      !fitsAllAndBothReturns &&
                      (strips.length * minStripW + 0.8 + returnW <=
                          scrollViewportW + 0.5);
                  final int wholeVisibleTrackCount = (scrollViewportW /
                          minStripW)
                      .floor()
                      .clamp(1, trackCount);
                  final double stripW =
                      fitsAllAndBothReturns
                          ? ((scrollViewportW - 0.8 - returnW * 2.0) /
                                  trackCount)
                              .clamp(minStripW, 176.0)
                          : (fitsAllAndReturnA
                              ? ((scrollViewportW - 0.8 - returnW) / trackCount)
                                  .clamp(minStripW, 176.0)
                              : (scrollViewportW / wholeVisibleTrackCount)
                                  .clamp(minStripW, 176.0));
                  const double offscreenSnapGap = 6.0;
                  final channelAndReturnChildren = <Widget>[
                    for (int i = 0; i < strips.length; i++)
                      _buildConsoleChannelStrip(
                        strip: strips[i],
                        index: i,
                        studioTheme: studioTheme,
                        width: stripW,
                      ),
                    if (!fitsAllAndBothReturns && !fitsAllAndReturnA)
                      const SizedBox(width: offscreenSnapGap),
                    Container(width: 0.8, color: studioTheme.divider),
                    _buildConsoleReturnStrip(
                      busKey: 'a',
                      title: 'Return A',
                      deviceLabel: 'Reverb',
                      accent: AppConstants.accentLavender,
                      strips: strips,
                      studioTheme: studioTheme,
                      width: returnW,
                    ),
                    if (fitsAllAndReturnA)
                      const SizedBox(width: offscreenSnapGap),
                    _buildConsoleReturnStrip(
                      busKey: 'b',
                      title: 'Return B',
                      deviceLabel: 'Delay',
                      accent: AppConstants.accentCyan,
                      strips: strips,
                      studioTheme: studioTheme,
                      width: returnW,
                    ),
                  ];
                  if (availW < 420.0) {
                    return TonaHorizontalWheelShelf(
                      child: Row(
                        crossAxisAlignment: CrossAxisAlignment.stretch,
                        children: <Widget>[
                          ...channelAndReturnChildren,
                          Container(width: 0.8, color: studioTheme.divider),
                          _buildConsoleMasterStrip(studioTheme, width: masterW),
                        ],
                      ),
                    );
                  }
                  final Widget scrollSection = ClipRect(
                    child: TonaHorizontalWheelShelf(
                      scrollViewKey: const Key(
                        'mixer_channels_horizontal_scroll',
                      ),
                      clipBehavior: Clip.hardEdge,
                      padding:
                          fitsAllAndBothReturns
                              ? EdgeInsets.zero
                              : const EdgeInsets.only(right: 10.0),
                      child: Row(
                        crossAxisAlignment: CrossAxisAlignment.stretch,
                        children: channelAndReturnChildren,
                      ),
                    ),
                  );
                  return Row(
                    crossAxisAlignment: CrossAxisAlignment.stretch,
                    children: <Widget>[
                      Expanded(child: scrollSection),
                      const SizedBox(width: masterSeparatorGap),
                      Container(width: 0.8, color: studioTheme.divider),
                      _buildConsoleMasterStrip(studioTheme, width: masterW),
                    ],
                  );
                },
              ),
            ),
          ],
        ),
      ),
    );
  }

  Widget _buildMixerConsoleHeader(StudioThemeData studioTheme) {
    return Container(
      key: const Key('mixer_console_header'),
      height: 32.0,
      decoration: BoxDecoration(
        color: studioTheme.surface,
        border: Border(
          bottom: BorderSide(color: studioTheme.divider, width: 0.8),
        ),
      ),
      padding: const EdgeInsets.symmetric(horizontal: 10.0),
      child: Row(
        children: <Widget>[
          Tooltip(
            message: 'Mixing Console & Routing Matrix',
            child: GestureDetector(
              behavior: HitTestBehavior.opaque,
              onDoubleTap: () {
                for (final s in widget.controller.arrangementTrackStrips) {
                  if (s.isMuted) widget.controller.toggleTrackMute(s.trackId);
                  if (s.isSoloed) widget.controller.toggleTrackSolo(s.trackId);
                }
              },
              child: _mixerClearBadge(
                key: const Key('mixer_console_title_badge'),
                height: 24.0,
                padding: const EdgeInsets.symmetric(horizontal: 8.0),
                child: Row(
                  mainAxisSize: MainAxisSize.min,
                  children: <Widget>[
                    TonaSvgIcon(
                      TonaIcon.sliders,
                      size: 13.0,
                      color: studioTheme.secondaryText,
                    ),
                    const SizedBox(width: 6.0),
                    Text(
                      'Mix Console',
                      key: const Key('mixer_console_title_label'),
                      style: _mixerMonoStyle(
                        studioTheme.primaryText,
                        fontSize: 11.0,
                      ),
                    ),
                  ],
                ),
              ),
            ),
          ),
          const Spacer(),
          if (widget.controller.hasAnyMutedTracks) ...<Widget>[
            TonaZeroLatencyTap.ink(
              gestureKey: const Key('mixer_header_unmute_all_btn'),
              borderRadius: BorderRadius.circular(5.0),
              onTap: widget.controller.unmuteAllTracks,
              child: Container(
                height: 24.0,
                padding: const EdgeInsets.symmetric(horizontal: 8.0),
                decoration: BoxDecoration(
                  color: AppConstants.accentCoral.withValues(alpha: 0.16),
                  borderRadius: BorderRadius.circular(5.0),
                ),
                alignment: Alignment.center,
                child: Text(
                  'Unmute All',
                  style: _mixerMonoStyle(
                    AppConstants.accentCoral,
                    fontSize: 10.0,
                  ),
                ),
              ),
            ),
            const SizedBox(width: 6.0),
          ],
          if (widget.controller.hasAnySoloedTracks) ...<Widget>[
            TonaZeroLatencyTap.ink(
              gestureKey: const Key('mixer_header_clear_solos_btn'),
              borderRadius: BorderRadius.circular(5.0),
              onTap: widget.controller.clearAllSolos,
              child: Container(
                height: 24.0,
                padding: const EdgeInsets.symmetric(horizontal: 8.0),
                decoration: BoxDecoration(
                  color: AppConstants.accentAmber.withValues(alpha: 0.16),
                  borderRadius: BorderRadius.circular(5.0),
                ),
                alignment: Alignment.center,
                child: Text(
                  'Clear Solos',
                  style: _mixerMonoStyle(
                    AppConstants.accentAmber,
                    fontSize: 10.0,
                  ),
                ),
              ),
            ),
            const SizedBox(width: 6.0),
          ],
          TonaZeroLatencyTap.ink(
            gestureKey: const Key('mixer_toggle_advanced_io_btn'),
            borderRadius: BorderRadius.circular(5.0),
            onTap: _toggleAdvancedMixerIo,
            child: Container(
              height: 24.0,
              padding: const EdgeInsets.symmetric(horizontal: 8.0),
              decoration: BoxDecoration(
                color:
                    _showAdvancedMixerIo
                        ? studioTheme.accentCyan.withValues(alpha: 0.16)
                        : Colors.transparent,
                borderRadius: BorderRadius.circular(5.0),
              ),
              alignment: Alignment.center,
              child: Text(
                'Sends & I/O',
                style: _mixerMonoStyle(
                  _showAdvancedMixerIo
                      ? studioTheme.accentCyan
                      : studioTheme.secondaryText,
                  fontSize: 10.5,
                  fontWeight:
                      _showAdvancedMixerIo ? FontWeight.w700 : FontWeight.w500,
                ),
              ),
            ),
          ),
        ],
      ),
    );
  }

  Widget _buildConsoleReturnStrip({
    required String busKey,
    required String title,
    required String deviceLabel,
    required Color accent,
    required List<ArrangementTrackStrip> strips,
    required StudioThemeData studioTheme,
    double width = 96.0,
  }) {
    final sendIdx = busKey == 'a' ? 0 : 1;
    final returnBusId = widget.controller.mixer.resolveReturnBusId(
      busKey,
      lens: widget.controller.lens,
    );
    final hasActiveSend = strips.any(
      (ArrangementTrackStrip s) =>
          (sendIdx == 0 ? s.sendADb : s.sendBDb) > -47.5,
    );
    final effectiveAccent = _readableMixerColor(accent, studioTheme);
    final returnDb =
        widget.controller.mixer.hasExplicitReturnVolume(returnBusId)
            ? widget.controller.mixer.returnVolumeDb(returnBusId)
            : (busKey == 'a' ? _returnBusADb : _returnBusBDb);
    final returnPan = widget.controller.mixer.returnPan(returnBusId);
    final returnMuted = widget.controller.mixer.isReturnMuted(returnBusId);
    void setReturnDbLive(double nextDb) {
      final clamped = nextDb.clamp(-60.0, 6.0);
      _setReturnBusLevelDb(busKey, clamped);
      widget.controller.mixer.updateReturnVolumeLive(returnBusId, clamped);
      widget.controller.setLiveNodeParameter(returnBusId, 'gain_db', clamped);
    }

    void commitReturnDb(double nextDb) {
      final clamped = nextDb.clamp(-60.0, 6.0);
      _setReturnBusLevelDb(busKey, clamped);
      widget.controller.setLiveNodeParameter(returnBusId, 'gain_db', clamped);
      widget.controller.mixer.updateReturnVolume(returnBusId, clamped);
    }

    return Container(
      key: Key('mixer_return_strip_$busKey'),
      width: width,
      padding: const EdgeInsets.symmetric(horizontal: 5.0, vertical: 6.0),
      child: Column(
        children: <Widget>[
          TonaZeroLatencyTap.ink(
            onTap:
                () => widget.controller.selectWorkbenchTab(
                  StudioWorkbenchTab.devices,
                ),
            onDoubleTap: () {
              for (final s in widget.controller.arrangementTrackStrips) {
                widget.controller.setTrackSend(s.trackId, sendIdx, -48.0);
              }
            },
            borderRadius: BorderRadius.circular(5.0),
            child: Column(
              children: <Widget>[
                Container(
                  width: double.infinity,
                  height: 3.5,
                  decoration: BoxDecoration(
                    color:
                        hasActiveSend ? effectiveAccent : studioTheme.divider,
                    borderRadius: BorderRadius.circular(2.0),
                  ),
                ),
                const SizedBox(height: 3.0),
                Container(
                  key: Key('mixer_return_bus_${busKey}_badge'),
                  height: 20.0,
                  padding: const EdgeInsets.symmetric(horizontal: 4.0),
                  decoration: _mixerTransparentDeco(),
                  alignment: Alignment.center,
                  child: Text(
                    title,
                    maxLines: 1,
                    overflow: TextOverflow.ellipsis,
                    style: _mixerMonoStyle(
                      hasActiveSend
                          ? effectiveAccent
                          : studioTheme.secondaryText,
                      fontWeight:
                          hasActiveSend ? FontWeight.w700 : FontWeight.w600,
                    ),
                  ),
                ),
              ],
            ),
          ),
          const SizedBox(height: 4.0),
          Container(
            height: 24.0,
            width: double.infinity,
            padding: const EdgeInsets.symmetric(horizontal: 4.0),
            decoration: BoxDecoration(
              color: studioTheme.interactiveSurface,
              borderRadius: BorderRadius.circular(5.0),
            ),
            alignment: Alignment.center,
            child: _buildMiniDevicePill(deviceLabel, studioTheme, dense: true),
          ),
          const SizedBox(height: 5.0),
          ValueListenableBuilder<double?>(
            valueListenable: _returnPanDragFor(returnBusId),
            builder: (BuildContext context, double? dragPan, _) {
              final effectivePan = dragPan ?? returnPan;
              return GestureDetector(
                key: Key('mixer_return_pan_$busKey'),
                behavior: HitTestBehavior.opaque,
                onDoubleTap: () {
                  _returnPanDragFor(returnBusId).value = null;
                  widget.controller.setLiveNodeParameter(
                    returnBusId,
                    'pan',
                    0.0,
                  );
                  widget.controller.mixer.updateReturnPan(returnBusId, 0.0);
                },
                onHorizontalDragUpdate: (DragUpdateDetails d) {
                  final cur = _returnPanDragFor(returnBusId).value ?? returnPan;
                  final next = (cur + (d.primaryDelta ?? 0.0) / 50.0).clamp(
                    -1.0,
                    1.0,
                  );
                  _returnPanDragFor(returnBusId).value = next;
                  widget.controller.setLiveNodeParameter(
                    returnBusId,
                    'pan',
                    next,
                  );
                },
                onHorizontalDragEnd: (_) {
                  final committed = _returnPanDragFor(returnBusId).value;
                  _returnPanDragFor(returnBusId).value = null;
                  if (committed != null) {
                    widget.controller.mixer.updateReturnPan(
                      returnBusId,
                      committed,
                    );
                  }
                },
                onHorizontalDragCancel: () {
                  _returnPanDragFor(returnBusId).value = null;
                },
                child: Container(
                  height: 24.0,
                  padding: const EdgeInsets.symmetric(horizontal: 5.0),
                  decoration: BoxDecoration(
                    color: studioTheme.interactiveSurface,
                    borderRadius: BorderRadius.circular(5.0),
                  ),
                  alignment: Alignment.center,
                  child: Text(
                    effectivePan.abs() < 0.01
                        ? 'Center'
                        : (effectivePan < 0
                            ? '${(effectivePan.abs() * 100).round()}L'
                            : '${(effectivePan * 100).round()}R'),
                    maxLines: 1,
                    style: _mixerMonoStyle(
                      studioTheme.secondaryText,
                      fontWeight: FontWeight.w600,
                    ),
                  ),
                ),
              );
            },
          ),
          const SizedBox(height: 4.0),
          Row(
            mainAxisAlignment: MainAxisAlignment.center,
            children: <Widget>[
              _buildStateButton(
                key: Key('mixer_return_mute_$busKey'),
                label: 'M',
                isActive: returnMuted,
                activeColor: AppConstants.accentCoral,
                studioTheme: studioTheme,
                onTap: () {
                  final nextMuted = !returnMuted;
                  widget.controller.setLiveNodeParameter(
                    returnBusId,
                    'muted',
                    nextMuted ? 1.0 : 0.0,
                  );
                  widget.controller.mixer.toggleReturnMute(returnBusId);
                },
              ),
              SizedBox(
                width:
                    width < _kCompactReturnStripWidthThreshold
                        ? _kCompactReturnActionGap
                        : _kStandardReturnActionGap,
              ),
              Flexible(
                child: Tooltip(
                  message:
                      'Solo-Safe Return ($returnBusId stays audible during track Solo)',
                  child: Container(
                    key: Key('mixer_return_solo_safe_$busKey'),
                    height: 24.0,
                    padding: EdgeInsets.symmetric(
                      horizontal:
                          width < _kCompactReturnStripWidthThreshold
                              ? _kCompactReturnSafeHorizontalPadding
                              : _kStandardReturnSafeHorizontalPadding,
                    ),
                    decoration: BoxDecoration(
                      color: studioTheme.interactiveSurface,
                      borderRadius: BorderRadius.circular(5.0),
                    ),
                    alignment: Alignment.center,
                    child: Text(
                      'SAFE',
                      maxLines: 1,
                      softWrap: false,
                      overflow: TextOverflow.ellipsis,
                      style: _mixerMonoStyle(
                        studioTheme.secondaryText,
                        fontWeight: FontWeight.w700,
                      ),
                    ),
                  ),
                ),
              ),
            ],
          ),
          const SizedBox(height: 6.0),
          Expanded(
            child: ValueListenableBuilder<RuntimeTelemetryFrame>(
              valueListenable: widget.controller.telemetryNotifier,
              builder: (
                BuildContext context,
                RuntimeTelemetryFrame notifierTele,
                _,
              ) {
                final tele =
                    (notifierTele.peakL > 0.0001 ||
                            notifierTele.peakR > 0.0001 ||
                            notifierTele.trackPeaks.isNotEmpty ||
                            notifierTele.currentBeat > 0.0)
                        ? notifierTele
                        : widget.controller.telemetry;
                final rawRetPeak =
                    (returnMuted || returnDb <= -59.5)
                        ? const (0.0, 0.0)
                        : (tele.trackPeaks[returnBusId] ??
                            tele.trackPeaks['return_$busKey'] ??
                            const (0.0, 0.0));
                final retPeak =
                    (!tele.isRunning &&
                            rawRetPeak.$1 <= 1e-4 &&
                            rawRetPeak.$2 <= 1e-4)
                        ? const (0.0, 0.0)
                        : (
                          rawRetPeak.$1.clamp(0.0, 4.0),
                          rawRetPeak.$2.clamp(0.0, 4.0),
                        );
                final returnStripKey = 'return_$busKey';
                _mixerPeakHold.recordLinearPeak(
                  returnStripKey,
                  retPeak.$1,
                  retPeak.$2,
                );
                final retRms = _mixerPeakHold.recordBallisticRms(
                  returnStripKey,
                  retPeak.$1,
                  retPeak.$2,
                );
                final returnDbEntryCtrl = _mixerPeakHold.dbEntryControllerFor(
                  returnStripKey,
                );
                return ValueListenableBuilder<int>(
                  valueListenable: _mixerPeakHold.tick,
                  builder:
                      (_, _, _) => TactileLogFader(
                        key: Key('mixer_tactile_log_fader_return_$busKey'),
                        label: title,
                        volumeDb: returnDb,
                        peakLevelL: retPeak.$1,
                        peakLevelR: retPeak.$2,
                        rmsLevelL: retRms.$1,
                        rmsLevelR: retRms.$2,
                        clipLatched: _mixerPeakHold.isClipped(returnStripKey),
                        onResetClipAndPeak: ({required bool altPressed}) {
                          if (altPressed) {
                            _mixerPeakHold.resetAllPeaks();
                          } else {
                            _mixerPeakHold.resetPeak(returnStripKey);
                          }
                        },
                        onHoverInfoChanged: widget.controller.setHoverInfo,
                        onRequestExternalDbEdit:
                            returnDbEntryCtrl.startDirectEntry,
                        height: 220.0,
                        width: 42.0,
                        accentColor:
                            hasActiveSend ? accent : studioTheme.secondaryText,
                        showDbReadout: false,
                        onChanged: setReturnDbLive,
                        onChangeEnd: commitReturnDb,
                      ),
                );
              },
            ),
          ),
          const SizedBox(height: 3.0),
          _buildCleanDbReadoutBadge(
            key: Key('mixer_fader_db_badge_return_$busKey'),
            db: returnDb,
            studioTheme: studioTheme,
            entryController: _mixerPeakHold.dbEntryControllerFor(
              'return_$busKey',
            ),
            onSubmittedDb: commitReturnDb,
            onDoubleTap: () => commitReturnDb(0.0),
          ),
        ],
      ),
    );
  }
}
