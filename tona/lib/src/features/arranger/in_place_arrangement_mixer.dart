import 'dart:async';

import 'package:flutter/gestures.dart'
    show PointerDeviceKind, kPrimaryMouseButton;
import 'package:flutter/material.dart';
import 'package:flutter/services.dart';

import '../../core/constants/app_constants.dart';
import '../../core/icons/tona_icons.dart';
import '../../core/models/studio_preferences_models.dart';
import '../../core/widgets/tactile_log_fader.dart';
import '../../core/widgets/tactile_rotary_knob.dart';
import '../midi/midi.dart';
import '../preferences/theme_manager.dart';
import '../../core/bridge/tona_studio_controller.dart';
import '../studio/timeline_ruler_and_markers.dart';

import 'package:tona/src/core/widgets/tona_zero_latency_tap.dart';

part 'in_place_arrangement_mixer_db_badge_part.dart';
part 'in_place_arrangement_mixer_row_part.dart';

StudioThemeData _resolveInPlaceMixerTheme(BuildContext context) =>
    StudioThemeScope.resolveEffective(context);

bool _isInPlaceMixerLightMode(StudioThemeData studioTheme) =>
    studioTheme.mode == StudioThemeMode.abletonLight ||
    studioTheme.background.computeLuminance() > 0.45;

/// Multi-channel hardware & virtual output bus routing targets (`Track AK.2`).
enum HardwareOutputBus {
  master1_2('Master 1/2', 'Main 1/2', 'out', 'Master Stereo PA (Outputs 1/2)'),
  cue3_4(
    'Cue 3/4',
    'Cue 3/4',
    'cue_out',
    'Private Headphone Cue (Outputs 3/4)',
  ),
  stem5_6(
    'Stem 5/6',
    'Stem 5/6',
    'stem_5_6',
    'External Hardware Stem Pair (Outputs 5/6)',
  ),
  surround5_1(
    'Surround 5.1',
    'Surr 5.1',
    'surround_5_1',
    '6-Channel Surround Spatial Bed',
  ),
  cvOut1(
    'CV Out 1',
    'CV Out 1',
    'cv_out_1',
    'DC-Coupled 1V/Oct Eurorack CV Out 1',
  );

  const HardwareOutputBus(
    this.label,
    this.compactLabel,
    this.tonaBusToken,
    this.description,
  );

  final String label;
  final String compactLabel;
  final String tonaBusToken;
  final String description;

  /// Cycles to the next hardware output bus target.
  HardwareOutputBus get nextBus {
    final idx = HardwareOutputBus.values.indexOf(this);
    return HardwareOutputBus.values[(idx + 1) %
        HardwareOutputBus.values.length];
  }
}

/// Descriptor for a single track mixer strip in the arrangement mixer.
@immutable
class ArrangementTrackStrip {
  const ArrangementTrackStrip({
    required this.trackId,
    required this.name,
    required this.color,
    required this.volumeDb,
    required this.pan, // -1.0 to 1.0
    required this.isMuted,
    required this.isSoloed,
    required this.isArmed,
    required this.sendADb,
    required this.sendBDb,
    required this.peakLevelL, // 0.0 to 1.0
    required this.peakLevelR, // 0.0 to 1.0
    required this.activePeerTouchHalo,
    this.outputBus = HardwareOutputBus.master1_2,
  });

  final String trackId;
  final String name;
  final Color color;
  final double volumeDb;
  final double pan;
  final bool isMuted;
  final bool isSoloed;
  final bool isArmed;
  final double sendADb;
  final double sendBDb;
  final double peakLevelL;
  final double peakLevelR;
  final Color? activePeerTouchHalo;
  final HardwareOutputBus outputBus;

