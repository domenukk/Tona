part of 'arranger_selection_view_model.dart';

extension ArrangerSelectionActionsExt on ArrangerSelectionViewModel {
  List<ClipSummary> _collectSelectedSummaries() {
    final list = store.arrangementSlice?.clips ?? <ClipSummary>[];
    final selected = <ClipSummary>[];
    for (final clip in list) {
      if (_selectedClips.contains(clip.id)) {
        selected.add(clip);
      }
    }
    return selected;
  }

  double _activeBeatsPerBar() {
    final tr = store.transportSlice;
    if (tr != null &&
        tr.timeSignatureNumerator > 0 &&
        tr.timeSignatureDenominator > 0) {
      return math.max(
        0.25,
        (tr.timeSignatureNumerator / tr.timeSignatureDenominator) * 4.0,
      );
    }
    return 4.0;
  }

  String _resolveTrackIdentForClip(ClipSummary clip) {
    final mixerTracks = store.tracksMixerSlice?.tracks;
    if (mixerTracks != null) {
      for (final t in mixerTracks) {
        if (t.id == clip.trackId && t.name.trim().isNotEmpty) {
          return t.name.trim();
        }
      }
    }
    return clip.trackId.value.toString();
  }

  String _resolveClipKeyString(ClipSummary clip) {
    final viaHook = resolveClipKey?.call(clip);
    if (viaHook != null && viaHook.trim().isNotEmpty) {
      return viaHook.trim();
    }
    final mapped = _clipKeyById[clip.id];
    if (mapped != null && mapped.trim().isNotEmpty) {
      return mapped.trim();
    }
    return clip.id.value.toString();
  }

  bool duplicateSelectedClips({Beat? targetStart}) {
    if (_selectedClips.isEmpty) return false;
    final selected = _collectSelectedSummaries();
    if (selected.isEmpty) return false;

    selected.sort((a, b) => a.start.value.compareTo(b.start.value));
    final minStart = selected.map((c) => c.start.value).reduce(math.min);
    final maxEnd = selected
        .map((c) => c.start.value + c.duration.value)
        .reduce(math.max);
    final totalSpan = maxEnd - minStart;

    if (selected.length == 1) {
      final only = selected.first;
      final newStart = targetStart ?? Beat(minStart + totalSpan);
      dispatchIntent(
        StudioIntentDuplicateClip(
          trackId: only.trackId,
          clipId: only.id,
          targetStart: newStart,
        ),
      );
      return true;
    }

    final bpb = _activeBeatsPerBar();
    final mutations = <Map<String, Object?>>[
      for (final clip in selected)
        <String, Object?>{
          'kind': 'paste',
          'track_id': _resolveTrackIdentForClip(clip),
          'clip_id': _resolveClipKeyString(clip),
          'new_start_bar':
              1.0 +
              (((targetStart?.value ?? (minStart + totalSpan)) +
                      (clip.start.value - minStart)) /
                  bpb),
        },
    ];
    dispatchStudioEvent(<String, Object?>{
      'event_kind': 'batch_clip_mutations',
      'mutations': mutations,
    });
    return true;
  }

  bool splitSelectedClips({Beat? splitAt}) {
    if (_selectedClips.isEmpty) return false;
    final splitBeat = splitAt ?? store.transportSlice?.playhead;
    if (splitBeat == null) return false;

    final selected = _collectSelectedSummaries();
    final splittable = <ClipSummary>[
      for (final clip in selected)
        if (splitBeat.value > clip.start.value &&
            splitBeat.value < clip.start.value + clip.duration.value)
          clip,
    ];
    if (splittable.isEmpty) return false;

    if (splittable.length == 1) {
      final only = splittable.first;
      dispatchIntent(
        StudioIntentSplitClip(
          trackId: only.trackId,
          clipId: only.id,
          splitAt: splitBeat,
        ),
      );
      return true;
    }

    final bpb = _activeBeatsPerBar();
    final splitBar = 1.0 + (splitBeat.value / bpb);
    dispatchStudioEvent(<String, Object?>{
      'event_kind': 'batch_clip_mutations',
      'mutations': <Map<String, Object?>>[
        for (final clip in splittable)
          <String, Object?>{
            'kind': 'split',
            'track_id': _resolveTrackIdentForClip(clip),
            'clip_id': _resolveClipKeyString(clip),
            'split_bar': splitBar,
          },
      ],
    });
    return true;
  }

