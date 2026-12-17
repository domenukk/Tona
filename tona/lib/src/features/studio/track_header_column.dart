import 'dart:async';
import 'dart:math' as math;

import 'package:flutter/material.dart';
import 'package:flutter/services.dart' show HardwareKeyboard;

import '../../core/icons/tona_icons.dart';

import '../../core/bridge/tona_studio_controller.dart';
import '../../core/constants/app_constants.dart';
import '../../core/models/studio_preferences_models.dart'
    show StudioTextInputRegion;
import '../../core/protocol/studio_protocol.g.dart';
import '../arranger/in_place_arrangement_mixer.dart';
import '../preferences/studio_export_file_saver.dart';
import '../preferences/theme_manager.dart';
import '../visualizers_and_collab/inline_element_comment_popover.dart';

import 'package:tona/src/core/widgets/tona_scroll_behavior.dart';
import 'package:tona/src/core/widgets/tona_zero_latency_tap.dart';

import 'instrument_library_picker_dialog.dart';
import 'timeline_comp_and_warp_extension.dart';
import 'track_instrument_picker_menu.dart';

export 'track_instrument_picker_menu.dart'
    show
        TrackInstrumentBadgeButton,
        TrackInstrumentChoice,
        TrackInstrumentGroup,
        TrackInstrumentPickerMenu,
        resolveTrackInstrumentBadgeLabel;

part 'track_header_column_integrated_part.dart';
part 'track_header_column_reorder_part.dart';

/// Available track types for adding new tracks.
enum StudioTrackType {
  instrument('Instrument'),
  drumKit('Drum Kit'),
  audio('Audio'),
  busGroup('Bus / Group'),
  returnTrack('Return'),
  visual('Visual');

  const StudioTrackType(this.label);
  final String label;
}

/// Palette colors for track color assignment.
const List<String> kTrackColorPalette = <String>[
  '#3b82f6',
  '#10b981',
  '#f59e0b',
  '#ef4444',
  '#8b5cf6',
  '#ec4899',
  '#06b6d4',
  '#84cc16',
];

/// Parses a hex color string into a Flutter [Color].
Color parseTrackColorHex(String hex) {
  final clean = hex.replaceAll('#', '');
  final val = clean.length == 6 ? int.tryParse('0xFF$clean') : null;
  return val != null ? Color(val) : AppConstants.accentCyan;
}

bool _isLightTrackTheme(StudioThemeData t) =>
    t.mode == StudioThemeMode.abletonLight ||
    t.background.computeLuminance() > 0.45;

StudioThemeData _resolveTrackHeaderTheme(
  BuildContext ctx,
  TonaStudioController? c,
) {
  final scope = StudioThemeScope.maybeOf(ctx);
  final scopeMgr = scope?.themeManager?.theme;
  final scoped = scope?.theme;
  final mgr = c?.themeManager.theme;
  final sL = scoped != null && _isLightTrackTheme(scoped);
  final mL = mgr != null && _isLightTrackTheme(mgr);
  if (scopeMgr != null &&
      (_isLightTrackTheme(scopeMgr) || (scoped != null && !sL && !mL))) {
    return scopeMgr;
  }
  if (c == null) return scoped ?? StudioThemeData.nordicObsidian;
  return (scoped != null && (sL || scoped.mode != mgr!.mode) && !mL)
      ? scoped
      : mgr!;
}

TextStyle _mono(double size, Color color, [FontWeight? weight]) => TextStyle(
  fontFamily: AppConstants.monoFontFamily,
  fontSize: size,
  height: 1.0,
  fontWeight: weight,
  color: color,
  fontFeatures: const <FontFeature>[FontFeature.tabularFigures()],
);

TextStyle _titleStyle(Color color, bool compact) => TextStyle(
  fontSize: 10.0,
  height: 1.0,
  letterSpacing: compact ? -0.45 : 0.0,
  fontWeight: FontWeight.w700,
  fontFeatures: const <FontFeature>[FontFeature.tabularFigures()],
  color: color,
);

