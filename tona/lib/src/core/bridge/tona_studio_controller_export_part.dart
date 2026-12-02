part of 'tona_studio_controller.dart';

final Expando<Map<String, double>> _rememberedAudioLoopBeatsExpando =
    Expando<Map<String, double>>('TonaRememberedAudioLoopBeats');

String _audioClipLoopMemoryKey(ArrangementClipBlock clip) {
  final sample = clip.samplePath ?? clip.sampleDisplayName ?? clip.label;
  return '${clip.trackId.toLowerCase()}::${sample.toLowerCase()}::${(clip.startBeat * 100.0).round()}';
}

extension TonaStudioControllerExportDelegates on TonaStudioController {
  Map<String, double> get _rememberedAudioLoopBeats =>
      _rememberedAudioLoopBeatsExpando[this] ??= <String, double>{};

  /// Returns the active or remembered explicit loop length in beats for an audio clip.
  double rememberedAudioClipLoopLengthBeats(ArrangementClipBlock clip) {
    final key = _audioClipLoopMemoryKey(clip);
    if (clip.loopEnabled && clip.loopLengthBeats > 0.0) {
      _rememberedAudioLoopBeats[key] = clip.loopLengthBeats;
      return clip.loopLengthBeats;
    }
    return _rememberedAudioLoopBeats[key] ??
        (clip.loopLengthBeats > 0.0 ? clip.loopLengthBeats : clip.lengthBeats);
  }

  static const Set<String> _kMultiFileExportBridgeCommands = <String>{
    'render_offline_audio',
    'render_mastered_offline_audio',
    'export_flac_audio',
    'export_stems_zip',
    'export_video',
    'export_ableton_als',
    'export_midi_smf',
    'export_seekable_tona_bundle_v3',
    'export_seekable_vibe_bundle_v3',
    'export_project_tree_zip',
    'get_project_tree_snapshot',
    'prepare_wasm_export_request',
  };

  static bool _isProjectMetaOrMainFile(String path) =>
      path == 'main.tona' ||
      path == 'main.vs' ||
      path == '.tona_project_meta.json' ||
      path == '.vibe_project_meta.json' ||
      path == 'project_meta.json';

  Future<Map<String, dynamic>> _executeExportBridgeCommand(
    Map<String, dynamic> req,
  ) {
    Map<String, dynamic> outbound = req;
    final cmd = req['cmd']?.toString() ?? '';
    if (_kMultiFileExportBridgeCommands.contains(cmd) &&
        !req.containsKey('workspace_files')) {
      final wsFiles = captureJjWorkspaceFiles();
      final hasTrackFiles = wsFiles.keys.any(
        (String k) => !_isProjectMetaOrMainFile(k),
      );
      if (hasTrackFiles) {
        final rawEv = req['event'];
        final mergedEv = <String, Object?>{
          if (rawEv is Map)
            for (final MapEntry<Object?, Object?> e in rawEv.entries)
              if (e.key != null) e.key.toString(): e.value,
          'workspace_files': wsFiles,
        };
        outbound = <String, dynamic>{
          ...req,
          'workspace_files': wsFiles,
          'event': mergedEv,
        };
      }
    }
    if (webBridge != null && !bridge.isNativeFfiBound) {
      return webBridge!.executeCommand(outbound);
    }
    return bridge.executeCommand(outbound);
  }

  Future<Map<String, dynamic>> _dispatchAndApplyBridgeEventAsync(
    Map<String, dynamic> eventPayload,
  ) async {
    final wireEvent = recordAndForwardStudioEvent(eventPayload);
    final request = <String, dynamic>{
      'cmd': 'dispatch_studio_event',
      'event': wireEvent,
    };
    if (bridge.isNativeFfiBound) {
      final resp = bridge.executeNativeCommandSync(request);
      final normalized = TonaStudioController._normalizeBridgeResponse(resp);
      _applyBridgeResponse(normalized);
      return normalized;
    }
    if (webBridge != null) {
      final wb = webBridge!;
      final seq = ++_clientMutationSeq;
      final tracked = _beginInFlightBridgeMutation();
      try {
        final resp = await wb.executeCommand(request);
        if (!_isDisposed && seq >= _acknowledgedMutationSeq) {
          _acknowledgedMutationSeq = seq;
          final normalized = TonaStudioController._normalizeBridgeResponse(
            resp,
          );
          if (normalized['status'] == 'document_updated' &&
              normalized['code'] is String) {
            final updatedCode = normalized['code'] as String;
            if (updatedCode.isNotEmpty) {
              browserStorageSetItem(
                studioStorageCodeKeyForProject(wb.projectId),
                updatedCode,
              );
              final rev =
                  (normalized['revision'] as num?)?.toInt() ?? _revision;
              browserStorageSetItem(
                studioStorageRevKeyForProject(wb.projectId),
                '$rev',
              );
            }
          }
          _applyBridgeResponse(normalized);
          return normalized;
        }
        return TonaStudioController._normalizeBridgeResponse(resp);
      } finally {
        _endInFlightBridgeMutation(tracked);
      }
    }
    final seq = ++_clientMutationSeq;
    final tracked = _beginInFlightBridgeMutation();
    try {
      final resp = await bridge.executeCommand(request);
      final normalized = TonaStudioController._normalizeBridgeResponse(resp);
      if (!_isDisposed && seq >= _acknowledgedMutationSeq) {
        _acknowledgedMutationSeq = seq;
        _applyBridgeResponse(normalized);
      }
      return normalized;
    } finally {
      _endInFlightBridgeMutation(tracked);
    }
  }