  ArrangementTrackStrip copyWith({
    String? trackId,
    String? name,
    Color? color,
    double? volumeDb,
    double? pan,
    bool? isMuted,
    bool? isSoloed,
    bool? isArmed,
    double? sendADb,
    double? sendBDb,
    double? peakLevelL,
    double? peakLevelR,
    Color? activePeerTouchHalo,
    HardwareOutputBus? outputBus,
  }) {
    return ArrangementTrackStrip(
      trackId: trackId ?? this.trackId,
      name: name ?? this.name,
      color: color ?? this.color,
      volumeDb: volumeDb ?? this.volumeDb,
      pan: pan ?? this.pan,
      isMuted: isMuted ?? this.isMuted,
      isSoloed: isSoloed ?? this.isSoloed,
      isArmed: isArmed ?? this.isArmed,
      sendADb: sendADb ?? this.sendADb,
      sendBDb: sendBDb ?? this.sendBDb,
      peakLevelL: peakLevelL ?? this.peakLevelL,
      peakLevelR: peakLevelR ?? this.peakLevelR,
      activePeerTouchHalo: activePeerTouchHalo ?? this.activePeerTouchHalo,
      outputBus: outputBus ?? this.outputBus,
    );
  }
}

/// Ableton Live 12 In-Place Arrangement Mixer (`⌥⌘M` toggleable) supporting both
/// vertical side-column mode (`horizontalDockMode == false`) and full horizontal
/// multi-channel console strip mode (`horizontalDockMode == true`, `Phase 2`).
class InPlaceArrangementMixer extends StatefulWidget {
  const InPlaceArrangementMixer({
    super.key,
    required this.tracks,
    required this.isVisible,
    required this.onVolumeChanged,
    this.onVolumeDragEnd,
    required this.onPanChanged,
    required this.onToggleMute,
    required this.onToggleSolo,
    required this.onToggleArm,
    this.onOutputBusChanged,
    this.masterVolumeDb = 0.0,
    this.onMasterVolumeChanged,
    this.masterPeakL = 0.86,
    this.masterPeakR = 0.84,
    this.width = 168.0,
    this.horizontalDockMode = false,
    this.headerOnly = false,
    this.matchTimelineRulerSubheaders = false,
    this.rowHeight = AppConstants.arrangementTrackRowHeight,
    this.scrollController,
    this.onSelectTrack,
    this.child,
  });

  final List<ArrangementTrackStrip> tracks;
  final bool isVisible;
  final void Function(String trackId, double volumeDb) onVolumeChanged;
  final void Function(String trackId, double volumeDb)? onVolumeDragEnd;
  final void Function(String trackId, double pan) onPanChanged;
  final void Function(String trackId) onToggleMute;
  final void Function(String trackId) onToggleSolo;
  final void Function(String trackId) onToggleArm;
  final void Function(String trackId, HardwareOutputBus bus)?
  onOutputBusChanged;
  final double masterVolumeDb;
  final ValueChanged<double>? onMasterVolumeChanged;
  final double masterPeakL;
  final double masterPeakR;
  final double width;
  final bool horizontalDockMode;
  final bool headerOnly;
  final bool matchTimelineRulerSubheaders;
  final double rowHeight;
  final ScrollController? scrollController;
  final ValueChanged<int>? onSelectTrack;
  final Widget? child;

  /// Computes the horizontal mixer channel strip width for [consoleMaxWidth] and [trackCount].
  static double computeHorizontalStripWidth({
    required double consoleMaxWidth,
    required int trackCount,
  }) {
    final isCompact = consoleMaxWidth > 0 && consoleMaxWidth < 600.0;
    final masterWidth = isCompact ? 84.0 : 92.0;
    final availTrackWidth = (consoleMaxWidth - masterWidth).clamp(80.0, 4000.0);
    final maxCompactVisible = trackCount <= 0 ? 1 : trackCount.clamp(1, 3);
    final visibleCount =
        isCompact
            ? (availTrackWidth / 102.0).floor().clamp(1, maxCompactVisible)
            : 1;
    return isCompact
        ? (availTrackWidth / visibleCount).clamp(102.0, 220.0)
        : 108.0;
  }

