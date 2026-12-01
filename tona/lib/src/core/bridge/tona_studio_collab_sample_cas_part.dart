part of 'tona_studio_deeplink_jj_part.dart';

/// Pluggable HTTP/worker binary blob client for `#s=<hash>` collaborator sample sync (`M39.4`).
class CollabSampleSyncTransport {
  const CollabSampleSyncTransport({this.uploadSampleBlob, this.fetchCasBlob});

  /// Uploads binary WAV bytes to `POST /api/samples/upload` + `PUT /api/tona/blobs/<sha256>`
  /// and returns the verified 64-character lowercase SHA-256 hex digest.
  final Future<String?> Function({
    required String sessionId,
    required String logicalPath,
    required Uint8List wavBytes,
    required String serverBaseUrl,
  })?
  uploadSampleBlob;

  /// Downloads verified binary audio bytes from `GET /api/tona/blobs/<sha256>`.
  final Future<Uint8List?> Function({
    required String sessionId,
    required String sha256Hex,
    required String serverBaseUrl,
  })?
  fetchCasBlob;
}

class _CollabSampleCasRuntimeState {
  CollabSampleSyncTransport? transport;
  final Map<String, String> casRefsByPath = <String, String>{};
  final Map<String, String> hydratedShaByPath = <String, String>{};
  final Set<String> hydratedSha256Set = <String>{};
  final Set<String> inFlightSha256Set = <String>{};
  final Set<String> announcedLogicalPaths = <String>{};
  StreamSubscription<Map<String, Object?>>? webBridgeCasSub;
}

final Expando<_CollabSampleCasRuntimeState> _collabSampleCasExpando =
    Expando<_CollabSampleCasRuntimeState>('TonaCollabSampleCasState');

_CollabSampleCasRuntimeState _sampleCasStateFor(
  TonaStudioController controller,
) {
  return _collabSampleCasExpando[controller] ??= _CollabSampleCasRuntimeState();
}

bool _isValidSha256HexString(String raw) {
  if (raw.length != 64) return false;
  for (int i = 0; i < 64; i++) {
    final c = raw.codeUnitAt(i);
    final ok =
        (c >= 0x30 && c <= 0x39) ||
        (c >= 0x61 && c <= 0x66) ||
        (c >= 0x41 && c <= 0x46);
    if (!ok) return false;
  }
  return true;
}

String? _extractSha256FromCasRef(String rawRef) {
  final clean = rawRef.trim();
  if (_isValidSha256HexString(clean)) return clean.toLowerCase();
  final base = clean.split('/').last.replaceAll('.wav', '').trim();
  if (_isValidSha256HexString(base)) return base.toLowerCase();
  return null;
}

const String _kRustFreezeCasPrefix = 'audio/freeze/';
const String _kAudioRecPrefix = 'audio/rec/';
const String _kAudioCompPrefix = 'audio/comp/';
const String _kWavSuffix = '.wav';
const String _kCompInfix = '_comp';
const List<String> _kSampleDirPrefixes = <String>[
  'assets/samples/',
  'assets/audio/',
  'samples/',
];

String _normalizeCasRefPath(String rawPath) {
  var clean = rawPath.trim().replaceAll('"', '').replaceAll('\\', '/');
  while (clean.startsWith('./')) {
    clean = clean.substring(2);
  }
  while (clean.startsWith('/')) {
    clean = clean.substring(1);
  }
  return clean.toLowerCase();
}

String _stripSampleFolderPrefix(String normLower) {
  var value = normLower;
  var changed = true;
  while (changed) {
    changed = false;
    for (final prefix in _kSampleDirPrefixes) {
      if (value.startsWith(prefix)) {
        value = value.substring(prefix.length);
        changed = true;
        break;
      }
    }
  }
  return value;
}

/// Resamples cached waveform [source] peaks to [bucketCount] max-amplitude buckets (`M40.8c`).
List<double> resampleWaveformPeakBuckets(List<double> source, int bucketCount) {
  final target = bucketCount.clamp(1, 2048);
  if (source.isEmpty) return const <double>[];
  if (source.length == target) return source;
  return List<double>.unmodifiable(
    List<double>.generate(target, (int i) {
      final start = (i * source.length) ~/ target;
      final end = ((i + 1) * source.length) ~/ target;
      if (end <= start) return source[start.clamp(0, source.length - 1)];
      var maxVal = 0.0;
      for (int j = start; j < end; j++) {
        if (source[j] > maxVal) maxVal = source[j];
      }
      return maxVal;
    }),
  );
}

