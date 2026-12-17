import 'dart:math' as math;

import 'package:flutter/foundation.dart'
    show ValueListenable, visibleForTesting;
import 'package:flutter/material.dart';

import '../../core/bridge/tona_rust_bridge.dart';
import '../../core/constants/app_constants.dart';
import '../../core/models/studio_models.dart';
import '../arranger/in_place_arrangement_mixer.dart';
import '../preferences/theme_manager.dart';

import 'package:tona/src/core/widgets/tona_zero_latency_tap.dart';

part 'session_clip_matrix_view_cells_part.dart';

/// Probabilistic clip/scene Follow Action modes (`Track Z.2`).
enum ClipFollowAction {
  next(
    'Next',
    'next',
    'Advance to next scene after section length',
    TonaIcon.chevronRight,
  ),
  repeat(
    'Repeat',
    'repeat',
    'Loop active clip/scene continuously',
    TonaIcon.repeatLoop,
  ),
  random(
    'Random',
    'random',
    'Jump to a random scene on bar boundary',
    TonaIcon.sparkles,
  ),
  jumpFirst('First', 'first', 'Return to Scene 1 (#intro)', TonaIcon.undo);

  const ClipFollowAction(
    this.label,
    this.wireSlug,
    this.description,
    this.icon,
  );
  final String label, wireSlug, description;
  final TonaIcon icon;

  static ClipFollowAction? tryFromWire(String? raw) {
    if (raw == null) return null;
    final clean = raw.trim().toLowerCase();
    final s = clean.startsWith('then ') ? clean.substring(5).trim() : clean;
    for (final m in ClipFollowAction.values) {
      if (m.wireSlug == s || m.label.toLowerCase() == s) return m;
    }
    return null;
  }
}

/// Global launch quantization division for Session Clip Matrix (`Track Z.2`).
enum LaunchQuantizeDivision {
  none('None', 'Off', 0.0),
  div1_16('1/16', '1/16', 0.25),
  div1_4('1/4', '1/4', 1.0),
  bar1('1 Bar', '1b', 4.0),
  bar2('2 Bars', '2b', 8.0),
  bar4('4 Bars', '4b', 16.0);

  const LaunchQuantizeDivision(this.label, this.shortLabel, this.beats);
  final String label;
  final String shortLabel;
  final double beats;

  double beatsForMeter(double beatsPerBar) {
    final safeBpb = beatsPerBar > 0.0 ? beatsPerBar : 4.0;
    return switch (this) {
      LaunchQuantizeDivision.none => 0.0,
      LaunchQuantizeDivision.div1_16 => 0.25,
      LaunchQuantizeDivision.div1_4 => 1.0,
      LaunchQuantizeDivision.bar1 => safeBpb,
      LaunchQuantizeDivision.bar2 => 2.0 * safeBpb,
      LaunchQuantizeDivision.bar4 => 4.0 * safeBpb,
    };
  }
}

/// Filtered playback/section transition snapshot decoupling 60-Hz beat/meter
/// telemetry from root [SessionClipMatrixView] rebuilds (`M41.8b`).
@immutable
class _SessionPlaybackTransitionState {
  const _SessionPlaybackTransitionState({
    required this.activeSection,
    required this.queuedSection,
    required this.isPlaying,
  });

  final String activeSection;
  final String queuedSection;
  final bool isPlaying;

  static String normalizeSection(String? raw) =>
      raw == null ? '' : raw.replaceFirst('#', '').trim().toLowerCase();

  @override
  bool operator ==(Object other) =>
      identical(this, other) ||
      other is _SessionPlaybackTransitionState &&
          other.activeSection == activeSection &&
          other.queuedSection == queuedSection &&
          other.isPlaying == isPlaying;

  @override
  int get hashCode => Object.hash(activeSection, queuedSection, isPlaying);
}