  Future<Uint8List> exportWavMaster({
    int bitDepth = 16,
    double? durationSeconds,
    int sampleRate = 44100,
    double? startBeat,
    double? endBeat,
    String? sectionName,
    String? trackId,
    StudioAudioDitherMode dither = StudioAudioDitherMode.off,
    StudioAudioNormalizationMode normalize = StudioAudioNormalizationMode.off,
  }) => exportMasterAudio(
    format: StudioAudioExportFormat.wav,
    bitDepth: bitDepth,
    durationSeconds: durationSeconds,
    sampleRate: sampleRate,
    startBeat: startBeat,
    endBeat: endBeat,
    sectionName: sectionName,
    trackId: trackId,
    dither: dither,
    normalize: normalize,
  );

  Future<Map<String, Uint8List>> exportWavStems({
    int bitDepth = 16,
    double? durationSeconds,
    int sampleRate = 44100,
    double? startBeat,
    double? endBeat,
    String? sectionName,
    StudioAudioDitherMode dither = StudioAudioDitherMode.off,
    StudioAudioNormalizationMode normalize = StudioAudioNormalizationMode.off,
  }) async {
    final dur = durationSeconds ?? _estimateProjectDurationSeconds();
    final trackNames = getTrackIdentifiers();
    final out = <String, Uint8List>{};
    for (final t in trackNames) {
      out[t] = await exportWavMaster(
        bitDepth: bitDepth,
        durationSeconds: dur,
        sampleRate: sampleRate,
        startBeat: startBeat,
        endBeat: endBeat,
        sectionName: sectionName,
        trackId: t,
        dither: dither,
        normalize: normalize,
      );
    }
    _lastStatusBanner =
        'Exported WAV Stems (${out.length} tracks, $bitDepth-bit)';
    notifyStudioChanged();
    return out;
  }

  Future<Uint8List> exportLoopRegionWav({
    int bitDepth = 16,
    int sampleRate = 44100,
    String? trackId,
  }) => exportWavMaster(
    bitDepth: bitDepth,
    sampleRate: sampleRate,
    startBeat: transport.loopStartBeat,
    endBeat:
        transport.loopEndBeat > transport.loopStartBeat
            ? transport.loopEndBeat
            : transport.loopStartBeat + 16.0,
    trackId: trackId,
  );

  Future<Uint8List> exportSectionWav(
    String sectionName, {
    int bitDepth = 16,
    int sampleRate = 44100,
    String? trackId,
  }) => exportWavMaster(
    bitDepth: bitDepth,
    sampleRate: sampleRate,
    sectionName: sectionName.trim().replaceFirst('#', ''),
    trackId: trackId,
  );

  Future<Uint8List> exportTrackStemWav(
    String trackId, {
    int bitDepth = 16,
    double? startBeat,
    double? endBeat,
    String? sectionName,
    int sampleRate = 44100,
  }) => exportWavMaster(
    bitDepth: bitDepth,
    sampleRate: sampleRate,
    startBeat: startBeat,
    endBeat: endBeat,
    sectionName: sectionName,
    trackId: trackId,
  );

  Uint8List exportTrackScriptVs(String trackFile) {
    final normalized = trackFile.trim();
    final isMain = normalized == 'main.tona' || normalized.isEmpty;
    final canonicalPath =
        isMain
            ? 'main.tona'
            : (normalized.startsWith('tracks/')
                ? normalized
                : 'tracks/${normalized.replaceAll('.tona', '')}.tona');
    if (!isMain) selectTrackFile(canonicalPath);
    final source = isMain ? _sourceCode : trackFileSource(canonicalPath);
    _lastStatusBanner = 'Exported $canonicalPath (${source.length} chars)';
    notifyStudioChanged();
    return Uint8List.fromList(utf8.encode(source));
  }

  static bool _isRiffWaveBytes(Uint8List bytes) =>
      bytes.length >= 12 &&
      bytes[0] == 0x52 &&
      bytes[1] == 0x49 &&
      bytes[2] == 0x46 &&
      bytes[3] == 0x46 &&
      bytes[8] == 0x57 &&
      bytes[9] == 0x41 &&
      bytes[10] == 0x56 &&
      bytes[11] == 0x45;

