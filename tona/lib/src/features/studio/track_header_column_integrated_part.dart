part of 'track_header_column.dart';

/// Compact track header rendered inside the track lane.
class TimelineIntegratedTrackHeader extends StatefulWidget {
  const TimelineIntegratedTrackHeader({
    required this.strip,
    required this.index,
    required this.isSelected,
    required this.isExpanded,
    required this.onToggleMute,
    required this.onToggleSolo,
    required this.onToggleAutomation,
    this.controller,
    this.onToggleArm,
    this.onBounceInPlace,
    this.onSelectTrackFallback,
    this.onDispatchIntent,
    this.focusedPeers = const <TrackPeerPresenceBadgeData>[],
    this.headerWidth = 168.0,
    this.wrapWithErgonomicsShell = false,
    this.rowHeight = 56.0,
    super.key,
  });

  final ArrangementTrackStrip strip;
  final int index;
  final bool isSelected, isExpanded;
  final VoidCallback onToggleMute, onToggleSolo, onToggleAutomation;
  final TonaStudioController? controller;
  final VoidCallback? onToggleArm, onBounceInPlace, onSelectTrackFallback;
  final ValueChanged<StudioIntent>? onDispatchIntent;
  final List<TrackPeerPresenceBadgeData> focusedPeers;
  final double headerWidth;
  final bool wrapWithErgonomicsShell;
  final double rowHeight;

  static String formatCompactTrackDb(double volumeDb) =>
      _TimelineIntegratedTrackHeaderState.formatCompactTrackDb(volumeDb);

  @override
  State<TimelineIntegratedTrackHeader> createState() =>
      _TimelineIntegratedTrackHeaderState();
}