bool _isRetirableRustFreezeCasPath(String rawPath) =>
    _normalizeCasRefPath(rawPath).startsWith(_kRustFreezeCasPrefix);

/// Parses `<N>` from `<track>_comp<N>.wav`, `audio/rec/<track>_comp<N>.wav`, or
/// `audio/comp/<track>_comp<N>.wav` using pure character matching (`M40.8c`).
int? parseTrackCompIndexFromPath(String rawPath, String cleanTrackIdent) {
  final norm = _normalizeCasRefPath(rawPath);
  final ident = cleanTrackIdent.trim().toLowerCase();
  if (!norm.endsWith(_kWavSuffix) || ident.isEmpty) return null;
  final barePrefix = '$ident$_kCompInfix';
  final String stem;
  if (norm.startsWith(_kAudioRecPrefix)) {
    stem = norm.substring(
      _kAudioRecPrefix.length,
      norm.length - _kWavSuffix.length,
    );
  } else if (norm.startsWith(_kAudioCompPrefix)) {
    stem = norm.substring(
      _kAudioCompPrefix.length,
      norm.length - _kWavSuffix.length,
    );
  } else if (!norm.contains('/')) {
    stem = norm.substring(0, norm.length - _kWavSuffix.length);
  } else {
    return null;
  }
  if (!stem.startsWith(barePrefix)) return null;
  final numPart = stem.substring(barePrefix.length);
  if (numPart.isEmpty) return null;
  for (int i = 0; i < numPart.length; i++) {
    final c = numPart.codeUnitAt(i);
    if (c < 0x30 || c > 0x39) return null;
  }
  return int.tryParse(numPart);
}

bool _isPathTokenDelimiter(int codeUnit) =>
    codeUnit <= 0x20 ||
    codeUnit == 0x22 ||
    codeUnit == 0x27 ||
    codeUnit == 0x28 ||
    codeUnit == 0x29 ||
    codeUnit == 0x2C ||
    codeUnit == 0x3B ||
    codeUnit == 0x7B ||
    codeUnit == 0x7D;

/// Computes `max(existing comp index across casPaths + source, counter)` for [cleanTrackIdent] (`M40.8c`).
int resolveMaxExistingCompIndex({
  required String cleanTrackIdent,
  required Iterable<String> casPaths,
  required String source,
  required int counter,
}) {
  final ident = cleanTrackIdent.trim().toLowerCase();
  int maxIdx = counter > 0 ? counter : 0;
  if (ident.isEmpty) return maxIdx;
  void consider(String candidate) {
    final parsed = parseTrackCompIndexFromPath(candidate, ident);
    if (parsed != null && parsed > maxIdx) maxIdx = parsed;
  }

  for (final path in casPaths) {
    consider(path);
  }
  for (final refPath in extractReferencedAudioPathsFromScript(source)) {
    consider(refPath);
  }
  if (source.toLowerCase().contains(_kCompInfix)) {
    for (final rawLine in source.split('\n')) {
      final commentIdx = rawLine.indexOf('//');
      final line = commentIdx >= 0 ? rawLine.substring(0, commentIdx) : rawLine;
      if (!line.toLowerCase().contains(_kCompInfix)) continue;
      int start = -1;
      for (int i = 0; i <= line.length; i++) {
        final isDelim =
            i == line.length || _isPathTokenDelimiter(line.codeUnitAt(i));
        if (!isDelim && start < 0) {
          start = i;
        } else if (isDelim && start >= 0) {
          final prev = line.substring(0, start).trimRight();
          if (!prev.endsWith('name:')) {
            consider(line.substring(start, i));
          }
          start = -1;
        }
      }
    }
  }
  return maxIdx;
}

bool _hasAudioFileExtension(String path) {
  final lower = path.toLowerCase();
  const exts = <String>['.wav', '.flac', '.mp3', '.ogg', '.aiff', '.m4a'];
  for (final ext in exts) {
    if (lower.endsWith(ext)) return true;
  }
  return false;
}