Widget _pillBox(
  Color fill,
  Color border,
  Widget child, {
  Key? key,
  double? w,
  double? h,
  EdgeInsetsGeometry? pad,
  AlignmentGeometry? align,
}) => Container(
  key: key,
  width: w,
  height: h,
  padding: pad,
  alignment: align,
  decoration: BoxDecoration(
    color: fill,
    borderRadius: BorderRadius.circular(5.0),
    border: Border.all(color: border, width: 0.8),
  ),
  child: child,
);

Widget _badgeBox(
  Key key,
  double height,
  Widget child, {
  double? width,
  EdgeInsetsGeometry? padding,
  EdgeInsetsGeometry? margin,
}) => Container(
  key: key,
  width: width,
  height: height,
  padding: padding,
  margin: margin,
  decoration: BoxDecoration(
    color: Colors.transparent,
    borderRadius: BorderRadius.circular(5.0),
    border: Border.all(color: Colors.transparent, width: 0.8),
  ),
  child: Center(widthFactor: 1.0, child: child),
);

PopupMenuItem<String> _menuBadge(
  String k,
  String v,
  String l,
  StudioThemeData st,
) => PopupMenuItem<String>(
  value: v,
  height: 28.0,
  child: _badgeBox(
    Key(k),
    20.0,
    Text(l, style: _mono(10.5, st.primaryText, FontWeight.w600)),
    padding: const EdgeInsets.symmetric(horizontal: 6.0),
  ),
);

/// Ephemeral remote peer presence badge model for track header focus indicators (`M8.3`).
class TrackPeerPresenceBadgeData {
  const TrackPeerPresenceBadgeData({
    required this.peerId,
    required this.displayName,
    required this.colorHex,
    this.avatarHead = '',
    this.selectedTrackId,
    this.selectedClipId,
    this.cursorLine = 1,
    this.cursorCol = 1,
  });

  final String peerId, displayName, colorHex, avatarHead;
  final String? selectedTrackId, selectedClipId;
  final int cursorLine, cursorCol;

  String get resolvedAvatarHead {
    final trimmed = avatarHead.trim();
    if (trimmed.isNotEmpty) return trimmed;
    final trimmedName = displayName.trim();
    final clean =
        trimmedName.startsWith('@') ? trimmedName.substring(1) : trimmedName;
    return clean.isNotEmpty ? clean.substring(0, 1).toUpperCase() : '?';
  }

  Color get resolvedColor => parseTrackColorHex(colorHex);
}

/// Circular peer avatar badge rendered on a track header when focused by a remote collaborator (`M8.3`).
class TrackPeerAvatarBadge extends StatelessWidget {
  const TrackPeerAvatarBadge({
    required this.trackId,
    required this.peer,
    super.key,
  });

  final String trackId;
  final TrackPeerPresenceBadgeData peer;

  @override
  Widget build(BuildContext context) {
    final isLight = _isLightTrackTheme(_resolveTrackHeaderTheme(context, null));
    final raw = peer.resolvedColor;
    final dark = isLight && raw.computeLuminance() > 0.45;
    final col = dark ? Color.lerp(raw, Colors.black, 0.35)! : raw;
    final txt = Text(
      peer.resolvedAvatarHead,
      style: _mono(10.0, col, FontWeight.w800),
    );
    const rMargin = EdgeInsets.only(right: 2.0);
    final k = Key('track_peer_avatar_badge_${trackId}_${peer.peerId}');
    return Tooltip(
      message: '${peer.displayName} is focusing $trackId',
      child: _badgeBox(k, 16.0, txt, width: 16.0, margin: rMargin),
    );
  }
}

/// Ephemeral remote peer avatar badge strip rendered on a track header (`M8.3`).
class TrackHeaderPresenceBadges extends StatelessWidget {
  const TrackHeaderPresenceBadges({
    required this.trackId,
    required this.focusedPeers,
    super.key,
  });

