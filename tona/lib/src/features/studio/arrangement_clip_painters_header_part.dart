part of 'arrangement_clip_painters.dart';

final Expando<({String clipId, int idx, Offset original, Offset current})>
_clipAutoPointDragByState =
    Expando<({String clipId, int idx, Offset original, Offset current})>(
      'clipAutoPointDragByState',
    );

final class _ClipAltDuplicateDragState {
  bool active = false;
  bool hasPointerDown = false;
  double downGlobalX = 0.0;
  double downGlobalY = 0.0;
  double origStartBeat = 0.0;
  String origTrackId = '';
  double startGlobalX = 0.0;
  double startGlobalY = 0.0;
  double targetBeat = 0.0;
  String targetTrackId = '';
}

final Expando<_ClipAltDuplicateDragState> _clipAltDupDragByState =
    Expando<_ClipAltDuplicateDragState>('clipAltDupDragByState');

/// Converts verbose script-formatted clip labels (e.g. `#intro · sub [C2 _ C2 _]`)
/// into clean, human-readable clip titles (`Intro`) while preserving custom names
/// and audio sample filenames.
String _simplifyArrangementClipTitle(
  String raw, {
  required String trackId,
  required String trackName,
}) {
  String s = raw.trim();
  if (s.isEmpty) return '';
  final bracketIdx = s.indexOf('[');
  if (bracketIdx > 0 && s.endsWith(']')) {
    s = s.substring(0, bracketIdx).trim();
  }
  final parts = <String>[];
  final trackIdLower = trackId.trim().toLowerCase();
  final trackNameLower = trackName.trim().toLowerCase();
  for (final rawSeg in s.split('·')) {
    String seg = rawSeg.trim();
    if (seg.isEmpty) continue;
    if (seg.startsWith('#')) {
      seg = seg.substring(1).trim();
      if (seg.isNotEmpty) {
        seg = seg[0].toUpperCase() + seg.substring(1);
      }
    }
    final low = seg.toLowerCase();
    if (low == trackIdLower || low == trackNameLower || low == 'pattern') {
      continue;
    }
    parts.add(seg);
  }
  if (parts.isEmpty) {
    final fallback = s.startsWith('#') ? s.substring(1).trim() : s;
    return fallback.isEmpty
        ? trackName
        : fallback[0].toUpperCase() + fallback.substring(1);
  }
  return parts.join(' · ');
}

