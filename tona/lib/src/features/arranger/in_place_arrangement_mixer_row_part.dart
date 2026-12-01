part of 'in_place_arrangement_mixer.dart';

final Expando<TactileLogFaderEntryController> _rowDbEntryCtrlByElement =
    Expando<TactileLogFaderEntryController>('inPlaceRowDbEntryCtrl');
final Expando<Set<int>> _rowPrimaryPointersByElement = Expando<Set<int>>(
  'inPlaceRowPrimaryPointers',
);

/// Reusable single-row In-Place Mixer Strip cell rendered inside the unified
/// `Row` of `CenterArrangementTimeline`'s single `ListView` (eliminating dual-ListView tearing).
class InPlaceTrackStripRowCell extends StatelessWidget {
  const InPlaceTrackStripRowCell({
    required this.track,
    required this.index,
    required this.height,
    required this.onVolumeChanged,
    this.onVolumeDragEnd,
    required this.onPanChanged,
    required this.onToggleMute,
    required this.onToggleSolo,
    required this.onToggleArm,
    this.onOutputBusChanged,
    this.width,
    this.showRightBorder = false,
    this.onPointerDownTrack,
    this.onPointerUpTrack,
    this.peerBadges,
    this.onSelectTrack,
    super.key,
  });

  final ArrangementTrackStrip track;
  final int index;
  final double height;
  final double? width;
  final bool showRightBorder;
  final void Function(String trackId, double volumeDb) onVolumeChanged;
  final void Function(String trackId, double volumeDb)? onVolumeDragEnd;
  final void Function(String trackId, double pan) onPanChanged;
  final void Function(String trackId) onToggleMute;
  final void Function(String trackId) onToggleSolo;
  final void Function(String trackId) onToggleArm;
  final void Function(String trackId, HardwareOutputBus bus)?
  onOutputBusChanged;
  final void Function(int pointerId, int trackIdx)? onPointerDownTrack;
  final void Function(int pointerId)? onPointerUpTrack;
  final Widget? peerBadges;
  final ValueChanged<int>? onSelectTrack;

  @override
  Widget build(BuildContext context) {
    final StudioThemeManager? themeManager =
        StudioThemeScope.maybeOf(context)?.themeManager;
    if (themeManager != null) {
      return ListenableBuilder(
        listenable: themeManager,
        builder: (BuildContext context, Widget? child) {
          return _buildRowCell(context);
        },
      );
    }
    return _buildRowCell(context);
  }

