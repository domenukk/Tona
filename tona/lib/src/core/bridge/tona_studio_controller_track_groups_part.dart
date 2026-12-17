part of 'tona_studio_controller.dart';

const Set<String> _kDrumHintKeywords = <String>{
  'kick',
  'snare',
  'hat',
  'hihat',
  'clap',
  'perc',
  'tom',
  'rim',
  'cymbal',
  'ride',
  'crash',
  'shaker',
  'drum',
  '808',
  '909',
};

final RegExp _kValidBusMemberIdentRe = RegExp(r'^[A-Za-z_][A-Za-z0-9_]*$');
const double _kSendAudibleThresholdDb = -89.9;

Map<String, List<String>> _scanFolderBusesFromRawSource(String source) {
  if (!source.contains('Bus(')) return const <String, List<String>>{};
  final out = <String, List<String>>{};
  final lines = source.split('\n');
  for (int i = 0; i < lines.length; i++) {
    final raw = lines[i];
    final commentPos = raw.indexOf('//');
    final cleanLine = commentPos >= 0 ? raw.substring(0, commentPos) : raw;
    final trimmed = cleanLine.trim();
    if (trimmed.isEmpty) continue;
    final body =
        trimmed.startsWith('let ') ? trimmed.substring(4).trimLeft() : trimmed;
    final eq = body.indexOf('=');
    if (eq <= 0) continue;
    final lhs = body.substring(0, eq).trim();
    final rhsStart = body.substring(eq + 1).trimLeft();
    if (!rhsStart.startsWith('Bus(')) continue;

    final argsBuf = StringBuffer();
    int depth = 1;
    String rest = rhsStart.substring(4);
    int lineCursor = i;
    while (depth > 0) {
      for (int c = 0; c < rest.length; c++) {
        final cu = rest.codeUnitAt(c);
        if (cu == 0x28) {
          depth++;
          argsBuf.writeCharCode(cu);
        } else if (cu == 0x29) {
          depth--;
          if (depth == 0) break;
          argsBuf.writeCharCode(cu);
        } else {
          argsBuf.writeCharCode(cu);
        }
      }
      if (depth == 0) break;
      lineCursor++;
      if (lineCursor >= lines.length) break;
      final nextRaw = lines[lineCursor];
      final nextComment = nextRaw.indexOf('//');
      rest = nextComment >= 0 ? nextRaw.substring(0, nextComment) : nextRaw;
      argsBuf.write(' ');
    }
    if (depth == 0) {
      final members = argsBuf
          .toString()
          .split(',')
          .map((String m) => m.trim())
          .where(
            (String m) =>
                m.isNotEmpty &&
                !m.contains(':') &&
                _kValidBusMemberIdentRe.hasMatch(m),
          )
          .toList(growable: false);
      if (lhs.isNotEmpty && members.isNotEmpty) {
        out[lhs] = members;
      }
      i = lineCursor;
    }
  }
  return out;
}

final class _MemberClipInterval {
  const _MemberClipInterval({
    required this.start,
    required this.end,
    required this.trackLower,
  });

  final double start;
  final double end;
  final String trackLower;
}

/// Merged beat span (`[startBeat, endBeat)`) used to render folder-bus overview summary bars.
@immutable
final class FolderSummaryBeatSpan {
  const FolderSummaryBeatSpan({
    required this.startBeat,
    required this.endBeat,
    required this.trackCount,
  });

  final double startBeat;
  final double endBeat;
  final int trackCount;

  double get lengthBeats => math.max(0.0, endBeat - startBeat);
}

/// Multi-track selection, folder-bus grouping/ungrouping, batch mixer helpers,
/// and Tonalang section-variation (`< #base`) actions (`Tondaw` <-> `Tonalang` 1:1 parity).
extension TonaStudioControllerTrackGroupsExt on TonaStudioController {
  static const double _kSummaryMergeEpsilonBeats = 0.02;

  bool isFolderBusTrack(String trackId) => folderBusChildrenMap.keys.any(
    (String k) => k.toLowerCase() == trackId.toLowerCase(),
  );

  String? parentFolderBusForTrack(String trackId) {
    final lower = trackId.toLowerCase();
    for (final entry in folderBusChildrenMap.entries) {
      if (entry.value.any((String c) => c.toLowerCase() == lower)) {
        return entry.key;
      }
    }
    return null;
  }

  bool isFolderBusCollapsed(String busId) {
    final lower = busId.toLowerCase();
    return _ergonomics.collapsedFolderBuses.any(
      (String b) => b.toLowerCase() == lower,
    );
  }

  bool isTrackHiddenByCollapsedFolder(String trackId) {
    final visited = <String>{trackId.trim().toLowerCase()};
    String? cursor = parentFolderBusForTrack(trackId);
    while (cursor != null) {
      final low = cursor.toLowerCase();
      if (!visited.add(low)) break;
      if (isFolderBusCollapsed(cursor)) return true;
      cursor = parentFolderBusForTrack(cursor);
    }
    return false;
  }