/// Pure character-loop scanner extracting deduplicated audio file paths referenced by `Audio(...)`,
/// `Sample(...)`, `Sampler(...)`, and `song { <track> <pos> "<path>" }` rows (`M39.4`).
List<String> extractReferencedAudioPathsFromScript(String source) {
  final seen = <String>{};
  final out = <String>[];
  void addPath(String raw) {
    final clean = raw.trim();
    if (clean.isNotEmpty && seen.add(clean)) {
      out.add(clean);
    }
  }

  final lines = source.split('\n');
  for (final rawLine in lines) {
    final commentIdx = rawLine.indexOf('//');
    final line =
        (commentIdx >= 0 ? rawLine.substring(0, commentIdx) : rawLine).trim();
    if (line.isEmpty || line.startsWith('marker ')) continue;
    int pos = 0;
    while (pos < line.length) {
      final quote = line.codeUnitAt(pos);
      if (quote == 0x22 || quote == 0x27) {
        final end = line.indexOf(String.fromCharCode(quote), pos + 1);
        if (end > pos + 1) {
          final before = line.substring(0, pos).trimRight();
          final candidate = line.substring(pos + 1, end).trim();
          final isNameProp = before.endsWith('name:');
          final isAudioCtor =
              before.endsWith('Audio(') ||
              before.endsWith('Sample(') ||
              before.endsWith('Sampler(') ||
              before.endsWith('sample:') ||
              before.endsWith('file:') ||
              before.endsWith('path:');
          if (!isNameProp &&
              (isAudioCtor || _hasAudioFileExtension(candidate))) {
            addPath(candidate);
          }
          pos = end + 1;
          continue;
        }
      }
      pos += 1;
    }
  }
  return out;
}

/// `#s=<hash>` collaborator binary CAS sample sync extension on [TonaStudioController] (`M39.4`).
extension TonaStudioCollabSampleCasExt on TonaStudioController {
  /// Returns `true` when an active `#s=<hash>` collaborative session or custom CAS transport is bound.
  bool get hasActiveCollabSampleSyncSession {
    final casState = _sampleCasStateFor(this);
    if (casState.transport != null || isWsSessionConnected) return true;
    final wb = webBridge;
    if (wb != null) {
      final proj = wb.projectId.trim().toLowerCase();
      return proj.isNotEmpty && proj != 'local' && proj != 'default_project';
    }
    final uriHash = CollabViewModel.extractSessionHashFromUri(Uri.base);
    return uriHash != null && uriHash.isNotEmpty;
  }

  /// Configures the binary blob upload/download transport for `#s=<hash>` sample sync (`M39.4`).
  void setCollabSampleSyncTransport(CollabSampleSyncTransport? transport) {
    _sampleCasStateFor(this).transport = transport;
  }

  /// Known `logicalPath -> sha256Hex` sample CAS asset mappings for the active session (`M39.4`).
  Map<String, String> get collabSampleCasRefs {
    final casState = _sampleCasStateFor(this);
    if (webBridge != null && casState.webBridgeCasSub == null) {
      bindWebBridgeCollabSampleCasEvents();
    }
    return Map<String, String>.unmodifiable(casState.casRefsByPath);
  }

  /// Records a remote or local `logicalPath -> sha256Hex` CAS reference for sync resolution (`M39.4`).
  void registerCollabSampleCasRef(String logicalPath, String sha256Hex) {
    final cleanPath = logicalPath.trim();
    final cleanSha = _extractSha256FromCasRef(sha256Hex);
    if (cleanPath.isEmpty ||
        cleanSha == null ||
        isPlaceholderSamplePathHash(cleanPath, cleanSha)) {
      return;
    }
    _sampleCasStateFor(this).casRefsByPath[cleanPath] = cleanSha;
  }