  Widget _buildRowCell(BuildContext context) {
    final studioTheme = _resolveInPlaceMixerTheme(context);
    final isLightMode = _isInPlaceMixerLightMode(studioTheme);
    final haloColor = track.activePeerTouchHalo;
    final effectiveHaloColor =
        (isLightMode &&
                haloColor != null &&
                haloColor.computeLuminance() > 0.35)
            ? Color.lerp(haloColor, const Color(0xFF0F172A), 0.42)!
            : haloColor;
    final effectiveDb = track.volumeDb;
    final effectiveBus = track.outputBus;
    final rowDbEntryCtrl =
        _rowDbEntryCtrlByElement[context] ??= TactileLogFaderEntryController();
    final primaryPointers = _rowPrimaryPointersByElement[context] ??= <int>{};
    final effectiveTrackColor =
        (isLightMode && track.color.computeLuminance() > 0.35)
            ? Color.lerp(track.color, const Color(0xFF0F172A), 0.42)!
            : track.color;

    return Container(
      key: Key('in_place_strip_${track.trackId}'),
      width: width,
      height: height,
      padding: EdgeInsets.symmetric(
        horizontal: 6,
        vertical: effectiveHaloColor != null ? 0.0 : 1.0,
      ),
      decoration: BoxDecoration(
        color:
            effectiveHaloColor != null
                ? effectiveHaloColor.withValues(alpha: 0.12)
                : studioTheme.card,
        border:
            effectiveHaloColor != null
                ? Border.all(
                  color:
                      isLightMode
                          ? effectiveHaloColor.withValues(alpha: 0.72)
                          : effectiveHaloColor,
                  width: 0.8,
                )
                : (showRightBorder
                    ? Border(
                      right: BorderSide(color: studioTheme.divider, width: 0.8),
                    )
                    : null),
      ),
      child: Row(
        children: <Widget>[
          Expanded(
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              mainAxisAlignment: MainAxisAlignment.spaceBetween,
              children: <Widget>[
                TonaZeroLatencyTap.ink(
                  onTap: () => onSelectTrack?.call(index),
                  onDoubleTap: () => onSelectTrack?.call(0),
                  borderRadius: BorderRadius.circular(5.0),
                  child: Row(
                    children: <Widget>[
                      Expanded(
                        child: Align(
                          alignment: Alignment.centerLeft,
                          child: Container(
                            key: Key(
                              'in_place_row_title_badge_${track.trackId}',
                            ),
                            height: 16.0,
                            padding: const EdgeInsets.symmetric(
                              horizontal: 5.0,
                            ),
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
                              child: Row(
                                mainAxisSize: MainAxisSize.min,
                                children: <Widget>[
                                  Container(
                                    key: Key(
                                      'in_place_row_color_dot_${track.trackId}',
                                    ),
                                    width: 6,
                                    height: 6,
                                    decoration: BoxDecoration(
                                      color: effectiveTrackColor,
                                      shape: BoxShape.circle,
                                    ),
                                  ),
                                  const SizedBox(width: 4),
                                  Flexible(
                                    child: Text(
                                      track.name,
                                      maxLines: 1,
                                      overflow: TextOverflow.ellipsis,
                                      style: TextStyle(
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
                                ],
                              ),
                            ),
                          ),
                        ),
                      ),
                      if (peerBadges != null) ...[
                        const SizedBox(width: 3.0),
                        peerBadges!,
                      ],
                    ],
                  ),
                ),
                InkWell(
                  key: Key('in_place_output_bus_${track.trackId}'),
                  onTap:
                      () => dispatchTapOrDoubleTap(
                        'row_bus_${track.trackId}',
                        onSingleTap: () {
                          final nextBus = effectiveBus.nextBus;
                          onOutputBusChanged?.call(track.trackId, nextBus);
                        },
                        onDoubleTap:
                            () => onOutputBusChanged?.call(
                              track.trackId,
                              HardwareOutputBus.master1_2,
                            ),
                      ),
                  borderRadius: BorderRadius.circular(5.0),
                  child: Container(
                    key: Key('in_place_row_bus_badge_${track.trackId}'),
                    height: 16.0,
                    padding: const EdgeInsets.symmetric(horizontal: 5.0),
                    decoration: BoxDecoration(
                      color: studioTheme.interactiveSurface,
                      borderRadius: BorderRadius.circular(5.0),
                    ),
                    child: Center(
                      widthFactor: 1.0,
                      child: Text(
                        effectiveBus.label,
                        maxLines: 1,
                        overflow: TextOverflow.ellipsis,
                        style: TextStyle(
                          fontSize: 10.0,
                          height: 1.0,
                          fontFamily: AppConstants.monoFontFamily,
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
                Row(
                  children: <Widget>[
                    buildStateButton(
                      'M',
                      track.isMuted,
                      AppConstants.accentCoral,
                      () => onToggleMute(track.trackId),
                      key: Key('in_place_mute_${track.trackId}'),
                      onDoubleTap: () {
                        if (track.isMuted) {
                          onToggleMute(track.trackId);
                        }
                      },
                    ),
                    const SizedBox(width: 1.5),
                    buildStateButton(
                      'S',
                      track.isSoloed,
                      AppConstants.accentAmber,
                      () => onToggleSolo(track.trackId),
                      key: Key('in_place_solo_${track.trackId}'),
                      onDoubleTap: () {
                        if (track.isSoloed) {
                          onToggleSolo(track.trackId);
                        }
                      },
                    ),
                    const SizedBox(width: 1.5),
                    buildStateButton(
                      'R',
                      track.isArmed,
                      AppConstants.accentCoral,
                      () => onToggleArm(track.trackId),
                      key: Key('in_place_arm_${track.trackId}'),
                      icon: TonaIcon.recordDot,
                      onDoubleTap: () {
                        if (track.isArmed) {
                          onToggleArm(track.trackId);
                        }
                      },
                    ),
                  ],
                ),
              ],
            ),
          ),
          const SizedBox(width: 4),
          Column(
            mainAxisAlignment: MainAxisAlignment.center,
            children: <Widget>[
              buildPanRotary(track, onPanChanged),
              const SizedBox(height: 2),
              Listener(
                key: Key('in_place_fader_${track.trackId}'),
                behavior: HitTestBehavior.opaque,
                onPointerDown: (PointerDownEvent event) {
                  if (event.buttons != 0 &&
                      (event.buttons & kPrimaryMouseButton) == 0) {
                    primaryPointers.remove(event.pointer);
                    return;
                  }
                  primaryPointers.add(event.pointer);
                  onPointerDownTrack?.call(event.pointer, index);
                },
                onPointerMove: (PointerMoveEvent event) {
                  if (!primaryPointers.contains(event.pointer) ||
                      (event.buttons != 0 &&
                          (event.buttons & kPrimaryMouseButton) == 0)) {
                    return;
                  }
                  final scale =
                      HardwareKeyboard.instance.isShiftPressed ? 0.025 : 0.25;
                  final newDb = (effectiveDb - event.delta.dy * scale).clamp(
                    -60.0,
                    6.0,
                  );
                  onVolumeChanged(track.trackId, newDb);
                },
                onPointerUp: (PointerUpEvent event) {
                  if (primaryPointers.remove(event.pointer)) {
                    onPointerUpTrack?.call(event.pointer);
                  }
                },
                onPointerCancel: (PointerCancelEvent event) {
                  primaryPointers.remove(event.pointer);
                },
                child: TactileInlineDbBadge(
                  badgeKey: Key('in_place_row_db_badge_${track.trackId}'),
                  textKey: Key('in_place_row_db_${track.trackId}'),
                  entryController: rowDbEntryCtrl,
                  volumeDb: effectiveDb,
                  studioTheme: studioTheme,
                  floorDbThreshold: -48.0,
                  spaceBeforeUnit: false,
                  width: 48.0,
                  height: 16.0,
                  letterSpacing: -0.35,
                  onSubmittedDb: (double nextDb) {
                    onVolumeChanged(track.trackId, nextDb);
                    onVolumeDragEnd?.call(track.trackId, nextDb);
                  },
                  onDoubleTapReset: () {
                    onVolumeChanged(track.trackId, 0.0);
                    onVolumeDragEnd?.call(track.trackId, 0.0);
                  },
                ),
              ),
            ],
          ),
          const SizedBox(width: 4),
          TactileLogFader(
            key: Key('mixer_tactile_log_fader_${track.trackId}'),
            label: track.name,
            volumeDb: effectiveDb,
            peakLevelL: track.peakLevelL,
            peakLevelR: track.peakLevelR,
            height: 48,
            width: 34,
            accentColor: track.color,
            showDbReadout: false,
            onRequestExternalDbEdit: rowDbEntryCtrl.startDirectEntry,
            onChanged: (double newDb) => onVolumeChanged(track.trackId, newDb),
            onChangeEnd:
                (double endDb) => onVolumeDragEnd?.call(track.trackId, endDb),
          ),
        ],
      ),
    );
  }

  static Widget buildRecordDotGlyph(Color color, {double size = 10.5}) =>
      TonaSvgIcon(TonaIcon.recordDot, size: size, color: color);

  static Widget buildAutomationCurveGlyph(Color color, {double size = 10.5}) =>
      TonaSvgIcon(TonaIcon.bezierCurve, size: size, color: color);

  static bool hasOpenTrackHeaderComments(
    TonaStudioController controller,
    String trackId,
  ) {
    final line = controller.resolveScriptLineForUiElement(
      elementKind: 'track_header',
      trackId: trackId,
    );
    return controller
        .commentsForElement(
          elementKind: 'track_header',
          elementId: trackId,
          line: line,
          trackId: trackId,
        )
        .any((t) => !t.isResolved);
  }

  static final Map<String, Timer> _doubleTapTimers = <String, Timer>{};
  static final Map<String, bool> _wasActiveOnFirstTap = <String, bool>{};

  static void dispatchTapOrDoubleTap(
    String id, {
    required VoidCallback onSingleTap,
    required VoidCallback onDoubleTap,
  }) {
    final activeTimer = _doubleTapTimers[id];
    if (activeTimer?.isActive ?? false) {
      activeTimer?.cancel();
      _doubleTapTimers.remove(id);
      onDoubleTap();
      return;
    }
    _doubleTapTimers[id] = Timer(const Duration(milliseconds: 85), () {});
    onSingleTap();
  }

  static Widget buildStateButton(
    String label,
    bool isActive,
    Color activeColor,
    VoidCallback onTap, {
    Key? key,
    TonaIcon? icon,
    VoidCallback? onDoubleTap,
  }) {
    return Builder(
      builder: (BuildContext context) {
        final StudioThemeManager? themeManager =
            StudioThemeScope.maybeOf(context)?.themeManager;
        Widget renderButton(BuildContext ctx) {
          final studioTheme = _resolveInPlaceMixerTheme(ctx);
          final isLightMode = _isInPlaceMixerLightMode(studioTheme);
          final effectiveActiveColor =
              (isLightMode && activeColor.computeLuminance() > 0.22)
                  ? (label == 'S'
                      ? const Color(0xFFB45309)
                      : const Color(0xFFB91C1C))
                  : activeColor;
          final btnId = (key ?? ValueKey<String>(label)).toString();
          final fg =
              isActive
                  ? (effectiveActiveColor.computeLuminance() < 0.38
                      ? Colors.white
                      : Colors.black)
                  : studioTheme.secondaryText;
          return InkWell(
            key: key,
            onTap: () {
              final activeTimer = _doubleTapTimers[btnId];
              if (activeTimer?.isActive ?? false) {
                activeTimer?.cancel();
                _doubleTapTimers.remove(btnId);
                final wasActive = _wasActiveOnFirstTap.remove(btnId) ?? false;
                if (onDoubleTap != null) {
                  onDoubleTap();
                } else if (!wasActive && isActive) {
                  onTap();
                }
                return;
              }
              _wasActiveOnFirstTap[btnId] = isActive;
              _doubleTapTimers[btnId] = Timer(
                const Duration(milliseconds: 85),
                () => _wasActiveOnFirstTap.remove(btnId),
              );
              onTap();
            },
            borderRadius: BorderRadius.circular(5.0),
            child: Container(
              width: 16,
              height: 18,
              alignment: Alignment.center,
              decoration: BoxDecoration(
                color: isActive ? effectiveActiveColor : Colors.transparent,
                borderRadius: BorderRadius.circular(5.0),
                border: Border.all(
                  color:
                      isActive
                          ? effectiveActiveColor.withValues(alpha: 0.9)
                          : Colors.transparent,
                  width: 0.8,
                ),
              ),
              child:
                  icon != null
                      ? TonaSvgIcon(icon, size: 10.5, color: fg)
                      : Text(
                        label,
                        style: TextStyle(
                          fontFamily: AppConstants.monoFontFamily,
                          fontSize: 10.0,
                          height: 1.0,
                          fontWeight: FontWeight.w800,
                          fontFeatures: const <FontFeature>[
                            FontFeature.tabularFigures(),
                          ],
                          color: fg,
                        ),
                      ),
            ),
          );
        }

        if (themeManager != null) {
          return ListenableBuilder(
            listenable: themeManager,
            builder: (BuildContext ctx, Widget? _) => renderButton(ctx),
          );
        }
        return renderButton(context);
      },
    );
  }

  static Widget buildPanRotary(
    ArrangementTrackStrip track,
    void Function(String trackId, double pan) onPanChanged,
  ) {
    return Builder(
      builder: (BuildContext context) {
        final StudioThemeManager? themeManager =
            StudioThemeScope.maybeOf(context)?.themeManager;
        Widget renderPan(BuildContext ctx) {
          final studioTheme = _resolveInPlaceMixerTheme(ctx);
          final isLightMode = _isInPlaceMixerLightMode(studioTheme);
          final isPanned = track.pan.abs() > 0.005;
          return GestureDetector(
            onDoubleTap: () {
              if (TactileRotaryKnob.activeDefaultDoubleClickReset) {
                onPanChanged(track.trackId, 0.0);
              }
            },
            onHorizontalDragUpdate: (DragUpdateDetails details) {
              final step =
                  HardwareKeyboard.instance.isShiftPressed ? 0.002 : 0.02;
              final newPan = (track.pan + details.delta.dx * step).clamp(
                -1.0,
                1.0,
              );
              onPanChanged(track.trackId, newPan);
            },
            onVerticalDragUpdate: (DragUpdateDetails details) {
              final step =
                  HardwareKeyboard.instance.isShiftPressed ? 0.002 : 0.02;
              final newPan = (track.pan - details.delta.dy * step).clamp(
                -1.0,
                1.0,
              );
              onPanChanged(track.trackId, newPan);
            },
            child: Container(
              key: Key('in_place_pan_rotary_box_${track.trackId}'),
              width: 30,
              height: 20,
              decoration: BoxDecoration(
                color: studioTheme.interactiveSurface,
                borderRadius: BorderRadius.circular(5.0),
              ),
              alignment: Alignment.center,
              child: Text(
                !isPanned
                    ? 'C'
                    : (track.pan < 0
                        ? 'L${(track.pan.abs() * 100).round()}'
                        : 'R${(track.pan * 100).round()}'),
                maxLines: 1,
                softWrap: false,
                style: TextStyle(
                  fontFamily: AppConstants.monoFontFamily,
                  fontSize: 10.0,
                  height: 1.0,
                  fontWeight: FontWeight.w700,
                  color:
                      isPanned
                          ? (isLightMode
                              ? const Color(0xFF0369A1)
                              : AppConstants.accentCyan)
                          : studioTheme.secondaryText,
                  fontFeatures: const <FontFeature>[
                    FontFeature.tabularFigures(),
                  ],
                ),
              ),
            ),
          );
        }

        if (themeManager != null) {
          return ListenableBuilder(
            listenable: themeManager,
            builder: (BuildContext ctx, Widget? _) => renderPan(ctx),
          );
        }
        return renderPan(context);
      },
    );
  }
}

extension _InPlaceArrangementMixerHeaderExt on _InPlaceArrangementMixerState {
  Widget _buildMixerHeader() {
    final studioTheme = _resolveInPlaceMixerTheme(context);
    return Column(
      mainAxisSize: MainAxisSize.min,
      children: <Widget>[
        Container(
          height: AppConstants.arrangementHeaderHeight,
          padding: const EdgeInsets.symmetric(horizontal: 6),
          alignment: Alignment.centerLeft,
          color: studioTheme.card,
          child: GestureDetector(
            behavior: HitTestBehavior.opaque,
            onDoubleTap: _resetAllTracksToUnity,
            child: Container(
              key: const Key('in_place_mixer_header_badge'),
              height: 22.0,
              padding: const EdgeInsets.symmetric(horizontal: 6.0),
              decoration: BoxDecoration(
                color: Colors.transparent,
                borderRadius: BorderRadius.circular(5.0),
                border: Border.all(color: Colors.transparent, width: 0.8),
              ),
              child: Center(
                widthFactor: 1.0,
                child: Row(
                  mainAxisSize: MainAxisSize.min,
                  children: <Widget>[
                    TonaSvgIcon(
                      TonaIcon.sliders,
                      size: 12,
                      color: studioTheme.secondaryText,
                    ),
                    const SizedBox(width: 6),
                    Flexible(
                      child: Text(
                        'Mixer',
                        style: TextStyle(
                          fontFamily: AppConstants.monoFontFamily,
                          fontSize: 10.0,
                          height: 1.0,
                          fontWeight: FontWeight.w600,
                          fontFeatures: const <FontFeature>[
                            FontFeature.tabularFigures(),
                          ],
                          color: studioTheme.secondaryText,
                        ),
                        overflow: TextOverflow.ellipsis,
                      ),
                    ),
                  ],
                ),
              ),
            ),
          ),
        ),
        if (widget.matchTimelineRulerSubheaders) ...<Widget>[
          Container(
            height: 22.0,
            padding: const EdgeInsets.symmetric(horizontal: 6.0),
            color: studioTheme.surface,
            child: Row(
              mainAxisAlignment: MainAxisAlignment.spaceBetween,
              children: <Widget>[
                _buildSubheaderBadge(
                  'in_place_subheader_track_badge',
                  'Track',
                  studioTheme,
                ),
                _buildSubheaderBadge(
                  'in_place_subheader_gain_badge',
                  'Gain',
                  studioTheme,
                ),
              ],
            ),
          ),
          Container(
            height: 20.0,
            padding: const EdgeInsets.symmetric(horizontal: 6.0),
            color: studioTheme.surface,
            child: Row(
              mainAxisAlignment: MainAxisAlignment.spaceBetween,
              children: <Widget>[
                _buildSubheaderBadge(
                  'in_place_subheader_sync_badge',
                  'Sync',
                  studioTheme,
                ),
                _buildSubheaderBadge(
                  'in_place_subheader_meter_badge',
                  '4/4 · 5/4',
                  studioTheme,
                ),
              ],
            ),
          ),
        ],
      ],
    );
  }

  Widget _buildSubheaderBadge(
    String keyName,
    String text,
    StudioThemeData studioTheme,
  ) => GestureDetector(
    behavior: HitTestBehavior.opaque,
    onDoubleTap: _resetAllTracksToUnity,
    child: Container(
      key: Key(keyName),
      height: 16.0,
      padding: const EdgeInsets.symmetric(horizontal: 4.0),
      decoration: BoxDecoration(
        color: Colors.transparent,
        borderRadius: BorderRadius.circular(5.0),
        border: Border.all(color: Colors.transparent, width: 0.8),
      ),
      child: Center(
        widthFactor: 1.0,
        child: Text(
          text,
          style: TextStyle(
            fontFamily: AppConstants.monoFontFamily,
            fontSize: 10.0,
            height: 1.0,
            fontFeatures: const <FontFeature>[FontFeature.tabularFigures()],
            color: studioTheme.secondaryText,
          ),
        ),
      ),
    ),
  );
}
