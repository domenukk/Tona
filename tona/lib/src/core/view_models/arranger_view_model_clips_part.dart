part of 'arranger_view_model.dart';

extension ArrangerViewModelClipsExt on ArrangerViewModel {
  void endDragGeometry({bool commit = true}) {
    final cid = _activeDragClipId;
    if (cid != null) {
      endArrangementClipDrag(cid, commit: commit);
    }
    _dragStartBeat = null;
    _dragStartDur = null;
    _dragStartOffset = null;
    _dragStartX = null;
    _dragStartY = null;
    _dragStartTrackId = null;
    _dragTargetTrackId = null;
    _dragStretchBaseNotes = null;
    _dragStretchBaseLoopBeats = null;
    _dragStretchBaseSourceBpm = null;
    _dragStretchSeqIndex = null;
    _dragStretchStepBeats = null;
    _dragStretchOrigStepCount = null;
    _pointerDownX = null;
    _pointerDownY = null;
  }

  void endArrangementClipDrag(String clipId, {bool commit = true}) {
    final kind = _activeDragGestureKind;
    final targetTrack = _dragTargetTrackId;
    final startTrack = _dragStartTrackId;
    if (_activeDragClipId == clipId) {
      _activeDragClipId = null;
      _activeDragGestureKind = ClipDragGestureKind.none;
    }
    if (commit) {
      final b = _findClipBlock(clipId);
      if (b != null) {
        if (suppressSingleLeadCommitForMultiDrag &&
            (kind == ClipDragGestureKind.move ||
                kind == ClipDragGestureKind.trimStart ||
                kind == ClipDragGestureKind.trimEnd)) {
          if (kind == ClipDragGestureKind.move) {
            final destTrack = targetTrack ?? b.trackId;
            _placeClipOnTrack(b, destTrack);
          }
          _notify();
          return;
        }
        switch (kind) {
          case ClipDragGestureKind.move:
            final destTrack = targetTrack ?? b.trackId;
            final srcTrack = startTrack ?? b.trackId;
            if (destTrack == srcTrack &&
                _dragStartBeat != null &&
                (b.startBeat - _dragStartBeat!).abs() < 1e-4) {
              _notify();
              return;
            }
            _placeClipOnTrack(b, destTrack);
            _resolveLastWinsOverlaps(destTrack, clipId);
            final newStartBar = beatToMutationBar(b.startBeat);
            if (onMoveClip != null) {
              onMoveClip!(
                trackId: srcTrack,
                clipId: clipId,
                newStartBar: newStartBar,
                targetTrackId: destTrack != srcTrack ? destTrack : null,
              );
            } else {
              _emitCommittedClipIntent(
                StudioIntentMoveClip(
                  trackId: _resolveTrackId(srcTrack),
                  clipId: _resolveClipId(clipId, trackId: srcTrack),
                  newStart: Beat(b.startBeat),
                  targetTrackId:
                      destTrack != srcTrack ? _resolveTrackId(destTrack) : null,
                ),
              );
            }
            break;
          case ClipDragGestureKind.trimStart:
            if (_dragStartBeat != null &&
                _dragStartDur != null &&
                (b.startBeat - _dragStartBeat!).abs() < 1e-4 &&
                (b.durationBeats - _dragStartDur!).abs() < 1e-4) {
              _notify();
              return;
            }
            _resolveLastWinsOverlaps(b.trackId, clipId);
            if (onTrimClip != null) {
              onTrimClip!(
                trackId: b.trackId,
                clipId: clipId,
                newStartBar: beatToMutationBar(b.startBeat),
                newLengthBars: durationBeatsToBarsAt(
                  b.startBeat,
                  b.durationBeats,
                ),
              );
            } else {
              _emitCommittedClipIntent(
                StudioIntentTrimClipStart(
                  trackId: _resolveTrackId(b.trackId),
                  clipId: _resolveClipId(clipId, trackId: b.trackId),
                  newStart: Beat(b.startBeat),
                ),
              );
            }
            break;
          case ClipDragGestureKind.trimEnd:
            if (_dragStartBeat != null &&
                _dragStartDur != null &&
                (b.startBeat - _dragStartBeat!).abs() < 1e-4 &&
                (b.durationBeats - _dragStartDur!).abs() < 1e-4) {
              _notify();
              return;
            }
            _resolveLastWinsOverlaps(b.trackId, clipId);
            if (onTrimClip != null) {
              onTrimClip!(
                trackId: b.trackId,
                clipId: clipId,
                newStartBar: beatToMutationBar(b.startBeat),
                newLengthBars: durationBeatsToBarsAt(
                  b.startBeat,
                  b.durationBeats,
                ),
              );
            } else {
              _emitCommittedClipIntent(
                StudioIntentTrimClipEnd(
                  trackId: _resolveTrackId(b.trackId),
                  clipId: _resolveClipId(clipId, trackId: b.trackId),
                  newEnd: Beat(b.startBeat + b.durationBeats),
                ),
              );
            }
            break;
          case ClipDragGestureKind.stretchEnd:
            _commitStretchedClip(b, clipId);
            break;
          case ClipDragGestureKind.slip:
            if (onSlipClip != null) {
              onSlipClip!(
                trackId: b.trackId,
                clipId: clipId,
                newSlipOffsetBeats: b.slipOffsetBeats,
              );
            } else {
              _emitCommittedClipIntent(
                StudioIntentSlipClipContent(
                  trackId: _resolveTrackId(b.trackId),
                  clipId: _resolveClipId(clipId, trackId: b.trackId),
                  offset: Beat(b.slipOffsetBeats),
                ),
              );
            }
            break;
          case ClipDragGestureKind.loop:
            updateArrangementClipLoopLength(clipId, 0.0, commit: true);
            break;
          case ClipDragGestureKind.none:
            commitArrangementClipBounds(clipId);
            break;
        }
      }
    }
    _notify();
  }