  /// Records a locally recorded/hydrated take `logicalPath -> sha256Hex` pair and returns `true` if updated (`M40.8c`).
  bool recordHydratedCollabSampleCasRef(String logicalPath, String sha256Hex) {
    final cleanPath = logicalPath.trim();
    final cleanSha = _extractSha256FromCasRef(sha256Hex);
    if (cleanPath.isEmpty ||
        cleanSha == null ||
        isPlaceholderSamplePathHash(cleanPath, cleanSha)) {
      return false;
    }
    final casState = _sampleCasStateFor(this);
    final prev = casState.casRefsByPath[cleanPath];
    casState.casRefsByPath[cleanPath] = cleanSha;
    casState.hydratedShaByPath[cleanPath] = cleanSha;
    casState.hydratedSha256Set.add(cleanSha);
    return prev != cleanSha;
  }

  /// Returns `true` when [rawPath] (or its normalized/basename path) is tracked in [collabSampleCasRefs]
  /// under a real content-addressed SHA-256 digest (`M40.8c`).
  bool hasCollabSampleCasRef(String rawPath) {
    final norm = _normalizeCasRefPath(rawPath);
    if (norm.isEmpty) return false;
    final strippedBuiltin = _stripSampleFolderPrefix(norm);
    final baseName = norm.split('/').last;
    final refs = _sampleCasStateFor(this).casRefsByPath;
    final directSha = refs[rawPath.trim()];
    if (directSha != null &&
        !isPlaceholderSamplePathHash(rawPath.trim(), directSha)) {
      return true;
    }
    for (final entry in refs.entries) {
      if (isPlaceholderSamplePathHash(entry.key, entry.value)) continue;
      final normKey = _normalizeCasRefPath(entry.key);
      if (normKey == norm) return true;
      if (strippedBuiltin.isNotEmpty &&
          _stripSampleFolderPrefix(normKey) == strippedBuiltin) {
        return true;
      }
      if (!normKey.contains('/') &&
          baseName.isNotEmpty &&
          normKey == baseName) {
        return true;
      }
    }
    return false;
  }

  /// Ingests `sample_cas_refs` (from top-level or nested `studio_state.metadata.sample_cas_refs`)
  /// emitted by Rust/Web Worker, skipping synthetic path-string placeholders and reconciling retired
  /// `audio/freeze/*` entries while preserving live takes and custom sample uploads (`M40.8c`).
  bool ingestRustSampleCasRefs(Object? rawRefs) {
    final effectiveRefs = extractNestedSampleCasRefs(rawRefs) ?? rawRefs;
    if (effectiveRefs is! Map<Object?, Object?>) return false;
    final casState = _sampleCasStateFor(this);
    final incomingNormalized = <String>{};
    var changed = false;
    for (final entry in effectiveRefs.entries) {
      final rawKey = entry.key?.toString() ?? '';
      final cleanPath = rawKey.trim();
      final cleanSha = _extractSha256FromCasRef(entry.value?.toString() ?? '');
      if (cleanPath.isEmpty || cleanSha == null) continue;
      if (isPlaceholderSamplePathHash(rawKey, cleanSha) ||
          isPlaceholderSamplePathHash(cleanPath, cleanSha)) {
        continue;
      }
      incomingNormalized.add(_normalizeCasRefPath(cleanPath));
      if (casState.casRefsByPath[cleanPath] != cleanSha) {
        casState.casRefsByPath[cleanPath] = cleanSha;
        changed = true;
      }
    }
    final retiredFreezeKeys = <String>[
      for (final existingKey in casState.casRefsByPath.keys)
        if (_isRetirableRustFreezeCasPath(existingKey) &&
            !incomingNormalized.contains(_normalizeCasRefPath(existingKey)))
          existingKey,
    ];
    for (final key in retiredFreezeKeys) {
      final removedSha = casState.casRefsByPath.remove(key);
      if (removedSha != null &&
          !casState.casRefsByPath.values.contains(removedSha)) {
        casState.hydratedSha256Set.remove(removedSha);
      }
      changed = true;
    }
    return changed;
  }