/// Interactive Session Clip Matrix View (`Track Z.2`).
class SessionClipMatrixView extends StatefulWidget {
  const SessionClipMatrixView({
    required this.controller,
    this.child,
    super.key,
  });

  /// Counter of root `_buildMatrixBody` invocations for 60-FPS isolation verification (`M41.8b`).
  @visibleForTesting
  static int debugRootBuildCount = 0;

  @visibleForTesting
  static void resetDebugBuildCount() {
    debugRootBuildCount = 0;
  }

  final TonaStudioController controller;
  final Widget? child;

  @override
  State<SessionClipMatrixView> createState() => _SessionClipMatrixViewState();
}

class _SessionClipMatrixViewState extends State<SessionClipMatrixView> {
  LaunchQuantizeDivision _quantize = LaunchQuantizeDivision.bar1;
  ClipFollowAction _followAction = ClipFollowAction.next;
  int _selectedSceneIndex = 0;
  late final ValueNotifier<_SessionPlaybackTransitionState>
  _transitionNotifier = ValueNotifier<_SessionPlaybackTransitionState>(
    _captureTransitionState(widget.controller),
  );

  @override
  void initState() {
    super.initState();
    _attachTelemetryListeners(widget.controller);
  }

  @override
  void didUpdateWidget(covariant SessionClipMatrixView oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (oldWidget.controller != widget.controller) {
      _detachTelemetryListeners(oldWidget.controller);
      _attachTelemetryListeners(widget.controller);
      _syncTransitionState();
    }
  }

  @override
  void dispose() {
    _detachTelemetryListeners(widget.controller);
    _transitionNotifier.dispose();
    super.dispose();
  }

  void _attachTelemetryListeners(TonaStudioController target) {
    target.telemetryNotifier.addListener(_syncTransitionState);
    target.transport.addListener(_syncTransitionState);
  }

  void _detachTelemetryListeners(TonaStudioController target) {
    target.telemetryNotifier.removeListener(_syncTransitionState);
    target.transport.removeListener(_syncTransitionState);
  }

  _SessionPlaybackTransitionState _captureTransitionState(
    TonaStudioController target,
  ) {
    final tele = target.telemetryNotifier.value;
    final rawActive = _resolveActiveSectionName(target);
    String queued = '';
    for (final st in target.live.trackSessionStates.values) {
      final q = _SessionPlaybackTransitionState.normalizeSection(
        st.queuedSectionName,
      );
      if (q.isNotEmpty) {
        queued = queued.isEmpty ? q : '$queued|$q';
      }
    }
    return _SessionPlaybackTransitionState(
      activeSection: _SessionPlaybackTransitionState.normalizeSection(
        rawActive,
      ),
      queuedSection: queued,
      isPlaying: tele.isRunning || target.isPlaying,
    );
  }

  void _syncTransitionState() {
    _transitionNotifier.value = _captureTransitionState(widget.controller);
  }

  void _setSelectedSceneIndex(int nextIndex) {
    setState(() => _selectedSceneIndex = nextIndex);
  }

  bool _trackHasGlobalBed(String trackId, String trackName) {
    final idLow = trackId.toLowerCase();
    final nameLow = trackName.toLowerCase();
    bool isGlobal(String sec) {
      final clean = sec.replaceFirst('#', '').trim().toLowerCase();
      return clean.isEmpty || clean == 'global';
    }

    return widget.controller.lens.drumPatterns.any(
          (DrumPatternLens d) =>
              (d.instrumentId.toLowerCase() == idLow ||
                  d.instrumentId.toLowerCase() == nameLow) &&
              isGlobal(d.sectionName),
        ) ||
        widget.controller.lens.melodicSequences.any(
          (MelodicSequenceLens m) =>
              (m.instrumentId.toLowerCase() == idLow ||
                  m.instrumentId.toLowerCase() == nameLow) &&
              isGlobal(m.sectionName),
        );
  }