  final String trackId;
  final List<TrackPeerPresenceBadgeData> focusedPeers;

  @override
  Widget build(BuildContext context) =>
      focusedPeers.isEmpty
          ? const SizedBox.shrink()
          : Row(
            key: Key('track_peer_badges_$trackId'),
            mainAxisSize: MainAxisSize.min,
            children: <Widget>[
              for (final peer in focusedPeers)
                TrackPeerAvatarBadge(trackId: trackId, peer: peer),
            ],
          );
}

/// Column widget hosting the list of integrated track headers and `+ Add Track` button.
class TrackHeaderColumn extends StatelessWidget {
  const TrackHeaderColumn({
    required this.tracks,
    required this.selectedIndex,
    required this.expandedTrackId,
    required this.onToggleMute,
    required this.onToggleSolo,
    required this.onToggleAutomation,
    this.expandedTrackIds = const <String>{},
    this.controller,
    this.scrollController,
    this.onToggleArm,
    this.onBounceInPlace,
    this.onDispatchIntent,
    this.onSelectTrack,
    this.peerPresenceFrames = const <TrackPeerPresenceBadgeData>[],
    this.focusedPeersByTrack =
        const <String, List<TrackPeerPresenceBadgeData>>{},
    this.headerWidth = 168.0,
    super.key,
  });

  final List<ArrangementTrackStrip> tracks;
  final int selectedIndex;
  final String? expandedTrackId;
  final Set<String> expandedTrackIds;
  final ValueChanged<String> onToggleMute, onToggleSolo, onToggleAutomation;
  final TonaStudioController? controller;
  final ScrollController? scrollController;
  final ValueChanged<String>? onToggleArm, onBounceInPlace;
  final ValueChanged<StudioIntent>? onDispatchIntent;
  final ValueChanged<int>? onSelectTrack;
  final List<TrackPeerPresenceBadgeData> peerPresenceFrames;
  final Map<String, List<TrackPeerPresenceBadgeData>> focusedPeersByTrack;
  final double headerWidth;

  int _resolveCanonicalStripIndex(
    ArrangementTrackStrip strip,
    int fallbackIndex,
  ) {
    final allStrips = controller?.arrangementTrackStrips ?? tracks;
    final idx = allStrips.indexWhere(
      (ArrangementTrackStrip s) => s.trackId == strip.trackId,
    );
    return idx >= 0 ? idx : fallbackIndex;
  }

  List<TrackPeerPresenceBadgeData> _peersFor(ArrangementTrackStrip strip) {
    final list =
        focusedPeersByTrack[strip.trackId] ??
        const <TrackPeerPresenceBadgeData>[];
    final byId = <String, TrackPeerPresenceBadgeData>{
      for (final p in list) p.peerId: p,
    };
    for (final frame in peerPresenceFrames) {
      if (frame.selectedTrackId == strip.trackId ||
          frame.selectedTrackId == strip.name) {
        byId[frame.peerId] = frame;
      }
    }
    return byId.values.toList(growable: false);
  }