  /// Subscribes to `StudioBridgeWeb.collabSampleCasEvents` so worker CAS upload/hydration
  /// messages update `casRefsByPath`, broadcast peer metadata, and hydrate missing blobs (`M39.4`).
  void bindWebBridgeCollabSampleCasEvents() {
    final wb = webBridge;
    if (wb == null) return;
    final casState = _sampleCasStateFor(this);
    unawaited(casState.webBridgeCasSub?.cancel());
    if (wb.latestSampleCasRefs != null) {
      ingestRustSampleCasRefs(wb.latestSampleCasRefs);
    }
    for (final entry in wb.recordedTakeCasRefs.entries) {
      recordHydratedCollabSampleCasRef(entry.key, entry.value);
    }
    casState.webBridgeCasSub = wb.collabSampleCasEvents.listen(
      _handleWorkerCollabSampleCasEvent,
    );
  }

  /// Cancels any active worker CAS event subscription on controller disposal.
  void disposeCollabSampleCasBindings() {
    final casState = _collabSampleCasExpando[this];
    if (casState == null) return;
    unawaited(casState.webBridgeCasSub?.cancel());
    casState.webBridgeCasSub = null;
  }

  /// Clears per-project CAS reference & hydration caches on project transitions (`M40.8f`).
  void clearCollabSampleCasForProjectSwitch() {
    final casState = _collabSampleCasExpando[this];
    if (casState == null) return;
    casState.casRefsByPath.clear();
    casState.hydratedShaByPath.clear();
    casState.hydratedSha256Set.clear();
    casState.inFlightSha256Set.clear();
    casState.announcedLogicalPaths.clear();
  }

  void _handleWorkerCollabSampleCasEvent(Map<String, Object?> msg) {
    if (dispatchWorkerInternalCasSyncEvent(msg)) return;
    final type = ((msg['type'] ?? msg['event']) as String? ?? '').trim();
    final logicalPath =
        ((msg['logicalPath'] ?? msg['logical_path']) as String? ?? '').trim();
    final rawSha =
        ((msg['sha256'] ?? msg['sha256_hex']) as String? ?? '').trim();
    final cleanSha = _extractSha256FromCasRef(rawSha);
    final casState = _sampleCasStateFor(this);

    if (type == 'collab_sample_cas_error') {
      if (cleanSha != null) {
        casState.inFlightSha256Set.remove('$logicalPath::$cleanSha');
        casState.inFlightSha256Set.remove(cleanSha);
      }
      final rawErr =
          ((msg['error'] ?? msg['message'])?.toString() ?? '').trim();
      final status = (msg['status'] ?? msg['statusCode'])?.toString().trim();
      final errMsg =
          rawErr.isNotEmpty
              ? rawErr
              : (status != null && status.isNotEmpty
                  ? 'HTTP $status'
                  : 'CAS sync error');
      debugPrint('[CollabSampleCAS] $logicalPath ($rawSha): $errMsg');
      setStatusBanner(
        logicalPath.isNotEmpty
            ? 'Sample sync error ($logicalPath): $errMsg'
            : 'Sample sync error: $errMsg',
      );
      notifyStudioChanged();
      return;
    }

    if (logicalPath.isEmpty || cleanSha == null) return;
    registerCollabSampleCasRef(logicalPath, cleanSha);

    if (type == 'collab_sample_cas_published' ||
        type == 'collab_sample_cas_uploaded') {
      final isRemotePeer =
          msg['peer_id'] is String &&
          (msg['peer_id'] as String).trim().isNotEmpty &&
          (msg['peer_id'] as String).trim() != localPeerId;
      if (isRemotePeer) {
        unawaited(
          handleRemoteSampleCasPublished(<String, Object?>{
            'logical_path': logicalPath,
            'sha256_hex': cleanSha,
          }),
        );
        return;
      }
      casState.hydratedSha256Set.add(cleanSha);
      if (isWsSessionConnected &&
          casState.announcedLogicalPaths.add('$logicalPath::$cleanSha')) {
        collab.sendWsMessage(<String, dynamic>{
          'type': 'sample_cas_published',
          'session_id': activeSessionId,
          'logical_path': logicalPath,
          'sha256_hex': cleanSha,
          'byte_len': (msg['byteLen'] as num?)?.toInt() ?? 0,
          'peer_id': localPeerId,
        });
      }
      notifyStudioChanged();
    } else if (type == 'collab_sample_cas_hydrated') {
      casState.inFlightSha256Set.remove('$logicalPath::$cleanSha');
      casState.inFlightSha256Set.remove(cleanSha);
      if (msg['hydrated'] == false) {
        return;
      }
      casState.hydratedShaByPath[logicalPath] = cleanSha;
      casState.hydratedSha256Set.add(cleanSha);
      dispatchStudioEvent(<String, dynamic>{
        'event_kind': 'register_sample_cas_asset',
        'logical_path': logicalPath,
        'sha256_hex': cleanSha,
      });
      notifyStudioChanged();
    }
  }