  Future<
    ({String cleanName, double durationSec, ClipWaveformPyramidData? pyramid})?
  >
  _registerSamplePayload(String fileName, List<int> rawBytes) async {
    final cleanName = sanitizeAudioSampleFileName(fileName.trim());
    if (cleanName.isEmpty || rawBytes.isEmpty) return null;
    Uint8List uint8 =
        rawBytes is Uint8List ? rawBytes : Uint8List.fromList(rawBytes);
    if (!_isRiffWaveBytes(uint8)) {
      final transcoded = await _webAudio.decodeEncodedAudioToWav(uint8);
      if (transcoded != null && _isRiffWaveBytes(transcoded)) {
        uint8 = transcoded;
      }
    }

    // Decode WAV once on the main thread; derive overview peaks from the decoded pyramid.
    final decoded = decodeWavBytesForSampleBank(uint8);
    double durationSec = decoded.durationSec;
    ClipWaveformPyramidData? pyramid = decoded.pyramid;
    final initialPeaks =
        (pyramid != null && !pyramid.isEmpty)
            ? pyramid.toOverviewPeaks(maxBins: 64)
            : SampleWaveformDecoder.registerSampleBytes(
              cleanName,
              uint8,
              bucketCount: 64,
            );
    if (initialPeaks.isNotEmpty) {
      _storeCachedSamplePeaks(cleanName, initialPeaks);
    }
    _webAudio.registerCustomSample(
      cleanName,
      uint8,
      interleavedPcm: decoded.interleavedPcm,
      sampleRate: decoded.sampleRate,
      channels: decoded.channels,
    );

    final collabSid = activeSessionId.trim();
    final serverBase = bridge.serverBaseUrl.trim();
    final authToken = preferences.collab.serverAuthToken.trim();
    if (webBridge != null) {
      bindWebBridgeCollabSampleCasEvents();
    }
    final resp = await _executeExportBridgeCommand(<String, Object?>{
      'cmd': 'load_custom_sample_wav',
      'sample_name': cleanName,
      'wav_bytes': uint8,
      if (hasActiveCollabSampleSyncSession && collabSid.isNotEmpty)
        'session_id': collabSid,
      if (hasActiveCollabSampleSyncSession && serverBase.isNotEmpty)
        'api_base_url': serverBase,
      if (hasActiveCollabSampleSyncSession &&
          authToken.isNotEmpty) ...<String, Object?>{
        'auth_token': authToken,
        'authToken': authToken,
      },
    });
    String? shaFromBridge;
    if (resp['status'] == 'error') {
      debugPrint(
        '[importSampleBytes] Bridge load_custom_sample_wav warning: ${resp['message']}',
      );
    } else {
      final rawSha = resp['sha256_hex'] as String?;
      if (rawSha != null && rawSha.trim().isNotEmpty) {
        shaFromBridge = rawSha.trim();
        registerCollabSampleCasRef(cleanName, shaFromBridge);
      }
      if (resp['pyramid'] != null) {
        final rustPyramid = ClipWaveformPyramidData.tryFromRustJson(
          resp['pyramid'],
        );
        if (rustPyramid != null && !rustPyramid.isEmpty) {
          pyramid = rustPyramid;
          if (rustPyramid.durationSeconds > 0.0) {
            durationSec = rustPyramid.durationSeconds;
          }
        }
      }
    }

    if (pyramid != null && !pyramid.isEmpty) {
      ClipWaveformPyramidCache.put(cleanName, pyramid);
      ClipWaveformPyramidCache.put(fileName.trim(), pyramid);
    }
    final resolvedPeaks =
        initialPeaks.isNotEmpty
            ? initialPeaks
            : (pyramid?.toOverviewPeaks(maxBins: 64) ?? const <double>[]);
    registerUploadedSample(
      cleanName,
      durationSec: durationSec,
      peaks: resolvedPeaks.isEmpty ? null : resolvedPeaks,
    );
    if (hasActiveCollabSampleSyncSession) {
      await publishCollabSampleAsset(
        logicalPath: cleanName,
        wavBytes: uint8,
        sha256Hex: shaFromBridge,
        alreadyRegisteredLocally: true,
      );
    }
    return (cleanName: cleanName, durationSec: durationSec, pyramid: pyramid);
  }