  /// Evaluates hierarchical Solo-in-Place audibility for [trackId] across folder-bus ancestors,
  /// folder-bus descendants, explicit mutes, and solo-safe return buses.
  bool isTrackEffectivelyAudible(
    String trackId, {
    List<ArrangementTrackStrip>? strips,
  }) {
    final clean = trackId.trim();
    if (clean.isEmpty) return false;
    final cleanLow = clean.toLowerCase();
    final allStrips = strips ?? arrangementTrackStrips;
    final byLower = <String, ArrangementTrackStrip>{
      for (final s in allStrips) s.trackId.trim().toLowerCase(): s,
    };
    final selfStrip = byLower[cleanLow];
    final selfMuted =
        selfStrip != null
            ? selfStrip.isMuted
            : (strips == null && mixer.isTrackExplicitlyMuted(clean));
    if (selfMuted) return false;

    bool hasSoloedAncestor = false;
    final visitedAnc = <String>{cleanLow};
    String? ancCursor = parentFolderBusForTrack(clean);
    while (ancCursor != null) {
      final ancLow = ancCursor.toLowerCase();
      if (!visitedAnc.add(ancLow)) break;
      final ancStrip = byLower[ancLow];
      final ancMuted =
          ancStrip != null
              ? ancStrip.isMuted
              : (strips == null && mixer.isTrackExplicitlyMuted(ancLow));
      if (ancMuted) return false;
      final ancSoloed =
          ancStrip != null
              ? ancStrip.isSoloed
              : (strips == null && mixer.isTrackExplicitlySoloed(ancLow));
      if (ancSoloed) {
        hasSoloedAncestor = true;
      }
      ancCursor = parentFolderBusForTrack(ancCursor);
    }

    final anySoloed =
        allStrips.any((ArrangementTrackStrip s) => s.isSoloed) ||
        (strips == null && mixer.hasAnySoloedOverride);
    if (!anySoloed) return true;
    final selfSoloed =
        selfStrip != null
            ? selfStrip.isSoloed
            : (strips == null && mixer.isTrackExplicitlySoloed(clean));
    if (selfSoloed || hasSoloedAncestor) {
      return true;
    }

    final groups = folderBusChildrenMap;
    final isFolder = isFolderBusTrack(clean);
    if (isFolder) {
      final stack = <String>[clean];
      final visitedDesc = <String>{cleanLow};
      while (stack.isNotEmpty) {
        final cur = stack.removeLast();
        final curLow = cur.toLowerCase();
        List<String>? directChildren;
        for (final entry in groups.entries) {
          if (entry.key.toLowerCase() == curLow) {
            directChildren = entry.value;
            break;
          }
        }
        if (directChildren == null) continue;
        for (final child in directChildren) {
          final childLow = child.toLowerCase();
          if (!visitedDesc.add(childLow)) continue;
          final childStrip = byLower[childLow];
          final childMuted =
              childStrip != null
                  ? childStrip.isMuted
                  : (strips == null && mixer.isTrackExplicitlyMuted(childLow));
          if (childMuted) continue;
          final childSoloed =
              childStrip != null
                  ? childStrip.isSoloed
                  : (strips == null && mixer.isTrackExplicitlySoloed(childLow));
          if (childSoloed) return true;
          stack.add(child);
        }
      }
    }

    if (cleanLow == 'master' ||
        cleanLow == 'out' ||
        mixer.isInternalReturnBus(clean)) {
      return true;
    }

    // Transitive upstream feeder (track or parent folder bus) sending > -89.9 dB into a
    // directly soloed unmuted return/aux/target track stays audible (matches Rust SSoT).
    final downstreamQueue = <String>[clean];
    final visitedDownstream = <String>{cleanLow};
    while (downstreamQueue.isNotEmpty) {
      final cur = downstreamQueue.removeAt(0);
      final curLow = cur.toLowerCase();
      final parentBus = parentFolderBusForTrack(cur);
      if (parentBus != null) {
        final pLow = parentBus.toLowerCase();
        final pStrip = byLower[pLow];
        final pMuted =
            pStrip != null
                ? pStrip.isMuted
                : (strips == null && mixer.isTrackExplicitlyMuted(pLow));
        if (!pMuted && visitedDownstream.add(pLow)) {
          downstreamQueue.add(parentBus);
        }
      }
      for (final row in _lens.mixRows) {
        if (row.target.trim().toLowerCase() != curLow) continue;
        for (final send in row.sends) {
          if (send.gainDb <= _kSendAudibleThresholdDb) continue;
          final dest = send.bus.trim();
          final destLow = dest.toLowerCase();
          final destStrip = byLower[destLow];
          final destMuted =
              destStrip != null
                  ? destStrip.isMuted
                  : (strips == null && mixer.isTrackExplicitlyMuted(destLow));
          if (destMuted) continue;
          final destSoloed =
              destStrip != null
                  ? destStrip.isSoloed
                  : (strips == null && mixer.isTrackExplicitlySoloed(destLow));
          if (destSoloed) {
            return true;
          }
          if (visitedDownstream.add(destLow)) {
            downstreamQueue.add(dest);
          }
        }
      }
    }

    if (isFolder) return false;

    final isSendTargeted = _lens.mixRows.any(
      (MixRowLens r) => r.sends.any(
        (MixSendLens s) =>
            s.gainDb > _kSendAudibleThresholdDb &&
            s.bus.trim().toLowerCase() == cleanLow,
      ),
    );
    final isNonFolderReturnBus =
        (mixer.declaredBuses.any((String b) => b.toLowerCase() == cleanLow) ||
            isSendTargeted) &&
        !groups.keys.any((String k) => k.toLowerCase() == cleanLow);
    return isNonFolderReturnBus;
  }