  ArrangementClipBlock? _findHonestSlotClip(
    ArrangementTrackStrip strip,
    String sectionName,
    double sectionStartBeat,
  ) {
    final cleanSec = sectionName.replaceFirst('#', '').trim().toLowerCase();
    SectionLens? declaredSec;
    for (final sec in widget.controller.lens.sections) {
      if (_matchesSectionName(sec.name, sectionName)) {
        declaredSec = sec;
        break;
      }
    }
    final activeInDeclared =
        declaredSec == null ||
        declaredSec.activeInstruments.any(
          (String id) =>
              id.toLowerCase() == strip.trackId.toLowerCase() ||
              id.toLowerCase() == strip.name.toLowerCase(),
        ) ||
        (declaredSec.activeInstruments.isEmpty &&
            _trackHasGlobalBed(strip.trackId, strip.name));

    for (final clip in widget.controller.clipsForTrack(strip.trackId)) {
      final rawLabel = clip.label.trim();
      if (rawLabel.isEmpty) continue;
      if (rawLabel.startsWith('#')) {
        final afterHash = rawLabel.substring(1);
        final sepIdx = afterHash.indexOf(' ');
        final dotIdx = afterHash.indexOf('·');
        int endIdx = afterHash.length;
        if (sepIdx >= 0 && sepIdx < endIdx) endIdx = sepIdx;
        if (dotIdx >= 0 && dotIdx < endIdx) endIdx = dotIdx;
        final clipSec = afterHash.substring(0, endIdx).trim().toLowerCase();
        if (clipSec == cleanSec) {
          if (activeInDeclared) return clip;
          continue;
        }
        if (sectionStartBeat > 0.0 &&
            (clip.startBeat - sectionStartBeat).abs() < 0.5) {
          return clip;
        }
        continue;
      }
      if ((clip.startBeat - sectionStartBeat).abs() < 0.5) {
        return clip;
      }
    }
    return null;
  }

  bool _slotHasClipContent(
    ArrangementTrackStrip strip,
    String sectionName,
    double sectionStartBeat,
  ) {
    if (_findHonestSlotClip(strip, sectionName, sectionStartBeat) != null) {
      return true;
    }
    for (final sec in widget.controller.lens.sections) {
      if (_matchesSectionName(sec.name, sectionName)) {
        return sec.activeInstruments.any(
          (String id) =>
              id.toLowerCase() == strip.trackId.toLowerCase() ||
              id.toLowerCase() == strip.name.toLowerCase(),
        );
      }
    }
    return false;
  }

  double get _beatsPerBar {
    final parts = widget.controller.transport.timeSignature.split('/');
    final numVal =
        parts.isNotEmpty ? (double.tryParse(parts[0].trim()) ?? 4.0) : 4.0;
    final denVal =
        parts.length > 1 ? (double.tryParse(parts[1].trim()) ?? 4.0) : 4.0;
    if (numVal <= 0.0 || denVal <= 0.0) return 4.0;
    return numVal * (4.0 / denVal);
  }

  static bool _matchesSectionName(String a, String? b) {
    if (b == null) return false;
    return a.replaceFirst('#', '').trim().toLowerCase() ==
        b.replaceFirst('#', '').trim().toLowerCase();
  }

  static Color _effectiveStripColor(Color raw, bool isLightTheme) =>
      (isLightTheme && raw.computeLuminance() > 0.20)
          ? Color.lerp(raw, const Color(0xFF0F172A), 0.60)!
          : raw;

  @override
  Widget build(BuildContext context) {
    if (widget.child != null) {
      return widget.child!;
    }
    return ListenableBuilder(
      listenable: Listenable.merge(<Listenable?>[
        widget.controller,
        widget.controller.live,
        _transitionNotifier,
        widget.controller.themeManager,
        StudioThemeScope.maybeOf(context)?.themeManager,
      ]),
      builder: (BuildContext context, _) => _buildMatrixBody(context),
    );
  }