  /// Uploads an uploaded, recorded, or bounced audio asset in a `#s=<hash>` collaborative session
  /// to `/api/tona/blobs/<sha256>`, registers it in local CAS via `RegisterSampleCasAsset`,
  /// and broadcasts its hash to connected session peers (`M39.4`, `M40.1`).
  Future<String?> publishCollabSampleAsset({
    required String logicalPath,
    required Uint8List wavBytes,
    String? sha256Hex,
    bool alreadyRegisteredLocally = false,
  }) async {
    final cleanPath = logicalPath.trim();
    if (cleanPath.isEmpty || wavBytes.isEmpty) return null;
    final casState = _sampleCasStateFor(this);
    final sessionId = activeSessionId;
    String? resolvedSha =
        sha256Hex != null ? _extractSha256FromCasRef(sha256Hex) : null;
    final customUpload = casState.transport?.uploadSampleBlob;
    final wb = webBridge;
    final workerOwnsHttpUpload = wb != null && customUpload == null;
    if (workerOwnsHttpUpload && casState.webBridgeCasSub == null) {
      bindWebBridgeCollabSampleCasEvents();
    }
    if (customUpload != null) {
      final uploaded = await customUpload(
        sessionId: sessionId,
        logicalPath: cleanPath,
        wavBytes: wavBytes,
        serverBaseUrl: bridge.serverBaseUrl,
      );
      if (uploaded != null) {
        final parsed = _extractSha256FromCasRef(uploaded);
        if (parsed != null) resolvedSha = parsed;
      }
    } else if (wb != null && !alreadyRegisteredLocally) {
      final authToken = preferences.collab.serverAuthToken.trim();
      wb.transport.postMessage(<String, Object?>{
        'type': 'upload_collab_sample_cas',
        'logicalPath': cleanPath,
        'wavBytes': wavBytes,
        'sessionId': sessionId,
        'apiBaseUrl': bridge.serverBaseUrl,
        if (authToken.isNotEmpty) 'authToken': authToken,
      });
    }
    if (!alreadyRegisteredLocally) {
      final decodedSample = decodeWavBytesForSampleBank(wavBytes);
      webAudio.registerCustomSample(
        cleanPath,
        wavBytes,
        interleavedPcm: decodedSample.interleavedPcm,
        sampleRate: decodedSample.sampleRate,
        channels: decodedSample.channels,
      );
    }
    if (resolvedSha != null) {
      casState.casRefsByPath[cleanPath] = resolvedSha;
      casState.hydratedSha256Set.add(resolvedSha);
      if (!alreadyRegisteredLocally) {
        dispatchStudioEvent(<String, Object?>{
          'event_kind': 'register_sample_cas_asset',
          'logical_path': cleanPath,
          'sha256_hex': resolvedSha,
          'byte_data': wavBytes,
        });
      }
      // Defer WS `sample_cas_published` until the worker's HTTP `PUT /api/tona/blobs/<sha256>`
      // completes and emits `collab_sample_cas_published` / `collab_sample_cas_uploaded`, so peers
      // never race into a mid-upload `404` and the post-upload event is never suppressed (`M40.1`).
      if (!workerOwnsHttpUpload &&
          isWsSessionConnected &&
          casState.announcedLogicalPaths.add('$cleanPath::$resolvedSha')) {
        collab.sendWsMessage(<String, Object?>{
          'type': 'sample_cas_published',
          'session_id': sessionId,
          'logical_path': cleanPath,
          'sha256_hex': resolvedSha,
          'byte_len': wavBytes.length,
          'peer_id': localPeerId,
        });
      }
      notifyStudioChanged();
    }
    return resolvedSha;
  }