  void commitClipEdit(String clipId) =>
      endArrangementClipDrag(clipId, commit: true);

  void commitArrangementClipBounds(String clipId) {
    final b = _findClipBlock(clipId);
    if (b != null) {
      final newStartBar = beatToMutationBar(b.startBeat);
      final newLenBars = durationBeatsToBarsAt(b.startBeat, b.durationBeats);
      if (onTrimClip != null) {
        onTrimClip!(
          trackId: b.trackId,
          clipId: clipId,
          newStartBar: newStartBar,
          newLengthBars: newLenBars,
        );
      } else {
        dispatchStudioEvent(<String, Object?>{
          'event_kind': 'trim_arrangement_clip',
          'track_id': b.trackId,
          'clip_id': clipId,
          'new_start_bar': newStartBar,
          'new_length_bars': newLenBars,
        });
      }
    }
  }

  /// Moves [clip] into [trackId]'s lane list (no-op when it is already there).
  void _placeClipOnTrack(ArrangementClipBlock clip, String trackId) {
    if (clip.trackId == trackId) return;
    _trackClips[clip.trackId]?.removeWhere((c) => c.clipId == clip.clipId);
    final dest = _trackClips.putIfAbsent(
      trackId,
      () => <ArrangementClipBlock>[],
    );
    dest
      ..removeWhere((c) => c.clipId == clip.clipId)
      ..add(clip.copyWith(trackId: trackId));
  }