  String? _resolveActiveSectionName(TonaStudioController c) {
    final notifySec = c.telemetryNotifier.value.activeSection;
    return (notifySec != null && notifySec.isNotEmpty)
        ? notifySec
        : c.telemetry.activeSection;
  }

  StudioThemeData _resolveStudioTheme(BuildContext context) {
    final StudioThemeScope? scope = StudioThemeScope.maybeOf(context);
    final StudioThemeData? scopeMgrTheme = scope?.themeManager?.theme;
    final StudioThemeData? scopeTheme = scope?.theme;
    final StudioThemeData mgrTheme = widget.controller.themeManager.theme;
    if (scopeMgrTheme != null &&
        (scopeMgrTheme.mode == StudioThemeMode.abletonLight ||
            scopeMgrTheme.background.computeLuminance() > 0.45 ||
            (scopeTheme != null &&
                scopeTheme.background.computeLuminance() <= 0.45 &&
                mgrTheme.background.computeLuminance() <= 0.45))) {
      return scopeMgrTheme;
    }
    if (scopeTheme != null &&
        (scopeTheme.mode == StudioThemeMode.abletonLight ||
            scopeTheme.background.computeLuminance() > 0.45 ||
            scopeTheme.mode != mgrTheme.mode) &&
        mgrTheme.background.computeLuminance() <= 0.45) {
      return scopeTheme;
    }
    return mgrTheme;
  }

  int _resolveActiveOrSelectedSceneIndex() {
    final sections = widget.controller.lens.sections;
    final activeSec = _resolveActiveSectionName(widget.controller);
    final playingIdx = sections.indexWhere(
      (s) => _matchesSectionName(s.name, activeSec),
    );
    return playingIdx >= 0
        ? playingIdx
        : _selectedSceneIndex.clamp(
          0,
          sections.isEmpty ? 0 : sections.length - 1,
        );
  }

  void _resetMatrixHeaderDefaults() {
    setState(() {
      _quantize = LaunchQuantizeDivision.bar1;
      _followAction = ClipFollowAction.next;
    });
    widget.controller.setLiveQuantizeDivision(
      LaunchQuantizeDivision.bar1.label,
      LaunchQuantizeDivision.bar1.beatsForMeter(_beatsPerBar),
    );
    widget.controller.setSceneFollowAction(
      _resolveActiveOrSelectedSceneIndex(),
      ClipFollowAction.next.label,
    );
  }

