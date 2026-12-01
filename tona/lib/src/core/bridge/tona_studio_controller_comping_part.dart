part of 'tona_studio_controller.dart';

final Expando<Map<String, List<ActiveCompSegment>>> _trackCompSegmentsExpando =
    Expando<Map<String, List<ActiveCompSegment>>>('TonaTrackCompSegments');
final Expando<Map<String, int>> _trackCompCounterExpando =
    Expando<Map<String, int>>('TonaTrackCompCounters');
typedef _PreparedCompRequest =
    ({
      String cleanTrackIdent,
      int previousCounter,
      String fallbackCompPath,
      double clampedXfadeMs,
      int sliceCount,
      Map<String, Object?> payload,
    });

extension TonaStudioControllerCompingExt on TonaStudioController {
  Map<String, List<ActiveCompSegment>> get _compSegmentsByTrack =>
      _trackCompSegmentsExpando[this] ??= <String, List<ActiveCompSegment>>{};

  Map<String, int> get _compCounterByTrack =>
      _trackCompCounterExpando[this] ??= <String, int>{};

  /// Returns the active ordered non-overlapping multi-take comp slices for [trackId] (`M39.4`).
  List<ActiveCompSegment> activeCompSegmentsForTrack(String trackId) {
    final clean = sanitizeCompTrackIdent(trackId);
    return List<ActiveCompSegment>.unmodifiable(
      _compSegmentsByTrack[clean] ?? const <ActiveCompSegment>[],
    );
  }

  /// Selects a time-range slice from a take lane (`take1`, `take2`, `take3`, ...) for [trackId],
  /// trimming/splitting any overlapping comp slices (last-selected wins) (`M39.4`).
  void selectTakeCompSegment({
    required String trackId,
    required ActiveCompSegment segment,
  }) {
    if (segment.endBeat <= segment.startBeat) return;
    final clean = sanitizeCompTrackIdent(trackId);
    final existing = _compSegmentsByTrack[clean] ?? const <ActiveCompSegment>[];
    final next = <ActiveCompSegment>[];
    for (final cur in existing) {
      if (cur.endBeat <= segment.startBeat ||
          cur.startBeat >= segment.endBeat) {
        next.add(cur);
      } else {
        if (cur.startBeat < segment.startBeat) {
          next.add(
            ActiveCompSegment(
              takeId: cur.takeId,
              startBeat: cur.startBeat,
              endBeat: segment.startBeat,
              sampleOffsetBeats: cur.sampleOffsetBeats,
              crossfadeMs: cur.crossfadeMs,
            ),
          );
        }
        if (cur.endBeat > segment.endBeat) {
          final delta = segment.endBeat - cur.startBeat;
          next.add(
            ActiveCompSegment(
              takeId: cur.takeId,
              startBeat: segment.endBeat,
              endBeat: cur.endBeat,
              sampleOffsetBeats: cur.sampleOffsetBeats + delta,
              crossfadeMs: cur.crossfadeMs,
            ),
          );
        }
      }
    }
    next.add(segment);
    next.sort(
      (ActiveCompSegment a, ActiveCompSegment b) =>
          a.startBeat.compareTo(b.startBeat),
    );
    _compSegmentsByTrack[clean] = next;
    setHoverInfo(
      'Comp slice: ${segment.takeId} [${segment.startBeat.toStringAsFixed(1)}..${segment.endBeat.toStringAsFixed(1)}]',
    );
    notifyStudioChanged();
  }

  static const String _kCompPathField = 'comp_path';
  static const String _kRenderCompTakesKind = 'render_comp_takes';
  static const String _kDispatchStudioEventCmd = 'dispatch_studio_event';

  /// Handles internal [kWorkerSampleCasRefsSyncType] and [kWorkerTakeCasRecordedType] events
  /// emitted by `StudioBridgeWeb`, returning `true` when handled (`M40.8c`).
  bool dispatchWorkerInternalCasSyncEvent(Map<String, Object?> msg) {
    final type = (msg['type'] as String? ?? '').trim();
    if (type == kWorkerSampleCasRefsSyncType) {
      if (ingestRustSampleCasRefs(msg[kSampleCasRefsField])) {
        notifyStudioChanged();
      }
      return true;
    }
    if (type == kWorkerTakeCasRecordedType) {
      final path =
          ((msg['logicalPath'] ?? msg['logical_path']) as String? ?? '').trim();
      final sha =
          ((msg['sha256'] ?? msg['sha256_hex']) as String? ?? '').trim();
      if (recordHydratedCollabSampleCasRef(path, sha)) {
        notifyStudioChanged();
      }
      return true;
    }
    return false;
  }