  /// Mirrors the Rust `song { }` policy (SPEC §13.2, `song_track_overlap.rs`): the clip placed
  /// last wins, and every other clip of the same track it covers is shortened, split or
  /// removed.
  List<ArrangementClipBlock> computeLastWinsOverlaps(
    List<ArrangementClipBlock> list,
    String winnerClipId,
  ) {
    final winnerIdx = list.indexWhere((c) => c.clipId == winnerClipId);
    if (winnerIdx < 0) return list;
    final winner = list[winnerIdx];
    final winStart = winner.startBeat;
    final winEnd = winner.startBeat + winner.durationBeats;
    final resolved = <ArrangementClipBlock>[];
    for (final clip in list) {
      final clipEnd = clip.startBeat + clip.durationBeats;
      final overlaps =
          clip.clipId != winnerClipId &&
          winEnd > clip.startBeat + ArrangerViewModel.overlapEpsilonBeats &&
          winStart < clipEnd - ArrangerViewModel.overlapEpsilonBeats;
      if (!overlaps) {
        resolved.add(clip);
        continue;
      }
      final keepsHead =
          winStart - clip.startBeat > ArrangerViewModel.overlapEpsilonBeats;
      final keepsTail =
          clipEnd - winEnd > ArrangerViewModel.overlapEpsilonBeats;
      if (keepsHead) {
        final headLen = winStart - clip.startBeat;
        resolved.add(
          clip.copyWith(
            durationBeats: headLen,
            lengthBeats: headLen,
            fadeOutBeats: 0.0,
          ),
        );
      }
      if (keepsTail) {
        final tailLen = clipEnd - winEnd;
        resolved.add(
          clip.copyWith(
            clipId:
                keepsHead
                    ? _uniqueClipIdOnTrack(list, clip.clipId)
                    : clip.clipId,
            startBeat: winEnd,
            durationBeats: tailLen,
            lengthBeats: tailLen,
            slipOffsetBeats: clip.slipOffsetBeats + (winEnd - clip.startBeat),
            fadeInBeats: 0.0,
          ),
        );
      }
    }
    resolved.sort((a, b) => a.startBeat.compareTo(b.startBeat));
    return resolved;
  }

  void _resolveLastWinsOverlaps(String trackId, String winnerClipId) {
    final list = _trackClips[trackId];
    if (list == null) return;
    _trackClips[trackId] = computeLastWinsOverlaps(list, winnerClipId);
  }

  /// First free `<base>_<n>` id on the track, matching Rust's clip-id de-duplication.
  String _uniqueClipIdOnTrack(List<ArrangementClipBlock> list, String base) {
    final taken = list.map((c) => c.clipId).toSet();
    var suffix = ArrangerViewModel.firstDuplicateClipSuffix;
    while (taken.contains('${base}_$suffix')) {
      suffix++;
    }
    return '${base}_$suffix';
  }

  /// Moves [clipId] to [newBeat]. During a drag (`commit: false`) the clip stays in its own
  /// lane so its gesture stays mounted; the target lane is only applied on commit.
  void moveArrangementClipToBeat(
    String clipId,
    double newBeat, {
    String? trackId,
    bool commit = false,
  }) {
    final b = _findClipBlock(clipId);
    if (b == null) return;
    if (commit && _activeDragClipId != clipId) {
      _pushUndo();
    }
    final srcTrack = b.trackId;
    final destTrack = trackId ?? srcTrack;
    final safeStart = math.max(0.0, newBeat);
    final moved = b.copyWith(startBeat: safeStart);
    _replaceClipBlock(moved);
    if (_activeDragClipId == clipId) {
      _activeDragGestureKind = ClipDragGestureKind.move;
    } else if (!commit) {
      _placeClipOnTrack(moved, destTrack);
      _resolveLastWinsOverlaps(destTrack, clipId);
    }
    if (commit) {
      _placeClipOnTrack(moved, destTrack);
      _resolveLastWinsOverlaps(destTrack, clipId);
      final newStartBar = beatToMutationBar(safeStart);
      if (onMoveClip != null) {
        onMoveClip!(
          trackId: srcTrack,
          clipId: clipId,
          newStartBar: newStartBar,
          targetTrackId: destTrack != srcTrack ? destTrack : null,
        );
      } else {
        _emitCommittedClipIntent(
          StudioIntentMoveClip(
            trackId: _resolveTrackId(srcTrack),
            clipId: _resolveClipId(clipId, trackId: srcTrack),
            newStart: Beat(safeStart),
            targetTrackId:
                destTrack != srcTrack ? _resolveTrackId(destTrack) : null,
          ),
        );
      }
    }
    _notify();
  }

  void moveArrangementClip(
    String clipId,
    double delta, {
    String? trackId,
    bool commit = false,
  }) {
    final b = _findClipBlock(clipId);
    if (b != null) {
      moveArrangementClipToBeat(
        clipId,
        b.startBeat + delta,
        trackId: trackId,
        commit: commit,
      );
    }
  }

  void snapArrangementClipToGrid(String clipId, {bool commit = false}) {
    final b = _findClipBlock(clipId);
    if (b != null) {
      moveArrangementClipToBeat(
        clipId,
        b.startBeat.roundToDouble(),
        commit: commit,
      );
    }
  }