  /// Applies a multi-touch fader gain update keyed by [pointerId] -> [trackIdx].
  static void applyMultiTouchFaderDelta({
    required Map<int, int> pointerToTrackMap,
    required int pointerId,
    required int trackIdx,
    required double newGainDb,
    required List<ArrangementTrackStrip> tracks,
    required void Function(String trackId, double volumeDb) onVolumeChanged,
  }) {
    pointerToTrackMap[pointerId] = trackIdx;
    if (trackIdx >= 0 && trackIdx < tracks.length) {
      onVolumeChanged(tracks[trackIdx].trackId, newGainDb.clamp(-48.0, 6.0));
    }
  }

  @override
  State<InPlaceArrangementMixer> createState() =>
      _InPlaceArrangementMixerState();
}

class _InPlaceArrangementMixerState extends State<InPlaceArrangementMixer> {
  final Map<int, int> _pointerToTrackIndex = <int, int>{};
  final Map<String, double> _liveTrackDb = <String, double>{};
  final Map<String, double> _liveTrackPan = <String, double>{};
  final Map<String, HardwareOutputBus> _liveOutputBus =
      <String, HardwareOutputBus>{};
  final Map<String, TactileLogFaderEntryController> _dbEntryControllers =
      <String, TactileLogFaderEntryController>{};
  double? _liveMasterDb;

  TactileLogFaderEntryController _dbEntryControllerFor(String id) =>
      _dbEntryControllers[id] ??= TactileLogFaderEntryController();

  Map<int, int> get activePointerToTrackIndex =>
      Map<int, int>.unmodifiable(_pointerToTrackIndex);

  void _resetAllTracksToUnity() {
    setState(() {
      for (final t in widget.tracks) {
        _liveTrackDb[t.trackId] = 0.0;
        _liveTrackPan[t.trackId] = 0.0;
      }
      _liveMasterDb = 0.0;
    });
    for (final t in widget.tracks) {
      widget.onVolumeChanged(t.trackId, 0.0);
      widget.onVolumeDragEnd?.call(t.trackId, 0.0);
      widget.onPanChanged(t.trackId, 0.0);
      if (t.isMuted) widget.onToggleMute(t.trackId);
      if (t.isSoloed) widget.onToggleSolo(t.trackId);
    }
    widget.onMasterVolumeChanged?.call(0.0);
  }

  @override
  void didUpdateWidget(covariant InPlaceArrangementMixer oldWidget) {
    super.didUpdateWidget(oldWidget);
    for (int idx = 0; idx < widget.tracks.length; idx++) {
      final t = widget.tracks[idx];
      ArrangementTrackStrip? oldTrack;
      for (final candidate in oldWidget.tracks) {
        if (candidate.trackId == t.trackId) {
          oldTrack = candidate;
          break;
        }
      }
      if (!_pointerToTrackIndex.values.contains(idx) &&
          (oldTrack == null || (oldTrack.volumeDb - t.volumeDb).abs() > 1e-6)) {
        _liveTrackDb[t.trackId] = t.volumeDb;
      }
      if (oldTrack == null || (oldTrack.pan - t.pan).abs() > 1e-6) {
        _liveTrackPan[t.trackId] = t.pan;
      }
      if (oldTrack == null || oldTrack.outputBus != t.outputBus) {
        _liveOutputBus[t.trackId] = t.outputBus;
      }
    }
    if (oldWidget.masterVolumeDb != widget.masterVolumeDb) {
      _liveMasterDb = widget.masterVolumeDb;
    }
  }

  @override
  Widget build(BuildContext context) {
    final StudioThemeManager? themeManager =
        StudioThemeScope.maybeOf(context)?.themeManager;
    if (themeManager != null) {
      return ListenableBuilder(
        listenable: themeManager,
        builder: (BuildContext context, Widget? child) {
          return _buildMixerContent(context);
        },
      );
    }
    return _buildMixerContent(context);
  }