  /// Registers rendered or bounced WAV bytes into binary sample storage and updates CAS refs once (`M40.1`).
  Future<void> registerSampleAsset(
    String logicalPath,
    Uint8List wavBytes,
  ) async {
    final cleanPath = logicalPath.trim();
    if (cleanPath.isEmpty || wavBytes.isEmpty) return;
    final decoded = decodeWavBytesForSampleBank(wavBytes);
    final localPyramid = decoded.pyramid;
    if (localPyramid != null && !localPyramid.isEmpty) {
      ClipWaveformPyramidCache.put(cleanPath, localPyramid);
    }
    _webAudio.registerCustomSample(
      cleanPath,
      wavBytes,
      interleavedPcm: decoded.interleavedPcm,
      sampleRate: decoded.sampleRate,
      channels: decoded.channels,
    );
    String shaHex = '';
    var bridgeStoredBytes = false;
    try {
      final resp = await _executeExportBridgeCommand(<String, Object?>{
        'cmd': 'load_custom_sample_wav',
        'sample_name': cleanPath,
        'wav_bytes': wavBytes,
      });
      final rawSha = resp['sha256_hex'] as String?;
      if (rawSha != null && rawSha.trim().isNotEmpty) {
        shaHex = rawSha.trim();
        bridgeStoredBytes = true;
      }
      final rustPyramid = ClipWaveformPyramidData.tryFromRustJson(
        resp['pyramid'],
      );
      if (rustPyramid != null && !rustPyramid.isEmpty) {
        ClipWaveformPyramidCache.put(cleanPath, rustPyramid);
      }
    } on Object catch (err) {
      debugPrint('[registerSampleAsset] load_custom_sample_wav warning: $err');
    }
    if (bridgeStoredBytes) {
      registerCollabSampleCasRef(cleanPath, shaHex);
      if (webBridge == null) {
        dispatchStudioEvent(<String, Object?>{
          'event_kind': 'register_sample_cas_asset',
          'logical_path': cleanPath,
          'sha256_hex': shaHex,
        });
      }
    } else {
      dispatchStudioEvent(<String, Object?>{
        'event_kind': 'register_sample_cas_asset',
        'logical_path': cleanPath,
        'sha256_hex': shaHex,
        'byte_data': wavBytes,
      });
    }
  }

  /// Returns `true` if [trackId] is declared as an `Audio()` / `AudioIn()` track.
  bool isCanonicalAudioTrack(String trackId) {
    final clean = trackId.trim().toLowerCase();
    if (clean.isEmpty) return false;
    return _lens.instruments.any(
          (i) =>
              i.instrumentId.toLowerCase() == clean &&
              (i.moduleType.toLowerCase() == 'audio' ||
                  i.moduleType.toLowerCase() == 'audioin'),
        ) ||
        extractDeclaredAudioTrackIds(
          _sourceCode,
        ).any((id) => id.toLowerCase() == clean);
  }

  /// Creates a canonical `<name> = Audio()` track (plus `mix { }` entry when present) via Rust SSOT.
  String addCanonicalAudioTrack({String? preferredName}) {
    final base = deriveAudioTrackBaseIdent(preferredName ?? 'audio');
    final existingLower = <String>{
      for (final inst in _lens.instruments) inst.instrumentId.toLowerCase(),
      for (final strip in arrangementTrackStrips) strip.trackId.toLowerCase(),
      for (final id in extractDeclaredTrackIdentifiers(_sourceCode))
        id.toLowerCase(),
    };
    String candidate = base;
    int suffix = 2;
    while (existingLower.contains(candidate.toLowerCase())) {
      candidate = '${base}_$suffix';
      suffix++;
    }
    spawnInstrument(varName: candidate, moduleType: 'Audio');
    _selectedInstrumentId = candidate;
    _lastStatusBanner = 'Added Audio track $candidate';
    notifyStudioChanged();
    return candidate;
  }

  /// Resolves the best available [ClipWaveformPyramidData] for [clip].
  ClipWaveformPyramidData? resolveClipWaveformPyramid(
    ArrangementClipBlock clip,
  ) {
    final direct = clip.waveformPyramid;
    if (direct != null && !direct.isEmpty) return direct;
    return ClipWaveformPyramidCache.lookup(clip.samplePath) ??
        ClipWaveformPyramidCache.lookup(clip.sampleDisplayName) ??
        ClipWaveformPyramidCache.lookup(clip.label);
  }

  ArrangementClipBlock? _findPlacedAudioClipInArranger({
    required String samplePath,
    required double startBeat,
    String? preferredTrackId,
  }) {
    final cleanPath = samplePath.trim().toLowerCase();
    final baseName = audioSampleBasename(samplePath).toLowerCase();
    bool matches(ArrangementClipBlock c) {
      if ((c.startBeat - startBeat).abs() > 0.15) return false;
      final cp = (c.samplePath ?? '').trim().toLowerCase();
      final dn = (c.sampleDisplayName ?? '').trim().toLowerCase();
      final lbl = c.label.trim().toLowerCase();
      return cp == cleanPath || dn == baseName || lbl == baseName;
    }

    if (preferredTrackId != null && preferredTrackId.isNotEmpty) {
      final hit =
          arranger.clipsForTrack(preferredTrackId).where(matches).lastOrNull;
      if (hit != null) return hit;
    }
    for (final c in arrangementClips) {
      if (matches(c)) return c;
    }
    return null;
  }

  void _focusPlacedAudioClip({
    required String focusTrackId,
    required double startBeat,
    required String banner,
    String? samplePath,
  }) {
    _selectedInstrumentId = focusTrackId;
    final match =
        (samplePath != null
            ? _findPlacedAudioClipInArranger(
              samplePath: samplePath,
              startBeat: startBeat,
              preferredTrackId: focusTrackId,
            )
            : null) ??
        arranger
            .clipsForTrack(focusTrackId)
            .where((c) => (c.startBeat - startBeat).abs() < 0.15)
            .lastOrNull;
    if (match != null) {
      selectArrangementClip(match.clipId, trackId: focusTrackId);
    }
    _lastStatusBanner = banner;
    syncStoreSlicesFromCurrentState();
    notifyStudioChanged();
  }

