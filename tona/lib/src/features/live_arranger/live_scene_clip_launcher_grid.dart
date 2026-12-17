import 'dart:math' as math;

import 'package:flutter/gestures.dart' show kDoubleTapTimeout;
import 'package:flutter/material.dart';
import 'package:flutter/scheduler.dart' show SchedulerBinding;

import '../../core/bridge/tona_rust_bridge.dart';
import '../../core/bridge/tona_studio_controller_live_session_part.dart';
import '../../core/constants/app_constants.dart';
import '../../core/models/studio_models.dart';
import '../../core/protocol/studio_protocol.g.dart';
import '../../core/widgets/tona_scroll_behavior.dart'
    show TonaHorizontalWheelShelf;
import '../../core/widgets/tona_zero_latency_tap.dart';
import '../arranger/in_place_arrangement_mixer.dart';
import '../preferences/theme_manager.dart';
import 'live_progress_ring.dart';
import 'live_syntax_parser.dart';

part 'live_scene_clip_launcher_cells_part.dart';
part 'live_scene_clip_launcher_header_part.dart';
part 'live_scene_clip_launcher_mixer_part.dart';

/// Launch quantization divisions supported in live grid (`SPEC.md` §16.1).
enum LiveLaunchQuantization {
  immediate('0', 0.0),
  div1_16('1/16', 0.25),
  div1_4('1/4', 1.0),
  bar1('1 Bar', 4.0),
  bar2('2 Bars', 8.0),
  bar4('4 Bars', 16.0);

  const LiveLaunchQuantization(this.label, this.beats);
  final String label;
  final double beats;

  double beatsForMeter(double beatsPerBar) {
    final safeBpb = beatsPerBar > 0.0 ? beatsPerBar : 4.0;
    return switch (this) {
      LiveLaunchQuantization.immediate => 0.0,
      LiveLaunchQuantization.div1_16 => 0.25,
      LiveLaunchQuantization.div1_4 => 1.0,
      LiveLaunchQuantization.bar1 => safeBpb,
      LiveLaunchQuantization.bar2 => 2.0 * safeBpb,
      LiveLaunchQuantization.bar4 => 4.0 * safeBpb,
    };
  }
}