  Widget _buildMixerContent(BuildContext context) {
    if (!widget.isVisible) {
      return const SizedBox.shrink();
    }
    if (widget.child != null) {
      return widget.child!;
    }
    if (widget.horizontalDockMode) {
      return _buildHorizontalConsoleDeck();
    }
    if (widget.headerOnly) {
      return SizedBox(width: widget.width, child: _buildMixerHeader());
    }

    final studioTheme = _resolveInPlaceMixerTheme(context);
    return Container(
      width: widget.width,
      decoration: BoxDecoration(
        color: studioTheme.surface,
        border: Border(
          right: BorderSide(color: studioTheme.divider, width: 0.8),
        ),
      ),
      child: Column(
        children: <Widget>[
          _buildMixerHeader(),
          Divider(color: studioTheme.divider, height: 0.8, thickness: 0.8),
          Expanded(
            child: ListView.separated(
              controller: widget.scrollController,
              padding: EdgeInsets.zero,
              itemCount: widget.tracks.length,
              separatorBuilder:
                  (_, _) => Divider(
                    color: studioTheme.divider,
                    height: 0.8,
                    thickness: 0.8,
                  ),
              itemBuilder: (BuildContext context, int index) {
                return _buildTrackStrip(widget.tracks[index], index);
              },
            ),
          ),
        ],
      ),
    );
  }

  Widget _buildHorizontalConsoleDeck() {
    return LayoutBuilder(
      builder: (BuildContext context, BoxConstraints consoleBox) {
        final isCompact =
            consoleBox.maxWidth > 0 && consoleBox.maxWidth < 600.0;
        final masterWidth = isCompact ? 84.0 : 92.0;
        final stripWidth = InPlaceArrangementMixer.computeHorizontalStripWidth(
          consoleMaxWidth: consoleBox.maxWidth,
          trackCount: widget.tracks.length,
        );

        final studioTheme = _resolveInPlaceMixerTheme(context);
        return Container(
          key: const Key('horizontal_arrangement_mixer_console'),
          height: 158.0,
          decoration: BoxDecoration(
            color: studioTheme.surface,
            border: Border(
              top: BorderSide(color: studioTheme.divider, width: 0.8),
              bottom: BorderSide(color: studioTheme.divider, width: 0.8),
            ),
          ),
          child: Row(
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: <Widget>[
              Expanded(
                child: SingleChildScrollView(
                  controller: widget.scrollController,
                  scrollDirection: Axis.horizontal,
                  padding:
                      isCompact
                          ? EdgeInsets.zero
                          : const EdgeInsets.only(right: 4.0),
                  child: Row(
                    crossAxisAlignment: CrossAxisAlignment.stretch,
                    children: <Widget>[
                      for (int i = 0; i < widget.tracks.length; i++)
                        _buildVerticalChannelStrip(
                          widget.tracks[i],
                          i,
                          stripWidth: stripWidth,
                          isCompact: isCompact,
                        ),
                    ],
                  ),
                ),
              ),
              _buildMasterBusVerticalStrip(width: masterWidth),
            ],
          ),
        );
      },
    );
  }