  /// Imports 1 or N audio stems via `<input type="file" multiple>` as canonical `Audio()` tracks.
  Future<List<String>> importMultipleAudioStems({
    List<OsDroppedAudioFile>? files,
    double startBeat = 0.0,
    String? targetTrackId,
  }) async {
    final picked = files ?? await pickMultipleOsAudioFiles();
    if (picked.isEmpty) return const <String>[];
    return placeDroppedAudioFilesOnTimeline(
      files: picked,
      targetTrackId: picked.length == 1 ? targetTrackId : null,
      dropBeat: startBeat,
    );
  }

  /// Registers dropped OS audio, MIDI, `.tona`, or `.als` file(s) and dispatches canonical Rust placement/import.
  Future<List<String>> placeDroppedAudioFilesOnTimeline({
    required List<OsDroppedAudioFile> files,
    String? targetTrackId,
    required double dropBeat,
  }) async {
    var importedProjectBundle = false;
    for (final file in files) {
      if (file.bytes.isEmpty) continue;
      if (isSupportedOsTonaBundleFileName(file.fileName)) {
        final b = file.bytes;
        final isBinaryBundle =
            b.length >= 4 &&
            ((b[0] == 0x54 && b[1] == 0x4F && b[2] == 0x4E && b[3] == 0x41) ||
                (b[0] == 0x56 &&
                    b[1] == 0x49 &&
                    b[2] == 0x42 &&
                    b[3] == 0x45) ||
                (b[0] == 0x28 && b[1] == 0xB5 && b[2] == 0x2F && b[3] == 0xFD));
        if (isBinaryBundle) {
          if (await importProjectBundle(b)) importedProjectBundle = true;
        } else {
          final scriptText = utf8.decode(b, allowMalformed: true);
          if (scriptText.trim().isNotEmpty) {
            loadScript(scriptText, quantized: false);
            _lastStatusBanner = 'Imported .tona Script';
            importedProjectBundle = true;
          }
        }
      } else if (isSupportedOsAbletonAlsFileName(file.fileName)) {
        if (await importAbletonAls(file.bytes)) importedProjectBundle = true;
      } else if (isSupportedOsProjectTreeZipFileName(file.fileName)) {
        if (await importProjectTreeZip(file.bytes)) {
          importedProjectBundle = true;
        }
      }
    }
    final midiFiles = files
        .where(
          (f) => f.bytes.isNotEmpty && isSupportedOsMidiFileName(f.fileName),
        )
        .toList(growable: false);
    for (final midi in midiFiles) {
      await importMidiSmf(
        midi.bytes,
        appendToProject: true,
        fileName: midi.fileName,
      );
    }
    final supported = files
        .where(
          (f) => f.bytes.isNotEmpty && isSupportedOsAudioFileName(f.fileName),
        )
        .toList(growable: false);
    if (supported.isEmpty) {
      return (importedProjectBundle || midiFiles.isNotEmpty)
          ? getTrackIdentifiers()
          : const <String>[];
    }
    final safeBeat = math.max(0.0, dropBeat);
    final bpm = transport.bpm > 20.0 ? transport.bpm : 120.0;
    final registered = <({String cleanName, double durBeats})>[];
    for (final file in supported) {
      final reg = await _registerSamplePayload(file.fileName, file.bytes);
      if (reg == null) continue;
      final durBeats = (reg.durationSec * (bpm / 60.0)).clamp(0.25, 1024.0);
      registered.add((cleanName: reg.cleanName, durBeats: durBeats));
    }
    if (registered.isEmpty) return const <String>[];

    if (registered.length == 1) {
      final only = registered.first;
      await _dispatchAndApplyBridgeEventAsync(<String, dynamic>{
        'event_kind': 'place_audio_clip_on_timeline',
        if (targetTrackId != null && targetTrackId.trim().isNotEmpty)
          'track_id': targetTrackId.trim(),
        'start_beat': safeBeat,
        'sample_path': only.cleanName,
        'duration_beats': only.durBeats,
      });
    } else {
      await _dispatchAndApplyBridgeEventAsync(<String, dynamic>{
        'event_kind': 'place_multi_stem_audio_clips',
        'start_beat': safeBeat,
        'stems': <Map<String, Object>>[
          for (final item in registered)
            <String, Object>{
              'sample_path': item.cleanName,
              'duration_beats': item.durBeats,
            },
        ],
      });
    }

    final placedTrackIds = <String>[];
    for (final item in registered) {
      final hit = _findPlacedAudioClipInArranger(
        samplePath: item.cleanName,
        startBeat: safeBeat,
        preferredTrackId: registered.length == 1 ? targetTrackId : null,
      );
      if (hit != null && hit.trackId.isNotEmpty) {
        placedTrackIds.add(hit.trackId);
      } else {
        placedTrackIds.add(
          (registered.length == 1 &&
                  targetTrackId != null &&
                  isCanonicalAudioTrack(targetTrackId))
              ? targetTrackId.trim()
              : deriveAudioTrackBaseIdent(item.cleanName),
        );
      }
    }
    if (placedTrackIds.isEmpty) return const <String>[];
    _focusPlacedAudioClip(
      focusTrackId: placedTrackIds.last,
      startBeat: safeBeat,
      samplePath: registered.last.cleanName,
      banner:
          placedTrackIds.length == 1
              ? 'Placed ${supported.first.fileName} on ${placedTrackIds.last}'
              : 'Imported ${placedTrackIds.length} audio stems onto timeline',
    );
    return placedTrackIds;
  }