  /// Prunes stale deleted or dissolved track/folder IDs from `collapsedFolderBuses` and
  /// `multiSelectedTrackIds` after `.tona` lens reloads, ungrouping, or undo/redo.
  void reconcileFolderAndSelectionStateWithLens() {
    final validFoldersLow = <String>{
      for (final b in folderBusChildrenMap.keys) b.trim().toLowerCase(),
    };
    _ergonomics.collapsedFolderBuses.removeWhere(
      (String b) => !validFoldersLow.contains(b.trim().toLowerCase()),
    );

    final validTracksLow = <String>{
      for (final i in _lens.instruments) i.instrumentId.trim().toLowerCase(),
      for (final g in _lens.trackGroups) g.busId.trim().toLowerCase(),
      for (final r in _lens.mixRows) r.target.trim().toLowerCase(),
      ...validFoldersLow,
    };
    mixer.syncExtendedMixMetadataFromSource(sourceCode);
    if (validTracksLow.isNotEmpty || sourceCode.trim().isEmpty) {
      mixer.pruneStaleTrackStates(validTracksLow);
    }
    if (validTracksLow.isNotEmpty) {
      _ergonomics.multiSelectedTrackIds.removeWhere(
        (String id) => !validTracksLow.contains(id.trim().toLowerCase()),
      );
      final anchor = _ergonomics.multiSelectAnchorTrackId;
      if (anchor != null &&
          !validTracksLow.contains(anchor.trim().toLowerCase())) {
        _ergonomics.multiSelectAnchorTrackId = null;
      }
    }
  }

  void toggleFolderBusCollapsed(String busId) {
    final lower = busId.toLowerCase();
    final existing = _ergonomics.collapsedFolderBuses
        .where((String b) => b.toLowerCase() == lower)
        .toList(growable: false);
    if (existing.isNotEmpty) {
      _ergonomics.collapsedFolderBuses.removeAll(existing);
    } else {
      _ergonomics.collapsedFolderBuses.add(busId);
    }
    notifyStudioChanged();
  }

  void groupTrackIntoFolderBus(
    String trackId, {
    String? busName,
    List<String>? extraChildTracks,
  }) {
    final cleanChild = trackId.trim();
    if (cleanChild.isEmpty) return;
    final cleanBus =
        (busName != null && busName.trim().isNotEmpty)
            ? busName.trim()
            : '${cleanChild}_bus';
    final children = <String>[
      cleanChild,
      if (extraChildTracks != null)
        for (final c in extraChildTracks)
          if (c.trim().isNotEmpty && c.trim() != cleanChild) c.trim(),
    ];
    _ergonomics.trackOrderOverride.clear();
    _ergonomics.multiSelectedTrackIds.clear();
    dispatchStudioEvent(<String, Object?>{
      'event_kind': 'group_tracks_into_folder_bus',
      'bus_name': cleanBus,
      'child_tracks': children,
    });
    syncStoreSlicesFromCurrentState();
    notifyStudioChanged();
  }

  /// Returns `true` when [trackId] is a scoped `name = kit { ... }` drum-kit bus.
  bool isScopedKitBusTrack(String trackId) {
    final lower = trackId.trim().toLowerCase();
    if (lower.isEmpty) return false;
    return _lens.trackGroups.any(
      (TrackGroupLens g) => g.isScopedKit && g.busId.toLowerCase() == lower,
    );
  }

  /// Active non-scoped-kit `Bus(...)` folder group IDs in declaration order.
  List<String> get nonScopedKitFolderBusIds {
    if (_lens.trackGroups.isNotEmpty) {
      return _lens.trackGroups
          .where((TrackGroupLens g) => !g.isScopedKit && g.busId.isNotEmpty)
          .map((TrackGroupLens g) => g.busId)
          .toList(growable: false);
    }
    return folderBusChildrenMap.keys.toList(growable: false);
  }