  Widget _buildVerticalChannelStrip(
    ArrangementTrackStrip track,
    int index, {
    double stripWidth = 98.0,
    bool isCompact = false,
  }) {
    final studioTheme = _resolveInPlaceMixerTheme(context);
    final isLightMode = _isInPlaceMixerLightMode(studioTheme);
    final haloColor = track.activePeerTouchHalo;
    final effectiveHaloColor =
        (isLightMode &&
                haloColor != null &&
                haloColor.computeLuminance() > 0.35)
            ? Color.lerp(haloColor, const Color(0xFF0F172A), 0.42)!
            : haloColor;
    final effectiveDb = _liveTrackDb[track.trackId] ?? track.volumeDb;
    final effectivePan = _liveTrackPan[track.trackId] ?? track.pan;
    final effectiveBus = _liveOutputBus[track.trackId] ?? track.outputBus;

    return Container(
      key: Key('in_place_strip_${track.trackId}'),
      width: stripWidth,
      decoration: BoxDecoration(
        color:
            effectiveHaloColor != null
                ? effectiveHaloColor.withValues(
                  alpha: isLightMode ? 0.10 : 0.12,
                )
                : Colors.transparent,
        borderRadius: BorderRadius.circular(5.0),
        border: Border.all(
          color: effectiveHaloColor ?? Colors.transparent,
          width: 0.8,
        ),
      ),
      padding: EdgeInsets.fromLTRB(
        isCompact ? 4.0 : 5.0,
        5.0,
        isCompact ? 4.0 : 5.0,
        3.0,
      ),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.center,
        children: <Widget>[
          TonaZeroLatencyTap.ink(
            onTap: () => widget.onSelectTrack?.call(index),
            onDoubleTap: () => widget.onSelectTrack?.call(0),
            borderRadius: BorderRadius.circular(5.0),
            child: Container(
              key: Key('in_place_strip_title_badge_${track.trackId}'),
              height: 18.0,
              padding: const EdgeInsets.symmetric(horizontal: 5.5),
              decoration: BoxDecoration(
                color: Colors.transparent,
                borderRadius: BorderRadius.circular(5.0),
                border: Border.all(color: Colors.transparent, width: 0.8),
              ),
              child: Center(
                widthFactor: 1.0,
                child: Text(
                  '${index + 1}. ${track.name}',
                  maxLines: 1,
                  overflow: TextOverflow.ellipsis,
                  style: TextStyle(
                    fontSize: 10.0,
                    height: 1.0,
                    fontWeight: FontWeight.w700,
                    color: studioTheme.primaryText,
                    fontFeatures: const <FontFeature>[
                      FontFeature.tabularFigures(),
                    ],
                  ),
                ),
              ),
            ),
          ),
          const SizedBox(height: 2.0),
          InkWell(
            key: Key('in_place_output_bus_${track.trackId}'),
            onTap:
                () => InPlaceTrackStripRowCell.dispatchTapOrDoubleTap(
                  'v_bus_${track.trackId}',
                  onSingleTap: () {
                    final nextBus = effectiveBus.nextBus;
                    setState(() {
                      _liveOutputBus[track.trackId] = nextBus;
                    });
                    widget.onOutputBusChanged?.call(track.trackId, nextBus);
                  },
                  onDoubleTap: () {
                    setState(
                      () =>
                          _liveOutputBus[track.trackId] =
                              HardwareOutputBus.master1_2,
                    );
                    widget.onOutputBusChanged?.call(
                      track.trackId,
                      HardwareOutputBus.master1_2,
                    );
                  },
                ),
            borderRadius: BorderRadius.circular(5.0),
            child: Container(
              key: Key('in_place_vertical_bus_badge_${track.trackId}'),
              height: 20.0,
              padding: const EdgeInsets.symmetric(horizontal: 5.5),
              decoration: BoxDecoration(
                color: Colors.transparent,
                borderRadius: BorderRadius.circular(5.0),
                border: Border.all(color: Colors.transparent, width: 0.8),
              ),
              child: Center(
                widthFactor: 1.0,
                child: Text(
                  stripWidth < 112.0
                      ? effectiveBus.compactLabel
                      : effectiveBus.label,
                  maxLines: 1,
                  overflow: TextOverflow.ellipsis,
                  style: TextStyle(
                    fontFamily: AppConstants.monoFontFamily,
                    fontSize: 10.0,
                    height: 1.0,
                    fontWeight: FontWeight.w500,
                    fontFeatures: const <FontFeature>[
                      FontFeature.tabularFigures(),
                    ],
                    color:
                        effectiveBus == HardwareOutputBus.cue3_4
                            ? (isLightMode
                                ? const Color(0xFF6D28D9)
                                : AppConstants.accentLavender)
                            : studioTheme.secondaryText,
                  ),
                ),
              ),
            ),
          ),
          const SizedBox(height: 3.0),
          Expanded(
            child: Row(
              crossAxisAlignment: CrossAxisAlignment.stretch,
              children: <Widget>[
                Expanded(
                  child: Column(
                    mainAxisAlignment: MainAxisAlignment.spaceBetween,
                    children: <Widget>[
                      _buildPanRotary(track.copyWith(pan: effectivePan)),
                      Row(
                        mainAxisSize: MainAxisSize.min,
                        mainAxisAlignment: MainAxisAlignment.center,
                        children: <Widget>[
                          _buildStateButton(
                            'M',
                            track.isMuted,
                            AppConstants.accentCoral,
                            () => widget.onToggleMute(track.trackId),
                            key: Key('in_place_mute_${track.trackId}'),
                            onDoubleTap: () {
                              if (track.isMuted) {
                                widget.onToggleMute(track.trackId);
                              }
                            },
                          ),
                          const SizedBox(width: 2.0),
                          _buildStateButton(
                            'S',
                            track.isSoloed,
                            AppConstants.accentAmber,
                            () => widget.onToggleSolo(track.trackId),
                            key: Key('in_place_solo_${track.trackId}'),
                            onDoubleTap: () {
                              if (track.isSoloed) {
                                widget.onToggleSolo(track.trackId);
                              }
                            },
                          ),
                        ],
                      ),
                      _buildStateButton(
                        'R',
                        track.isArmed,
                        AppConstants.accentCoral,
                        () => widget.onToggleArm(track.trackId),
                        key: Key('in_place_arm_${track.trackId}'),
                        icon: TonaIcon.recordDot,
                        onDoubleTap: () {
                          if (track.isArmed) {
                            widget.onToggleArm(track.trackId);
                          }
                        },
                      ),
                    ],
                  ),
                ),
                SizedBox(width: isCompact ? 2.0 : 3.0),
                KeyedSubtree(
                  key: Key('in_place_fader_${track.trackId}'),
                  child: Column(
                    children: <Widget>[
                      Expanded(
                        child: TactileLogFader(
                          key: Key('mixer_tactile_log_fader_${track.trackId}'),
                          label: track.name,
                          volumeDb: effectiveDb,
                          peakLevelL: track.peakLevelL,
                          peakLevelR: track.peakLevelR,
                          height: 88.0,
                          width: isCompact ? 34.0 : 38.0,
                          accentColor: track.color,
                          showDbReadout: false,
                          onRequestExternalDbEdit:
                              _dbEntryControllerFor(
                                track.trackId,
                              ).startDirectEntry,
                          onChanged: (double newDb) {
                            setState(() {
                              _liveTrackDb[track.trackId] = newDb;
                            });
                            widget.onVolumeChanged(track.trackId, newDb);
                          },
                          onChangeEnd:
                              (double endDb) => widget.onVolumeDragEnd?.call(
                                track.trackId,
                                endDb,
                              ),
                        ),
                      ),
                      const SizedBox(height: 1.0),
                      _buildCleanDbBadge(
                        Key('in_place_fader_db_badge_${track.trackId}'),
                        effectiveDb,
                        track.color,
                        entryController: _dbEntryControllerFor(track.trackId),
                        onSubmittedDb: (double nextDb) {
                          setState(() => _liveTrackDb[track.trackId] = nextDb);
                          widget.onVolumeChanged(track.trackId, nextDb);
                          widget.onVolumeDragEnd?.call(track.trackId, nextDb);
                        },
                        onDoubleTap: () {
                          setState(() => _liveTrackDb[track.trackId] = 0.0);
                          widget.onVolumeChanged(track.trackId, 0.0);
                          widget.onVolumeDragEnd?.call(track.trackId, 0.0);
                        },
                      ),
                    ],
                  ),
                ),
              ],
            ),
          ),
        ],
      ),
    );
  }

  Widget _buildCleanDbBadge(
    Key key,
    double db,
    Color color, {
    required ValueChanged<double> onSubmittedDb,
    TactileLogFaderEntryController? entryController,
    VoidCallback? onDoubleTap,
  }) {
    final studioTheme = _resolveInPlaceMixerTheme(context);
    final effectiveColor =
        (_isInPlaceMixerLightMode(studioTheme) &&
                color.computeLuminance() > 0.20)
            ? Color.lerp(color, const Color(0xFF0F172A), 0.62)!
            : color;
    return TactileInlineDbBadge(
      badgeKey: key,
      entryController: entryController,
      volumeDb: db,
      studioTheme: studioTheme,
      floorDbThreshold: -48.0,
      textColor: effectiveColor,
      width: 54.0,
      height: 14.0,
      letterSpacing: -0.3,
      onSubmittedDb: onSubmittedDb,
      onDoubleTapReset: onDoubleTap,
    );
  }

  Widget _buildMasterBusVerticalStrip({double width = 92.0}) {
    final studioTheme = _resolveInPlaceMixerTheme(context);
    final isLightMode = _isInPlaceMixerLightMode(studioTheme);
    final effectiveMasterDb = _liveMasterDb ?? widget.masterVolumeDb;
    return Container(
      key: const Key('in_place_master_strip'),
      width: width,
      decoration: BoxDecoration(
        color: Colors.transparent,
        borderRadius: BorderRadius.circular(5.0),
        border: Border.all(color: Colors.transparent, width: 0.8),
      ),
      padding: const EdgeInsets.fromLTRB(6.0, 5.0, 6.0, 3.0),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.center,
        children: <Widget>[
          GestureDetector(
            behavior: HitTestBehavior.opaque,
            onDoubleTap: () {
              setState(() => _liveMasterDb = 0.0);
              widget.onMasterVolumeChanged?.call(0.0);
            },
            child: Container(
              key: const Key('in_place_master_title_badge'),
              height: 18.0,
              padding: const EdgeInsets.symmetric(horizontal: 6.0),
              decoration: BoxDecoration(
                color: Colors.transparent,
                borderRadius: BorderRadius.circular(5.0),
                border: Border.all(color: Colors.transparent, width: 0.8),
              ),
              child: Center(
                widthFactor: 1.0,
                child: Text(
                  'Master',
                  maxLines: 1,
                  style: TextStyle(
                    fontFamily: AppConstants.monoFontFamily,
                    fontSize: 10.0,
                    height: 1.0,
                    fontWeight: FontWeight.w600,
                    fontFeatures: const <FontFeature>[
                      FontFeature.tabularFigures(),
                    ],
                    color: studioTheme.primaryText,
                  ),
                ),
              ),
            ),
          ),
          const SizedBox(height: 2.0),
          GestureDetector(
            behavior: HitTestBehavior.opaque,
            onDoubleTap: () {
              setState(() => _liveMasterDb = 0.0);
              widget.onMasterVolumeChanged?.call(0.0);
            },
            child: Container(
              key: const Key('in_place_master_output_bus_badge'),
              height: 20.0,
              padding: const EdgeInsets.symmetric(horizontal: 6.0),
              decoration: BoxDecoration(
                color: Colors.transparent,
                borderRadius: BorderRadius.circular(5.0),
                border: Border.all(color: Colors.transparent, width: 0.8),
              ),
              child: Center(
                widthFactor: 1.0,
                child: Text(
                  'Main Out',
                  maxLines: 1,
                  overflow: TextOverflow.ellipsis,
                  style: TextStyle(
                    fontFamily: AppConstants.monoFontFamily,
                    fontSize: 10.0,
                    height: 1.0,
                    fontWeight: FontWeight.w500,
                    fontFeatures: const <FontFeature>[
                      FontFeature.tabularFigures(),
                    ],
                    color:
                        isLightMode
                            ? const Color(0xFF0369A1)
                            : AppConstants.accentCyan,
                  ),
                ),
              ),
            ),
          ),
          const SizedBox(height: 3.0),
          Expanded(
            child: Column(
              children: <Widget>[
                Expanded(
                  child: TactileLogFader(
                    key: const Key('master_bus_tactile_log_fader'),
                    label: 'Master',
                    volumeDb: effectiveMasterDb,
                    peakLevelL: widget.masterPeakL,
                    peakLevelR: widget.masterPeakR,
                    height: 88.0,
                    width: width <= 86.0 ? 40.0 : 44.0,
                    accentColor: AppConstants.accentCyan,
                    showDbReadout: false,
                    onRequestExternalDbEdit:
                        _dbEntryControllerFor('master').startDirectEntry,
                    onChanged: (double newDb) {
                      setState(() {
                        _liveMasterDb = newDb;
                      });
                      widget.onMasterVolumeChanged?.call(newDb);
                    },
                  ),
                ),
                const SizedBox(height: 1.0),
                _buildCleanDbBadge(
                  const Key('in_place_fader_db_badge_master'),
                  effectiveMasterDb,
                  AppConstants.accentCyan,
                  entryController: _dbEntryControllerFor('master'),
                  onSubmittedDb: (double nextDb) {
                    setState(() => _liveMasterDb = nextDb);
                    widget.onMasterVolumeChanged?.call(nextDb);
                  },
                  onDoubleTap: () {
                    setState(() => _liveMasterDb = 0.0);
                    widget.onMasterVolumeChanged?.call(0.0);
                  },
                ),
              ],
            ),
          ),
        ],
      ),
    );
  }

  Widget _buildTrackStrip(ArrangementTrackStrip track, int index) {
    final effectiveDb = _liveTrackDb[track.trackId] ?? track.volumeDb;
    final effectivePan = _liveTrackPan[track.trackId] ?? track.pan;
    final effectiveBus = _liveOutputBus[track.trackId] ?? track.outputBus;

    return InPlaceTrackStripRowCell(
      track: track.copyWith(
        volumeDb: effectiveDb,
        pan: effectivePan,
        outputBus: effectiveBus,
      ),
      index: index,
      height: widget.rowHeight,
      onVolumeChanged: (String tid, double newDb) {
        setState(() {
          _liveTrackDb[tid] = newDb;
        });
        widget.onVolumeChanged(tid, newDb);
      },
      onVolumeDragEnd: widget.onVolumeDragEnd,
      onPanChanged: (String tid, double newPan) {
        setState(() {
          _liveTrackPan[tid] = newPan;
        });
        widget.onPanChanged(tid, newPan);
      },
      onToggleMute: widget.onToggleMute,
      onToggleSolo: widget.onToggleSolo,
      onToggleArm: widget.onToggleArm,
      onOutputBusChanged: (String tid, HardwareOutputBus nextBus) {
        setState(() {
          _liveOutputBus[tid] = nextBus;
        });
        widget.onOutputBusChanged?.call(tid, nextBus);
      },
      onPointerDownTrack: (int pointerId, int idx) {
        _pointerToTrackIndex[pointerId] = idx;
        _liveTrackDb[track.trackId] = effectiveDb;
      },
      onPointerUpTrack: (int pointerId) {
        final currentDb = _liveTrackDb[track.trackId] ?? track.volumeDb;
        widget.onVolumeDragEnd?.call(track.trackId, currentDb);
        _pointerToTrackIndex.remove(pointerId);
      },
      onSelectTrack: widget.onSelectTrack,
    );
  }

  Widget _buildStateButton(
    String label,
    bool isActive,
    Color activeColor,
    VoidCallback onTap, {
    Key? key,
    TonaIcon? icon,
    VoidCallback? onDoubleTap,
  }) {
    return InPlaceTrackStripRowCell.buildStateButton(
      label,
      isActive,
      activeColor,
      onTap,
      key: key,
      icon: icon,
      onDoubleTap: onDoubleTap,
    );
  }

  Widget _buildPanRotary(ArrangementTrackStrip track) {
    return InPlaceTrackStripRowCell.buildPanRotary(track, (
      String tid,
      double newPan,
    ) {
      setState(() {
        _liveTrackPan[tid] = newPan;
      });
      widget.onPanChanged(tid, newPan);
    });
  }
}