/// Filtered playback/scene transition snapshot decoupling 60-Hz beat/meter
/// telemetry from root [LiveSceneClipLauncherGrid] rebuilds (`M41.8b`).
@immutable
class _LauncherPlaybackTransitionState {
  const _LauncherPlaybackTransitionState({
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
      other is _LauncherPlaybackTransitionState &&
          other.activeSection == activeSection &&
          other.queuedSection == queuedSection &&
          other.isPlaying == isPlaying;

  @override
  int get hashCode => Object.hash(activeSection, queuedSection, isPlaying);
}

/// Dedicated Live Scene & Clip Launcher Matrix Grid (`SPEC.md` §16, `ML.12`).
class LiveSceneClipLauncherGrid extends StatefulWidget {
  const LiveSceneClipLauncherGrid({
    super.key,
    required this.controller,
    this.studioTheme,
  });

  /// Counter of root grid `ListenableBuilder` rebuilds for 60-FPS isolation verification (`M41.8b`).
  @visibleForTesting
  static int debugRootBuildCount = 0;

  @visibleForTesting
  static void resetDebugBuildCount() {
    debugRootBuildCount = 0;
  }

  final TonaStudioController controller;
  final StudioThemeData? studioTheme;

  @override
  State<LiveSceneClipLauncherGrid> createState() =>
      _LiveSceneClipLauncherGridState();
}

class _LiveSceneClipLauncherGridState extends State<LiveSceneClipLauncherGrid> {
  LiveLaunchQuantization _quantization = LiveLaunchQuantization.bar1;
  int? _queuedSceneIndex;
  int? _morphingSceneIndex;
  String _lastSyncedCode = '';
  final Map<String, Duration> _lastTapStampByKey = <String, Duration>{};
  late final ValueNotifier<_LauncherPlaybackTransitionState>
  _transitionNotifier = ValueNotifier<_LauncherPlaybackTransitionState>(
    _captureTransitionState(widget.controller),
  );

  void _mutateState(VoidCallback fn) => setState(fn);

  void _handleZeroLatencyTap(
    String slot, {
    required VoidCallback onSingleTap,
    VoidCallback? onDoubleTap,
  }) {
    if (onDoubleTap == null) {
      onSingleTap();
      return;
    }
    final now = SchedulerBinding.instance.currentSystemFrameTimeStamp;
    final prev = _lastTapStampByKey[slot];
    if (prev != null) {
      final elapsed = now - prev;
      if (elapsed > Duration.zero && elapsed <= kDoubleTapTimeout) {
        _lastTapStampByKey.remove(slot);
        onDoubleTap();
        return;
      }
    }
    _lastTapStampByKey[slot] = now;
    SchedulerBinding.instance.ensureVisualUpdate();
    onSingleTap();
  }

  void _handleAddScene() {
    final sections = widget.controller.lens.sections;
    final existing = <String>{
      for (final s in sections)
        s.name.replaceFirst('#', '').trim().toLowerCase(),
    };
    int idx = sections.length + 1;
    String nextName = 'scene_$idx';
    while (existing.contains(nextName)) {
      idx++;
      nextName = 'scene_$idx';
    }
    if (sections.isNotEmpty) {
      widget.controller.duplicateSection(
        sectionIdx: sections.length - 1,
        newName: nextName,
      );
    } else {
      final trimmed = _currentCode.trimRight();
      final appended =
          trimmed.isEmpty
              ? '#$nextName 4bars {\n}\n'
              : '$trimmed\n\n#$nextName 4bars {\n}\n';
      widget.controller.loadScript(appended, quantized: false);
    }
  }

  void _updateQueuedSceneForLaunch(int sceneIndex) {
    setState(() {
      _morphingSceneIndex = null;
      _queuedSceneIndex =
          _quantization == LiveLaunchQuantization.immediate ? null : sceneIndex;
    });
  }

  void _resetLauncherToDefault() {
    setState(() {
      _quantization = LiveLaunchQuantization.bar1;
      _queuedSceneIndex = null;
      _morphingSceneIndex = null;
    });
    widget.controller.setLiveQuantizeDivision(
      LiveLaunchQuantization.bar1.label,
      LiveLaunchQuantization.bar1.beatsForMeter(_beatsPerBar),
    );
    widget.controller.seekToBeat(0.0);
    _lastSyncedCode = _currentCode;
  }

  double get _beatsPerBar {
    final sig = widget.controller.transport.timeSignature;
    final parts = sig.split('/');
    final numVal =
        parts.isNotEmpty ? (double.tryParse(parts[0].trim()) ?? 4.0) : 4.0;
    final denVal =
        parts.length > 1 ? (double.tryParse(parts[1].trim()) ?? 4.0) : 4.0;
    if (numVal <= 0.0 || denVal <= 0.0) return 4.0;
    return numVal * (4.0 / denVal);
  }

  String get _currentCode {
    return widget.controller.store.workspaceSlice?.codeText ??
        widget.controller.sourceCode;
  }

  static String _formatLauncherTrackColumnTitle(String name, double trackColW) {
    final minLen = trackColW < 92.0 ? 8 : 10;
    final hasSep = name.contains('_') || name.contains(' ');
    if (trackColW >= 115.0 || name.length < minLen || !hasSep) {
      return name;
    }
    final parts = name.contains('_') ? name.split('_') : name.split(' ');
    if (parts.length >= 2) {
      final prefix = parts.first;
      final suffix = parts.last;
      final shortPrefix = prefix.length > 4 ? prefix.substring(0, 4) : prefix;
      final maxSfx = trackColW < 92.0 ? (shortPrefix.length >= 4 ? 2 : 3) : 4;
      final shortSuffix =
          suffix.length > maxSfx ? suffix.substring(0, maxSfx) : suffix;
      return '${shortPrefix}_$shortSuffix';
    }
    return name;
  }

  @override
  void initState() {
    super.initState();
    _syncQuantizationFromScript();
    _attachTelemetryListeners(widget.controller);
  }

  @override
  void didUpdateWidget(covariant LiveSceneClipLauncherGrid oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (oldWidget.controller != widget.controller) {
      _detachTelemetryListeners(oldWidget.controller);
      _attachTelemetryListeners(widget.controller);
      _syncTransitionState();
    }
    if (_currentCode != _lastSyncedCode ||
        oldWidget.controller.sourceCode != widget.controller.sourceCode) {
      _syncQuantizationFromScript();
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

  String? _resolveActiveSectionName(TonaStudioController target) {
    final notifierTele = target.telemetryNotifier.value;
    return (notifierTele.activeSection != null &&
            notifierTele.activeSection!.isNotEmpty)
        ? notifierTele.activeSection
        : target.telemetry.activeSection;
  }

  _LauncherPlaybackTransitionState _captureTransitionState(
    TonaStudioController target,
  ) {
    final tele = target.telemetryNotifier.value;
    final normActive = _LauncherPlaybackTransitionState.normalizeSection(
      _resolveActiveSectionName(target),
    );
    final sections = target.lens.sections;
    String queued = '';
    if (_queuedSceneIndex != null &&
        _queuedSceneIndex! >= 0 &&
        _queuedSceneIndex! < sections.length) {
      final candidate = _LauncherPlaybackTransitionState.normalizeSection(
        sections[_queuedSceneIndex!].name,
      );
      if (candidate != normActive) {
        queued = candidate;
      }
    }
    for (final st in target.live.trackSessionStates.values) {
      final q = _LauncherPlaybackTransitionState.normalizeSection(
        st.queuedSectionName,
      );
      if (q.isNotEmpty) {
        queued = queued.isEmpty ? q : '$queued|$q';
      }
    }
    return _LauncherPlaybackTransitionState(
      activeSection: normActive,
      queuedSection: queued,
      isPlaying: tele.isRunning || target.isPlaying,
    );
  }

  void _syncTransitionState() {
    final sections = widget.controller.lens.sections;
    final normActive = _LauncherPlaybackTransitionState.normalizeSection(
      _resolveActiveSectionName(widget.controller),
    );
    if (_queuedSceneIndex != null &&
        _queuedSceneIndex! >= 0 &&
        _queuedSceneIndex! < sections.length &&
        _LauncherPlaybackTransitionState.normalizeSection(
              sections[_queuedSceneIndex!].name,
            ) ==
            normActive) {
      _queuedSceneIndex = null;
    }
    _transitionNotifier.value = _captureTransitionState(widget.controller);
  }

  void _syncQuantizationFromScript() {
    _lastSyncedCode = _currentCode;
    final parsed = LiveSyntaxParser.parse(
      _currentCode,
      beatsPerBar: _beatsPerBar,
    );
    final q = parsed.launchQuantization.trim().toLowerCase();
    if (q == '0' ||
        q.startsWith('0beat') ||
        q.startsWith('0.beat') ||
        q.startsWith('0bar') ||
        q.startsWith('0.bar') ||
        q == 'none' ||
        q == 'immediate') {
      _quantization = LiveLaunchQuantization.immediate;
    } else if (q == '1/16') {
      _quantization = LiveLaunchQuantization.div1_16;
    } else if (q.contains('4bar') ||
        q.contains('4.bar') ||
        q.contains('4 bar')) {
      _quantization = LiveLaunchQuantization.bar4;
    } else if (q.contains('2bar') ||
        q.contains('2.bar') ||
        q.contains('2 bar')) {
      _quantization = LiveLaunchQuantization.bar2;
    } else if (q.contains('1beat') ||
        q.contains('1.beat') ||
        q.contains('1 beat') ||
        q == '1/4') {
      _quantization = LiveLaunchQuantization.div1_4;
    } else {
      _quantization = LiveLaunchQuantization.bar1;
    }
  }

  @override
  Widget build(BuildContext context) {
    final StudioThemeScope? outerScope = StudioThemeScope.maybeOf(context);
    return ListenableBuilder(
      listenable: Listenable.merge(<Listenable?>[
        widget.controller,
        widget.controller.live,
        _transitionNotifier,
        widget.controller.store.liveSliceNotifier,
        widget.controller.themeManager,
        outerScope?.themeManager,
      ]),
      builder: (BuildContext context, Widget? child) {
        LiveSceneClipLauncherGrid.debugRootBuildCount++;
        final StudioThemeScope? scope = StudioThemeScope.maybeOf(context);
        final StudioThemeData? scoped =
            scope?.themeManager != null &&
                    (scope!.themeManager!.theme.mode ==
                            StudioThemeMode.abletonLight ||
                        scope.themeManager!.theme.background
                                .computeLuminance() >
                            0.45 ||
                        scope.theme.background.computeLuminance() <= 0.45)
                ? scope.themeManager!.theme
                : scope?.theme;
        final mgrTheme = widget.controller.themeManager.theme;
        final theme =
            (scoped != null &&
                    (scoped.mode == StudioThemeMode.abletonLight ||
                        scoped.background.computeLuminance() > 0.45) &&
                    (widget.studioTheme == null ||
                        widget.studioTheme!.background.computeLuminance() <=
                            0.45) &&
                    mgrTheme.background.computeLuminance() <= 0.45)
                ? scoped
                : (widget.studioTheme ?? scoped ?? mgrTheme);
        if (_currentCode != _lastSyncedCode) {
          _syncQuantizationFromScript();
        }
        final sections = widget.controller.lens.sections;
        final videoTrackIds = <String>{
          for (final inst in widget.controller.lens.instruments)
            if (inst.moduleType.toLowerCase().contains('video') ||
                inst.instrumentId.toLowerCase() == 'stage')
              inst.instrumentId.toLowerCase(),
          'stage',
        };
        final strips = widget.controller
            .visibleOrderedTrackStrips()
            .where(
              (ArrangementTrackStrip s) =>
                  !videoTrackIds.contains(s.trackId.toLowerCase()) &&
                  !videoTrackIds.contains(s.name.toLowerCase()),
            )
            .toList(growable: false);
        final activeSec = _resolveActiveSectionName(widget.controller);
        final liveSlice = widget.controller.store.liveSlice;
        final parsedLive = LiveSyntaxParser.parse(
          _currentCode,
          beatsPerBar: _beatsPerBar,
          liveSlice: liveSlice,
          lens: widget.controller.lens,
          sceneFollowActions: widget.controller.live.sceneFollowActions,
        );

        return StudioThemeScope(
          theme: theme,
          themeManager: scope?.themeManager ?? widget.controller.themeManager,
          child: Container(
            key: const Key('live_scene_clip_launcher_grid'),
            color: theme.background,
            padding: const EdgeInsets.symmetric(
              horizontal: 10.0,
              vertical: 8.0,
            ),
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.stretch,
              children: <Widget>[
                _buildTopBar(theme),
                const SizedBox(height: 8.0),
                Expanded(
                  child: LayoutBuilder(
                    builder: (BuildContext context, BoxConstraints box) {
                      final availW =
                          box.maxWidth.isFinite ? box.maxWidth : 1400.0;
                      final isDense = availW < 1100.0 || strips.length > 6;
                      final hasAnyFollowBadge = sections.indexed.any((
                        (int idx, SectionLens s) entry,
                      ) {
                        final (int idx, SectionLens s) = entry;
                        final sliceAction =
                            liveSlice != null && idx < liveSlice.scenes.length
                                ? liveSlice.scenes[idx].action
                                : null;
                        final vmAction =
                            widget.controller.live.sceneFollowActions[idx];
                        final parsedAction = parsedLive.getActionForSection(
                          s.name,
                        );
                        return (sliceAction != null &&
                                sliceAction.isNotEmpty) ||
                            (vmAction != null && vmAction.isNotEmpty) ||
                            (parsedAction?.badgeText.isNotEmpty ?? false);
                      });
                      final sceneColW = isDense ? 104.0 : 124.0;
                      final rightColW =
                          hasAnyFollowBadge
                              ? (isDense
                                  ? 284.0
                                  : (availW < 1100.0 ? 296.0 : 324.0))
                              : (availW < 920.0
                                  ? 168.0
                                  : (availW < 1100.0 ? 188.0 : 176.0));
                      final trackColW = ((availW - sceneColW - rightColW) /
                                  math.max(1, strips.length) -
                              6.0)
                          .clamp(64.0, 236.0);
                      final tableW =
                          sceneColW +
                          strips.length * (trackColW + 6.0) +
                          rightColW;
                      return SingleChildScrollView(
                        scrollDirection: Axis.vertical,
                        child: TonaHorizontalWheelShelf(
                          translateUnmodifiedVerticalWheel: false,
                          child: Column(
                            crossAxisAlignment: CrossAxisAlignment.start,
                            children: <Widget>[
                              _buildTrackColumnsHeader(
                                strips,
                                theme,
                                sceneColW: sceneColW,
                                trackColW: trackColW,
                                rightColW: rightColW,
                              ),
                              Container(
                                height: 0.8,
                                width: tableW,
                                color: theme.divider,
                                margin: const EdgeInsets.symmetric(
                                  vertical: 4.0,
                                ),
                              ),
                              for (int sIdx = 0; sIdx < sections.length; sIdx++)
                                _buildSceneRow(
                                  sceneIndex: sIdx,
                                  section: sections[sIdx],
                                  strips: strips,
                                  activeSectionName: activeSec,
                                  liveSlice: liveSlice,
                                  parsedLive: parsedLive,
                                  theme: theme,
                                  sceneColW: sceneColW,
                                  trackColW: trackColW,
                                  rightColW: rightColW,
                                ),
                              _buildTrackStopRow(
                                strips,
                                theme,
                                sceneColW: sceneColW,
                                trackColW: trackColW,
                                rightColW: rightColW,
                              ),
                              if (strips.isNotEmpty)
                                _buildSessionChannelMixerRow(
                                  strips,
                                  theme,
                                  sceneColW: sceneColW,
                                  trackColW: trackColW,
                                  rightColW: rightColW,
                                ),
                              _buildAddSceneRow(theme: theme, tableW: tableW),
                            ],
                          ),
                        ),
                      );
                    },
                  ),
                ),
              ],
            ),
          ),
        );
      },
    );
  }
}