  /// Explicit multi-track selection set (`Ctrl/Cmd+Click` or `Shift+Click` on track headers).
  Set<String> get multiSelectedTrackIds =>
      Set<String>.unmodifiable(_ergonomics.multiSelectedTrackIds);

  /// Returns `true` when [trackId] is part of the active multi-track selection.
  bool isTrackMultiSelected(String trackId) {
    final lower = trackId.trim().toLowerCase();
    if (lower.isEmpty) return false;
    return _ergonomics.multiSelectedTrackIds.any(
      (String id) => id.toLowerCase() == lower,
    );
  }

  /// Clears any multi-track header selection back to single-track focus.
  void clearMultiTrackSelection({bool notify = true}) {
    if (_ergonomics.multiSelectedTrackIds.isEmpty &&
        _ergonomics.multiSelectAnchorTrackId == null) {
      return;
    }
    _ergonomics.multiSelectedTrackIds.clear();
    _ergonomics.multiSelectAnchorTrackId = null;
    if (notify) notifyStudioChanged();
  }

  /// Ordered target track IDs for track-group and batch operations, honoring multi-selection
  /// first and falling back to [fallbackTrackId] or the active focused track.
  List<String> effectiveSelectedTrackIds({String? fallbackTrackId}) {
    final orderedVisible = visibleOrderedTrackStrips();
    final allStrips = arrangementTrackStrips;
    final orderedAllIds = <String>[
      for (final s in orderedVisible) s.trackId,
      for (final s in allStrips)
        if (!orderedVisible.any((v) => v.trackId == s.trackId)) s.trackId,
    ];
    final multi = _ergonomics.multiSelectedTrackIds;
    if (multi.isNotEmpty &&
        (fallbackTrackId == null || isTrackMultiSelected(fallbackTrackId))) {
      final matched = orderedAllIds
          .where(isTrackMultiSelected)
          .toList(growable: false);
      if (matched.isNotEmpty) return matched;
      return multi.toList(growable: false);
    }
    final primary =
        (fallbackTrackId != null && fallbackTrackId.trim().isNotEmpty)
            ? fallbackTrackId.trim()
            : (_selectedInstrumentId ??
                selectedArrangementTrackId ??
                (orderedAllIds.isNotEmpty ? orderedAllIds.first : ''));
    if (primary.isEmpty) return const <String>[];
    return <String>[primary];
  }

  /// Handles single-click, `Ctrl/Cmd+Click` toggle, and `Shift+Click` range selection on track headers.
  void handleTrackHeaderTapSelection(
    String trackId, {
    required bool toggleModifier,
    required bool rangeModifier,
  }) {
    final clean = trackId.trim();
    if (clean.isEmpty) return;

    final visibleIds = visibleOrderedTrackStrips()
        .map((ArrangementTrackStrip s) => s.trackId)
        .toList(growable: false);
    final fullIdx = arrangementTrackStrips.indexWhere(
      (ArrangementTrackStrip s) => s.trackId == clean,
    );

    if (rangeModifier && visibleIds.isNotEmpty) {
      final anchor =
          _ergonomics.multiSelectAnchorTrackId ??
          _selectedInstrumentId ??
          selectedArrangementTrackId ??
          clean;
      final anchorIdx = visibleIds.indexWhere(
        (String id) => id.toLowerCase() == anchor.toLowerCase(),
      );
      final targetIdx = visibleIds.indexWhere(
        (String id) => id.toLowerCase() == clean.toLowerCase(),
      );
      if (anchorIdx >= 0 && targetIdx >= 0) {
        final lo = math.min(anchorIdx, targetIdx);
        final hi = math.max(anchorIdx, targetIdx);
        if (!toggleModifier) {
          _ergonomics.multiSelectedTrackIds.clear();
        }
        for (int i = lo; i <= hi; i++) {
          _ergonomics.multiSelectedTrackIds.add(visibleIds[i]);
        }
        _ergonomics.multiSelectAnchorTrackId = visibleIds[anchorIdx];
        if (fullIdx >= 0) {
          selectTrackByIndex(fullIdx);
        } else {
          selectInstrument(clean);
        }
        notifyStudioChanged();
        return;
      }
    }

    if (toggleModifier) {
      if (_ergonomics.multiSelectedTrackIds.isEmpty) {
        final prevActive =
            _selectedInstrumentId ?? selectedArrangementTrackId ?? '';
        if (prevActive.isNotEmpty) {
          _ergonomics.multiSelectedTrackIds.add(prevActive);
        }
      }
      final existing = _ergonomics.multiSelectedTrackIds
          .where((String id) => id.toLowerCase() == clean.toLowerCase())
          .toList(growable: false);
      if (existing.isNotEmpty && _ergonomics.multiSelectedTrackIds.length > 1) {
        _ergonomics.multiSelectedTrackIds.removeAll(existing);
      } else {
        _ergonomics.multiSelectedTrackIds.add(clean);
      }
      _ergonomics.multiSelectAnchorTrackId = clean;
      if (fullIdx >= 0) {
        selectTrackByIndex(fullIdx);
      } else {
        selectInstrument(clean);
      }
      notifyStudioChanged();
      return;
    }

    _ergonomics.multiSelectedTrackIds.clear();
    _ergonomics.multiSelectAnchorTrackId = clean;
    if (fullIdx >= 0) {
      selectTrackByIndex(fullIdx);
    } else {
      selectInstrument(clean);
    }
  }