  Widget _buildMatrixBody(BuildContext context) {
    SessionClipMatrixView.debugRootBuildCount++;
    final sections = widget.controller.lens.sections;
    final activeSec = _resolveActiveSectionName(widget.controller);
    final scope = StudioThemeScope.maybeOf(context);
    final studioTheme = _resolveStudioTheme(context);

    return LayoutBuilder(
      builder: (BuildContext context, BoxConstraints constraints) {
        final maxCols = constraints.maxWidth < 460.0 ? 4 : 8;
        final videoTrackIds = <String>{
          for (final inst in widget.controller.lens.instruments)
            if (inst.moduleType.toLowerCase().contains('video') ||
                inst.instrumentId.toLowerCase() == 'stage')
              inst.instrumentId.toLowerCase(),
          'stage',
        };
        final allNonVideoStrips = widget.controller
            .visibleOrderedTrackStrips()
            .where(
              (ArrangementTrackStrip s) =>
                  !videoTrackIds.contains(s.trackId.toLowerCase()) &&
                  !videoTrackIds.contains(s.name.toLowerCase()),
            )
            .toList(growable: false);
        final strips = allNonVideoStrips.take(maxCols).toList();
        final selectedId = widget.controller.selectedInstrumentId;
        if (strips.isNotEmpty &&
            selectedId != null &&
            selectedId.isNotEmpty &&
            !strips.any(
              (ArrangementTrackStrip s) =>
                  s.trackId == selectedId ||
                  s.trackId.toLowerCase() == selectedId.toLowerCase(),
            )) {
          final selectedIdx = allNonVideoStrips.indexWhere(
            (ArrangementTrackStrip s) =>
                s.trackId == selectedId ||
                s.trackId.toLowerCase() == selectedId.toLowerCase(),
          );
          if (selectedIdx >= 0) {
            strips[strips.length - 1] = allNonVideoStrips[selectedIdx];
          }
        }
        return StudioThemeScope(
          theme: studioTheme,
          themeManager: scope?.themeManager ?? widget.controller.themeManager,
          child: Container(
            key: const Key('session_clip_matrix_view'),
            decoration: BoxDecoration(
              color: studioTheme.background,
              borderRadius: BorderRadius.circular(5.0),
            ),
            padding: const EdgeInsets.all(10),
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.stretch,
              children: <Widget>[
                _buildMatrixHeader(compact: constraints.maxWidth < 560.0),
                const SizedBox(height: 8),
                Expanded(
                  child: SingleChildScrollView(
                    child: Column(
                      crossAxisAlignment: CrossAxisAlignment.stretch,
                      children: <Widget>[
                        _buildTrackColumnsHeader(strips),
                        Divider(
                          height: 8,
                          thickness: 0.8,
                          color: studioTheme.divider,
                        ),
                        for (int sIdx = 0; sIdx < sections.length; sIdx++)
                          _buildSceneRow(
                            sceneIndex: sIdx,
                            sectionName: sections[sIdx].name,
                            sectionStartBeat: sections[sIdx].startBeat,
                            durationBeats: sections[sIdx].durationBeats,
                            isPlaying: _matchesSectionName(
                              sections[sIdx].name,
                              activeSec,
                            ),
                            strips: strips,
                          ),
                      ],
                    ),
                  ),
                ),
              ],
            ),
          ),
        );
      },
    );
  }

  Widget _buildMatrixHeader({required bool compact}) {
    final studioTheme = _resolveStudioTheme(context);
    final isLightTheme =
        studioTheme.mode == StudioThemeMode.abletonLight ||
        studioTheme.background.computeLuminance() > 0.45;
    final activeCyan =
        isLightTheme ? const Color(0xFF0369A1) : AppConstants.accentCyan;
    final activeAmber =
        isLightTheme ? const Color(0xFF92400E) : AppConstants.accentAmber;

    final quantizeGroup = <Widget>[
      Tooltip(
        message: 'Session Clip Matrix (Tab)',
        child: GestureDetector(
          behavior: HitTestBehavior.opaque,
          onDoubleTap: _resetMatrixHeaderDefaults,
          child: Container(
            key: const Key('session_matrix_title_badge'),
            height: 24.0,
            padding: const EdgeInsets.symmetric(horizontal: 7.0),
            decoration: BoxDecoration(
              color: Colors.transparent,
              borderRadius: BorderRadius.circular(5.0),
            ),
            child: Center(
              widthFactor: 1.0,
              child: Row(
                mainAxisSize: MainAxisSize.min,
                children: <Widget>[
                  TonaSvgIcon(
                    TonaIcon.grid,
                    size: 12.0,
                    color: studioTheme.secondaryText,
                  ),
                  const SizedBox(width: 4.5),
                  Text(
                    'Session',
                    style: TextStyle(
                      fontFamily: AppConstants.monoFontFamily,
                      fontSize: 10.0,
                      height: 1.0,
                      fontWeight: FontWeight.w700,
                      fontFeatures: const <FontFeature>[
                        FontFeature.tabularFigures(),
                      ],
                      color: studioTheme.primaryText,
                    ),
                  ),
                ],
              ),
            ),
          ),
        ),
      ),
      const SizedBox(width: 10),
      Tooltip(
        message: 'Launch Quantize',
        child: GestureDetector(
          behavior: HitTestBehavior.opaque,
          onDoubleTap: () {
            setState(() => _quantize = LaunchQuantizeDivision.bar1);
            widget.controller.setLiveQuantizeDivision(
              LaunchQuantizeDivision.bar1.label,
              LaunchQuantizeDivision.bar1.beatsForMeter(_beatsPerBar),
            );
          },
          child: Container(
            key: const Key('session_quantize_label_badge'),
            height: 24.0,
            padding: const EdgeInsets.symmetric(horizontal: 7.0),
            decoration: BoxDecoration(
              color: Colors.transparent,
              borderRadius: BorderRadius.circular(5.0),
            ),
            child: Center(
              widthFactor: 1.0,
              child: Row(
                mainAxisSize: MainAxisSize.min,
                children: <Widget>[
                  TonaSvgIcon(
                    TonaIcon.magnet,
                    size: 12.0,
                    color: studioTheme.secondaryText,
                  ),
                  const SizedBox(width: 4.5),
                  Text(
                    'Quantize',
                    style: TextStyle(
                      fontFamily: AppConstants.monoFontFamily,
                      fontSize: 10.0,
                      height: 1.0,
                      fontWeight: FontWeight.w700,
                      fontFeatures: const <FontFeature>[
                        FontFeature.tabularFigures(),
                      ],
                      color: studioTheme.secondaryText,
                    ),
                  ),
                ],
              ),
            ),
          ),
        ),
      ),
      const SizedBox(width: 6),
      for (final q in LaunchQuantizeDivision.values)
        Padding(
          padding: const EdgeInsets.only(right: 4),
          child: Tooltip(
            message: 'Quantize: ${q.label}',
            child: TonaZeroLatencyTap.ink(
              gestureKey: Key('session_quantize_${q.name}'),
              onTap: () {
                setState(() => _quantize = q);
                widget.controller.setLiveQuantizeDivision(
                  q.label,
                  q.beatsForMeter(_beatsPerBar),
                );
              },
              onDoubleTap: () {
                setState(() => _quantize = LaunchQuantizeDivision.bar1);
                widget.controller.setLiveQuantizeDivision(
                  LaunchQuantizeDivision.bar1.label,
                  LaunchQuantizeDivision.bar1.beatsForMeter(_beatsPerBar),
                );
              },
              borderRadius: BorderRadius.circular(5.0),
              child: Container(
                key: Key('session_quantize_pill_box_${q.name}'),
                height: 24.0,
                padding: const EdgeInsets.symmetric(horizontal: 7.0),
                decoration: BoxDecoration(
                  color:
                      _quantize == q
                          ? activeCyan.withValues(
                            alpha: isLightTheme ? 0.16 : 0.22,
                          )
                          : studioTheme.interactiveSurface,
                  borderRadius: BorderRadius.circular(5.0),
                  border:
                      _quantize == q
                          ? Border.all(color: activeCyan, width: 0.8)
                          : null,
                ),
                child: Center(
                  widthFactor: 1.0,
                  child: Text(
                    q.shortLabel,
                    style: TextStyle(
                      fontFamily: AppConstants.monoFontFamily,
                      fontSize: 10.0,
                      fontWeight: FontWeight.w700,
                      fontFeatures: const <FontFeature>[
                        FontFeature.tabularFigures(),
                      ],
                      color:
                          _quantize == q
                              ? activeCyan
                              : studioTheme.secondaryText,
                    ),
                  ),
                ),
              ),
            ),
          ),
        ),
    ];

    final followGroup = <Widget>[
      Tooltip(
        message: 'Scene Follow Action',
        child: GestureDetector(
          behavior: HitTestBehavior.opaque,
          onDoubleTap: () {
            setState(() => _followAction = ClipFollowAction.next);
            widget.controller.setSceneFollowAction(
              _resolveActiveOrSelectedSceneIndex(),
              ClipFollowAction.next.label,
            );
          },
          child: Container(
            key: const Key('session_follow_label_badge'),
            height: 24.0,
            padding: const EdgeInsets.symmetric(horizontal: 7.0),
            decoration: BoxDecoration(
              color: Colors.transparent,
              borderRadius: BorderRadius.circular(5.0),
            ),
            child: Center(
              widthFactor: 1.0,
              child: Row(
                mainAxisSize: MainAxisSize.min,
                children: <Widget>[
                  TonaSvgIcon(
                    TonaIcon.repeatLoop,
                    size: 12.0,
                    color: studioTheme.secondaryText,
                  ),
                  const SizedBox(width: 4.5),
                  Text(
                    'Follow',
                    style: TextStyle(
                      fontFamily: AppConstants.monoFontFamily,
                      fontSize: 10.0,
                      height: 1.0,
                      fontWeight: FontWeight.w700,
                      fontFeatures: const <FontFeature>[
                        FontFeature.tabularFigures(),
                      ],
                      color: studioTheme.secondaryText,
                    ),
                  ),
                ],
              ),
            ),
          ),
        ),
      ),
      const SizedBox(width: 6),
      for (final fa in ClipFollowAction.values)
        Padding(
          padding: const EdgeInsets.only(right: 4),
          child: Tooltip(
            message: 'Follow: ${fa.label} — ${fa.description}',
            child: TonaZeroLatencyTap.ink(
              gestureKey: Key('session_follow_action_${fa.name}'),
              onTap: () {
                setState(() => _followAction = fa);
                widget.controller.setSceneFollowAction(
                  _resolveActiveOrSelectedSceneIndex(),
                  fa.label,
                );
              },
              onDoubleTap: () {
                setState(() => _followAction = ClipFollowAction.next);
                widget.controller.setSceneFollowAction(
                  _resolveActiveOrSelectedSceneIndex(),
                  ClipFollowAction.next.label,
                );
              },
              borderRadius: BorderRadius.circular(5.0),
              child: Container(
                key: Key('session_follow_pill_box_${fa.name}'),
                height: 24.0,
                padding: const EdgeInsets.symmetric(horizontal: 7.0),
                decoration: BoxDecoration(
                  color:
                      _followAction == fa
                          ? activeAmber.withValues(
                            alpha: isLightTheme ? 0.16 : 0.22,
                          )
                          : studioTheme.interactiveSurface,
                  borderRadius: BorderRadius.circular(5.0),
                  border:
                      _followAction == fa
                          ? Border.all(color: activeAmber, width: 0.8)
                          : null,
                ),
                child: Center(
                  widthFactor: 1.0,
                  child: Row(
                    mainAxisSize: MainAxisSize.min,
                    children: <Widget>[
                      TonaSvgIcon(
                        fa.icon,
                        size: 12.0,
                        color:
                            _followAction == fa
                                ? activeAmber
                                : studioTheme.secondaryText,
                      ),
                      const SizedBox(width: 4),
                      Text(
                        fa.label,
                        style: TextStyle(
                          fontFamily: AppConstants.monoFontFamily,
                          fontSize: 10.0,
                          height: 1.0,
                          fontWeight: FontWeight.w700,
                          fontFeatures: const <FontFeature>[
                            FontFeature.tabularFigures(),
                          ],
                          color:
                              _followAction == fa
                                  ? activeAmber
                                  : studioTheme.secondaryText,
                        ),
                      ),
                    ],
                  ),
                ),
              ),
            ),
          ),
        ),
    ];

    if (compact) {
      return Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: <Widget>[
          SingleChildScrollView(
            scrollDirection: Axis.horizontal,
            child: Row(children: quantizeGroup),
          ),
          const SizedBox(height: 6),
          SingleChildScrollView(
            scrollDirection: Axis.horizontal,
            child: Row(children: followGroup),
          ),
        ],
      );
    }

    return SingleChildScrollView(
      scrollDirection: Axis.horizontal,
      child: Row(
        children: <Widget>[
          ...quantizeGroup,
          const SizedBox(width: 10),
          ...followGroup,
        ],
      ),
    );
  }
}
