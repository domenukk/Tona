part of 'tona_studio_controller.dart';

extension TonaStudioControllerMultiClipExt on TonaStudioController {
  /// Lazily mounted [ArrangerSelectionViewModel] bound to this controller (`M39.6`).
  ArrangerSelectionViewModel get arrangerSelection =>
      _arrangerSelectionByController[this] ??= ArrangerSelectionViewModel(
        store: store,
        dispatchIntent: postIntent,
        dispatchStudioEvent: dispatchStudioEvent,
        dispatchCommand: _dispatchCommand,
        resolveClipKey: (ClipSummary summary) {
          for (final strip in arrangementTrackStrips) {
            for (final c in clipsForTrack(strip.trackId)) {
              if (_toClipId(c.clipId, trackName: strip.trackId) == summary.id) {
                return c.clipId;
              }
            }
          }
          return null;
        },
      );

  List<ArrangementClipBlock> get _multiClipboard =>
      _multiClipboardByController[this] ??= <ArrangementClipBlock>[];

  static ClipId _toClipId(String sourceClipId, {String trackName = ''}) =>
      ClipId(deterministicStudioClipId(trackName, sourceClipId));

  /// Synchronizes [arrangerSelection] with the controller's active [_selectedClipIds].
  void syncArrangerSelectionFromController() {
    final refs = <String, ClipRef>{};
    for (final cid in _selectedClipIds) {
      final blk = _findArrangementClipBlockById(cid);
      if (blk != null) {
        refs[cid] = ClipRef(
          trackId: resolveTrackIdForDevice(blk.trackId),
          clipId: _toClipId(cid, trackName: blk.trackId),
          startBeat: Beat(blk.startBeat),
          duration: Beat(blk.lengthBeats),
        );
      }
    }
    arrangerSelection.setSelectedClipKeys(_selectedClipIds, refsByKey: refs);
  }

  ArrangementClipBlock? _findArrangementClipBlockById(String clipId) {
    final direct = arranger.findClipBlock(clipId);
    if (direct != null) return direct;
    for (final strip in arrangementTrackStrips) {
      for (final c in arranger.clipsForTrack(strip.trackId)) {
        if (c.clipId == clipId) return c;
      }
    }
    return null;
  }

  /// Replaces the multi-clip selection with [clipIds] and syncs [arrangerSelection].
  void setSelectedArrangementClipIds(
    Iterable<String> clipIds, {
    String? primaryClipId,
  }) {
    final ordered = <String>[];
    for (final id in clipIds) {
      if (id.trim().isNotEmpty && !ordered.contains(id)) {
        ordered.add(id);
      }
    }
    _selectedClipIds
      ..clear()
      ..addAll(ordered);
    final primary =
        (primaryClipId != null && ordered.contains(primaryClipId))
            ? primaryClipId
            : (ordered.isNotEmpty ? ordered.last : null);
    if (primary != null) {
      final blk = _findArrangementClipBlockById(primary);
      arranger.selectClip(primary, trackId: blk?.trackId);
      if (blk != null && blk.trackId.isNotEmpty) {
        _selectedInstrumentId = blk.trackId;
      }
    }
    syncArrangerSelectionFromController();
    notifyStudioChanged();
  }

  /// Toggles [clipId] in or out of the multi-clip selection (`Shift+Click`, `M39.6`).
  void toggleArrangementClipInSelection(String clipId, {String? trackId}) {
    if (_selectedClipIds.contains(clipId)) {
      _selectedClipIds.remove(clipId);
      if (_selectedClipIds.isNotEmpty) {
        final nextPrimary = _selectedClipIds.last;
        final blk = _findArrangementClipBlockById(nextPrimary);
        arranger.selectClip(nextPrimary, trackId: blk?.trackId);
      }
    } else {
      if (_selectedClipIds.isEmpty &&
          arranger.activeClipId != null &&
          arranger.activeClipId != clipId) {
        _selectedClipIds.add(arranger.activeClipId!);
      }
      _selectedClipIds.add(clipId);
      arranger.selectClip(clipId, trackId: trackId);
      if (trackId != null && trackId.isNotEmpty) {
        _selectedInstrumentId = trackId;
      }
    }
    syncArrangerSelectionFromController();
    notifyStudioChanged();
  }