  /// Picks a clean, collision-free `.tona` folder bus identifier for [trackIds].
  String suggestFolderBusNameForTracks(List<String> trackIds) {
    final existingLower = <String>{
      for (final s in arrangementTrackStrips) s.trackId.toLowerCase(),
      for (final i in _lens.instruments) i.instrumentId.toLowerCase(),
      for (final b in folderBusChildrenMap.keys) b.toLowerCase(),
      'master',
      'out',
    };
    final String baseStem;
    if (trackIds.length == 1) {
      final clean = _sanitizeTrackIdentifier(trackIds.first);
      baseStem = clean.isEmpty ? 'group_bus' : '${clean}_bus';
    } else {
      final allDrumLike =
          trackIds.isNotEmpty &&
          trackIds.every((String id) {
            final low = id.toLowerCase();
            return _kDrumHintKeywords.any(low.contains);
          });
      baseStem = allDrumLike ? 'drums_bus' : 'group_bus';
    }
    if (!existingLower.contains(baseStem)) return baseStem;
    int suffix = 2;
    while (existingLower.contains('${baseStem}_$suffix')) {
      suffix++;
    }
    return '${baseStem}_$suffix';
  }

  /// Groups the active multi-selected tracks (or [fallbackTrackId] / focused track) into a
  /// canonical Tonalang `<bus> = Bus(track1, track2, ...)` folder group.
  void groupSelectedTracksIntoFolderBus({
    String? busName,
    String? fallbackTrackId,
  }) {
    final rawTargets = effectiveSelectedTrackIds(
      fallbackTrackId: fallbackTrackId,
    );
    final groupable = rawTargets
        .where(
          (String id) =>
              id.trim().isNotEmpty &&
              id.toLowerCase() != 'master' &&
              !isFolderBusTrack(id),
        )
        .toList(growable: false);
    if (groupable.isEmpty) return;

    final resolvedBus =
        (busName != null && busName.trim().isNotEmpty)
            ? _sanitizeTrackIdentifier(busName)
            : suggestFolderBusNameForTracks(groupable);
    if (resolvedBus.isEmpty) return;

    // Clear manual trackOrderOverride so the newly formed group clusters cleanly together.
    _ergonomics.trackOrderOverride.clear();
    _ergonomics.multiSelectedTrackIds.clear();
    _ergonomics.multiSelectAnchorTrackId = resolvedBus;

    dispatchStudioEvent(<String, Object?>{
      'event_kind': 'group_tracks_into_folder_bus',
      'bus_name': resolvedBus,
      'child_tracks': groupable,
    });
    syncStoreSlicesFromCurrentState();
    notifyStudioChanged();
  }

  /// Appends [trackId] (or all selected groupable tracks when [trackId] is multi-selected)
  /// into an existing non-scoped-kit folder bus [busId].
  void addTrackToExistingFolderBus(String trackId, String busId) {
    final cleanBus = busId.trim();
    if (cleanBus.isEmpty || isScopedKitBusTrack(cleanBus)) return;
    final targets = effectiveSelectedTrackIds(fallbackTrackId: trackId)
        .where(
          (String id) =>
              id.trim().isNotEmpty &&
              id.toLowerCase() != cleanBus.toLowerCase() &&
              !isFolderBusTrack(id),
        )
        .toList(growable: false);
    if (targets.isEmpty) return;

    _ergonomics.trackOrderOverride.clear();
    _ergonomics.multiSelectedTrackIds.clear();
    dispatchStudioEvent(<String, Object?>{
      'event_kind': 'group_tracks_into_folder_bus',
      'bus_name': cleanBus,
      'child_tracks': targets,
    });
    syncStoreSlicesFromCurrentState();
    notifyStudioChanged();
  }