  /// Places an internal browser audio sample directly onto exact `(targetTrackId, dropBeat)` via Rust SSOT.
  String placeBrowserSampleOnTimeline({
    required String samplePath,
    String? targetTrackId,
    required double dropBeat,
    double? durationBeats,
  }) {
    final cleanPath = samplePath.trim().replaceAll('"', '');
    if (cleanPath.isEmpty) return '';
    final normalizedKey = normalizeBuiltinSamplePath(cleanPath);
    final safeBeat = math.max(0.0, dropBeat);
    final bpm = transport.bpm > 20.0 ? transport.bpm : 120.0;
    final cachedPyramid =
        ClipWaveformPyramidCache.lookup(cleanPath) ??
        (normalizedKey.isNotEmpty
            ? ClipWaveformPyramidCache.lookup(normalizedKey)
            : null);
    final effDur =
        durationBeats ??
        (cachedPyramid != null && cachedPyramid.durationSeconds > 0.0
            ? (cachedPyramid.durationSeconds * (bpm / 60.0)).clamp(0.25, 1024.0)
            : 16.0);
    dispatchStudioEvent(<String, dynamic>{
      'event_kind': 'place_audio_clip_on_timeline',
      if (targetTrackId != null && targetTrackId.trim().isNotEmpty)
        'track_id': targetTrackId.trim(),
      'start_beat': safeBeat,
      'sample_path': cleanPath,
      'duration_beats': effDur,
    });
    final placedClip = _findPlacedAudioClipInArranger(
      samplePath: cleanPath,
      startBeat: safeBeat,
      preferredTrackId: targetTrackId,
    );
    final resolvedTrackId =
        placedClip?.trackId ??
        ((targetTrackId != null && isCanonicalAudioTrack(targetTrackId))
            ? targetTrackId.trim()
            : deriveAudioTrackBaseIdent(cleanPath));
    _focusPlacedAudioClip(
      focusTrackId: resolvedTrackId,
      startBeat: safeBeat,
      samplePath: cleanPath,
      banner: 'Placed ${audioSampleBasename(cleanPath)} on $resolvedTrackId',
    );
    if (cachedPyramid == null) {
      unawaited(_fetchAndCacheSamplePyramid(cleanPath));
    }
    return resolvedTrackId;
  }

  /// Returns `true` when [samplePath] is a local recorded/consolidated/comped/silence asset
  /// or a session CAS sample in [collabSampleCasRefs] that must never trigger `GET /samples/` (`M40.8c`).
  bool isLocalOrSessionCasSample(String samplePath) =>
      isLocalCasOrRecordedSamplePath(samplePath) ||
      hasCollabSampleCasRef(samplePath);

  /// Resolves the static web sample URL for [samplePath], or `null` for local/CAS samples (`M40.8c`).
  String? resolveSamplePyramidWebFetchUrl(String samplePath) {
    if (isLocalOrSessionCasSample(samplePath)) return null;
    final resolved = resolveBuiltinSampleWebUrl(samplePath);
    return resolved.isEmpty ? null : resolved;
  }

  List<double> _decodeLocalDriverSamplePeaks(
    String samplePath, {
    String normalizedKey = '',
    int bucketCount = 64,
  }) {
    final raw =
        _webAudio.getSampleWavBytes(samplePath) ??
        (normalizedKey.isNotEmpty
            ? _webAudio.getSampleWavBytes(normalizedKey)
            : null);
    if (raw == null || raw.isEmpty) return const <double>[];
    return SampleWaveformDecoder.decodeWavBytes(
      raw is Uint8List ? raw : Uint8List.fromList(raw),
      bucketCount: bucketCount,
    );
  }