  String? _extractCanonicalCompPathFromResponse(Map<Object?, Object?> resp) {
    for (final candidate in <Object?>[
      resp[_kCompPathField],
      (resp['document_updated'] as Map<Object?, Object?>?)?[_kCompPathField],
      (resp['documentUpdated'] as Map<Object?, Object?>?)?[_kCompPathField],
    ]) {
      final path = (candidate as String? ?? '').trim();
      if (path.isNotEmpty) return path;
    }
    return null;
  }

  String? _extractCompBridgeError(Map<Object?, Object?> resp) {
    final status = (resp['status'] as String? ?? '').trim().toLowerCase();
    final rawErr = resp['error'];
    final hasErr =
        rawErr != null &&
        rawErr != false &&
        (rawErr is! String || rawErr.trim().isNotEmpty);
    if (status != 'error' && !hasErr) return null;
    final msg = (resp['message'] ?? rawErr)?.toString().trim() ?? '';
    return msg.isNotEmpty ? msg : 'Failed to render multi-take comp';
  }

  String _adoptCanonicalCompResponse({
    required Map<Object?, Object?> resp,
    required String cleanTrackIdent,
    required String fallbackCompPath,
  }) {
    final docRefs = extractWebDocumentSampleCasRefs(resp);
    if (docRefs != null) ingestRustSampleCasRefs(docRefs);
    final explicit = _extractCanonicalCompPathFromResponse(resp);
    if (explicit != null) {
      final idx = parseTrackCompIndexFromPath(explicit, cleanTrackIdent);
      if (idx != null && idx > (_compCounterByTrack[cleanTrackIdent] ?? 0)) {
        _compCounterByTrack[cleanTrackIdent] = idx;
      }
      return explicit;
    }
    final postMax = resolveMaxExistingCompIndex(
      cleanTrackIdent: cleanTrackIdent,
      casPaths: collabSampleCasRefs.keys,
      source: _sourceCode,
      counter: _compCounterByTrack[cleanTrackIdent] ?? 0,
    );
    final fbIdx =
        parseTrackCompIndexFromPath(fallbackCompPath, cleanTrackIdent) ?? 0;
    if (postMax > fbIdx) {
      _compCounterByTrack[cleanTrackIdent] = postMax;
      return 'audio/rec/${cleanTrackIdent}_comp$postMax.wav';
    }
    return fallbackCompPath;
  }

  /// Resolves the canonical recorded/CAS audio sample path for `(trackId, takeId)` (`M40.8c`).
  String resolveTakeSamplePath(String trackId, String takeId) {
    final rawTake = takeId.trim().replaceAll('\\', '/');
    if (rawTake.isEmpty) return '';
    if (rawTake.contains('/') ||
        (rawTake.contains('.') &&
            resolveBuiltinSampleWebUrl(rawTake).isNotEmpty)) {
      return rawTake;
    }
    final clean = sanitizeCompTrackIdent(trackId);
    final defaultPath = 'audio/rec/${clean}_$rawTake.wav';
    if (collabSampleCasRefs.containsKey(defaultPath)) return defaultPath;
    final targetStem = '${clean}_${rawTake.toLowerCase()}';
    String? suffixMatch;
    for (final rawCand in <String>[
      ...collabSampleCasRefs.keys,
      for (final u in uploadedSamples) u.fileName,
      for (final c in clipsForTrack(trackId))
        if (c.samplePath != null) c.samplePath!,
    ]) {
      final cand = rawCand.trim().replaceAll('\\', '/');
      if (cand.isEmpty) continue;
      final base = cand.split('/').last.toLowerCase();
      if (base.contains('_comp')) continue;
      final dot = base.lastIndexOf('.');
      final stem = dot > 0 ? base.substring(0, dot) : base;
      if (stem == targetStem) return cand;
      if (suffixMatch == null &&
          stem.endsWith('_$targetStem') &&
          !arrangementTrackStrips.any((t) {
            final tc = sanitizeCompTrackIdent(t.trackId);
            return tc != clean && stem.startsWith('${tc}_take');
          })) {
        suffixMatch = cand;
      }
    }
    return suffixMatch ?? defaultPath;
  }