  /// Dissolves a folder `Bus(...)` declaration while keeping every member track, pattern,
  /// clip, FX chain, and child `mix { }` row intact.
  void ungroupFolderBus([String? trackOrBusId]) {
    final candidate =
        (trackOrBusId != null && trackOrBusId.trim().isNotEmpty)
            ? trackOrBusId.trim()
            : (_selectedInstrumentId ?? selectedArrangementTrackId ?? '');
    if (candidate.isEmpty) return;

    String? resolvedBus;
    if (isFolderBusTrack(candidate) && !isScopedKitBusTrack(candidate)) {
      resolvedBus = folderBusChildrenMap.keys.firstWhere(
        (String k) => k.toLowerCase() == candidate.toLowerCase(),
        orElse: () => candidate,
      );
    } else {
      final parent = parentFolderBusForTrack(candidate);
      if (parent != null && !isScopedKitBusTrack(parent)) {
        resolvedBus = parent;
      }
    }
    if (resolvedBus == null || resolvedBus.isEmpty) return;

    _ergonomics.collapsedFolderBuses.removeWhere(
      (String b) => b.toLowerCase() == resolvedBus!.toLowerCase(),
    );
    _ergonomics.trackOrderOverride.clear();
    _ergonomics.multiSelectedTrackIds.clear();

    dispatchStudioEvent(<String, Object?>{
      'event_kind': 'ungroup_folder_bus',
      'bus_id': resolvedBus,
    });
    syncStoreSlicesFromCurrentState();
    notifyStudioChanged();
  }

  /// Removes a single member track from its parent folder `Bus(...)` (dissolving the bus
  /// automatically if it was the final member).
  void removeTrackFromFolderBus([String? trackId]) {
    final candidate =
        (trackId != null && trackId.trim().isNotEmpty)
            ? trackId.trim()
            : (_selectedInstrumentId ?? selectedArrangementTrackId ?? '');
    if (candidate.isEmpty) return;
    final parent = parentFolderBusForTrack(candidate);
    if (parent == null || isScopedKitBusTrack(parent)) return;

    _ergonomics.trackOrderOverride.clear();
    dispatchStudioEvent(<String, Object?>{
      'event_kind': 'remove_track_from_folder_bus',
      'track_id': candidate,
    });
    syncStoreSlicesFromCurrentState();
    notifyStudioChanged();
  }

  /// Collapses all folder buses when any are expanded, or expands all when all are collapsed.
  void toggleFoldAllFolderBuses() {
    final buses = folderBusChildrenMap.keys.toList(growable: false);
    if (buses.isEmpty) return;
    final allCollapsed = buses.every(isFolderBusCollapsed);
    _ergonomics.collapsedFolderBuses.clear();
    if (!allCollapsed) {
      _ergonomics.collapsedFolderBuses.addAll(buses);
    }
    notifyStudioChanged();
  }

  /// True when at least one track strip or `.tona` `mix { }` row is muted.
  bool get hasAnyMutedTracks =>
      arrangementTrackStrips.any((ArrangementTrackStrip s) => s.isMuted) ||
      _lens.mixRows.any((MixRowLens r) => r.isMuted);

  /// True when at least one track strip or explicit bus/return override is currently soloed.
  bool get hasAnySoloedTracks =>
      arrangementTrackStrips.any((ArrangementTrackStrip s) => s.isSoloed) ||
      mixer.hasAnySoloedOverride;

  /// Clears `mute` across every muted track in 1 atomic `.tona` `mix { }` edit.
  void unmuteAllTracks() {
    final clearedLocal = mixer.clearAllMutesLocal();
    final allTrackIds = <String>{
      ...clearedLocal,
      for (final s in arrangementTrackStrips)
        if (s.isMuted) s.trackId,
      for (final r in _lens.mixRows)
        if (r.isMuted) r.target,
    };
    for (final id in allTrackIds) {
      setLiveNodeParameter(id, 'muted', 0.0);
    }
    dispatchStudioEvent(const <String, Object?>{
      'event_kind': 'unmute_all_tracks',
    });
    _syncLiveSoloAndMuteNodes();
    syncStoreSlicesFromCurrentState();
    _syncWebScheduleAfterMixEdit();
    notifyStudioChanged();
  }

  /// Clears `solo` across every soloed track in the mixer.
  void clearAllSolos() {
    final clearedIds = mixer.clearAllSolos();
    for (final id in clearedIds) {
      _webAudio.setTrackSolo(id, solo: false);
      setLiveNodeParameter(id, 'soloed', 0.0);
    }
    _syncLiveSoloAndMuteNodes();
    syncStoreSlicesFromCurrentState();
    _syncWebScheduleAfterMixEdit();
    notifyStudioChanged();
  }

  /// Duplicates [trackId] (or the currently active track) with all clips, patterns, and FX.
  void duplicateActiveOrSelectedTrack([String? trackId]) {
    final target =
        (trackId != null && trackId.trim().isNotEmpty)
            ? trackId.trim()
            : (_selectedInstrumentId ??
                selectedArrangementTrackId ??
                (arrangementTrackStrips.isNotEmpty
                    ? arrangementTrackStrips.first.trackId
                    : ''));
    if (target.isEmpty || isFolderBusTrack(target)) return;
    duplicateTrackFullFidelity(target);
  }