  /// Publishes a newly recorded or multi-take-comped asset in an active `#s=<hash>` collab session (`M39.4`).
  Future<String?> publishRecordedOrCompedCollabAsset(String logicalPath) async {
    final cleanPath = logicalPath.trim();
    if (cleanPath.isEmpty || !hasActiveCollabSampleSyncSession) return null;
    final casState = _sampleCasStateFor(this);
    final rawBytes = webAudio.getSampleWavBytes(cleanPath);
    if (rawBytes != null && rawBytes.isNotEmpty) {
      final uint8 =
          rawBytes is Uint8List ? rawBytes : Uint8List.fromList(rawBytes);
      return publishCollabSampleAsset(
        logicalPath: cleanPath,
        wavBytes: uint8,
        sha256Hex: casState.casRefsByPath[cleanPath],
      );
    }
    final existingSha = casState.casRefsByPath[cleanPath];
    if (existingSha != null &&
        isWsSessionConnected &&
        casState.announcedLogicalPaths.add('$cleanPath::$existingSha')) {
      collab.sendWsMessage(<String, dynamic>{
        'type': 'sample_cas_published',
        'session_id': activeSessionId,
        'logical_path': cleanPath,
        'sha256_hex': existingSha,
        'peer_id': localPeerId,
      });
      return existingSha;
    }
    return null;
  }

  /// Fetches a missing `#s=<hash>` collaborator audio blob from `GET /api/tona/blobs/<sha256>`,
  /// hydrates the local audio runtime, and registers it via `RegisterSampleCasAsset` (`M39.4`, `P0-2`).
  Future<bool> fetchAndHydrateCollabSampleAsset({
    required String logicalPath,
    required String sha256Hex,
  }) async {
    final cleanPath = logicalPath.trim();
    final cleanSha = _extractSha256FromCasRef(sha256Hex);
    if (cleanPath.isEmpty || cleanSha == null) return false;
    final casState = _sampleCasStateFor(this);
    casState.casRefsByPath[cleanPath] = cleanSha;
    if (casState.hydratedShaByPath[cleanPath] == cleanSha &&
        casState.hydratedSha256Set.contains(cleanSha)) {
      return true;
    }
    final inFlightKey = '$cleanPath::$cleanSha';
    if (!casState.inFlightSha256Set.add(inFlightKey)) return false;
    var workerHandlesCompletion = false;
    try {
      final customFetch = casState.transport?.fetchCasBlob;
      if (customFetch != null) {
        final bytes = await customFetch(
          sessionId: activeSessionId,
          sha256Hex: cleanSha,
          serverBaseUrl: bridge.serverBaseUrl,
        );
        if (bytes == null || bytes.isEmpty) return false;
        _hydrateDownloadedCasSampleBytes(cleanPath, cleanSha, bytes, casState);
        return true;
      }
      final wb = webBridge;
      if (wb != null) {
        if (casState.webBridgeCasSub == null) {
          bindWebBridgeCollabSampleCasEvents();
        }
        final authToken = preferences.collab.serverAuthToken.trim();
        workerHandlesCompletion = true;
        wb.transport.postMessage(<String, Object?>{
          'type': 'sync_collab_sample_cas',
          'logicalPath': cleanPath,
          'sha256': cleanSha,
          'sessionId': activeSessionId,
          'apiBaseUrl': bridge.serverBaseUrl,
          if (authToken.isNotEmpty) 'authToken': authToken,
        });
        return true;
      }
      final base = bridge.serverBaseUrl.trim();
      if (base.startsWith('http://') || base.startsWith('https://')) {
        final uri = Uri.parse(
          '${base.endsWith('/') ? base.substring(0, base.length - 1) : base}'
          '/api/tona/blobs/$cleanSha?session_id=${Uri.encodeQueryComponent(activeSessionId)}',
        );
        final token = preferences.collab.serverAuthToken.trim();
        final resp = await http.get(
          uri,
          headers: <String, String>{
            if (token.isNotEmpty) 'Authorization': 'Bearer $token',
          },
        );
        if (resp.statusCode == 200 && resp.bodyBytes.isNotEmpty) {
          _hydrateDownloadedCasSampleBytes(
            cleanPath,
            cleanSha,
            resp.bodyBytes,
            casState,
          );
          return true;
        }
        debugPrint(
          '[CollabSampleCAS] Native HTTP GET $uri failed: HTTP ${resp.statusCode}',
        );
      }
      return false;
    } catch (err) {
      workerHandlesCompletion = false;
      debugPrint(
        '[CollabSampleCAS] Fetch failed for $cleanPath ($cleanSha): $err',
      );
      return false;
    } finally {
      if (!workerHandlesCompletion) {
        casState.inFlightSha256Set.remove(inFlightKey);
      }
    }
  }