  Future<void> _fetchAndCacheSamplePyramid(String samplePath) async {
    try {
      final isLocalCas = isLocalOrSessionCasSample(samplePath);
      final normalizedKey = normalizeBuiltinSamplePath(samplePath);
      final resp = await _executeExportBridgeCommand(<String, Object?>{
        'cmd': 'get_mipmap_waveform_pyramid',
        'sample_path': samplePath,
      });
      final rustPyramid = ClipWaveformPyramidData.tryFromRustJson(
        resp['pyramid'],
      );
      if (rustPyramid != null && !rustPyramid.isEmpty) {
        ClipWaveformPyramidCache.put(samplePath, rustPyramid);
        if (normalizedKey.isNotEmpty && normalizedKey != samplePath) {
          ClipWaveformPyramidCache.put(normalizedKey, rustPyramid);
        }
        notifyStudioChanged();
        return;
      }
      if (isLocalCas &&
          (kIsWeb || webBridge != null || hasCollabSampleCasRef(samplePath))) {
        final localPeaks = _decodeLocalDriverSamplePeaks(
          samplePath,
          normalizedKey: normalizedKey,
        );
        if (localPeaks.isNotEmpty) {
          _storeCachedSamplePeaks(samplePath, localPeaks);
          if (normalizedKey.isNotEmpty && normalizedKey != samplePath) {
            _storeCachedSamplePeaks(normalizedKey, localPeaks);
          }
          notifyStudioChanged();
        }
        return;
      }
      final webUrl = resolveSamplePyramidWebFetchUrl(samplePath);
      if (kIsWeb && webUrl == null) return;
      final peaks = await SampleWaveformDecoder.decodePeaks(
        normalizedKey.isNotEmpty ? normalizedKey : samplePath,
        bucketCount: 64,
        webUrlOverride: webUrl,
      );
      if (peaks.isNotEmpty) {
        _storeCachedSamplePeaks(samplePath, peaks);
        if (normalizedKey.isNotEmpty && normalizedKey != samplePath) {
          _storeCachedSamplePeaks(normalizedKey, peaks);
        }
        notifyStudioChanged();
      }
    } on Object catch (err) {
      debugPrint('[_fetchAndCacheSamplePyramid] $samplePath: $err');
    }
  }

  /// Mutates canonical `song { }` properties on an audio clip row via Rust SSOT and refreshes arranger state.
  void updateAudioClipSongProperties({
    required ArrangementClipBlock clip,
    double? gainDb,
    double? fadeInBeats,
    double? fadeOutBeats,
    AutomationCurveShape? fadeCurve,
    bool? loopEnabled,
    double? loopLengthBeats,
    ArrangementClipWarpMode? warpMode,
    double? clipBpm,
    double? pitchSemitones,
    bool? isReversed,
  }) {
    final loopKey = _audioClipLoopMemoryKey(clip);
    double? effectiveLoopLength = loopLengthBeats;
    if (loopEnabled == false) {
      if (clip.loopLengthBeats > 0.0) {
        _rememberedAudioLoopBeats[loopKey] = clip.loopLengthBeats;
      }
      effectiveLoopLength = null;
    } else if (loopEnabled == true && effectiveLoopLength == null) {
      effectiveLoopLength = _rememberedAudioLoopBeats[loopKey];
    } else if (effectiveLoopLength != null && effectiveLoopLength > 0.0) {
      _rememberedAudioLoopBeats[loopKey] = effectiveLoopLength;
    }
    final nextClip = clip.copyWith(
      gainDb: gainDb ?? clip.gainDb,
      fadeInBeats: fadeInBeats ?? clip.fadeInBeats,
      fadeOutBeats: fadeOutBeats ?? clip.fadeOutBeats,
      fadeInCurve: fadeCurve ?? clip.fadeInCurve,
      fadeOutCurve: fadeCurve ?? clip.fadeOutCurve,
      curveShape: fadeCurve ?? clip.curveShape,
      loopEnabled: loopEnabled ?? clip.loopEnabled,
      loopLengthBeats: effectiveLoopLength ?? clip.loopLengthBeats,
      warpMode: warpMode ?? clip.warpMode,
      clipBpm: clipBpm ?? clip.clipBpm,
      pitchSemitones: pitchSemitones ?? clip.pitchSemitones,
      isReversed: isReversed ?? clip.isReversed,
    );
    arranger.insertClipBlock(nextClip);
    dispatchStudioEvent(<String, dynamic>{
      'event_kind': 'update_audio_clip_properties',
      'track_id': clip.trackId,
      'clip_id': clip.clipId,
      'clip_label': clip.samplePath ?? clip.sampleDisplayName ?? clip.label,
      'start_beat': clip.startBeat,
      if (gainDb != null) 'gain_db': gainDb,
      if (fadeInBeats != null) 'fade_in_beats': fadeInBeats,
      if (fadeOutBeats != null) 'fade_out_beats': fadeOutBeats,
      if (fadeCurve != null) 'fade_curve': fadeCurve.fadeTonaTag,
      if (loopEnabled != null) 'loop_enabled': loopEnabled,
      if (effectiveLoopLength != null) 'loop_length_beats': effectiveLoopLength,
      if (warpMode != null) 'warp_mode': warpMode.tonaTag,
      if (clipBpm != null) 'source_bpm': clipBpm,
      if (pitchSemitones != null) 'pitch_semitones': pitchSemitones,
      if (isReversed != null) 'reverse': isReversed,
    });
    notifyStudioChanged();
  }