  /// Clears multi-clip selection across both controller and [arrangerSelection].
  void clearArrangementClipSelection() {
    if (_selectedClipIds.isEmpty && !arrangerSelection.hasSelection) return;
    _selectedClipIds.clear();
    arrangerSelection.clearSelection();
    notifyStudioChanged();
  }

  /// Resolves the canonical `track_id` owning the currently selected arrangement clip(s).
  String? resolveSelectedClipsTrackId() {
    for (final cid in _selectedClipIds) {
      final blk = _findArrangementClipBlockById(cid);
      if (blk != null && blk.trackId.trim().isNotEmpty) {
        return blk.trackId.trim();
      }
    }
    final activeId = selectedArrangementClipId;
    if (activeId != null) {
      final blk = _findArrangementClipBlockById(activeId);
      if (blk != null && blk.trackId.trim().isNotEmpty) {
        return blk.trackId.trim();
      }
    }
    final selTrack = selectedArrangementTrackId ?? selectedInstrumentId;
    if (selTrack != null && selTrack.trim().isNotEmpty) {
      return selTrack.trim();
    }
    return arrangementTrackStrips.firstOrNull?.trackId;
  }

  void _setTrackClipsInArranger(
    String trackId,
    List<ArrangementClipBlock> nextClips,
  ) {
    final snap = arranger.snapshotClips();
    snap[trackId] = List<ArrangementClipBlock>.from(nextClips);
    arranger.restoreClipsSnapshot(snap);
  }

  void consolidateSelectedClips() => consolidateSelectedArrangementClips();

  /// Consolidates selected clips (`Cmd/Ctrl+J`) per track across all selected tracks.
  void consolidateSelectedArrangementClips({
    Iterable<String>? explicitClipIds,
  }) {
    final ids =
        explicitClipIds != null
            ? explicitClipIds
                .where((s) => s.trim().isNotEmpty)
                .map((s) => s.trim())
                .toList()
            : (_selectedClipIds.isNotEmpty
                ? _selectedClipIds.toList()
                : (selectedArrangementClipId != null
                    ? <String>[selectedArrangementClipId!]
                    : <String>[]));
    final byTrack = <String, List<ArrangementClipBlock>>{};
    for (final cid in ids) {
      final blk = _findArrangementClipBlockById(cid);
      if (blk != null && blk.trackId.trim().isNotEmpty) {
        byTrack
            .putIfAbsent(blk.trackId.trim(), () => <ArrangementClipBlock>[])
            .add(blk);
      }
    }
    if (byTrack.isEmpty) {
      final fallbackTid = resolveSelectedClipsTrackId();
      dispatchStudioEvent(<String, Object?>{
        'event_kind': 'consolidate_selection',
        '_from_multi_consolidate': true,
        if (fallbackTid != null && fallbackTid.isNotEmpty)
          'track_id': fallbackTid,
        if (ids.isNotEmpty) 'clip_ids': ids,
      });
      return;
    }
    final entries = byTrack.entries.toList(growable: false);
    final consolidatedClipIds = <String>[];
    for (int idx = 0; idx < entries.length; idx++) {
      final entry = entries[idx];
      final tid = entry.key;
      final matched = List<ArrangementClipBlock>.from(entry.value)
        ..sort((a, b) => a.startBeat.compareTo(b.startBeat));
      if (matched.isEmpty) continue;
      final trackIds = matched.map((c) => c.clipId).toList(growable: false);
      final minStart = matched.map((c) => c.startBeat).reduce(math.min);
      final maxEnd = matched
          .map((c) => c.startBeat + c.lengthBeats)
          .reduce(math.max);
      dispatchStudioEvent(<String, Object?>{
        'event_kind': 'consolidate_selection',
        '_from_multi_consolidate': true,
        if (idx < entries.length - 1) '_suppress_consolidate_snapshot': true,
        'track_id': tid,
        'clip_ids': trackIds,
        'start_beat': minStart,
        if (maxEnd > minStart) 'end_beat': maxEnd,
        if (maxEnd > minStart) 'duration_beats': maxEnd - minStart,
      });
      if (!bridge.isNativeFfiBound &&
          webBridge == null &&
          matched.length > 1 &&
          maxEnd > minStart) {
        final primary = matched.first;
        final remaining =
            arranger
                .clipsForTrack(tid)
                .where((c) => !trackIds.contains(c.clipId))
                .toList();
        final consolidated = primary.copyWith(
          startBeat: minStart,
          lengthBeats: maxEnd - minStart,
          durationBeats: maxEnd - minStart,
          label: '${tid}_consolidated',
        );
        _setTrackClipsInArranger(tid, <ArrangementClipBlock>[
          ...remaining,
          consolidated,
        ]);
        consolidatedClipIds.add(consolidated.clipId);
      }
    }
    if (consolidatedClipIds.isNotEmpty) {
      setSelectedArrangementClipIds(consolidatedClipIds);
    }
    syncStoreSlicesFromCurrentState();
    _syncWebScheduleAfterMixEdit();
  }