  void copySelectedClips() {
    if (_selectedClips.isEmpty) return;
    final selected = _collectSelectedSummaries();
    if (selected.isEmpty) return;

    ArrangerSelectionViewModel._globalClipboard = ClipClipboardPayload(
      clipsJson: selected.map((c) => c.toJson()).toList(),
      copiedAtMs: DateTime.now().millisecondsSinceEpoch,
    );
    _notify();
  }

  void cutSelectedClips() {
    copySelectedClips();
    deleteSelectedClips();
  }

  bool pasteClips({TrackId? targetTrackId, Beat? pasteAt}) {
    final payload = ArrangerSelectionViewModel._globalClipboard;
    if (payload == null || payload.clipsJson.isEmpty) return false;

    final parsedClips = payload.clipsJson.map(ClipSummary.fromJson).toList();
    if (parsedClips.isEmpty) return false;

    final destTrack = targetTrackId ?? parsedClips.first.trackId;
    final destBeat =
        pasteAt ?? store.transportSlice?.playhead ?? const Beat(0.0);
    final clipIds = parsedClips.map((c) => c.id).toList();

    dispatchIntent(
      StudioIntentPasteClips(
        targetTrackId: destTrack,
        pasteAt: destBeat,
        clipIds: clipIds,
      ),
    );
    return true;
  }

  bool deleteSelectedClips() {
    if (_selectedClips.isEmpty) return false;
    final selected = _collectSelectedSummaries();
    if (selected.isEmpty) {
      clearSelection();
      return false;
    }

    final byTrack = <TrackId, List<ClipId>>{};
    for (final clip in selected) {
      byTrack.putIfAbsent(clip.trackId, () => <ClipId>[]).add(clip.id);
    }

    if (byTrack.length == 1) {
      final only = byTrack.entries.first;
      dispatchIntent(
        StudioIntentDeleteClips(trackId: only.key, clipIds: only.value),
      );
    } else {
      final items = <Map<String, Object?>>[
        for (final clip in selected)
          <String, Object?>{
            'track_id': _resolveTrackIdentForClip(clip),
            'clip_id': _resolveClipKeyString(clip),
            'target_beat': clip.start.value,
          },
      ];
      dispatchStudioEvent(<String, Object?>{
        'event_kind': 'delete_selection',
        '_from_multi_delete': true,
        'track_id': items.first['track_id'],
        'clip_ids': <String>[
          for (final clip in selected) _resolveClipKeyString(clip),
        ],
        'items': items,
      });
    }
    clearSelection();
    return true;
  }

  bool toggleMuteSelectedClips() {
    if (_selectedClips.isEmpty) return false;
    final selected = _collectSelectedSummaries();
    if (selected.isEmpty) return false;

    if (selected.length == 1) {
      final only = selected.first;
      dispatchIntent(
        StudioIntentToggleClipMute(trackId: only.trackId, clipId: only.id),
      );
      return true;
    }

    dispatchStudioEvent(<String, Object?>{
      'event_kind': 'batch_clip_mutations',
      'mutations': <Map<String, Object?>>[
        for (final clip in selected)
          <String, Object?>{
            'kind': 'mute',
            'track_id': _resolveTrackIdentForClip(clip),
            'clip_id': _resolveClipKeyString(clip),
            'muted': !clip.muted,
          },
      ],
    });
    return true;
  }