  void splitArrangementClipAtBeat(String clipId, double splitBeat) {
    final b = _findClipBlock(clipId);
    const minDur = ArrangerViewModel.minClipDurationBeats;
    if (b != null &&
        b.durationBeats > 0.25 &&
        splitBeat >= b.startBeat + minDur &&
        splitBeat <= b.startBeat + b.durationBeats - minDur) {
      _pushUndo();
      final leftLen = splitBeat - b.startBeat;
      final rightLen = b.durationBeats - leftLen;
      final left = b.copyWith(
        clipId: '${clipId}_L',
        durationBeats: leftLen,
        lengthBeats: leftLen,
      );
      final right = b.copyWith(
        clipId: '${clipId}_R',
        startBeat: splitBeat,
        durationBeats: rightLen,
        lengthBeats: rightLen,
        slipOffsetBeats: b.slipOffsetBeats + leftLen,
      );
      final list = _trackClips[b.trackId] ?? <ArrangementClipBlock>[];
      final idx = list.indexWhere((c) => c.clipId == clipId);
      if (idx >= 0) {
        list.removeAt(idx);
        list.insertAll(idx, [left, right]);
      }
      _activeClipId = right.clipId;
      dispatchStudioEvent({
        'event_kind': 'split_arrangement_clip',
        'track_id': b.trackId,
        'clip_id': clipId,
        'split_bar': beatToMutationBar(splitBeat),
      });
      _notify();
    }
  }

  void splitSelectedTrackClipInHalf({double? atBeat}) {
    if (_activeClipId != null) {
      final b = _findClipBlock(_activeClipId!);
      if (b != null) {
        const minDur = ArrangerViewModel.minClipDurationBeats;
        final usePlayhead =
            atBeat != null &&
            atBeat >= b.startBeat + minDur &&
            atBeat <= b.startBeat + b.durationBeats - minDur &&
            (atBeat - b.startBeat).abs() > 1e-4;
        final targetBeat =
            usePlayhead ? atBeat : (b.startBeat + b.durationBeats / 2.0);
        splitArrangementClipAtBeat(_activeClipId!, targetBeat);
      }
    }
  }

  void resizeArrangementClip(
    String clipId,
    double newStart,
    double newDur, {
    bool commit = true,
  }) {
    final b = _findClipBlock(clipId);
    if (b != null) {
      final rawStart =
          (newStart.isNaN || newStart.isInfinite) ? b.startBeat : newStart;
      final rawDur =
          (newDur.isNaN || newDur.isInfinite) ? b.durationBeats : newDur;
      final safeStart = math.max(0.0, rawStart);
      final dur = math.max(ArrangerViewModel.minClipDurationBeats, rawDur);
      final updated = b.copyWith(
        startBeat: safeStart,
        durationBeats: dur,
        lengthBeats: dur,
      );
      _replaceClipBlock(updated);
      if (commit) {
        _resolveLastWinsOverlaps(b.trackId, clipId);
        dispatchStudioEvent({
          'event_kind': 'trim_arrangement_clip',
          'track_id': b.trackId,
          'clip_id': clipId,
          'new_start_bar': beatToMutationBar(updated.startBeat),
          'new_length_bars': durationBeatsToBarsAt(updated.startBeat, dur),
        });
      }
      _notify();
    }
  }

  void resizeArrangementClipRight(String id, double delta) =>
      trimArrangementClipEnd(id, delta);

  void resizeArrangementClipLeft(String id, double delta) =>
      trimArrangementClipStart(id, delta);