class _TimelineIntegratedTrackHeaderState
    extends State<TimelineIntegratedTrackHeader> {
  bool _isHovered = false;
  double _lastVolTapDx = 0.0;
  bool _isDraggingVolBar = false;

  ArrangementTrackStrip get strip => widget.strip;
  int get index => widget.index;
  bool get isSelected => widget.isSelected;
  bool get isExpanded => widget.isExpanded;
  VoidCallback get onToggleMute => widget.onToggleMute;
  VoidCallback get onToggleSolo => widget.onToggleSolo;
  VoidCallback get onToggleAutomation => widget.onToggleAutomation;
  TonaStudioController? get controller => widget.controller;
  VoidCallback? get onToggleArm => widget.onToggleArm;
  VoidCallback? get onBounceInPlace => widget.onBounceInPlace;
  ValueChanged<StudioIntent>? get onDispatchIntent => widget.onDispatchIntent;
  List<TrackPeerPresenceBadgeData> get focusedPeers => widget.focusedPeers;
  double get headerWidth => widget.headerWidth;

  Widget _buildHeaderRow1(bool isCompact, Color? peerCol, StudioThemeData st) {
    final c = controller;
    final hasOpenComments =
        c != null &&
        InPlaceTrackStripRowCell.hasOpenTrackHeaderComments(c, strip.trackId);
    final showComment = hasOpenComments || _isHovered;
    final isBus = c != null && c.isFolderBusTrack(strip.trackId);
    final isCollapsed = isBus && c.isFolderBusCollapsed(strip.trackId);
    final isFrozen = c != null && c.isTrackFrozen(strip.trackId);
    return Row(
      children: <Widget>[
        if (isBus)
          GestureDetector(
            key: Key('track_folder_chevron_${strip.trackId}'),
            behavior: HitTestBehavior.opaque,
            onTap: () => c.toggleFolderBusCollapsed(strip.trackId),
            child: ConstrainedBox(
              constraints: BoxConstraints(
                minWidth: 24.0,
                minHeight: widget.rowHeight < 50.0 ? 20.0 : 24.0,
              ),
              child: Center(
                widthFactor: 1.0,
                child: Padding(
                  padding: const EdgeInsets.only(right: 3.0),
                  child: TonaSvgIcon(
                    isCollapsed ? TonaIcon.chevronRight : TonaIcon.chevronDown,
                    size: 11.5,
                    color: st.secondaryText,
                  ),
                ),
              ),
            ),
          ),
        Expanded(child: _buildTitleBadge(isCompact, st)),
        if (!isCompact && c != null && !isBus) ...<Widget>[
          const SizedBox(width: 2.0),
          TrackInstrumentBadgeButton(
            trackId: strip.trackId,
            controller: c,
            badgeLabel: resolveTrackInstrumentBadgeLabel(c, strip.trackId),
            isFrozen: isFrozen,
            studioTheme: st,
            onInstrumentSelected:
                (String expr) => c.swapTrackInstrument(strip.trackId, expr),
          ),
        ],
        if (!isCompact && c != null && peerCol != null) ...<Widget>[
          const SizedBox(width: 2.0),
          Flexible(
            flex: 0,
            child: RemoteActiveEditPill(
              controller: c,
              trackId: strip.trackId,
              compact: true,
            ),
          ),
        ],
        if (c != null && !(isCompact && strip.name.length >= 13))
          ClipRect(
            child: Align(
              alignment: Alignment.center,
              widthFactor: showComment ? 1.0 : 0.0,
              child: Opacity(
                opacity: showComment ? 1.0 : 0.0,
                child: IgnorePointer(
                  ignoring: !showComment,
                  child: InlineElementCommentBadge(
                    controller: c,
                    elementKind: 'track_header',
                    elementId: strip.trackId,
                    trackId: strip.trackId,
                    showLineNumber: false,
                  ),
                ),
              ),
            ),
          ),
      ],
    );
  }

  Widget _buildHeaderRow2(bool isCompact, StudioThemeData st) {
    final badges = TrackHeaderPresenceBadges(
      trackId: strip.trackId,
      focusedPeers: focusedPeers,
    );
    return Row(
      children: <Widget>[
        if (isCompact) ...<Widget>[
          Flexible(
            flex: 3,
            child: SingleChildScrollView(
              scrollDirection: Axis.horizontal,
              child: _buildCompactControlGroup(st),
            ),
          ),
          const SizedBox(width: 2.0),
          badges,
        ] else ...<Widget>[
          _buildCompactControlGroup(st),
          const SizedBox(width: 4.0),
          if (focusedPeers.isNotEmpty) ...<Widget>[
            badges,
            const SizedBox(width: 2.0),
          ],
        ],
        if (!isCompact && focusedPeers.isEmpty) ...<Widget>[
          _buildDbBadge(st),
          const SizedBox(width: 3.0),
        ],
        Expanded(child: _buildVolumeBar(st)),
      ],
    );
  }

  Widget _buildHeader(BuildContext context) {
    final isCompact = headerWidth < 130.0;
    final st = _resolveTrackHeaderTheme(context, controller);
    final raw = resolveRemoteActiveEditColor(
      controller,
      trackId: strip.trackId,
    );
    final dark =
        _isLightTrackTheme(st) && raw != null && raw.computeLuminance() > 0.45;
    final peerCol = dark ? Color.lerp(raw, Colors.black, 0.35)! : raw;
    final tm =
        StudioThemeScope.maybeOf(context)?.themeManager ??
        controller?.themeManager;
    final isChildOfFolder =
        controller != null &&
        controller!.parentFolderBusForTrack(strip.trackId) != null;
    final effectiveSelected =
        isSelected ||
        (controller?.isTrackMultiSelected(strip.trackId) ?? false);
    final headerBody = Container(
      key: Key('integrated_track_header_${strip.trackId}'),
      width: headerWidth - 8.0,
      padding: EdgeInsets.only(left: isChildOfFolder ? 8.0 : 0.0, right: 4.0),
      decoration: BoxDecoration(
        color: effectiveSelected ? st.interactiveSurface : Colors.transparent,
        border: Border(right: BorderSide(color: st.divider, width: 0.8)),
      ),
      child: Row(
        children: <Widget>[
          Container(
            width: 3.5,
            margin: const EdgeInsets.symmetric(vertical: 2.0),
            decoration: BoxDecoration(
              color: peerCol ?? strip.color,
              borderRadius: BorderRadius.circular(2.0),
            ),
          ),
          const SizedBox(width: 4.0),
          Expanded(
            child: Column(
              mainAxisAlignment: MainAxisAlignment.center,
              crossAxisAlignment: CrossAxisAlignment.start,
              children: <Widget>[
                _buildHeaderRow1(isCompact, peerCol, st),
                SizedBox(height: widget.rowHeight < 50.0 ? 1.0 : 3.0),
                _buildHeaderRow2(isCompact, st),
              ],
            ),
          ),
        ],
      ),
    );
    final wrappedHeader =
        widget.wrapWithErgonomicsShell
            ? SizedBox(
              width: headerWidth - 8.0,
              child: _TrackHeaderErgonomicsShell(
                trackId: strip.trackId,
                trackIndex: index,
                trackName: strip.name,
                rowHeight: widget.rowHeight,
                studioTheme: st,
                controller: controller,
                onDispatchIntent: onDispatchIntent,
                child: headerBody,
              ),
            )
            : headerBody;
    return StudioThemeScope(
      theme: st,
      themeManager: tm,
      child: MouseRegion(
        onEnter: (_) {
          if (!_isHovered) setState(() => _isHovered = true);
        },
        onExit: (_) {
          if (_isHovered) setState(() => _isHovered = false);
        },
        child: GestureDetector(
          behavior: HitTestBehavior.opaque,
          onTap: _selectCanonicalTrack,
          onSecondaryTapUp: (d) => _openContextMenu(context, d.globalPosition),
          onLongPressStart: (d) => _openContextMenu(context, d.globalPosition),
          child: wrappedHeader,
        ),
      ),
    );
  }

  @override
  Widget build(BuildContext context) => ListenableBuilder(
    listenable: Listenable.merge(<Listenable?>[
      controller?.themeManager,
      StudioThemeScope.maybeOf(context)?.themeManager,
    ]),
    builder: (BuildContext ctx, _) => _buildHeader(ctx),
  );

  void _resetTrackStateAndSelect() {
    if (strip.isMuted) onToggleMute();
    if (strip.isSoloed) onToggleSolo();
    if (strip.isArmed) onToggleArm?.call();
    _selectCanonicalTrack();
  }

  Widget _buildSoundingDot(
    TonaStudioController c,
    Color dotColor,
    StudioThemeData st,
  ) => SizedBox(
    width: 9.0,
    height: 12.0,
    child: Align(
      alignment: Alignment.centerLeft,
      child: Container(
        width: 5.0,
        height: 5.0,
        decoration: BoxDecoration(
          color:
              strip.isMuted
                  ? st.secondaryText.withValues(alpha: 0.35)
                  : dotColor.withValues(alpha: 0.85),
          shape: BoxShape.circle,
        ),
      ),
    ),
  );

  Widget _buildTitleBadge(bool compact, StudioThemeData st) {
    final c = controller;
    final dot =
        _isLightTrackTheme(st)
            ? const Color(0xFF15803D)
            : AppConstants.statusGreen;
    return Align(
      alignment: Alignment.centerLeft,
      child: GestureDetector(
        behavior: HitTestBehavior.opaque,
        onDoubleTap: _resetTrackStateAndSelect,
        child: _badgeBox(
          Key('track_header_title_badge_${strip.trackId}'),
          18.0,
          Row(
            mainAxisSize: MainAxisSize.min,
            children: <Widget>[
              if (c != null) _buildSoundingDot(c, dot, st),
              Flexible(
                child: Text(
                  '${index + 1}. ${strip.name}',
                  maxLines: 1,
                  overflow: TextOverflow.ellipsis,
                  style: _titleStyle(st.primaryText, compact),
                ),
              ),
            ],
          ),
          padding: EdgeInsets.symmetric(horizontal: compact ? 2.0 : 3.0),
        ),
      ),
    );
  }

  void _resetTrackGain() {
    controller?.updateTrackVolumeLive(strip.trackId, 0.0);
    controller?.updateTrackVolume(strip.trackId, 0.0);
  }

  static const double _kMinTrackVolumeDb = -60.0;
  static const double _kMaxTrackVolumeDb = 6.0;
  static const double _kTrackVolumeSpanDb =
      _kMaxTrackVolumeDb - _kMinTrackVolumeDb;
  static const double _kTrackSilenceFloorDb = -59.5;

  static String formatCompactTrackDb(double volumeDb) =>
      volumeDb < _kTrackSilenceFloorDb
          ? '-infdB'
          : '${volumeDb.toStringAsFixed(1)}dB';

  Widget _buildDbBadge(StudioThemeData st) => SizedBox(
    width: 48.0,
    child: GestureDetector(
      behavior: HitTestBehavior.opaque,
      onDoubleTap: _resetTrackGain,
      child: Container(
        key: Key('track_header_db_badge_${strip.trackId}'),
        height: 18.0,
        padding: const EdgeInsets.symmetric(horizontal: 1.0),
        alignment: Alignment.centerRight,
        decoration: BoxDecoration(
          color: Colors.transparent,
          borderRadius: BorderRadius.circular(5.0),
          border: Border.all(color: Colors.transparent, width: 0.8),
        ),
        child: Text(
          formatCompactTrackDb(strip.volumeDb),
          textAlign: TextAlign.right,
          maxLines: 1,
          softWrap: false,
          overflow: TextOverflow.ellipsis,
          style: _mono(10.0, st.secondaryText).copyWith(letterSpacing: -0.35),
        ),
      ),
    ),
  );

  Color _effectiveColor(bool isLight) =>
      (isLight && strip.color.computeLuminance() > 0.35)
          ? Color.lerp(strip.color, const Color(0xFF0F172A), 0.42)!
          : strip.color;

  static Widget _barGrad(List<Color> colors) => Container(
    decoration: BoxDecoration(
      gradient: LinearGradient(colors: colors),
      borderRadius: BorderRadius.circular(5.0),
    ),
  );

  Widget _buildVolumeFillStack(
    double normVol,
    TonaStudioController? c,
    bool isLight,
  ) => FractionallySizedBox(
    key: Key('track_header_volume_fill_${strip.trackId}'),
    alignment: Alignment.centerLeft,
    widthFactor: normVol,
    child: _barGrad(<Color>[
      _effectiveColor(isLight).withValues(alpha: 0.45),
      _effectiveColor(isLight).withValues(alpha: 0.72),
    ]),
  );

  Widget _buildVolumeBar(StudioThemeData studioTheme) => LayoutBuilder(
    builder: (BuildContext context, BoxConstraints volBox) {
      final isLight = _isLightTrackTheme(studioTheme);
      final barW = math.max(1.0, volBox.maxWidth);
      final normVol =
          strip.isMuted || strip.volumeDb < _kTrackSilenceFloorDb
              ? 0.0
              : ((strip.volumeDb - _kMinTrackVolumeDb) / _kTrackVolumeSpanDb)
                  .clamp(0.04, 1.0);
      double dbAt(double dx) => (_kMinTrackVolumeDb +
              (dx / barW).clamp(0.0, 1.0) * _kTrackVolumeSpanDb)
          .clamp(_kMinTrackVolumeDb, _kMaxTrackVolumeDb);
      final c = controller;
      void setVol(double dx, [bool live = false]) =>
          live
              ? c!.updateTrackVolumeLive(strip.trackId, dbAt(dx))
              : c!.updateTrackVolume(strip.trackId, dbAt(dx));
      return TonaZeroLatencyTap(
        gestureKey: Key('track_header_volume_bar_${strip.trackId}'),
        behavior: HitTestBehavior.opaque,
        onDoubleTap: c == null ? null : _resetTrackGain,
        onTapDown:
            c == null
                ? null
                : (d) {
                  _lastVolTapDx = d.localPosition.dx;
                  _isDraggingVolBar = false;
                  setVol(d.localPosition.dx, true);
                },
        onTap:
            c == null
                ? null
                : () {
                  if (!_isDraggingVolBar) {
                    setVol(_lastVolTapDx);
                  }
                },
        onHorizontalDragStart:
            c == null
                ? null
                : (_) {
                  _isDraggingVolBar = true;
                },
        onHorizontalDragUpdate:
            c == null ? null : (d) => setVol(d.localPosition.dx, true),
        onHorizontalDragEnd:
            c == null
                ? null
                : (_) {
                  _isDraggingVolBar = false;
                  c.updateTrackVolume(
                    strip.trackId,
                    c.mixer.trackMixOverrides[strip.trackId]?.volumeDb ??
                        strip.volumeDb,
                  );
                },
        onHorizontalDragCancel:
            c == null
                ? null
                : () {
                  _isDraggingVolBar = false;
                },
        child: Padding(
          padding: const EdgeInsets.symmetric(vertical: 4.0),
          child: _pillBox(
            studioTheme.background,
            studioTheme.divider,
            _buildVolumeFillStack(normVol, c, isLight),
            h: 7.0,
            align: Alignment.centerLeft,
          ),
        ),
      );
    },
  );

  Widget _mBtn(
    String k,
    String lbl,
    bool on,
    Color col,
    VoidCallback? fn, {
    Widget Function(Color fg, double size)? glyphBuilder,
  }) => MiniTrackBtn(
    key: Key('track_${k}_btn_${strip.trackId}'),
    label: lbl,
    glyphBuilder: glyphBuilder,
    active: on,
    activeColor: col,
    compact: true,
    onTap: fn ?? () {},
  );

  Widget _buildCompactControlGroup(StudioThemeData studioTheme) {
    final isLight = _isLightTrackTheme(studioTheme);
    final red = isLight ? const Color(0xFFB91C1C) : AppConstants.accentCoral;
    final err = isLight ? const Color(0xFFB91C1C) : AppConstants.statusError;
    final amb = isLight ? const Color(0xFFB45309) : AppConstants.accentAmber;
    final cyn = isLight ? const Color(0xFF0369A1) : AppConstants.accentCyan;
    final c = controller;
    void handleMuteTap() {
      if (c != null &&
          c.multiSelectedTrackIds.length >= 2 &&
          c.isTrackMultiSelected(strip.trackId)) {
        c.toggleMuteSelectedTracksOrSingle(strip.trackId);
      } else {
        onToggleMute();
      }
    }

    void handleSoloTap() {
      if (c != null &&
          c.multiSelectedTrackIds.length >= 2 &&
          c.isTrackMultiSelected(strip.trackId)) {
        c.toggleSoloSelectedTracksOrSingle(strip.trackId);
      } else {
        onToggleSolo();
      }
    }

    return Row(
      mainAxisSize: MainAxisSize.min,
      children: <Widget>[
        _mBtn('mute', 'M', strip.isMuted, red, handleMuteTap),
        const SizedBox(width: 1.5),
        _mBtn('solo', 'S', strip.isSoloed, amb, handleSoloTap),
        const SizedBox(width: 1.5),
        _mBtn(
          'arm',
          'R',
          strip.isArmed,
          err,
          onToggleArm,
          glyphBuilder:
              (Color fg, double s) =>
                  InPlaceTrackStripRowCell.buildRecordDotGlyph(fg, size: s),
        ),
        const SizedBox(width: 1.5),
        _mBtn(
          'auto',
          'A',
          isExpanded,
          cyn,
          onToggleAutomation,
          glyphBuilder:
              (Color fg, double s) =>
                  InPlaceTrackStripRowCell.buildAutomationCurveGlyph(
                    fg,
                    size: s,
                  ),
        ),
      ],
    );
  }

  List<(String, String)> _buildContextMenuEntries() {
    final c = controller;
    final isBus = c != null && c.isFolderBusTrack(strip.trackId);
    final isScopedKit = c != null && c.isScopedKitBusTrack(strip.trackId);
    final parentBus = c?.parentFolderBusForTrack(strip.trackId);
    final parentIsScopedKit =
        parentBus != null && (c?.isScopedKitBusTrack(parentBus) ?? false);
    final multiCount = c?.multiSelectedTrackIds.length ?? 0;
    final isMultiTarget =
        c != null && multiCount >= 2 && c.isTrackMultiSelected(strip.trackId);
    final existingFolderBuses = c?.nonScopedKitFolderBusIds ?? const <String>[];

    return <(String, String)>[
      ('rename', 'Rename'),
      ('duplicate', 'Duplicate Track'),
      (
        'delete',
        isMultiTarget ? 'Delete Selected Tracks ($multiCount)' : 'Delete Track',
      ),
      ('color', isMultiTarget ? 'Change Color ($multiCount)' : 'Change Color'),
      if (!isBus)
        (
          'group_folder_bus',
          isMultiTarget
              ? 'Group Selected Tracks ($multiCount)'
              : 'Group into Folder Bus',
        ),
      if (!isBus)
        for (final String busId in existingFolderBuses)
          if (parentBus == null ||
              busId.toLowerCase() != parentBus.toLowerCase())
            ('add_to_group:$busId', 'Add to Group: $busId'),
      if (parentBus != null && !parentIsScopedKit)
        ('remove_from_group', 'Remove from Group ($parentBus)'),
      if (isBus && !isScopedKit) ('ungroup_folder_bus', 'Ungroup Folder Bus'),
      if (c != null && c.hasAnyMutedTracks)
        ('unmute_all_tracks', 'Unmute All Tracks'),
      if (c != null && c.hasAnySoloedTracks)
        ('clear_all_solos', 'Clear All Solos'),
      ('freeze_toggle', 'Freeze Track'),
      ('bounce_in_place', 'Bounce in Place'),
      ('export_stem_wav', 'Export Track Stem (.wav)'),
      ('export_track_vs', 'Export Track Script (.tona)'),
      ('load_sample', 'Load Audio Sample...'),
      ('move_up', 'Move Up'),
      ('move_down', 'Move Down'),
    ];
  }

  void _afterFrame(BuildContext ctx, VoidCallback fn) =>
      WidgetsBinding.instance.addPostFrameCallback((_) {
        if (ctx.mounted) fn();
      });

  void _selectCanonicalTrack() {
    final c = controller;
    if (c == null) {
      widget.onSelectTrackFallback?.call();
      return;
    }
    final hw = HardwareKeyboard.instance;
    final toggleMod = hw.isControlPressed || hw.isMetaPressed;
    final rangeMod = hw.isShiftPressed;
    c.handleTrackHeaderTapSelection(
      strip.trackId,
      toggleModifier: toggleMod,
      rangeModifier: rangeMod,
    );
    if (!toggleMod && !rangeMod) {
      widget.onSelectTrackFallback?.call();
    }
  }

  TrackId _resolveCanonicalTrackId() {
    final direct = int.tryParse(strip.trackId);
    if (direct != null) return TrackId(direct);
    final c = controller;
    if (c != null) {
      final mixerMatch =
          c.store.tracksMixerSlice?.tracks
              .where((t) => t.name == strip.trackId)
              .firstOrNull;
      if (mixerMatch != null) return mixerMatch.id;
      final fullIdx = c.arrangementTrackStrips.indexWhere(
        (s) => s.trackId == strip.trackId,
      );
      if (fullIdx >= 0) return TrackId(fullIdx + 1);
      return c.resolveTrackIdForDevice(strip.trackId);
    }
    return TrackId(index + 1);
  }

  void _emit(
    StudioIntent intent,
    String kind, [
    Map<String, Object?> extra = const <String, Object?>{},
  ]) {
    if (onDispatchIntent != null) {
      onDispatchIntent!(intent);
    } else {
      controller?.dispatchStudioEvent(<String, Object?>{
        'event_kind': kind,
        'track_id': strip.trackId,
        ...extra,
      });
    }
  }

  void _openContextMenu(BuildContext context, Offset globalPosition) async {
    final overlay =
        Overlay.of(context, rootOverlay: true).context.findRenderObject()
            as RenderBox?;
    if (overlay == null) return;
    final st = _resolveTrackHeaderTheme(context, controller);
    final id = _resolveCanonicalTrackId();
    final isFrozen = controller?.isTrackFrozen(strip.trackId) ?? false;
    final action = await showMenu<String>(
      context: context,
      popUpAnimationStyle: AnimationStyle.noAnimation,
      color: st.surface,
      shape: RoundedRectangleBorder(
        borderRadius: BorderRadius.circular(5.0),
        side: BorderSide(color: st.divider, width: 0.8),
      ),
      position: RelativeRect.fromRect(
        globalPosition & const Size(1, 1),
        Offset.zero & overlay.size,
      ),
      items: <PopupMenuEntry<String>>[
        for (final (String val, String lbl) in _buildContextMenuEntries())
          _menuBadge(
            'track_ctx_menu_badge_${val.replaceAll(':', '_')}',
            val,
            val == 'freeze_toggle'
                ? (isFrozen ? 'Unfreeze Track' : 'Freeze Track')
                : lbl,
            st,
          ),
      ],
    );
    if (action == null || !context.mounted) return;
    final c = controller;
    void save(String ext, List<int> data, String mime) =>
        StudioExportFileSaver.saveExportedBytes(
          '${strip.trackId}$ext',
          data,
          mimeType: mime,
        );
    if (c != null && action.startsWith('add_to_group:')) {
      final targetBus = action.substring('add_to_group:'.length).trim();
      if (targetBus.isNotEmpty) {
        c.addTrackToExistingFolderBus(strip.trackId, targetBus);
      }
      return;
    }
    switch (action) {
      case 'group_folder_bus' when c != null:
        if (c.multiSelectedTrackIds.length >= 2 &&
            c.isTrackMultiSelected(strip.trackId)) {
          c.groupSelectedTracksIntoFolderBus(fallbackTrackId: strip.trackId);
        } else {
          c.groupTrackIntoFolderBus(strip.trackId);
        }
      case 'remove_from_group' when c != null:
        c.removeTrackFromFolderBus(strip.trackId);
      case 'ungroup_folder_bus' when c != null:
        c.ungroupFolderBus(strip.trackId);
      case 'unmute_all_tracks' when c != null:
        c.unmuteAllTracks();
      case 'clear_all_solos' when c != null:
        c.clearAllSolos();
      case 'freeze_toggle' when c != null:
        if (isFrozen) {
          c.unfreezeTrack(strip.trackId);
        } else {
          unawaited(() async {
            try {
              await c.freezeTrack(strip.trackId);
            } on Object catch (e) {
              debugPrint('[TrackHeader] Freeze track failed: $e');
              c.setStatusBanner('Freeze track failed: $e');
            }
          }());
        }
      case 'bounce_in_place':
        onBounceInPlace?.call();
      case 'export_stem_wav' when c != null:
        try {
          final wav = await c.exportTrackStemWav(strip.trackId);
          save('_stem.wav', wav, 'audio/wav');
        } on Object catch (e) {
          debugPrint('[TrackHeader] Export stem WAV failed: $e');
          c.setStatusBanner('Stem export failed: $e');
        }
      case 'export_track_vs' when c != null:
        try {
          final vs = c.exportTrackScriptVs(strip.trackId);
          save('.tona', vs, 'text/plain;charset=utf-8');
        } on Object catch (e) {
          debugPrint('[TrackHeader] Export track .tona failed: $e');
          c.setStatusBanner('Track script export failed: $e');
        }
      case 'load_sample' when c != null:
        try {
          c.selectInstrument(strip.trackId);
          if (c.isCanonicalAudioTrack(strip.trackId)) {
            await c.importMultipleAudioStems(targetTrackId: strip.trackId);
          } else {
            await c.uploadAndLoadSampleFile();
          }
        } on Object catch (e) {
          debugPrint('[TrackHeader] Load sample failed: $e');
          c.setStatusBanner('Sample import failed: $e');
        }
      case 'rename':
        _afterFrame(context, () => _showRenameDialog(context, id, strip.name));
      case 'duplicate':
        if (onDispatchIntent != null) {
          onDispatchIntent!(StudioIntentDuplicateTrack(trackId: id));
        } else if (c != null) {
          c.duplicateTrackFullFidelity(strip.trackId);
        }
      case 'delete':
        if (c != null &&
            c.multiSelectedTrackIds.length >= 2 &&
            c.isTrackMultiSelected(strip.trackId)) {
          c.deleteSelectedTracksOrSingle(strip.trackId);
        } else if (onDispatchIntent != null ||
            strip.trackId.trim().isNotEmpty) {
          _emit(StudioIntentDeleteTrack(trackId: id), 'delete_track');
        }
      case 'color':
        _afterFrame(context, () => _showColorDialog(context, id));
      case 'move_up' || 'move_down':
        final targetIdx =
            action == 'move_up' ? math.max(0, index - 1) : index + 1;
        if (onDispatchIntent != null || index != targetIdx) {
          _emit(
            StudioIntentReorderTrack(trackId: id, newIndex: targetIdx),
            'reorder_track',
            <String, Object?>{'new_index': targetIdx},
          );
        }
    }
  }

  Future<T?> _showScopedTrackDialog<T>(
    BuildContext context,
    StudioThemeData st,
    String key,
    String title,
    WidgetBuilder body,
    List<Widget> Function(BuildContext) acts,
  ) {
    final tm =
        StudioThemeScope.maybeOf(context)?.themeManager ??
        controller?.themeManager;
    final tTxt = Text(
      title,
      style: _mono(12.0, st.primaryText, FontWeight.w700),
    );
    const pad = EdgeInsets.symmetric(horizontal: 8.0);
    return showDialog<T>(
      context: context,
      builder:
          (BuildContext ctx) => StudioThemeScope(
            theme: st,
            themeManager: tm,
            child: AlertDialog(
              backgroundColor: st.surface,
              surfaceTintColor: Colors.transparent,
              shape: RoundedRectangleBorder(
                borderRadius: BorderRadius.circular(10.0),
                side: BorderSide(color: st.divider, width: 0.8),
              ),
              title: Align(
                alignment: Alignment.centerLeft,
                child: _badgeBox(Key(key), 26.0, tTxt, padding: pad),
              ),
              content: body(ctx),
              actions: acts(ctx),
            ),
          ),
    );
  }

  static InputBorder _renameInputBorder(Color color) => OutlineInputBorder(
    borderRadius: BorderRadius.circular(5.0),
    borderSide: BorderSide(color: color, width: 0.8),
  );

  static Widget _cancelBtn(
    BuildContext ctx,
    String key,
    StudioThemeData st, [
    bool? v,
  ]) => TextButton(
    key: Key(key),
    onPressed: () => Navigator.of(ctx).pop(v),
    style: TextButton.styleFrom(
      foregroundColor: st.secondaryText,
      backgroundColor: st.interactiveSurface,
      tapTargetSize: MaterialTapTargetSize.shrinkWrap,
      visualDensity: VisualDensity.compact,
      minimumSize: const Size(64.0, 28.0),
      padding: const EdgeInsets.symmetric(horizontal: 10.0),
      shape: RoundedRectangleBorder(
        borderRadius: BorderRadius.circular(5.0),
        side: BorderSide(color: st.divider, width: 0.8),
      ),
    ),
    child: Text(
      'Cancel',
      style: _mono(11.0, st.secondaryText, FontWeight.w600),
    ),
  );

  Future<void> _showRenameDialog(
    BuildContext ctx,
    TrackId id,
    String cur,
  ) async {
    final st = _resolveTrackHeaderTheme(ctx, controller);
    final isLight = _isLightTrackTheme(st);
    final cyn = isLight ? const Color(0xFF0369A1) : st.accentCyan;
    final fg = isLight ? Colors.white : Colors.black;
    String txt = cur;
    final bdr = _renameInputBorder(st.divider);
    const pad = EdgeInsets.symmetric(horizontal: 10.0, vertical: 9.0);
    final dec = InputDecoration(
      labelText: 'Track Name',
      labelStyle: _mono(12.0, st.secondaryText),
      isDense: true,
      filled: true,
      fillColor: st.background,
      contentPadding: pad,
      border: bdr,
      enabledBorder: bdr,
      focusedBorder: _renameInputBorder(cyn),
    );
    final ok = await _showScopedTrackDialog<bool>(
      ctx,
      st,
      'track_rename_dialog_title_badge',
      'Rename Track',
      (BuildContext c) => StudioTextInputRegion(
        child: TextFormField(
          key: const Key('input_rename_track'),
          autofocus: true,
          initialValue: cur,
          selectionControls: EmptyTextSelectionControls(),
          style: _mono(13.0, st.primaryText),
          decoration: dec,
          onChanged: (String v) => txt = v,
          onFieldSubmitted: (String v) {
            txt = v;
            Navigator.of(c).pop(true);
          },
        ),
      ),
      (BuildContext c) => <Widget>[
        _cancelBtn(c, 'btn_cancel_rename_track', st, false),
        ElevatedButton(
          key: const Key('btn_confirm_rename'),
          onPressed: () => Navigator.of(c).pop(true),
          style: ElevatedButton.styleFrom(
            backgroundColor: cyn,
            foregroundColor: fg,
            tapTargetSize: MaterialTapTargetSize.shrinkWrap,
            visualDensity: VisualDensity.compact,
            minimumSize: const Size(68.0, 28.0),
            padding: const EdgeInsets.symmetric(horizontal: 10.0),
            shape: RoundedRectangleBorder(
              borderRadius: BorderRadius.circular(5.0),
              side: BorderSide(color: cyn, width: 0.8),
            ),
          ),
          child: Text('Rename', style: _mono(11.0, fg, FontWeight.w700)),
        ),
      ],
    );
    if (ok == true && txt.trim().isNotEmpty) {
      final n = txt.trim();
      _emit(
        StudioIntentRenameTrack(trackId: id, name: n),
        'rename_track',
        <String, Object?>{'new_name': n},
      );
    }
  }

  Future<void> _showColorDialog(BuildContext context, TrackId id) async {
    final st = _resolveTrackHeaderTheme(context, controller);
    final hex = await _showScopedTrackDialog<String>(
      context,
      st,
      'track_color_dialog_title_badge',
      'Change Track Color',
      (BuildContext ctx) => Wrap(
        spacing: 8.0,
        runSpacing: 8.0,
        children: <Widget>[
          for (final String c in kTrackColorPalette)
            InkWell(
              key: Key('color_chip_$c'),
              onTap: () => Navigator.of(ctx).pop(c),
              child: _pillBox(
                parseTrackColorHex(c),
                st.divider,
                const SizedBox.shrink(),
                w: 32.0,
                h: 32.0,
              ),
            ),
        ],
      ),
      (BuildContext ctx) => <Widget>[
        _cancelBtn(ctx, 'btn_cancel_color_track', st),
      ],
    );
    if (hex != null) {
      final c = controller;
      if (c != null &&
          c.multiSelectedTrackIds.length >= 2 &&
          c.isTrackMultiSelected(strip.trackId)) {
        c.setSelectedTracksOrSingleColor(strip.trackId, hex);
      } else if (onDispatchIntent != null) {
        onDispatchIntent!(
          StudioIntentSetTrackColor(trackId: id, colorHex: hex),
        );
      } else {
        c?.updateTrackColor(strip.trackId, parseTrackColorHex(hex));
      }
    }
  }
}