  String? _resolveTrackIdentifierForConsolidate(
    List<ClipSummary> selected, {
    String? explicitTrackId,
  }) {
    final trimmed = explicitTrackId?.trim();
    if (trimmed != null && trimmed.isNotEmpty) return trimmed;
    final TrackId? tid =
        selected.isNotEmpty
            ? selected.first.trackId
            : (_clipRefs.values.isNotEmpty
                ? _clipRefs.values.first.trackId
                : null);
    if (tid == null) return null;
    final mixerTracks = store.tracksMixerSlice?.tracks;
    if (mixerTracks != null) {
      for (final t in mixerTracks) {
        if (t.id == tid && t.name.trim().isNotEmpty) {
          return t.name.trim();
        }
      }
    }
    return tid.value.toString();
  }

  bool consolidateSelectedClips({String? trackId}) {
    if (_selectedClips.isEmpty && _selectedClipKeys.isEmpty) return false;
    final selected = _collectSelectedSummaries();
    if (selected.isEmpty && _clipRefs.isEmpty && _selectedClipKeys.isEmpty) {
      return false;
    }
    selected.sort((a, b) => a.start.value.compareTo(b.start.value));
    if (trackId == null && selected.isNotEmpty) {
      final byTrack = <TrackId, List<ClipSummary>>{};
      for (final clip in selected) {
        byTrack.putIfAbsent(clip.trackId, () => <ClipSummary>[]).add(clip);
      }
      if (byTrack.length > 1) {
        final entries = <MapEntry<TrackId, List<ClipSummary>>>[
          for (final entry in byTrack.entries)
            if (entry.value.isNotEmpty) entry,
        ];
        for (int idx = 0; idx < entries.length; idx++) {
          final entry = entries[idx];
          final trackClips = List<ClipSummary>.from(entry.value)
            ..sort((a, b) => a.start.value.compareTo(b.start.value));
          final resolvedTid =
              _resolveTrackIdentifierForConsolidate(trackClips) ??
              _resolveTrackIdentForClip(trackClips.first);
          final minStart = trackClips
              .map((c) => c.start.value)
              .reduce(math.min);
          final maxEnd = trackClips
              .map((c) => c.start.value + c.duration.value)
              .reduce(math.max);
          final seenKeys = <String>{};
          final trackClipIds = <String>[
            for (final clip in trackClips)
              if (_resolveClipKeyString(clip).trim() case final k
                  when k.isNotEmpty && seenKeys.add(k))
                k,
          ];
          dispatchStudioEvent(<String, Object?>{
            'event_kind': 'consolidate_selection',
            '_from_multi_consolidate': true,
            if (idx < entries.length - 1)
              '_suppress_consolidate_snapshot': true,
            'track_id': resolvedTid,
            'clip_ids': trackClipIds,
            'start_beat': minStart,
            if (maxEnd > minStart) 'end_beat': maxEnd,
            if (maxEnd > minStart) 'duration_beats': maxEnd - minStart,
          });
        }
        return true;
      }
    }
    final Iterable<String> rawIds =
        _selectedClipKeys.isNotEmpty
            ? _selectedClipKeys
            : (selected.isNotEmpty
                ? selected.map((c) => c.id.value.toString())
                : ((_selectedClips.map((c) => c.value.toString()).toList())
                  ..sort()));
    final seenSingle = <String>{};
    final dedupedSingleIds = <String>[
      for (final id in rawIds)
        if (id.trim().isNotEmpty && seenSingle.add(id.trim())) id.trim(),
    ];
    final resolvedTrackId = _resolveTrackIdentifierForConsolidate(
      selected,
      explicitTrackId: trackId,
    );
    final double? minStart =
        selected.isNotEmpty
            ? selected.map((c) => c.start.value).reduce(math.min)
            : (_clipRefs.values.isNotEmpty
                ? _clipRefs.values
                    .map((r) => r.startBeat.value)
                    .reduce(math.min)
                : null);
    final double? maxEnd =
        selected.isNotEmpty
            ? selected
                .map((c) => c.start.value + c.duration.value)
                .reduce(math.max)
            : (_clipRefs.values.isNotEmpty
                ? _clipRefs.values
                    .map((r) => r.startBeat.value + r.duration.value)
                    .reduce(math.max)
                : null);
    dispatchStudioEvent(<String, Object?>{
      'event_kind': 'consolidate_selection',
      if (resolvedTrackId != null) 'track_id': resolvedTrackId,
      'clip_ids': dedupedSingleIds,
      if (minStart != null) 'start_beat': minStart,
      if (maxEnd != null && minStart != null && maxEnd > minStart)
        'end_beat': maxEnd,
      if (maxEnd != null && minStart != null && maxEnd > minStart)
        'duration_beats': maxEnd - minStart,
    });
    return true;
  }