  void trimArrangementClipStart(
    String id,
    double delta, {
    double? newStart,
    double? newDur,
    double? newOffset,
    bool commit = false,
  }) {
    final b = _findClipBlock(id);
    if (b != null) {
      final safeDelta = (delta.isNaN || delta.isInfinite) ? 0.0 : delta;
      final clipEnd = b.startBeat + b.durationBeats;
      final calculatedStart = newStart ?? (b.startBeat + safeDelta);
      final safeStart =
          calculatedStart
              .clamp(
                0.0,
                math.max(0.0, clipEnd - ArrangerViewModel.minClipDurationBeats),
              )
              .toDouble();
      final actualDelta = safeStart - b.startBeat;
      final effectiveDur = math.max(
        ArrangerViewModel.minClipDurationBeats,
        clipEnd - safeStart,
      );
      final effectiveOffset = newOffset ?? (b.slipOffsetBeats + actualDelta);
      final updated = b.copyWith(
        startBeat: safeStart,
        durationBeats: effectiveDur,
        lengthBeats: effectiveDur,
        slipOffsetBeats: effectiveOffset,
      );
      _replaceClipBlock(updated);
      if (_activeDragClipId == id) {
        _activeDragGestureKind = ClipDragGestureKind.trimStart;
      } else if (!commit) {
        _resolveLastWinsOverlaps(b.trackId, id);
      }
      if (commit) {
        _resolveLastWinsOverlaps(b.trackId, id);
        if (onTrimClip != null) {
          onTrimClip!(
            trackId: b.trackId,
            clipId: id,
            newStartBar: beatToMutationBar(safeStart),
            newLengthBars: durationBeatsToBarsAt(safeStart, effectiveDur),
          );
        } else {
          _emitCommittedClipIntent(
            StudioIntentTrimClipStart(
              trackId: _resolveTrackId(b.trackId),
              clipId: _resolveClipId(id, trackId: b.trackId),
              newStart: Beat(safeStart),
            ),
          );
        }
      }
      _notify();
    }
  }

  void trimArrangementClipEnd(
    String id,
    double delta, {
    double? newEnd,
    bool commit = false,
  }) {
    final b = _findClipBlock(id);
    if (b != null) {
      final safeDelta = (delta.isNaN || delta.isInfinite) ? 0.0 : delta;
      final calculatedEnd =
          newEnd ?? (b.startBeat + b.durationBeats + safeDelta);
      final newDur = math.max(
        ArrangerViewModel.minClipDurationBeats,
        calculatedEnd - b.startBeat,
      );
      final updated = b.copyWith(durationBeats: newDur, lengthBeats: newDur);
      _replaceClipBlock(updated);
      if (_activeDragClipId == id) {
        _activeDragGestureKind = ClipDragGestureKind.trimEnd;
      } else if (!commit) {
        _resolveLastWinsOverlaps(b.trackId, id);
      }
      if (commit) {
        _resolveLastWinsOverlaps(b.trackId, id);
        if (onTrimClip != null) {
          onTrimClip!(
            trackId: b.trackId,
            clipId: id,
            newStartBar: beatToMutationBar(b.startBeat),
            newLengthBars: durationBeatsToBarsAt(b.startBeat, newDur),
          );
        } else {
          _emitCommittedClipIntent(
            StudioIntentTrimClipEnd(
              trackId: _resolveTrackId(b.trackId),
              clipId: _resolveClipId(id, trackId: b.trackId),
              newEnd: Beat(b.startBeat + newDur),
            ),
          );
        }
      }
      _notify();
    }
  }

  void slipArrangementClipContent(
    String clipId,
    double delta, {
    double? offset,
    bool commit = false,
  }) {
    final b = _findClipBlock(clipId);
    if (b != null) {
      final rawSlipOffset = offset ?? (b.slipOffsetBeats + delta);
      final clampedSlip =
          b.isAudioClip ? math.max(0.0, rawSlipOffset) : rawSlipOffset;
      final newSlipOffset = (clampedSlip * 10000.0).round() / 10000.0;
      final updated = b.copyWith(slipOffsetBeats: newSlipOffset);
      _replaceClipBlock(updated);
      _activeDragGestureKind = ClipDragGestureKind.slip;
      if (commit) {
        if (onSlipClip != null) {
          onSlipClip!(
            trackId: b.trackId,
            clipId: clipId,
            newSlipOffsetBeats: newSlipOffset,
          );
        } else {
          _emitCommittedClipIntent(
            StudioIntentSlipClipContent(
              trackId: _resolveTrackId(b.trackId),
              clipId: _resolveClipId(clipId, trackId: b.trackId),
              offset: Beat(newSlipOffset),
            ),
          );
        }
      }
      _notify();
    }
  }