/// Fluid, de-boxed pill toggle button for track mute, solo, arm, and automation sublane.
class MiniTrackBtn extends StatelessWidget {
  const MiniTrackBtn({
    required this.label,
    required this.active,
    required this.activeColor,
    required this.onTap,
    this.glyphBuilder,
    this.compact = false,
    super.key,
  });

  final String label;
  final Widget Function(Color fg, double size)? glyphBuilder;
  final bool active, compact;
  final Color activeColor;
  final VoidCallback onTap;

  @override
  Widget build(BuildContext context) => ListenableBuilder(
    listenable: Listenable.merge(<Listenable?>[
      StudioThemeScope.maybeOf(context)?.themeManager,
    ]),
    builder: (BuildContext context, _) {
      final st = _resolveTrackHeaderTheme(context, null);
      final activeFg =
          activeColor.computeLuminance() < 0.38 ? Colors.white : Colors.black;
      final fg = active ? activeFg : st.secondaryText;
      return InkWell(
        onTap: onTap,
        borderRadius: BorderRadius.circular(5.0),
        child: _pillBox(
          active ? activeColor : Colors.transparent,
          active ? activeColor.withValues(alpha: 0.9) : Colors.transparent,
          glyphBuilder != null
              ? glyphBuilder!(fg, compact ? 10.5 : 11.5)
              : Text(label, style: _mono(10.0, fg, FontWeight.w800)),
          w: compact ? 16.0 : 20.0,
          h: compact ? 18.0 : 20.0,
          align: Alignment.center,
        ),
      );
    },
  );
}