  /// Creates an inherited Tonalang section variation (`#<var> <len> < #<base> { }`)
  /// from [sectionIdx] (or the active playhead section when omitted).
  void createSectionVariation({int? sectionIdx, String? newName}) {
    if (_lens.sections.isEmpty) return;
    int resolvedIdx = sectionIdx ?? -1;
    if (resolvedIdx < 0 || resolvedIdx >= _lens.sections.length) {
      final beat = currentBeat;
      resolvedIdx = _lens.sections.indexWhere(
        (SectionLens s) =>
            beat >= s.startBeat - 0.05 &&
            beat < s.startBeat + s.durationBeats - 0.05,
      );
      if (resolvedIdx < 0) resolvedIdx = 0;
    }
    dispatchStudioEvent(<String, Object?>{
      'event_kind': 'create_section_variation',
      'section_idx': resolvedIdx,
      if (newName != null && newName.trim().isNotEmpty)
        'new_name': newName.trim(),
    });
    syncStoreSlicesFromCurrentState();
    notifyStudioChanged();
  }

  /// Toggles mute across all multi-selected tracks when [clickedTrackId] is part of a
  /// multi-selection (`>= 2` tracks), otherwise toggles [clickedTrackId] alone.
  void toggleMuteSelectedTracksOrSingle(String clickedTrackId) {
    if (_ergonomics.multiSelectedTrackIds.length >= 2 &&
        isTrackMultiSelected(clickedTrackId)) {
      final targets = effectiveSelectedTrackIds(
        fallbackTrackId: clickedTrackId,
      );
      final clickedMuted =
          arrangementTrackStrips
              .where((ArrangementTrackStrip s) => s.trackId == clickedTrackId)
              .firstOrNull
              ?.isMuted ??
          false;
      final desiredMute = !clickedMuted;
      for (final id in targets) {
        final curMuted =
            arrangementTrackStrips
                .where((ArrangementTrackStrip s) => s.trackId == id)
                .firstOrNull
                ?.isMuted ??
            false;
        if (curMuted != desiredMute) {
          toggleTrackMute(id);
        }
      }
      return;
    }
    toggleTrackMute(clickedTrackId);
  }

  /// Toggles solo across all multi-selected tracks when [clickedTrackId] is part of a
  /// multi-selection (`>= 2` tracks), otherwise toggles [clickedTrackId] alone.
  void toggleSoloSelectedTracksOrSingle(String clickedTrackId) {
    if (_ergonomics.multiSelectedTrackIds.length >= 2 &&
        isTrackMultiSelected(clickedTrackId)) {
      final targets = effectiveSelectedTrackIds(
        fallbackTrackId: clickedTrackId,
      );
      final clickedSolo =
          arrangementTrackStrips
              .where((ArrangementTrackStrip s) => s.trackId == clickedTrackId)
              .firstOrNull
              ?.isSoloed ??
          false;
      final desiredSolo = !clickedSolo;
      for (final id in targets) {
        final curSolo =
            arrangementTrackStrips
                .where((ArrangementTrackStrip s) => s.trackId == id)
                .firstOrNull
                ?.isSoloed ??
            false;
        if (curSolo != desiredSolo) {
          toggleTrackSolo(id);
        }
      }
      return;
    }
    toggleTrackSolo(clickedTrackId);
  }

  /// Sets [colorHex] across all multi-selected tracks in 1 atomic `.tona` edit when
  /// [clickedTrackId] belongs to an active multi-selection (`>= 2` tracks), or updates
  /// [clickedTrackId] alone otherwise.
  void setSelectedTracksOrSingleColor(String clickedTrackId, String colorHex) {
    final cleanHex = colorHex.trim();
    if (cleanHex.isEmpty) return;
    final normalizedHex = cleanHex.startsWith('#') ? cleanHex : '#$cleanHex';
    final parsedColor = TonaStudioControllerDelegates.parseTrackColorHex(
      normalizedHex,
    );
    final targets =
        (_ergonomics.multiSelectedTrackIds.length >= 2 &&
                isTrackMultiSelected(clickedTrackId))
            ? effectiveSelectedTrackIds(fallbackTrackId: clickedTrackId)
                .where(
                  (String id) =>
                      id.trim().isNotEmpty &&
                      id.trim().toLowerCase() != 'master',
                )
                .toList(growable: false)
            : <String>[clickedTrackId.trim()];
    if (targets.isEmpty) return;
    if (targets.length == 1) {
      updateTrackColor(targets.first, parsedColor);
      notifyStudioChanged();
      return;
    }
    mixer.updateTracksColorLocal(targets, parsedColor);
    dispatchStudioEvent(<String, Object?>{
      'event_kind': 'set_tracks_color',
      'track_ids': targets,
      'color_hex': normalizedHex,
    });
    syncStoreSlicesFromCurrentState();
    notifyStudioChanged();
  }