  void trimArrangementClip(
    String clipId, {
    double? newStartBeat,
    double? newEndBeat,
    bool commit = true,
  }) {
    final b = _findClipBlock(clipId);
    if (b == null) return;
    if (newStartBeat != null) {
      trimArrangementClipStart(
        clipId,
        newStartBeat - b.startBeat,
        newStart: newStartBeat,
        commit: commit,
      );
    } else if (newEndBeat != null) {
      trimArrangementClipEnd(
        clipId,
        newEndBeat - (b.startBeat + b.durationBeats),
        newEnd: newEndBeat,
        commit: commit,
      );
    }
  }

  void slipArrangementClip(
    String clipId,
    double newSlipOffsetBeats, {
    bool commit = true,
  }) => slipArrangementClipContent(
    clipId,
    newSlipOffsetBeats,
    offset: newSlipOffsetBeats,
    commit: commit,
  );

  void setArrangementClipLoopLength(
    String clipId,
    double loopLengthBeats, {
    bool commit = true,
  }) => updateArrangementClipLoopLength(
    clipId,
    0.0,
    newLoopLength: loopLengthBeats,
    commit: commit,
  );

  void resetClipModifications(String clipId) {
    final b = _findClipBlock(clipId);
    if (b == null) return;
    final reset = b.copyWith(
      gainDb: 0.0,
      fadeInBeats: 0.0,
      fadeOutBeats: 0.0,
      slipOffsetBeats: 0.0,
      pitchSemitones: 0.0,
      isMuted: false,
      isReversed: false,
    );
    _replaceClipBlock(reset);
    dispatchStudioEvent(<String, Object?>{
      'event_kind': 'update_clip_properties',
      'track_id': b.trackId,
      'clip_id': clipId,
      'clip_label': b.label,
      'start_beat': b.startBeat,
      'gain_db': 0.0,
      'fade_in_beats': 0.0,
      'fade_out_beats': 0.0,
      'slip_offset_beats': 0.0,
      'pitch_semitones': 0.0,
      'muted': false,
      'reverse': false,
    });
    _notify();
  }

  void updateArrangementClipLoopLength(
    String clipId,
    double delta, {
    double? newLoopLength,
    bool commit = false,
  }) {
    final b = _findClipBlock(clipId);
    if (b != null) {
      final safeLen = math.max(
        ArrangerViewModel.minClipDurationBeats,
        newLoopLength ?? (b.loopLengthBeats + delta),
      );
      final updated = b.copyWith(loopLengthBeats: safeLen);
      _replaceClipBlock(updated);
      if (commit) {
        dispatchStudioEvent({
          'event_kind': 'update_clip_properties',
          'track_id': b.trackId,
          'clip_id': clipId,
          'clip_label': b.label,
          'start_beat': b.startBeat,
          'loop_enabled': true,
          'loop_length_beats': safeLen,
          'loop_bars': safeLen / _beatsPerBar,
        });
      }
      _notify();
    }
  }

  static double _firstFreeBeatAtOrAfter(
    List<ArrangementClipBlock> existing,
    double minStartBeat,
    double durationBeats,
  ) {
    final sorted = List<ArrangementClipBlock>.from(existing)
      ..sort((a, b) => a.startBeat.compareTo(b.startBeat));
    var candidate = minStartBeat;
    for (final c in sorted) {
      final end = c.startBeat + c.durationBeats;
      if (candidate + durationBeats <=
          c.startBeat + ArrangerViewModel.overlapEpsilonBeats) {
        break;
      }
      if (end > candidate + ArrangerViewModel.overlapEpsilonBeats) {
        candidate = end;
      }
    }
    return candidate;
  }