  /// Copies all currently selected clips (preserving relative offsets & tracks).
  void copyMultiSelectedClips() {
    final selected = <ArrangementClipBlock>[
      for (final cid in _selectedClipIds)
        if (_findArrangementClipBlockById(cid) case final blk?) blk,
    ];
    if (selected.isEmpty) {
      final active =
          activeClipId != null
              ? _findArrangementClipBlockById(activeClipId!)
              : null;
      if (active != null) selected.add(active);
    }
    if (selected.isEmpty) {
      arranger.copyActiveClip();
      return;
    }
    selected.sort((a, b) => a.startBeat.compareTo(b.startBeat));
    _multiClipboard
      ..clear()
      ..addAll(selected);
    arranger.copyActiveClip();
    arrangerSelection.copySelectedClips();
    notifyStudioChanged();
  }

  /// Pastes all copied clips starting at [playheadBeat], preserving relative offsets & cross-track lanes.
  void pasteMultiSelectedClipsAtBeat(
    double playheadBeat, {
    String? targetTrackId,
  }) {
    final copied = List<ArrangementClipBlock>.from(_multiClipboard);
    if (copied.isEmpty) {
      final singleClip =
          arranger.clipboardClip ??
          (activeClipId != null
              ? _findArrangementClipBlockById(activeClipId!)
              : null);
      if (singleClip != null) {
        copied.add(singleClip);
      }
    }
    if (copied.isEmpty) return;
    _handledClipActionInTurn = 'paste_selection';
    scheduleMicrotask(() => _handledClipActionInTurn = null);
    final minStart = copied.map((c) => c.startBeat).reduce(math.min);
    final copiedTracks = <String>{for (final c in copied) c.trackId};
    final singleDestOverride =
        copiedTracks.length == 1
            ? (targetTrackId ?? selectedInstrumentId)
            : null;
    final pastedSpecs = <({String destTrackId, String tempId, double beat})>[];
    final items = <Map<String, Object?>>[];
    int suffix = DateTime.now().millisecondsSinceEpoch % 10000;
    for (final orig in copied) {
      final itemTargetBeat = math.max(
        0.0,
        playheadBeat + (orig.startBeat - minStart),
      );
      final destTrackId =
          (singleDestOverride != null && singleDestOverride.trim().isNotEmpty)
              ? singleDestOverride.trim()
              : orig.trackId;
      final newId = '${orig.clipId}_paste_${suffix++}';
      final pasted = orig.copyWith(
        clipId: newId,
        trackId: destTrackId,
        startBeat: itemTargetBeat,
        label: '${orig.label} (paste)',
      );
      arranger.insertClipBlock(pasted);
      pastedSpecs.add((
        destTrackId: destTrackId,
        tempId: newId,
        beat: itemTargetBeat,
      ));
      items.add(<String, Object?>{
        'track_id': orig.trackId,
        'clip_id': orig.clipId,
        'target_track_id': destTrackId,
        'target_beat': itemTargetBeat,
      });
    }
    dispatchStudioEvent(<String, Object?>{
      'event_kind': 'paste_selection',
      '_from_multi_paste': true,
      'track_id': items.first['target_track_id'],
      'clip_id': copied.first.clipId,
      'clip_ids': <String>[for (final orig in copied) orig.clipId],
      'target_beat': math.max(0.0, playheadBeat),
      'items': items,
    });
    final resolvedPastedIds = <String>[
      for (final p in pastedSpecs)
        _resolveCommittedClipId(
          trackId: p.destTrackId,
          originalClipId: p.tempId,
          expectedStartBeat: p.beat,
        ),
    ];
    setSelectedArrangementClipIds(resolvedPastedIds);
    syncStoreSlicesFromCurrentState();
    _syncWebScheduleAfterMixEdit();
  }