  Widget _buildTrackRow(
    ArrangementTrackStrip strip,
    int i,
    double adaptiveBaseH,
    double vZoom,
    StudioThemeData st,
  ) {
    final tid = strip.trackId;
    final canonicalIdx = _resolveCanonicalStripIndex(strip, i);
    final isExp =
        expandedTrackIds.contains(tid) ||
        tid == expandedTrackId ||
        (controller?.isTrackAutomationSubLaneExpanded(tid) ?? false);
    final rowH = resolveSyncedTrackRowHeight(
      controller: controller,
      trackId: tid,
      adaptiveBaseH: adaptiveBaseH,
      vZoom: vZoom,
      isExpanded: isExp,
    );
    final extraDrawerH = computeExpandedTrackExtraDrawerHeight(controller, tid);
    final headerCell = SizedBox(
      height: rowH,
      child: _TrackHeaderErgonomicsShell(
        trackId: tid,
        trackIndex: canonicalIdx,
        trackName: strip.name,
        rowHeight: rowH,
        studioTheme: st,
        controller: controller,
        onDispatchIntent: onDispatchIntent,
        child: InkWell(
          onTap: () => onSelectTrack?.call(canonicalIdx),
          child: TimelineIntegratedTrackHeader(
            strip: strip,
            index: canonicalIdx,
            isSelected:
                canonicalIdx == selectedIndex ||
                (controller?.isTrackMultiSelected(tid) ?? false),
            isExpanded: isExp,
            controller: controller,
            focusedPeers: _peersFor(strip),
            headerWidth: headerWidth,
            onDispatchIntent: onDispatchIntent,
            onSelectTrackFallback:
                onSelectTrack == null
                    ? null
                    : () => onSelectTrack!(canonicalIdx),
            onToggleMute: () => onToggleMute(tid),
            onToggleSolo: () => onToggleSolo(tid),
            onToggleAutomation: () => onToggleAutomation(tid),
            onToggleArm: () => onToggleArm?.call(tid),
            onBounceInPlace: () => onBounceInPlace?.call(tid),
          ),
        ),
      ),
    );
    if (extraDrawerH <= 0.0) return headerCell;
    return SizedBox(
      height: rowH + extraDrawerH,
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: <Widget>[
          headerCell,
          Expanded(
            child: DecoratedBox(
              decoration: BoxDecoration(
                color: st.surface,
                border: Border(
                  right: BorderSide(color: st.divider, width: 0.8),
                ),
              ),
            ),
          ),
        ],
      ),
    );
  }

  Widget _buildColumnContent(BuildContext context) {
    final st = _resolveTrackHeaderTheme(context, controller);
    final visibleTracks =
        controller != null
            ? controller!.visibleOrderedTrackStrips(tracks)
            : tracks;
    final screenH = MediaQuery.sizeOf(context).height;
    final stripCount = math.max(1, visibleTracks.length);
    const baseRowH = AppConstants.arrangementTrackRowHeight;
    final adaptiveBaseH =
        screenH >= 960.0
            ? ((screenH - 460.0) / stripCount).clamp(baseRowH, 104.0)
            : (screenH < 820.0 ? 48.0 : baseRowH);
    final vZoom = controller?.trackVerticalZoom ?? 1.0;

    final trackRows = <Widget>[
      for (int i = 0; i < visibleTracks.length; i++) ...<Widget>[
        if (i > 0) Divider(height: 0.8, thickness: 0.8, color: st.divider),
        _buildTrackRow(visibleTracks[i], i, adaptiveBaseH, vZoom, st),
      ],
    ];
    final stickyFooter = Container(
      key: const Key('track_header_sticky_add_footer'),
      color: st.surface,
      alignment: Alignment.centerLeft,
      child: AddTrackButton(
        onDispatchIntent: onDispatchIntent,
        controller: controller,
      ),
    );

    return StudioThemeScope(
      theme: st,
      themeManager:
          StudioThemeScope.maybeOf(context)?.themeManager ??
          controller?.themeManager,
      child: SizedBox(
        width: headerWidth,
        child: LayoutBuilder(
          builder: (BuildContext ctx, BoxConstraints box) {
            if (box.hasBoundedHeight) {
              return Column(
                crossAxisAlignment: CrossAxisAlignment.stretch,
                children: <Widget>[
                  Expanded(
                    child: TonaNoScrollbar(
                      child: SingleChildScrollView(
                        key: const Key('track_header_scroll_view'),
                        controller: scrollController,
                        child: Column(
                          crossAxisAlignment: CrossAxisAlignment.stretch,
                          children: trackRows,
                        ),
                      ),
                    ),
                  ),
                  Divider(height: 0.8, thickness: 0.8, color: st.divider),
                  stickyFooter,
                ],
              );
            }
            return Column(
              mainAxisSize: MainAxisSize.min,
              crossAxisAlignment: CrossAxisAlignment.stretch,
              children: <Widget>[...trackRows, stickyFooter],
            );
          },
        ),
      ),
    );
  }

  @override
  Widget build(BuildContext context) => ListenableBuilder(
    listenable: Listenable.merge(<Listenable?>[
      controller,
      controller?.themeManager,
      StudioThemeScope.maybeOf(context)?.themeManager,
    ]),
    builder: (BuildContext ctx, _) => _buildColumnContent(ctx),
  );
}