  void duplicateArrangementClip(String clipId, {double? targetStartBeat}) {
    final b = _findClipBlock(clipId);
    if (b != null) {
      _pushUndo();
      String ownerKey = b.trackId;
      for (final entry in _trackClips.entries) {
        if (entry.value.any((ArrangementClipBlock c) => c.clipId == clipId)) {
          ownerKey = entry.key;
          break;
        }
      }
      final existingList = List<ArrangementClipBlock>.from(
        clipsForTrack(ownerKey),
      );
      final existingIds =
          existingList.map((ArrangementClipBlock c) => c.clipId).toSet();
      String dupId = '${clipId}_dup';
      int suffix = 2;
      while (existingIds.contains(dupId)) {
        dupId = '${clipId}_dup$suffix';
        suffix++;
      }
      final resolvedStart =
          targetStartBeat != null
              ? math.max(0.0, targetStartBeat)
              : _firstFreeBeatAtOrAfter(
                existingList,
                b.startBeat + b.durationBeats,
                b.durationBeats,
              );
      final dup = b.copyWith(
        clipId: dupId,
        trackId: ownerKey,
        startBeat: resolvedStart,
      );
      _preservedMutationClips.clear();
      _inClipMutationDispatch = true;
      final matchingKeys = <String>[
        for (final entry in _trackClips.entries)
          if (entry.value.any((ArrangementClipBlock c) => c.clipId == clipId))
            entry.key,
      ];
      if (matchingKeys.isEmpty) matchingKeys.add(ownerKey);
      for (final k in matchingKeys) {
        final base =
            (_trackClips[k] != null && _trackClips[k]!.isNotEmpty)
                ? _trackClips[k]!
                : List<ArrangementClipBlock>.from(existingList);
        _trackClips[k] = base;
        if (!base.any((ArrangementClipBlock c) => c.clipId == dupId)) {
          base.add(dup.copyWith(trackId: k));
          _resolveLastWinsOverlaps(k, dupId);
        }
      }
      if (targetStartBeat != null) {
        dispatchStudioEvent({
          'event_kind': 'paste_arrangement_clip',
          'track_id': ownerKey,
          'clip_id': clipId,
          'new_start_bar': beatToMutationBar(resolvedStart),
        });
      } else {
        dispatchStudioEvent({
          'event_kind': 'duplicate_arrangement_clip',
          'track_id': ownerKey,
          'clip_id': clipId,
        });
      }
      _preservedMutationClips.clear();
      for (final k in matchingKeys) {
        final current = clipsForTrack(k);
        if (current.length <= existingList.length) {
          final list = _trackClips.putIfAbsent(
            k,
            () => List<ArrangementClipBlock>.from(existingList),
          );
          if (!list.any((ArrangementClipBlock c) => c.clipId == dupId)) {
            list.add(dup.copyWith(trackId: k));
            _resolveLastWinsOverlaps(k, dupId);
          }
        }
      }
      _notify();
    }
  }

  void pasteClipboardClip({double? playheadBeat, String? targetTrackId}) {
    final src =
        _clipboardClip ??
        (_activeClipId != null ? _findClipBlock(_activeClipId!) : null);
    if (src == null) return;
    _pushUndo();
    final srcClipId = src.clipId;
    final srcTrackId = src.trackId;
    final destTrackId = targetTrackId ?? srcTrackId;
    final existing = clipsForTrack(destTrackId);
    final existingIds =
        existing.map((ArrangementClipBlock c) => c.clipId).toSet();
    String pastedId = '${srcClipId}_paste';
    int suffix = 2;
    while (existingIds.contains(pastedId)) {
      pastedId = '${srcClipId}_paste$suffix';
      suffix++;
    }
    final desiredStart =
        (playheadBeat != null && playheadBeat >= 0.0)
            ? playheadBeat
            : src.startBeat + src.durationBeats;
    final targetStart = math.max(0.0, desiredStart);
    final newStartBar = beatToMutationBar(targetStart);
    final pasted = src.copyWith(
      clipId: pastedId,
      trackId: destTrackId,
      startBeat: targetStart,
    );
    _trackClips
        .putIfAbsent(destTrackId, () => <ArrangementClipBlock>[])
        .add(pasted);
    _resolveLastWinsOverlaps(destTrackId, pastedId);
    if (onPasteClip != null) {
      onPasteClip!(
        trackId: srcTrackId,
        clipId: srcClipId,
        targetBeat: targetStart,
        newStartBar: newStartBar,
        targetTrackId: destTrackId,
      );
    } else {
      dispatchStudioEvent(<String, Object?>{
        'event_kind': 'paste_arrangement_clip',
        'track_id': srcTrackId,
        'clip_id': srcClipId,
        'target_beat': targetStart,
        'new_start_bar': newStartBar,
        'target_track_id': destTrackId,
      });
    }
    _activeClipId = pastedId;
    _notify();
  }