  void _removeAndDispatchMultiClipSelection({required bool isCut}) {
    final ids =
        _selectedClipIds.isNotEmpty
            ? _selectedClipIds.toList()
            : (activeClipId != null ? <String>[activeClipId!] : <String>[]);
    if (ids.isEmpty) return;
    if (isCut) {
      copyMultiSelectedClips();
    }
    final byTrack = <String, List<String>>{};
    final items = <Map<String, Object?>>[];
    final resolvedAllIds = <String>[];
    for (final cid in ids) {
      final blk = _findArrangementClipBlockById(cid);
      if (blk != null) {
        byTrack.putIfAbsent(blk.trackId, () => <String>[]).add(cid);
        resolvedAllIds.add(cid);
        items.add(<String, Object?>{
          'track_id': blk.trackId,
          'clip_id': cid,
          'target_track_id': blk.trackId,
          'target_beat': blk.startBeat,
        });
      }
    }
    if (items.isEmpty) return;
    final eventKind = isCut ? 'cut_selection' : 'delete_selection';
    _handledClipActionInTurn = eventKind;
    scheduleMicrotask(() => _handledClipActionInTurn = null);
    for (final entry in byTrack.entries) {
      final remaining =
          arranger
              .clipsForTrack(entry.key)
              .where((c) => !entry.value.contains(c.clipId))
              .toList();
      _setTrackClipsInArranger(entry.key, remaining);
      _syncLaneFileAfterClipEdit(trackId: entry.key);
    }
    dispatchStudioEvent(<String, Object?>{
      'event_kind': eventKind,
      if (isCut) '_from_multi_cut': true else '_from_multi_delete': true,
      'track_id': items.first['track_id'],
      'clip_id': resolvedAllIds.first,
      'clip_ids': resolvedAllIds,
      'items': items,
    });
    _selectedClipIds.clear();
    arrangerSelection.clearSelection();
    syncStoreSlicesFromCurrentState();
    _syncWebScheduleAfterMixEdit();
    notifyStudioChanged();
  }

  /// Cuts all currently selected clips across all tracks and commits to `.tona`.
  void cutMultiSelectedClips() =>
      _removeAndDispatchMultiClipSelection(isCut: true);

  /// Deletes all currently selected clips across all tracks and commits to `.tona`.
  void deleteMultiSelectedClips() =>
      _removeAndDispatchMultiClipSelection(isCut: false);