/// Public button widget for adding a new track.
///
/// Tapping the `+ Add Track` pill adds an [StudioTrackType.instrument] track immediately
/// (no menu round-trip). The adjacent chevron opens the track-type menu without the default
/// Material popup animation so other types are one instant click away.
class AddTrackButton extends StatelessWidget {
  const AddTrackButton({
    this.onDispatchIntent,
    this.controller,
    super.key = const Key('add_track_button'),
  });

  final ValueChanged<StudioIntent>? onDispatchIntent;
  final TonaStudioController? controller;

  /// Track type added by a plain tap on the `+ Add Track` pill.
  static const StudioTrackType defaultTrackType = StudioTrackType.instrument;
  static const double _buttonHeight = 28.0;
  static const double _menuOffsetY = 34.0;
  static const double _chevronWidth = 24.0;

  void _handleTrackTypeSelected(String trackType) {
    final c = controller;
    if (trackType == StudioTrackType.audio.label && c != null) {
      c.addCanonicalAudioTrack();
      return;
    }
    if (onDispatchIntent != null) {
      final n = (c?.arrangementTrackStrips.length ?? 0) + 1;
      final defaultName = switch (trackType) {
        'Bus / Group' => 'bus_$n',
        'Return' => 'return_$n',
        _ => 'New $trackType',
      };
      onDispatchIntent!(
        StudioIntentAddTrack(name: defaultName, trackType: trackType),
      );
      if (trackType == StudioTrackType.visual.label) {
        c?.updateVideoOutStage(c.videoStageState);
      }
      return;
    }
    if (c == null) return;
    final n = c.arrangementTrackStrips.length + 1;
    switch (trackType) {
      case 'Drum Kit':
        c.spawnInstrument(varName: 'drums_$n', moduleType: 'DrumRack');
      case 'Audio':
        c.addCanonicalAudioTrack(preferredName: 'audio_$n');
      case 'Bus / Group':
        c.spawnInstrument(varName: 'bus_$n', moduleType: 'Bus');
      case 'Return':
        c.spawnInstrument(varName: 'return_$n', moduleType: 'Reverb');
      case 'Visual':
        c.updateVideoOutStage(c.videoStageState);
      default:
        c.spawnInstrument(varName: 'track_$n', moduleType: 'PolySynth');
    }
  }

  static const String _kBrowseLibraryValue = '__tona_add_from_library__';

  Future<void> _openLibraryPicker(
    BuildContext context,
    StudioThemeData st,
  ) async {
    final c = controller;
    if (c == null) return;
    final picked = await InstrumentLibraryPickerDialog.show(
      context,
      controller: c,
      mode: InstrumentLibraryMode.addTrack,
      studioTheme: st,
    );
    if (picked == null) return;
    applyInstrumentLibrarySelection(
      c,
      picked,
      mode: InstrumentLibraryMode.addTrack,
    );
  }