  Future<String?> importSampleBytes(
    String fileName,
    List<int> wavBytes, {
    bool spawnIfNone = true,
    double startBeat = 0.0,
    String? targetTrackId,
  }) async {
    final reg = await _registerSamplePayload(fileName, wavBytes);
    if (reg == null) return null;
    if (spawnIfNone) {
      final bpm = transport.bpm > 20.0 ? transport.bpm : 120.0;
      final durBeats = (reg.durationSec * (bpm / 60.0)).clamp(0.25, 1024.0);
      await _dispatchAndApplyBridgeEventAsync(<String, dynamic>{
        'event_kind': 'place_audio_clip_on_timeline',
        if (targetTrackId != null && targetTrackId.trim().isNotEmpty)
          'track_id': targetTrackId.trim(),
        'start_beat': math.max(0.0, startBeat),
        'sample_path': reg.cleanName,
        'duration_beats': durBeats,
      });
      final placedClip = _findPlacedAudioClipInArranger(
        samplePath: reg.cleanName,
        startBeat: math.max(0.0, startBeat),
        preferredTrackId: targetTrackId,
      );
      if (placedClip != null && placedClip.trackId.isNotEmpty) {
        _selectedInstrumentId = placedClip.trackId;
      }
    }
    _lastStatusBanner =
        'Imported sample ${reg.cleanName} (${reg.durationSec.toStringAsFixed(2)}s)';
    notifyStudioChanged();
    return reg.cleanName;
  }

  List<String> getTrackIdentifiers() {
    final list = <String>[];
    for (final inst in _lens.instruments) {
      if (!list.contains(inst.instrumentId)) list.add(inst.instrumentId);
    }
    for (final sec in _lens.sections) {
      for (final inst in sec.activeInstruments) {
        if (!list.contains(inst)) list.add(inst);
      }
    }
    for (final mel in _lens.melodicSequences) {
      if (!list.contains(mel.instrumentId)) list.add(mel.instrumentId);
    }
    for (final drum in _lens.drumPatterns) {
      if (!list.contains(drum.instrumentId)) list.add(drum.instrumentId);
    }
    if (list.isEmpty ||
        _sourceCode.contains('import ') ||
        _sourceCode.contains('use ')) {
      final candidateFiles = <String>{
        ..._workspaceTrackFiles,
        ..._workspaceFileSources.keys,
      };
      for (final f in candidateFiles) {
        if (_isProjectMetaOrMainFile(f)) continue;
        if ((list.isEmpty || _sourceCode.contains(f)) &&
            _workspaceFileSources.containsKey(f) &&
            (_workspaceFileSources[f]?.trim().isNotEmpty ?? false)) {
          final name = f
              .replaceAll('tracks/', '')
              .replaceAll('.tona', '')
              .replaceAll('.vs', '');
          if (name != 'main' && !list.contains(name)) list.add(name);
        }
      }
    }
    if (list.isEmpty) {
      for (final id in extractDeclaredTrackIdentifiers(_sourceCode)) {
        if (!list.contains(id)) list.add(id);
      }
    }
    return list;
  }

  double _estimateProjectDurationSeconds() {
    final bpm = _lens.bpm > 0.0 ? _lens.bpm : 120.0;
    if (_lens.sections.isNotEmpty) {
      final lastSec = _lens.sections.last;
      final totalBeats = lastSec.startBeat + lastSec.durationBeats;
      if (totalBeats > 0.0) {
        return totalBeats * (60.0 / bpm);
      }
    }
    return 16.0 * (60.0 / bpm);
  }

  /// Delegates nested `sample_cas_refs` lookup directly to [extractWebDocumentSampleCasRefs] (`M40.8c`).
  Map<String, String>? extractNestedSampleCasRefs(Object? rawDoc) =>
      extractWebDocumentSampleCasRefs(rawDoc);

  /// Delegates synthetic path-string SHA-256 detection to [isSyntheticSamplePathSha256] (`M40.8c`).
  bool isPlaceholderSamplePathHash(String path, String sha) =>
      isSyntheticSamplePathSha256(path, sha);

  Future<List<double>> fetchSampleWaveformPeaks(
    String samplePath, {
    int bucketCount = 64,
  }) async {
    final clean = samplePath.trim();
    if (clean.isEmpty) return const <double>[];
    final normalizedKey = normalizeBuiltinSamplePath(clean);
    if (isLocalOrSessionCasSample(clean) &&
        (kIsWeb || webBridge != null || hasCollabSampleCasRef(clean))) {
      final peaks = _decodeLocalDriverSamplePeaks(
        clean,
        normalizedKey: normalizedKey,
        bucketCount: bucketCount,
      );
      if (peaks.isNotEmpty) {
        _storeCachedSamplePeaks(clean, peaks);
        notifyStudioChanged();
        return peaks;
      }
      return _lookupInMemorySamplePeaks(clean, normalizedKey, bucketCount);
    }
    final webUrl = resolveSamplePyramidWebFetchUrl(clean);
    if (kIsWeb && webUrl == null) return const <double>[];
    final peaks = await SampleWaveformDecoder.decodePeaks(
      clean,
      bucketCount: bucketCount,
      webUrlOverride: webUrl,
    );
    if (peaks.isEmpty) {
      _errorMessage = 'Sample file not found: $samplePath';
      notifyStudioChanged();
      return const <double>[];
    }
    _storeCachedSamplePeaks(clean, peaks);
    notifyStudioChanged();
    return peaks;
  }
}