  /// Duplicates all currently selected clips in a single `batch_clip_mutations` pass (`M40.8`).
  void duplicateMultiSelectedClips({Iterable<String>? explicitClipIds}) {
    final ids =
        explicitClipIds != null
            ? [
              for (final s in explicitClipIds)
                if (s.trim().isNotEmpty) s.trim(),
            ]
            : (_selectedClipIds.isNotEmpty
                ? _selectedClipIds.toList()
                : <String>[if (activeClipId != null) activeClipId!]);
    final selected = <ArrangementClipBlock>[
      for (final cid in ids)
        if (_findArrangementClipBlockById(cid) case final blk?) blk,
    ];
    if (selected.isEmpty) return;
    if (selected.length == 1) {
      duplicateArrangementClip(selected.first.clipId);
      return;
    }
    selected.sort((a, b) => a.startBeat.compareTo(b.startBeat));
    final minStart = selected.map((c) => c.startBeat).reduce(math.min);
    final maxEnd = selected
        .map((c) => c.startBeat + c.lengthBeats)
        .reduce(math.max);
    final totalSpan = math.max(0.25, maxEnd - minStart);
    final mutations = <Map<String, Object?>>[];
    final placed = <({String trackId, String tempId, double beat})>[];
    int suffix = DateTime.now().millisecondsSinceEpoch % 10000;
    for (final orig in selected) {
      final destBeat = minStart + totalSpan + (orig.startBeat - minStart);
      final tempId = '${orig.clipId}_dup_${suffix++}';
      arranger.insertClipBlock(
        orig.copyWith(
          clipId: tempId,
          startBeat: destBeat,
          label: '${orig.label} (dup)',
        ),
      );
      placed.add((trackId: orig.trackId, tempId: tempId, beat: destBeat));
      mutations.add(<String, Object?>{
        'kind': 'paste',
        'track_id': orig.trackId,
        'clip_id': orig.clipId,
        'new_start_bar': beatToContinuousBar(destBeat),
      });
    }
    dispatchStudioEvent(<String, Object?>{
      'event_kind': 'batch_clip_mutations',
      'mutations': mutations,
    });
    setSelectedArrangementClipIds(<String>[
      for (final p in placed)
        _resolveCommittedClipId(
          trackId: p.trackId,
          originalClipId: p.tempId,
          expectedStartBeat: p.beat,
        ),
    ]);
    syncStoreSlicesFromCurrentState();
    _syncWebScheduleAfterMixEdit();
  }

  /// Toggles mute across all multi-selected clips in a single `batch_clip_mutations` undo step (`M40.8f`).
  void toggleMuteMultiSelectedClips({Iterable<String>? explicitClipIds}) {
    final ids =
        explicitClipIds != null
            ? <String>[
              for (final s in explicitClipIds)
                if (s.trim().isNotEmpty) s.trim(),
            ]
            : (_selectedClipIds.isNotEmpty
                ? _selectedClipIds.toList()
                : <String>[
                  if (selectedArrangementClipId != null)
                    selectedArrangementClipId!,
                ]);
    final selected = <ArrangementClipBlock>[
      for (final cid in ids)
        if (_findArrangementClipBlockById(cid) case final blk?) blk,
    ];
    if (selected.isEmpty) return;
    if (selected.length == 1) {
      toggleArrangementClipMute(selected.first.clipId);
      return;
    }
    final nextMuted = selected.any((c) => !c.isMuted);
    final mutations = <Map<String, Object?>>[];
    for (final clip in selected) {
      arranger.insertClipBlock(clip.copyWith(isMuted: nextMuted));
      mutations.add(<String, Object?>{
        'kind': 'mute',
        'track_id': clip.trackId,
        'clip_id': clip.clipId,
        'muted': nextMuted,
      });
    }
    dispatchStudioEvent(<String, Object?>{
      'event_kind': 'batch_clip_mutations',
      'mutations': mutations,
    });
    setSelectedArrangementClipIds(ids);
    syncStoreSlicesFromCurrentState();
    _syncWebScheduleAfterMixEdit();
    notifyStudioChanged();
  }