  _PreparedCompRequest? _prepareRenderCompTakesPayload(
    String trackId,
    double crossfadeMs,
  ) {
    final clean = sanitizeCompTrackIdent(trackId);
    final segs = _compSegmentsByTrack[clean];
    if (segs == null || segs.isEmpty) return null;
    final prevCounter = _compCounterByTrack[clean] ?? 0;
    final nextNum =
        resolveMaxExistingCompIndex(
          cleanTrackIdent: clean,
          casPaths: collabSampleCasRefs.keys,
          source: _sourceCode,
          counter: prevCounter,
        ) +
        1;
    _compCounterByTrack[clean] = nextNum;
    final fallbackPath = 'audio/rec/${clean}_comp$nextNum.wav';
    final clampedXfade = crossfadeMs.clamp(0.0, 200.0).toDouble();
    final segPayloads = <Map<String, Object>>[
      for (final s in segs)
        <String, Object>{
          'take_path': resolveTakeSamplePath(trackId, s.takeId),
          'take_id': s.takeId,
          'start_beat': s.startBeat,
          'end_beat': s.endBeat,
          'source_offset_beats': s.sampleOffsetBeats,
        },
    ];
    return (
      cleanTrackIdent: clean,
      previousCounter: prevCounter,
      fallbackCompPath: fallbackPath,
      clampedXfadeMs: clampedXfade,
      sliceCount: segs.length,
      payload: <String, Object?>{
        'event_kind': _kRenderCompTakesKind,
        'track_id': trackId,
        _kCompPathField: fallbackPath,
        'crossfade_ms': clampedXfade,
        'segments': segPayloads,
      },
    );
  }

  String? _finalizeCompDispatchResponse(
    _PreparedCompRequest prep,
    Map<Object?, Object?> resp, {
    bool publishInBackground = true,
  }) {
    if (_isDisposed) return null;
    final errMsg = _extractCompBridgeError(resp);
    if (errMsg != null) {
      final fbIdx = parseTrackCompIndexFromPath(
        prep.fallbackCompPath,
        prep.cleanTrackIdent,
      );
      if (fbIdx != null && _compCounterByTrack[prep.cleanTrackIdent] == fbIdx) {
        _compCounterByTrack[prep.cleanTrackIdent] = prep.previousCounter;
      }
      _errorMessage = errMsg;
      debugPrint('[commitMultiTakeComp] $errMsg');
      setHoverInfo('Comp failed: $errMsg');
      notifyStudioChanged();
      return null;
    }
    final canonical = _adoptCanonicalCompResponse(
      resp: resp,
      cleanTrackIdent: prep.cleanTrackIdent,
      fallbackCompPath: prep.fallbackCompPath,
    );
    if (publishInBackground && hasActiveCollabSampleSyncSession) {
      unawaited(publishRecordedOrCompedCollabAsset(canonical));
    }
    setHoverInfo(
      'Committed multi-take comp $canonical (${prep.sliceCount} slices, ${prep.clampedXfadeMs.toStringAsFixed(1)}ms equal-power xfade)',
    );
    notifyStudioChanged();
    return canonical;
  }

  /// Renders and commits selected multi-take slices into `audio/rec/<track>_comp<N>.wav` (`M39.4`, `M40.8c`).
  String? commitMultiTakeComp({
    required String trackId,
    double crossfadeMs = 4.0,
  }) {
    final prep = _prepareRenderCompTakesPayload(trackId, crossfadeMs);
    if (prep == null) return null;
    if (bridge.isNativeFfiBound) {
      final raw = bridge.executeNativeCommandSync(<String, Object?>{
        'cmd': _kDispatchStudioEventCmd,
        'event': recordAndForwardStudioEvent(prep.payload),
      });
      final normalized = TonaStudioController._normalizeBridgeResponse(raw);
      _applyBridgeResponse(normalized);
      return _finalizeCompDispatchResponse(prep, normalized);
    }
    if (webBridge != null) {
      unawaited(
        _dispatchAndApplyBridgeEventAsync(prep.payload).then(
          (Map<Object?, Object?> resp) =>
              _finalizeCompDispatchResponse(prep, resp),
        ),
      );
      notifyStudioChanged();
      return prep.fallbackCompPath;
    }
    dispatchStudioEvent(prep.payload);
    return _finalizeCompDispatchResponse(prep, const <String, Object?>{
      'status': 'ok',
    });
  }

  /// Async [commitMultiTakeComp] awaiting canonical `'comp_path'` and collab CAS publish (`M40.8c`).
  Future<String?> commitMultiTakeCompAsync({
    required String trackId,
    double crossfadeMs = 4.0,
  }) async {
    final prep = _prepareRenderCompTakesPayload(trackId, crossfadeMs);
    if (prep == null) return null;
    final resp = await _dispatchAndApplyBridgeEventAsync(prep.payload);
    final canonical = _finalizeCompDispatchResponse(
      prep,
      resp,
      publishInBackground: false,
    );
    if (canonical != null && !_isDisposed && hasActiveCollabSampleSyncSession) {
      await publishRecordedOrCompedCollabAsset(canonical);
    }
    return canonical;
  }

  /// Clears staged comp take selections for [trackId] (`M39.4`).
  void clearTakeCompSegments(String trackId) {
    final clean = sanitizeCompTrackIdent(trackId);
    _compSegmentsByTrack.remove(clean);
    notifyStudioChanged();
  }
}