extension _InteractiveArrangementClipHeaderAndAutoExt
    on _InteractiveArrangementClipCardState {
  _ClipAltDuplicateDragState get _altDupState =>
      _clipAltDupDragByState[this] ??= _ClipAltDuplicateDragState();

  void _recordPanDownOrigin(DragDownDetails details) {
    _altDupState
      ..hasPointerDown = true
      ..downGlobalX = details.globalPosition.dx
      ..downGlobalY = details.globalPosition.dy;
  }

  void _startMoveOrAltDuplicate(
    DragStartDetails details,
    double safeTotalW, {
    required bool selectIfUnselected,
  }) {
    if (selectIfUnselected ||
        (!controller.selectedClipIds.contains(clip.clipId) &&
            controller.activeClipId != clip.clipId)) {
      controller.selectArrangementClip(clip.clipId, trackId: strip.trackId);
    }
    final hw = HardwareKeyboard.instance;
    if (hw.isAltPressed &&
        !hw.isShiftPressed &&
        !hw.isControlPressed &&
        !hw.isMetaPressed) {
      final cur = controller.arranger.findClipBlock(clip.clipId) ?? clip;
      final originX =
          _altDupState.hasPointerDown
              ? _altDupState.downGlobalX
              : details.globalPosition.dx;
      final originY =
          _altDupState.hasPointerDown
              ? _altDupState.downGlobalY
              : details.globalPosition.dy;
      _altDupState
        ..active = true
        ..hasPointerDown = false
        ..origStartBeat = cur.startBeat
        ..origTrackId = strip.trackId
        ..startGlobalX = originX
        ..startGlobalY = originY
        ..targetBeat = cur.startBeat
        ..targetTrackId = strip.trackId;
      _applyAltDuplicatePosition(details.globalPosition, safeTotalW);
      return;
    }
    _altDupState.active = false;
    _beginClipDrag(details, ClipDragGestureKind.move, safeTotalW: safeTotalW);
  }

  void _applyAltDuplicatePosition(Offset globalPos, double safeTotalW) {
    final beatsPerPx = totalTimelineBeats / math.max(safeTotalW, 1.0);
    final deltaBeats = (globalPos.dx - _altDupState.startGlobalX) * beatsPerPx;
    final rawBeat = math.max(0.0, _altDupState.origStartBeat + deltaBeats);
    final snappedBeat = controller.arranger.snapBeatToGrid(
      rawBeat,
      magneticSnapEnabled: controller.magneticSnapEnabled,
      bypassSnap: HardwareKeyboard.instance.isShiftPressed,
      tripletGridEnabled: controller.tripletGridEnabled,
    );
    String destTrack = _altDupState.origTrackId;
    final strips = controller.arrangementTrackStrips;
    if (strips.isNotEmpty) {
      final dy = globalPos.dy - _altDupState.startGlobalY;
      final shift = (dy / math.max(24.0, widget.trackRowHeight)).round();
      final srcIdx = strips.indexWhere(
        (s) => s.trackId == _altDupState.origTrackId,
      );
      if (srcIdx >= 0) {
        final destIdx = (srcIdx + shift).clamp(0, strips.length - 1);
        destTrack = strips[destIdx].trackId;
      }
    }
    _altDupState
      ..targetBeat = math.max(0.0, snappedBeat)
      ..targetTrackId = destTrack;
  }

  void _updateMoveSlipOrAltDuplicate(
    DragUpdateDetails details,
    double safeTotalW,
  ) {
    if (_altDupState.active) {
      _applyAltDuplicatePosition(details.globalPosition, safeTotalW);
      return;
    }
    _updateClipMoveOrSlip(details, safeTotalW);
  }

  void _endMoveSlipOrAltDuplicate(DragEndDetails _) {
    if (_altDupState.active) {
      _altDupState.active = false;
      final targetBeat = _altDupState.targetBeat;
      final targetTrackId = _altDupState.targetTrackId;
      final cur = controller.arranger.findClipBlock(clip.clipId) ?? clip;
      final existing = controller.clipsForTrack(targetTrackId);
      final existingIds = existing.map((c) => c.clipId).toSet();
      String dupId = '${clip.clipId}_dup';
      int suffix = 2;
      while (existingIds.contains(dupId)) {
        dupId = '${clip.clipId}_dup$suffix';
        suffix++;
      }
      controller.arranger.insertClipBlock(
        cur.copyWith(
          clipId: dupId,
          trackId: targetTrackId,
          startBeat: targetBeat,
        ),
      );
      controller.dispatchStudioEvent(<String, Object?>{
        'event_kind': 'paste_arrangement_clip',
        'track_id': clip.trackId,
        'clip_id': clip.clipId,
        'target_beat': targetBeat,
        'target_track_id': targetTrackId,
        'new_start_bar': controller.arranger.beatToMutationBar(targetBeat),
      });
      controller.notifyStudioChanged();
      return;
    }
    controller.arranger.endDragGeometry(commit: true);
  }

  void _cancelMoveSlipOrAltDuplicate() {
    if (_altDupState.active) {
      _altDupState.active = false;
      return;
    }
    controller.arranger.endDragGeometry(commit: false);
  }

  Widget _buildBorderlessClipHeaderBar(
    double safeTotalW, {
    required bool isSelected,
    bool isCompactMobile = false,
  }) {
    final effectiveClipColor = resolveEffectiveArrangementClipColor(
      controller,
      clip,
      strip.color,
    );
    final headerTheme = _resolveClipTheme(context);
    final headerIsLight =
        headerTheme.mode == StudioThemeMode.abletonLight ||
        headerTheme.background.computeLuminance() > 0.45;
    final clipColors = ClipCardSurfaceColors.resolve(
      effectiveClipColor,
      isLightMode: headerIsLight,
      isMuted: clip.isMuted,
      theme: headerTheme,
    );
    final hPad =
        (visibleWidth != null && visibleWidth! < 235.0)
            ? 2.0
            : ((isCompactMobile ||
                    (visibleWidth != null && visibleWidth! < 280.0))
                ? 3.5
                : 5.0);
    return MouseRegion(
      cursor: SystemMouseCursors.grab,
      child: GestureDetector(
        key: Key('clip_move_handle_${clip.clipId}'),
        behavior: HitTestBehavior.opaque,
        onTap: () {
          if (!mounted) return;
          controller.selectArrangementClip(clip.clipId, trackId: strip.trackId);
        },
        onSecondaryTapUp:
            (TapUpDetails details) => _showArrangementClipContextMenu(
              context,
              details.globalPosition,
            ),
        onPanDown: _recordPanDownOrigin,
        onPanStart:
            (DragStartDetails d) => _startMoveOrAltDuplicate(
              d,
              safeTotalW,
              selectIfUnselected: true,
            ),
        onPanUpdate:
            (DragUpdateDetails d) =>
                _updateMoveSlipOrAltDuplicate(d, safeTotalW),
        onPanEnd: _endMoveSlipOrAltDuplicate,
        onPanCancel: _cancelMoveSlipOrAltDuplicate,
        child: Container(
          height: isCompactMobile ? 20.0 : 18.0,
          padding: EdgeInsets.symmetric(horizontal: hPad, vertical: 0.5),
          decoration: BoxDecoration(
            color: clipColors.headerFill,
            borderRadius: const BorderRadius.vertical(
              top: Radius.circular(4.2),
            ),
          ),
          child: Align(
            alignment: Alignment.centerLeft,
            child: SizedBox(
              width:
                  visibleWidth != null
                      ? math.max(0.0, visibleWidth! - hPad * 2.0)
                      : double.infinity,
              child: LayoutBuilder(
                builder: (BuildContext context, BoxConstraints hdrConstraints) {
                  final isSplitClip =
                      clip.label.contains('✂') ||
                      clip.clipId.endsWith('_L') ||
                      clip.clipId.endsWith('_R');
                  final studioTheme = _resolveClipTheme(context);
                  final isLightMode =
                      studioTheme.mode == StudioThemeMode.abletonLight ||
                      studioTheme.background.computeLuminance() > 0.45;
                  final activeAmber =
                      isLightMode
                          ? const Color(0xFF92400E)
                          : AppConstants.accentAmber;
                  final rawCleanLabel = clip.label.replaceAll('✂', '').trim();
                  final resolvedAudioName =
                      clip.sampleDisplayName ??
                      (clip.samplePath != null && clip.samplePath!.isNotEmpty
                          ? audioSampleBasename(clip.samplePath!)
                          : null);
                  final preferredLabel =
                      (resolvedAudioName != null &&
                              resolvedAudioName.isNotEmpty &&
                              (rawCleanLabel.isEmpty ||
                                  rawCleanLabel.contains('· Pattern') ||
                                  rawCleanLabel == clip.clipId ||
                                  rawCleanLabel.startsWith('${clip.trackId}_')))
                          ? resolvedAudioName
                          : rawCleanLabel;
                  final isTightHdr = hdrConstraints.maxWidth < 280.0;
                  final isVeryTightHdr = hdrConstraints.maxWidth < 235.0;
                  final displayLabel = _simplifyArrangementClipTitle(
                    preferredLabel,
                    trackId: strip.trackId,
                    trackName: strip.name,
                  );
                  final showAudioMetaBadge =
                      clip.isAudioClip &&
                      hdrConstraints.maxWidth >= 140.0 &&
                      (clip.warpMode != ArrangementClipWarpMode.beats ||
                          clip.isReversed ||
                          clip.pitchSemitones.abs() >= 0.05 ||
                          clip.sampleDisplayName != null);
                  final audioMetaParts = <String>[
                    clip.warpMode.compactBadge,
                    if (clip.pitchSemitones.abs() >= 0.05)
                      '${clip.pitchSemitones > 0 ? '+' : ''}${clip.pitchSemitones.round()}st',
                    if (clip.isReversed) 'REV',
                  ];
                  final audioMetaLabel = audioMetaParts.join('·');
                  final showDuplicateSlot =
                      hdrConstraints.maxWidth >= 255.0 &&
                      (visibleWidth == null || visibleWidth! >= 280.0);
                  final showMicroActions = _isHovered;
                  final activeSongMeter =
                      controller.transport.timeSignature.isNotEmpty
                          ? controller.transport.timeSignature
                          : '4/4';
                  final isGenuinelyPolymetric =
                      clip.polymeterBadge.isNotEmpty &&
                      clip.polymeterBadge != activeSongMeter;
                  final resolvedLine = controller.resolveScriptLineForUiElement(
                    elementKind: 'arrangement_clip',
                    trackId: clip.trackId,
                    barBeat: clip.startBeat,
                  );
                  final hasOpenClipComments = controller
                      .commentsForElement(
                        elementKind: 'arrangement_clip',
                        elementId: clip.clipId,
                        line: resolvedLine,
                        trackId: clip.trackId,
                        barBeat: clip.startBeat,
                      )
                      .any((t) => !t.isResolved);
                  final showCommentBadge =
                      hasOpenClipComments || showMicroActions;
                  final letterSp =
                      (isVeryTightHdr && displayLabel.length > 28)
                          ? -0.7
                          : ((isVeryTightHdr && displayLabel.length > 20)
                              ? -0.55
                              : ((isTightHdr && displayLabel.length >= 25)
                                  ? -0.65
                                  : ((isTightHdr && displayLabel.length > 20)
                                      ? -0.35
                                      : 0.0)));
                  void resetClipSlipGainAndLoop() {
                    final current =
                        controller.arranger.findClipBlock(clip.clipId) ?? clip;
                    if (current.gainDb.abs() > 1e-6) {
                      controller.updateArrangementClipTensionAndGain(
                        clip.clipId,
                        deltaGainDb: -current.gainDb,
                      );
                    }
                    controller.arranger.insertClipBlock(
                      current.copyWith(
                        trackId: strip.trackId,
                        slipOffsetBeats: 0.0,
                        gainDb: 0.0,
                        loopLengthBeats: current.durationBeats,
                      ),
                    );
                  }

                  return Row(
                    children: <Widget>[
                      if (hdrConstraints.maxWidth >= 34.0) ...<Widget>[
                        Expanded(
                          child: Align(
                            alignment: Alignment.centerLeft,
                            child: GestureDetector(
                              behavior: HitTestBehavior.opaque,
                              onDoubleTap: resetClipSlipGainAndLoop,
                              child: Container(
                                key: Key(
                                  'clip_header_title_badge_${clip.clipId}',
                                ),
                                height: 16.0,
                                padding: EdgeInsets.symmetric(
                                  horizontal: isVeryTightHdr ? 2.5 : 4.0,
                                ),
                                decoration:
                                    InteractiveArrangementClipCard._pillDeco(
                                      Colors.transparent,
                                    ),
                                child: Center(
                                  widthFactor: 1.0,
                                  child: Row(
                                    mainAxisSize: MainAxisSize.min,
                                    children: <Widget>[
                                      if (isSplitClip)
                                        Padding(
                                          padding: const EdgeInsets.only(
                                            right: 3.0,
                                          ),
                                          child: TonaSvgIcon(
                                            TonaIcon.scissors,
                                            size: 9.5,
                                            color: clipColors.headerIcon,
                                          ),
                                        ),
                                      Flexible(
                                        child: Text(
                                          displayLabel,
                                          maxLines: 1,
                                          overflow: TextOverflow.ellipsis,
                                          strutStyle: const StrutStyle(
                                            fontSize: 10.0,
                                            height: 1.15,
                                            leading: 0.0,
                                            forceStrutHeight: false,
                                          ),
                                          style:
                                              InteractiveArrangementClipCard._hdrStyle(
                                                clipColors.headerText,
                                                letterSpacing: letterSp,
                                                decoration:
                                                    clip.isMuted
                                                        ? TextDecoration
                                                            .lineThrough
                                                        : TextDecoration.none,
                                              ),
                                        ),
                                      ),
                                    ],
                                  ),
                                ),
                              ),
                            ),
                          ),
                        ),
                        const SizedBox(width: 4.0),
                      ] else
                        const Spacer(),
                      if (showAudioMetaBadge) ...<Widget>[
                        Container(
                          key: Key('clip_audio_warp_badge_${clip.clipId}'),
                          height: 15.0,
                          padding: const EdgeInsets.symmetric(horizontal: 4.0),
                          decoration: InteractiveArrangementClipCard._pillDeco(
                            Colors.transparent,
                          ),
                          child: Center(
                            widthFactor: 1.0,
                            child: Text(
                              audioMetaLabel,
                              maxLines: 1,
                              overflow: TextOverflow.clip,
                              style: InteractiveArrangementClipCard._hdrStyle(
                                clipColors.headerIcon,
                              ),
                            ),
                          ),
                        ),
                        const SizedBox(width: 3.0),
                      ],
                      if (isGenuinelyPolymetric &&
                          hdrConstraints.maxWidth >= 140.0) ...<Widget>[
                        GestureDetector(
                          behavior: HitTestBehavior.opaque,
                          onDoubleTap: resetClipSlipGainAndLoop,
                          child: Container(
                            key: Key('clip_polymeter_badge_${clip.clipId}'),
                            height: 15.0,
                            padding: const EdgeInsets.symmetric(
                              horizontal: 4.0,
                            ),
                            decoration:
                                InteractiveArrangementClipCard._pillDeco(
                                  Colors.transparent,
                                ),
                            child: Center(
                              widthFactor: 1.0,
                              child: Text(
                                clip.polymeterBadge,
                                maxLines: 1,
                                overflow: TextOverflow.clip,
                                style: InteractiveArrangementClipCard._hdrStyle(
                                  activeAmber,
                                ),
                              ),
                            ),
                          ),
                        ),
                        const SizedBox(width: 3.0),
                      ],
                      if (hdrConstraints.maxWidth >= 280.0) ...<Widget>[
                        ClipRect(
                          child: Align(
                            alignment: Alignment.center,
                            widthFactor: showCommentBadge ? 1.0 : 0.0,
                            child: Opacity(
                              opacity: showCommentBadge ? 1.0 : 0.0,
                              child: IgnorePointer(
                                ignoring: !showCommentBadge,
                                child: Padding(
                                  padding: const EdgeInsets.only(right: 3.0),
                                  child: InlineElementCommentBadge(
                                    controller: controller,
                                    elementKind: 'arrangement_clip',
                                    elementId: clip.clipId,
                                    trackId: clip.trackId,
                                    barBeat: clip.startBeat,
                                  ),
                                ),
                              ),
                            ),
                          ),
                        ),
                      ],
                      if (hdrConstraints.maxWidth >= 68.0) ...<Widget>[
                        Opacity(
                          opacity:
                              (clip.gainDb.abs() >= 0.05 || showMicroActions)
                                  ? 1.0
                                  : 0.0,
                          child: MouseRegion(
                            cursor: SystemMouseCursors.resizeUpDown,
                            child: GestureDetector(
                              key: Key('clip_gain_badge_${clip.clipId}'),
                              behavior: HitTestBehavior.opaque,
                              dragStartBehavior: DragStartBehavior.down,
                              onDoubleTap: () {
                                final current =
                                    controller.arranger.findClipBlock(
                                      clip.clipId,
                                    ) ??
                                    clip;
                                if (current.gainDb.abs() > 1e-6) {
                                  controller
                                      .updateArrangementClipTensionAndGain(
                                        clip.clipId,
                                        deltaGainDb: -current.gainDb,
                                      );
                                }
                              },
                              onVerticalDragStart: (_) {},
                              onVerticalDragUpdate:
                                  (DragUpdateDetails d) => controller
                                      .updateArrangementClipTensionAndGain(
                                        clip.clipId,
                                        deltaGainDb:
                                            -d.delta.dy * _kClipGainDbPerPixel,
                                        commit: false,
                                      ),
                              onVerticalDragEnd:
                                  (_) => controller
                                      .commitArrangementClipGainAndTension(
                                        clip.clipId,
                                      ),
                              child: Container(
                                height: 15.0,
                                padding: EdgeInsets.symmetric(
                                  horizontal: isVeryTightHdr ? 2.5 : 4.0,
                                ),
                                decoration:
                                    InteractiveArrangementClipCard._pillDeco(
                                      clip.gainDb.abs() >= 0.05
                                          ? clipColors.headerText.withValues(
                                            alpha: 0.14,
                                          )
                                          : Colors.transparent,
                                    ),
                                child: Center(
                                  widthFactor: 1.0,
                                  child: Text(
                                    clip.gainDb.abs() < 0.05
                                        ? '0dB'
                                        : '${clip.gainDb >= 0.0 ? '+' : ''}${clip.gainDb.toStringAsFixed(1)}dB',
                                    maxLines: 1,
                                    overflow: TextOverflow.clip,
                                    style:
                                        InteractiveArrangementClipCard._hdrStyle(
                                          clipColors.headerText,
                                        ),
                                  ),
                                ),
                              ),
                            ),
                          ),
                        ),
                        const SizedBox(width: 2.0),
                      ],
                      if (hdrConstraints.maxWidth >= 20.0) ...<Widget>[
                        Opacity(
                          opacity:
                              (clip.isMuted || showMicroActions) ? 1.0 : 0.0,
                          child: InkWell(
                            key: Key('clip_mute_btn_${clip.clipId}'),
                            onTap:
                                () => controller.toggleArrangementClipMute(
                                  clip.clipId,
                                ),
                            child: Container(
                              key: Key('clip_mute_badge_${clip.clipId}'),
                              padding: EdgeInsets.symmetric(
                                horizontal:
                                    isVeryTightHdr
                                        ? 1.5
                                        : (isTightHdr ? 2.5 : 4.5),
                                vertical: 2.5,
                              ),
                              decoration:
                                  InteractiveArrangementClipCard._pillDeco(
                                    clip.isMuted
                                        ? (isLightMode
                                            ? const Color(0xFFB91C1C)
                                            : AppConstants.accentCoral)
                                        : Colors.transparent,
                                    clip.isMuted
                                        ? (isLightMode
                                            ? const Color(0xFFB91C1C)
                                            : AppConstants.accentCoral)
                                        : Colors.transparent,
                                  ),
                              child: TonaSvgIcon(
                                clip.isMuted
                                    ? TonaIcon.muteSpeaker
                                    : TonaIcon.volumeUp,
                                size: isTightHdr ? 9.5 : 10.5,
                                color:
                                    clip.isMuted
                                        ? (isLightMode
                                            ? Colors.white
                                            : Colors.black)
                                        : clipColors.headerIcon,
                              ),
                            ),
                          ),
                        ),
                        if (showDuplicateSlot)
                          SizedBox(width: isTightHdr ? 2.0 : 3.0),
                      ],
                      if (showDuplicateSlot)
                        Opacity(
                          opacity: showMicroActions ? 1.0 : 0.0,
                          child: InkWell(
                            key: Key('clip_duplicate_btn_${clip.clipId}'),
                            onTap:
                                () => controller.duplicateArrangementClip(
                                  clip.clipId,
                                ),
                            child: Container(
                              padding: EdgeInsets.symmetric(
                                horizontal: isTightHdr ? 2.5 : 4.5,
                                vertical: 2.5,
                              ),
                              decoration:
                                  InteractiveArrangementClipCard._pillDeco(
                                    Colors.transparent,
                                  ),
                              child: TonaSvgIcon(
                                TonaIcon.copy,
                                size: isTightHdr ? 9.5 : 10.5,
                                color: clipColors.headerIcon,
                              ),
                            ),
                          ),
                        ),
                    ],
                  );
                },
              ),
            ),
          ),
        ),
      ),
    );
  }

  Future<void> _showArrangementClipContextMenu(
    BuildContext context,
    Offset globalPosition,
  ) async {
    if (!controller.selectedClipIds.contains(clip.clipId)) {
      controller.selectArrangementClip(clip.clipId, trackId: strip.trackId);
    }
    final isMultiSelected =
        controller.selectedClipIds.length > 1 &&
        controller.selectedClipIds.contains(clip.clipId);
    final overlay = Overlay.maybeOf(context)?.context.findRenderObject();
    if (overlay is! RenderBox || !overlay.hasSize) {
      if (isMultiSelected) {
        controller.toggleMuteMultiSelectedClips();
      } else {
        controller.toggleArrangementClipMute(clip.clipId);
      }
      return;
    }
    final studioTheme = _resolveClipTheme(context);
    final selected = await showMenu<_ClipHeaderContextAction>(
      context: context,
      color: studioTheme.surface,
      surfaceTintColor: Colors.transparent,
      shape: RoundedRectangleBorder(
        borderRadius: BorderRadius.circular(5.0),
        side: BorderSide(color: studioTheme.divider, width: 0.8),
      ),
      position: RelativeRect.fromRect(
        Rect.fromLTWH(globalPosition.dx, globalPosition.dy, 1.0, 1.0),
        Offset.zero & overlay.size,
      ),
      items: <PopupMenuEntry<_ClipHeaderContextAction>>[
        _buildClipMenuItem(
          _ClipHeaderContextAction.splitAtPlayhead,
          'Split at Playhead',
          studioTheme,
        ),
        _buildClipMenuItem(
          _ClipHeaderContextAction.duplicate,
          isMultiSelected ? 'Duplicate Selection' : 'Duplicate Clip',
          studioTheme,
        ),
        _buildClipMenuItem(
          _ClipHeaderContextAction.consolidate,
          'Consolidate Selection',
          studioTheme,
        ),
        _buildClipMenuItem(
          _ClipHeaderContextAction.toggleMute,
          isMultiSelected
              ? 'Mute / Unmute Selection'
              : (clip.isMuted ? 'Unmute Clip' : 'Mute Clip'),
          studioTheme,
        ),
        const PopupMenuDivider(height: 6.0),
        _buildClipMenuItem(
          _ClipHeaderContextAction.delete,
          isMultiSelected ? 'Delete Selection' : 'Delete Clip',
          studioTheme,
          isDestructive: true,
        ),
      ],
    );
    if (selected == null) return;
    switch (selected) {
      case _ClipHeaderContextAction.splitAtPlayhead:
        if (controller.selectedClipIds.length > 1) {
          controller.splitSelectedClipsAtPlayhead(
            playheadBeatOverride: controller.telemetry.currentBeat,
            fallbackClip: clip,
          );
        } else {
          final playheadBeat = controller.telemetry.currentBeat;
          final clipStartBeat = clip.startBeat;
          final clipEndBeat = clipStartBeat + clip.lengthBeats;
          final splitBeat =
              (playheadBeat > clipStartBeat + 0.125 &&
                      playheadBeat < clipEndBeat - 0.125)
                  ? playheadBeat
                  : clipStartBeat + (clip.lengthBeats * 0.5);
          controller.splitArrangementClipAtBeat(clip.clipId, splitBeat);
        }
      case _ClipHeaderContextAction.duplicate:
        if (controller.selectedClipIds.length > 1) {
          controller.duplicateMultiSelectedClips();
        } else {
          controller.duplicateArrangementClip(clip.clipId);
        }
      case _ClipHeaderContextAction.consolidate:
        controller.consolidateSelectedArrangementClips();
      case _ClipHeaderContextAction.toggleMute:
        if (controller.selectedClipIds.length > 1) {
          controller.toggleMuteMultiSelectedClips();
        } else {
          controller.toggleArrangementClipMute(clip.clipId);
        }
      case _ClipHeaderContextAction.delete:
        if (controller.selectedClipIds.length > 1) {
          controller.deleteMultiSelectedClips();
        } else {
          controller.selectArrangementClip(clip.clipId, trackId: strip.trackId);
          controller.deleteSelectedClips();
        }
    }
  }

  PopupMenuItem<_ClipHeaderContextAction> _buildClipMenuItem(
    _ClipHeaderContextAction action,
    String label,
    StudioThemeData studioTheme, {
    bool isDestructive = false,
  }) => PopupMenuItem<_ClipHeaderContextAction>(
    key: Key('clip_ctx_${action.name}_${clip.clipId}'),
    value: action,
    height: 30.0,
    child: Text(
      label,
      style: TextStyle(
        fontFamily: AppConstants.monoFontFamily,
        fontSize: 11.0,
        fontWeight: FontWeight.w600,
        fontFeatures: const <FontFeature>[FontFeature.tabularFigures()],
        color:
            isDestructive ? AppConstants.statusError : studioTheme.primaryText,
      ),
    ),
  );
}

enum _ClipHeaderContextAction {
  splitAtPlayhead,
  duplicate,
  consolidate,
  toggleMute,
  delete,
}