  /// Splits all selected clips intersecting [playheadBeatOverride] (or [currentBeat]) in 1 undo step
  /// without sticky-switching `activeEditTool` to `'razor'` (`M40.8f`).
  void splitSelectedClipsAtPlayhead({
    double? playheadBeatOverride,
    ArrangementClipBlock? fallbackClip,
  }) {
    final beat = playheadBeatOverride ?? currentBeat;
    final ids =
        _selectedClipIds.isNotEmpty
            ? _selectedClipIds.toList()
            : <String>[
              if (selectedArrangementClipId != null)
                selectedArrangementClipId!
              else if (fallbackClip != null)
                fallbackClip.clipId,
            ];
    final selected = <ArrangementClipBlock>[
      for (final cid in ids)
        if (_findArrangementClipBlockById(cid) case final blk?) blk,
    ];
    if (selected.isEmpty && fallbackClip != null) {
      selected.add(fallbackClip);
    }
    if (selected.isEmpty) {
      splitSelectedTrackClipInHalf();
      return;
    }
    final intersecting = <ArrangementClipBlock>[
      for (final clip in selected)
        if (beat > clip.startBeat + 0.125 &&
            beat < clip.startBeat + clip.lengthBeats - 0.125)
          clip,
    ];
    if (intersecting.length > 1) {
      final splitBar = beatToContinuousBar(beat);
      final mutations = <Map<String, Object?>>[
        for (final clip in intersecting)
          <String, Object?>{
            'kind': 'split',
            'track_id': clip.trackId,
            'clip_id': clip.clipId,
            'split_bar': splitBar,
          },
      ];
      if (!bridge.isNativeFfiBound && webBridge == null) {
        for (final clip in intersecting) {
          arranger.splitArrangementClipAtBeat(clip.clipId, beat);
        }
      }
      dispatchStudioEvent(<String, Object?>{
        'event_kind': 'batch_clip_mutations',
        'mutations': mutations,
      });
      syncStoreSlicesFromCurrentState();
      _syncWebScheduleAfterMixEdit();
      notifyStudioChanged();
      return;
    }
    if (intersecting.length == 1) {
      splitArrangementClipAtBeat(intersecting.first.clipId, beat);
      return;
    }
    final target = fallbackClip ?? selected.first;
    final fallbackSplitBeat =
        fallbackClip != null
            ? target.startBeat + (target.lengthBeats * 0.5)
            : beat;
    splitArrangementClipAtBeat(target.clipId, fallbackSplitBeat);
  }

  String _resolveCommittedClipId({
    required String trackId,
    required String originalClipId,
    required double expectedStartBeat,
  }) {
    if (_findArrangementClipBlockById(originalClipId) != null) {
      return originalClipId;
    }
    for (final c in clipsForTrack(trackId)) {
      if ((c.startBeat - expectedStartBeat).abs() < 0.05) return c.clipId;
    }
    return originalClipId;
  }

  /// Moves sibling clips in a multi-clip selection coherently with the dragged lead clip.
  void moveMultiSelectedClipsCoherently({
    required Map<
      String,
      ({String trackId, double startBeat, double lengthBeats})
    >
    snapshots,
    required String leadClipId,
    required double deltaBeats,
    required bool commit,
  }) {
    final resolvedIds = <String>[];
    final batch = <Map<String, Object?>>[];
    String? resolvedLeadId;
    for (final entry in snapshots.entries) {
      final snap = entry.value;
      final nextStart = math.max(0.0, snap.startBeat + deltaBeats);
      final cur = _findArrangementClipBlockById(entry.key);
      if (cur != null && (commit || entry.key != leadClipId)) {
        arranger.insertClipBlock(cur.copyWith(startBeat: nextStart));
      }
      if (commit) {
        final destTrack =
            (entry.key == leadClipId &&
                    cur != null &&
                    cur.trackId.isNotEmpty &&
                    cur.trackId != snap.trackId)
                ? cur.trackId
                : null;
        batch.add(<String, Object?>{
          'kind': 'move',
          'track_id': snap.trackId,
          'clip_id': entry.key,
          'new_start_bar': beatToContinuousBar(nextStart),
          if (destTrack != null) 'target_track_id': destTrack,
        });
      }
    }
    if (commit && batch.isNotEmpty) {
      dispatchStudioEvent(<String, Object?>{
        'event_kind': 'batch_clip_mutations',
        'mutations': batch,
      });
    }
    for (final entry in snapshots.entries) {
      final nextStart = math.max(0.0, entry.value.startBeat + deltaBeats);
      final cid =
          commit
              ? _resolveCommittedClipId(
                trackId: entry.value.trackId,
                originalClipId: entry.key,
                expectedStartBeat: nextStart,
              )
              : entry.key;
      resolvedIds.add(cid);
      if (entry.key == leadClipId) resolvedLeadId = cid;
    }
    setSelectedArrangementClipIds(
      resolvedIds,
      primaryClipId: resolvedLeadId ?? leadClipId,
    );
    if (commit) {
      syncStoreSlicesFromCurrentState();
      _syncWebScheduleAfterMixEdit();
    }
  }