  /// Deletes all multi-selected tracks in 1 atomic `.tona` edit when [clickedTrackId] belongs
  /// to an active multi-selection (`>= 2` tracks), or deletes [clickedTrackId] alone otherwise.
  void deleteSelectedTracksOrSingle(String clickedTrackId) {
    final targets =
        (_ergonomics.multiSelectedTrackIds.length >= 2 &&
                isTrackMultiSelected(clickedTrackId))
            ? effectiveSelectedTrackIds(fallbackTrackId: clickedTrackId)
                .where(
                  (String id) =>
                      id.trim().isNotEmpty &&
                      id.trim().toLowerCase() != 'master',
                )
                .toList(growable: false)
            : <String>[clickedTrackId.trim()];
    if (targets.isEmpty) return;
    final removedLow = <String>{
      for (final id in targets) id.trim().toLowerCase(),
    };
    _ergonomics.multiSelectedTrackIds.removeWhere(
      (String id) => removedLow.contains(id.trim().toLowerCase()),
    );
    _ergonomics.collapsedFolderBuses.removeWhere(
      (String id) => removedLow.contains(id.trim().toLowerCase()),
    );
    _ergonomics.trackOrderOverride.removeWhere(
      (String id) => removedLow.contains(id.trim().toLowerCase()),
    );
    if (_ergonomics.multiSelectAnchorTrackId != null &&
        removedLow.contains(
          _ergonomics.multiSelectAnchorTrackId!.trim().toLowerCase(),
        )) {
      _ergonomics.multiSelectAnchorTrackId = null;
    }
    dispatchStudioEvent(<String, Object?>{
      'event_kind': 'delete_tracks',
      'track_ids': targets,
    });
    syncStoreSlicesFromCurrentState();
    notifyStudioChanged();
  }

  /// Computes merged non-overlapping beat spans across all transitive member tracks of [busId]
  /// for rendering folder overview summary bars on the arrangement timeline.
  List<FolderSummaryBeatSpan> folderSummaryBeatSpansForBus(String busId) {
    final lower = busId.trim().toLowerCase();
    if (lower.isEmpty) return const <FolderSummaryBeatSpan>[];
    final groups = folderBusChildrenMap;
    final transitiveMembers = <String>[];
    final visited = <String>{lower};
    final queue = <String>[busId.trim()];
    while (queue.isNotEmpty) {
      final cur = queue.removeAt(0);
      final curLow = cur.toLowerCase();
      List<String>? direct;
      for (final entry in groups.entries) {
        if (entry.key.toLowerCase() == curLow) {
          direct = entry.value;
          break;
        }
      }
      if (direct == null) continue;
      for (final member in direct) {
        final mLow = member.trim().toLowerCase();
        if (mLow.isEmpty || !visited.add(mLow)) continue;
        transitiveMembers.add(member.trim());
        if (isFolderBusTrack(member)) {
          queue.add(member.trim());
        }
      }
    }
    if (transitiveMembers.isEmpty) {
      return const <FolderSummaryBeatSpan>[];
    }

    final rawIntervals = <_MemberClipInterval>[];
    for (final member in transitiveMembers) {
      for (final clip in clipsForTrack(member)) {
        if (clip.isMuted || clip.lengthBeats <= 0.0) continue;
        rawIntervals.add(
          _MemberClipInterval(
            start: clip.startBeat,
            end: clip.startBeat + clip.lengthBeats,
            trackLower: member.toLowerCase(),
          ),
        );
      }
    }
    if (rawIntervals.isEmpty) return const <FolderSummaryBeatSpan>[];

    rawIntervals.sort((_MemberClipInterval a, _MemberClipInterval b) {
      final cmp = a.start.compareTo(b.start);
      return cmp != 0 ? cmp : a.end.compareTo(b.end);
    });

    final merged = <FolderSummaryBeatSpan>[];
    double curStart = rawIntervals.first.start;
    double curEnd = rawIntervals.first.end;
    final curTracks = <String>{rawIntervals.first.trackLower};

    for (int i = 1; i < rawIntervals.length; i++) {
      final iv = rawIntervals[i];
      if (iv.start <= curEnd + _kSummaryMergeEpsilonBeats) {
        curEnd = math.max(curEnd, iv.end);
        curTracks.add(iv.trackLower);
      } else {
        merged.add(
          FolderSummaryBeatSpan(
            startBeat: curStart,
            endBeat: curEnd,
            trackCount: curTracks.length,
          ),
        );
        curStart = iv.start;
        curEnd = iv.end;
        curTracks
          ..clear()
          ..add(iv.trackLower);
      }
    }
    merged.add(
      FolderSummaryBeatSpan(
        startBeat: curStart,
        endBeat: curEnd,
        trackCount: curTracks.length,
      ),
    );
    return List<FolderSummaryBeatSpan>.unmodifiable(merged);
  }
}