  Widget _buildTypeMenu(
    BuildContext context,
    StudioThemeData st,
  ) => PopupMenuButton<String>(
    key: const Key('btn_add_track'),
    tooltip: 'Add Track of Type…',
    offset: const Offset(0.0, _menuOffsetY),
    popUpAnimationStyle: AnimationStyle.noAnimation,
    color: st.surface,
    shape: RoundedRectangleBorder(
      borderRadius: BorderRadius.circular(5.0),
      side: BorderSide(color: st.divider, width: 0.8),
    ),
    constraints: const BoxConstraints(minWidth: 184.0, maxHeight: 340.0),
    onSelected: (String value) {
      if (value == _kBrowseLibraryValue) {
        _openLibraryPicker(context, st);
        return;
      }
      _handleTrackTypeSelected(value);
    },
    itemBuilder: (_) {
      final isTouchWidth = MediaQuery.sizeOf(context).width < 1100.0;
      final c = controller;
      return <PopupMenuEntry<String>>[
        if (c != null) ...<PopupMenuEntry<String>>[
          PopupMenuItem<String>(
            key: const Key('add_track_menu_browse_library'),
            value: _kBrowseLibraryValue,
            height: isTouchWidth ? 40.0 : 32.0,
            child: Row(
              mainAxisSize: MainAxisSize.min,
              children: <Widget>[
                TonaSvgIcon(TonaIcon.search, size: 12.0, color: st.accentCyan),
                const SizedBox(width: 6.0),
                Text(
                  'From Library…',
                  style: _mono(10.5, st.accentCyan, FontWeight.w700),
                ),
              ],
            ),
          ),
          const PopupMenuDivider(height: 6.0),
        ],
        for (final StudioTrackType t in StudioTrackType.values)
          _menuBadge('add_track_menu_badge_${t.name}', t.label, t.label, st),
      ];
    },
    child: SizedBox(
      key: const Key('add_track_type_chevron'),
      width: _chevronWidth,
      height: _buttonHeight,
      child: Center(
        child: TonaSvgIcon(
          TonaIcon.chevronDown,
          size: 11.0,
          color: st.secondaryText,
        ),
      ),
    ),
  );

  Widget _buildButton(BuildContext context) {
    final st = _resolveTrackHeaderTheme(context, controller);
    return LayoutBuilder(
      builder: (BuildContext context, BoxConstraints constraints) {
        final isCompactHeader =
            constraints.maxWidth.isFinite && constraints.maxWidth < 148.0;
        final lbl = Text(
          isCompactHeader ? '+ Track' : '+ Add Track',
          maxLines: 1,
          overflow: TextOverflow.ellipsis,
          style: _mono(11.0, st.primaryText, FontWeight.w600),
        );
        return Align(
          alignment: Alignment.centerLeft,
          widthFactor: 1.0,
          heightFactor: 1.0,
          child: Padding(
            padding: const EdgeInsets.symmetric(horizontal: 2.0, vertical: 4.0),
            child: Row(
              mainAxisSize: MainAxisSize.min,
              children: <Widget>[
                Flexible(
                  child: Tooltip(
                    message: 'Add ${defaultTrackType.label} Track',
                    child: GestureDetector(
                      key: const Key('add_track_instant_tap'),
                      behavior: HitTestBehavior.opaque,
                      onTap:
                          () =>
                              _handleTrackTypeSelected(defaultTrackType.label),
                      child: Container(
                        key: const Key('add_track_button_pill'),
                        height: _buttonHeight,
                        padding: EdgeInsets.symmetric(
                          horizontal: isCompactHeader ? 6.0 : 8.0,
                        ),
                        decoration: BoxDecoration(
                          color: st.interactiveSurface,
                          borderRadius: BorderRadius.circular(5.0),
                        ),
                        child: Center(widthFactor: 1.0, child: lbl),
                      ),
                    ),
                  ),
                ),
                _buildTypeMenu(context, st),
              ],
            ),
          ),
        );
      },
    );
  }

  @override
  Widget build(BuildContext context) => ListenableBuilder(
    listenable: Listenable.merge(<Listenable?>[
      controller?.themeManager,
      StudioThemeScope.maybeOf(context)?.themeManager,
    ]),
    builder: (BuildContext ctx, _) => _buildButton(ctx),
  );
}