  /// Right-trims sibling clips in a multi-clip selection coherently with the lead clip.
  void trimEndMultiSelectedClipsCoherently({
    required Map<
      String,
      ({String trackId, double startBeat, double lengthBeats})
    >
    snapshots,
    required String leadClipId,
    required double deltaLengthBeats,
    required bool commit,
  }) {
    final resolvedIds = <String>[];
    final batch = <Map<String, Object?>>[];
    String? resolvedLeadId;
    for (final entry in snapshots.entries) {
      final snap = entry.value;
      final nextLen = math.max(0.25, snap.lengthBeats + deltaLengthBeats);
      final cur = _findArrangementClipBlockById(entry.key);
      if (cur != null && (commit || entry.key != leadClipId)) {
        arranger.insertClipBlock(
          cur.copyWith(lengthBeats: nextLen, durationBeats: nextLen),
        );
      }
      if (commit) {
        final startBar = beatToContinuousBar(snap.startBeat);
        final endBar = beatToContinuousBar(snap.startBeat + nextLen);
        batch.add(<String, Object?>{
          'kind': 'trim',
          'track_id': snap.trackId,
          'clip_id': entry.key,
          'new_start_bar': startBar,
          'new_length_bars': math.max(0.0625, endBar - startBar),
        });
      }
    }
    if (commit && batch.isNotEmpty) {
      dispatchStudioEvent(<String, Object?>{
        'event_kind': 'batch_clip_mutations',
        'mutations': batch,
      });
    }
    for (final entry in snapshots.entries) {
      final cid =
          commit
              ? _resolveCommittedClipId(
                trackId: entry.value.trackId,
                originalClipId: entry.key,
                expectedStartBeat: entry.value.startBeat,
              )
              : entry.key;
      resolvedIds.add(cid);
      if (entry.key == leadClipId) resolvedLeadId = cid;
    }
    setSelectedArrangementClipIds(
      resolvedIds,
      primaryClipId: resolvedLeadId ?? leadClipId,
    );
    if (commit) {
      syncStoreSlicesFromCurrentState();
      _syncWebScheduleAfterMixEdit();
    }
  }

  /// Persists empty-lane double-click / pencil clip creation directly into `.tona` (`M39.6`).
  ArrangementClipBlock? createEmptyLaneClip({
    required String trackId,
    required double startBeat,
    required double durationBeats,
  }) {
    final cleanTrack = trackId.trim();
    if (cleanTrack.isEmpty) return null;
    final safeStart = math.max(0.0, startBeat);
    final safeDur = math.max(0.25, durationBeats);
    final barNum = beatToContinuousBar(safeStart).floor();
    final clipName = '${cleanTrack}_bar$barNum';

    final isAudio = isCanonicalAudioTrack(cleanTrack);
    final clip = ArrangementClipBlock(
      clipId: clipName,
      trackId: cleanTrack,
      label: clipName,
      startBeat: safeStart,
      lengthBeats: safeDur,
      durationBeats: safeDur,
      loopLengthBeats: safeDur,
      isAudioClip: isAudio,
      samplePath: isAudio ? 'audio/${cleanTrack}_bar$barNum.wav' : null,
      automationPoints: const <Offset>[Offset(0.0, 0.5), Offset(1.0, 0.5)],
    );
    dispatchStudioEvent(<String, Object?>{
      'event_kind': 'create_empty_lane_clip',
      'track_id': cleanTrack,
      'start_beat': safeStart,
      'duration_beats': safeDur,
      'clip_id': clipName,
    });
    if (arranger.clipsForTrack(cleanTrack).every((c) => c.clipId != clipName)) {
      arranger.insertClipBlock(clip);
    }
    syncStoreSlicesFromCurrentState();
    setSelectedArrangementClipIds(<String>[clipName], primaryClipId: clipName);
    return clip;
  }
}

final Expando<ArrangerSelectionViewModel> _arrangerSelectionByController =
    Expando<ArrangerSelectionViewModel>('tonaArrangerSelectionViewModel');

final Expando<List<ArrangementClipBlock>> _multiClipboardByController =
    Expando<List<ArrangementClipBlock>>('tonaMultiClipClipboard');