  void toggleArrangementClipMute(String clipId) {
    final b = _findClipBlock(clipId);
    if (b == null) return;
    final updated = b.copyWith(isMuted: !b.isMuted);
    _replaceClipBlock(updated);
    dispatchStudioEvent({
      'event_kind': 'set_clip_muted',
      'track_id': b.trackId,
      'clip_id': clipId,
      'muted': updated.isMuted,
    });
    _notify();
  }

  void updateArrangementClipGainDb(String clipId, double gainDb) {
    final b = _findClipBlock(clipId);
    if (b == null) return;
    final updated = b.copyWith(gainDb: gainDb.clamp(-24.0, 12.0));
    _replaceClipBlock(updated);
    dispatchStudioEvent({
      'event_kind': 'update_clip_gain_and_tension',
      'track_id': b.trackId,
      'clip_id': clipId,
      'gain_db': updated.gainDb,
      'curve_tension': updated.tension,
    });
    if (_findClipBlock(clipId) == null) {
      insertClipBlock(updated);
    } else {
      _replaceClipBlock(updated);
    }
    _notify();
  }

  void updateArrangementClipFadeIn(String clipId, double delta) =>
      _updateFade(clipId, fadeInDelta: delta);
  void updateArrangementClipFadeOut(String clipId, double delta) =>
      _updateFade(clipId, fadeOutDelta: delta);

  void _updateFade(String clipId, {double? fadeInDelta, double? fadeOutDelta}) {
    final b = _findClipBlock(clipId);
    if (b == null) return;
    final double inB =
        fadeInDelta != null
            ? (b.fadeInBeats + fadeInDelta)
                .clamp(0.0, math.max(0.0, b.durationBeats - b.fadeOutBeats))
                .toDouble()
            : b.fadeInBeats;
    final double outB =
        fadeOutDelta != null
            ? (b.fadeOutBeats + fadeOutDelta)
                .clamp(0.0, math.max(0.0, b.durationBeats - inB))
                .toDouble()
            : b.fadeOutBeats;
    final updated = b.copyWith(fadeInBeats: inB, fadeOutBeats: outB);
    _preservedMutationClips.clear();
    _replaceClipBlock(updated);
    dispatchStudioEvent({
      'event_kind': 'update_clip_fade',
      'track_id': b.trackId,
      'clip_id': clipId,
      'fade_in_beats': inB,
      'fade_out_beats': outB,
    });
    if (_findClipBlock(clipId) == null) {
      insertClipBlock(updated);
    } else {
      _replaceClipBlock(updated);
    }
    _notify();
  }

  /// Updates a clip's gain / curve tension. Drags pass `commit: false` for a local preview and
  /// call [commitArrangementClipGainAndTension] once on release, so a gesture is one edit.
  void updateArrangementClipTensionAndGain(
    String clipId, {
    double deltaTension = 0.0,
    double deltaGainDb = 0.0,
    bool commit = true,
  }) {
    final b = _findClipBlock(clipId);
    if (b == null) return;
    _replaceClipBlock(
      b.copyWith(
        tension: (b.tension + deltaTension).clamp(-1.0, 1.0),
        gainDb: (b.gainDb + deltaGainDb).clamp(-24.0, 12.0),
      ),
    );
    if (commit) commitArrangementClipGainAndTension(clipId);
    _notify();
  }

  /// Writes the clip's current gain / curve tension to the song once.
  void commitArrangementClipGainAndTension(String clipId) {
    final current = _findClipBlock(clipId);
    if (current == null) return;
    dispatchStudioEvent({
      'event_kind': 'update_clip_gain_and_tension',
      'track_id': current.trackId,
      'clip_id': clipId,
      'gain_db': current.gainDb,
      'curve_tension': current.tension,
    });
    if (_findClipBlock(clipId) == null) {
      insertClipBlock(current);
    } else {
      _replaceClipBlock(current);
    }
    _notify();
  }
}