  void _hydrateDownloadedCasSampleBytes(
    String cleanPath,
    String cleanSha,
    Uint8List bytes,
    _CollabSampleCasRuntimeState casState,
  ) {
    final decoded = decodeWavBytesForSampleBank(bytes);
    webAudio.registerCustomSample(
      cleanPath,
      bytes,
      interleavedPcm: decoded.interleavedPcm,
      sampleRate: decoded.sampleRate,
      channels: decoded.channels,
    );
    dispatchStudioEvent(<String, Object?>{
      'event_kind': 'register_sample_cas_asset',
      'logical_path': cleanPath,
      'sha256_hex': cleanSha,
      'byte_data': bytes,
    });
    casState.hydratedShaByPath[cleanPath] = cleanSha;
    casState.hydratedSha256Set.add(cleanSha);
    notifyStudioChanged();
  }

  /// Hydrates every collaborator CAS blob announced in the authoritative `session_state`
  /// manifest so late joiners and reloaded tabs immediately play recorded/frozen audio (`P0-2`).
  Future<int> syncSessionSampleCasManifest(
    Map<String, String> manifestRefs, {
    String? source,
    Iterable<String>? extraSources,
  }) async {
    int hydrated = 0;
    for (final entry in manifestRefs.entries) {
      final cleanPath = entry.key.trim();
      final cleanSha = _extractSha256FromCasRef(entry.value);
      if (cleanPath.isEmpty || cleanSha == null) continue;
      registerCollabSampleCasRef(cleanPath, cleanSha);
      final ok = await fetchAndHydrateCollabSampleAsset(
        logicalPath: cleanPath,
        sha256Hex: cleanSha,
      );
      if (ok) hydrated += 1;
    }
    if (source != null && source.isNotEmpty) {
      hydrated += await syncMissingCollabSamplesForSource(source);
    }
    if (extraSources != null) {
      for (final laneSource in extraSources) {
        if (laneSource.isNotEmpty) {
          hydrated += await syncMissingCollabSamplesForSource(laneSource);
        }
      }
    }
    return hydrated;
  }

  /// Handles an incoming collaborator `sample_cas_published` announcement (`M39.4`).
  Future<bool> handleRemoteSampleCasPublished(
    Map<String, Object?> payload,
  ) async {
    final logicalPath =
        ((payload['logical_path'] ?? payload['logicalPath']) as String? ?? '')
            .trim();
    final sha256Hex =
        ((payload['sha256_hex'] ?? payload['sha256']) as String? ?? '').trim();
    if (logicalPath.isEmpty || _extractSha256FromCasRef(sha256Hex) == null) {
      return false;
    }
    return fetchAndHydrateCollabSampleAsset(
      logicalPath: logicalPath,
      sha256Hex: sha256Hex,
    );
  }

  /// Scans [source] for referenced audio files and fetches any missing `#s=<hash>` CAS blobs (`M39.4`).
  Future<int> syncMissingCollabSamplesForSource(
    String source, {
    Map<String, String>? remoteSampleCasRefs,
  }) async {
    final casState = _sampleCasStateFor(this);
    if (remoteSampleCasRefs != null) {
      for (final entry in remoteSampleCasRefs.entries) {
        registerCollabSampleCasRef(entry.key, entry.value);
      }
    }
    final referenced = extractReferencedAudioPathsFromScript(source);
    int hydratedCount = 0;
    for (final path in referenced) {
      final sha = casState.casRefsByPath[path];
      if (sha == null || casState.hydratedShaByPath[path] == sha) continue;
      final ok = await fetchAndHydrateCollabSampleAsset(
        logicalPath: path,
        sha256Hex: sha,
      );
      if (ok) hydratedCount += 1;
    }
    return hydratedCount;
  }
}