  bool handleContextMenuAction(
    ClipContextMenuAction action, {
    ClipSummary? targetClip,
    Beat? targetBeat,
    TrackId? targetTrackId,
    String? stringArg,
  }) {
    if (targetClip != null && !_selectedClips.contains(targetClip.id)) {
      selectClip(
        targetClip.id,
        trackId: targetClip.trackId,
        startBeat: targetClip.start,
        duration: targetClip.duration,
      );
    }

    switch (action) {
      case ClipContextMenuAction.split:
        return splitSelectedClips(splitAt: targetBeat);
      case ClipContextMenuAction.duplicate:
        return duplicateSelectedClips(targetStart: targetBeat);
      case ClipContextMenuAction.copy:
        copySelectedClips();
        return true;
      case ClipContextMenuAction.cut:
        cutSelectedClips();
        return true;
      case ClipContextMenuAction.paste:
        return pasteClips(targetTrackId: targetTrackId, pasteAt: targetBeat);
      case ClipContextMenuAction.deleteClip:
        return deleteSelectedClips();
      case ClipContextMenuAction.toggleMute:
        return toggleMuteSelectedClips();
      case ClipContextMenuAction.consolidate:
        return consolidateSelectedClips();
      case ClipContextMenuAction.rename:
        if (targetClip != null && stringArg != null && stringArg.isNotEmpty) {
          dispatchIntent(
            StudioIntentRenameClip(
              trackId: targetClip.trackId,
              clipId: targetClip.id,
              name: stringArg,
            ),
          );
          return true;
        }
        return false;
      case ClipContextMenuAction.changeColor:
        if (targetClip != null && stringArg != null && stringArg.isNotEmpty) {
          dispatchIntent(
            StudioIntentSetClipColor(
              trackId: targetClip.trackId,
              clipId: targetClip.id,
              colorHex: stringArg,
            ),
          );
          return true;
        }
        return false;
      case ClipContextMenuAction.selectAll:
        selectAll();
        return true;
    }
  }

  bool handleShortcut({
    required String key,
    bool ctrlOrCmd = false,
    bool shift = false,
    Beat? atBeat,
    TrackId? onTrack,
  }) {
    final lowerKey = key.toLowerCase();
    if (ctrlOrCmd) {
      if (lowerKey == 'd') return duplicateSelectedClips(targetStart: atBeat);
      if (lowerKey == 'e') return splitSelectedClips(splitAt: atBeat);
      if (lowerKey == 'c') {
        copySelectedClips();
        return true;
      }
      if (lowerKey == 'x') {
        cutSelectedClips();
        return true;
      }
      if (lowerKey == 'v') {
        return pasteClips(targetTrackId: onTrack, pasteAt: atBeat);
      }
      if (lowerKey == 'a') {
        selectAll();
        return true;
      }
      if (lowerKey == 'j') return consolidateSelectedClips();
    } else {
      if (lowerKey == 's') return splitSelectedClips(splitAt: atBeat);
      if (lowerKey == 'm') return toggleMuteSelectedClips();
      if (key == 'Delete' || key == 'Backspace') return deleteSelectedClips();
      if (key == 'Escape') {
        clearSelection();
        return true;
      }
    }
    return false;
  }
}
