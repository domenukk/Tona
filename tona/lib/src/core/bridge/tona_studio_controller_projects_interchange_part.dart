part of 'tona_studio_controller.dart';

/// Returns `true` when [bytes] begins with a seekable `.tona` v3 bundle magic header
/// (`TONA`, legacy `VIBE`, or Zstandard frame magic).
bool isBinaryTonaBundleBytes(List<int> bytes) =>
    bytes.length >= 4 &&
    ((bytes[0] == 0x54 &&
            bytes[1] == 0x4F &&
            bytes[2] == 0x4E &&
            bytes[3] == 0x41) ||
        (bytes[0] == 0x56 &&
            bytes[1] == 0x49 &&
            bytes[2] == 0x42 &&
            bytes[3] == 0x45) ||
        (bytes[0] == 0x28 &&
            bytes[1] == 0xB5 &&
            bytes[2] == 0x2F &&
            bytes[3] == 0xFD));

/// Decodes [bytes] as a plausible plain-text `.tona` script, or returns `null` for binary/corrupt payloads.
String? tryDecodePlainTonaScript(List<int> bytes) {
  if (bytes.isEmpty || isBinaryTonaBundleBytes(bytes) || bytes.contains(0)) {
    return null;
  }
  try {
    final text = utf8.decode(bytes, allowMalformed: false);
    final trimmed = text.trim();
    if (trimmed.isEmpty) return null;
    final hasTonaSyntax =
        trimmed.contains('{') ||
        trimmed.contains('=') ||
        trimmed.contains('(') ||
        trimmed.startsWith('//') ||
        trimmed.startsWith('#');
    return hasTonaSyntax ? text : null;
  } on FormatException catch (err) {
    debugPrint('[tryDecodePlainTonaScript] Non-UTF-8 bytes: ${err.message}');
    return null;
  }
}

extension TonaStudioControllerProjectsInterchangeExt on TonaStudioController {
  /// Renders stereo PCM buffers for browser `web_video_muxer.ts` audio+video muxing (`M39.9`, `M40.4`).
  Future<
    ({
      Float32List left,
      Float32List right,
      int sampleRate,
      double durationSeconds,
    })
  >
  renderStereoPcmForVideoMux({
    int sampleRate = 48000,
    StudioAudioNormalizationMode normalize = StudioAudioNormalizationMode.off,
    double? durationSeconds,
    double? startBeat,
    double? endBeat,
    String? sectionName,
  }) async {
    final hasRange =
        startBeat != null ||
        endBeat != null ||
        (sectionName != null && sectionName.isNotEmpty);
    final dur =
        durationSeconds ??
        ((hasRange || masterTempoMap.length > 1)
            ? null
            : computeFullSongDurationSeconds());
    final resp = await _executeExportBridgeCommand(<String, Object?>{
      'cmd': 'render_offline_audio',
      'code': _sourceCode,
      if (dur != null) 'duration_seconds': dur,
      if (startBeat != null) 'start_beat': startBeat,
      if (endBeat != null) 'end_beat': endBeat,
      if (sectionName != null && sectionName.isNotEmpty)
        'section_name': sectionName,
      'sample_rate': sampleRate,
      'bit_depth': 16,
      'include_wav': false,
      'include_pcm': true,
      if (normalize != StudioAudioNormalizationMode.off) ...<String, Object?>{
        'mode': normalize.wireSlug,
        'event': <String, Object?>{'normalize': normalize.wireSlug},
      },
    });
    if (resp['status'] != 'offline_audio_rendered') {
      throw StateError(
        'Audio render for video mux failed: ${resp['message'] ?? resp['status']}',
      );
    }
    final left = _extractFloat32Pcm(resp['left']);
    final right = _extractFloat32Pcm(resp['right']);
    final outSr = (resp['sample_rate'] as num?)?.toInt() ?? sampleRate;
    final fallbackDur =
        dur ??
        (left.isNotEmpty
            ? left.length / math.max(1, outSr)
            : computeFullSongDurationSeconds());
    return (
      left: left,
      right: right,
      sampleRate: outSr,
      durationSeconds:
          (resp['duration_seconds'] as num?)?.toDouble() ?? fallbackDur,
    );
  }

  Future<Uint8List> _exportBinaryArtifact({
    required Map<String, dynamic> req,
    required String expectedStatus,
    required String bytesKey,
    required String banner,
    required String errorSubject,
  }) async {
    _setIsExporting(true);
    try {
      final resp = await _executeExportBridgeCommand(req);
      final bytes = _extractBinaryBytes(resp[bytesKey]);
      if (resp['status'] == expectedStatus && bytes.isNotEmpty) {
        _lastStatusBanner = banner;
        notifyStudioChanged();
        return bytes;
      }
      throw StateError(
        'Failed to export $errorSubject: ${resp['message'] ?? resp['status']}',
      );
    } finally {
      _setIsExporting(false);
    }
  }

  Future<Uint8List> exportTonaBundleV3() => _exportBinaryArtifact(
    req: <String, dynamic>{
      'cmd': 'export_seekable_tona_bundle_v3',
      'code': _sourceCode,
    },
    expectedStatus: 'tona_bundle_v3_exported',
    bytesKey: 'bundle_bytes',
    banner: 'Exported .tona v3.0 Bundle',
    errorSubject: '.tona v3 bundle',
  );

  /// Exports the project as a canonical plain-text multi-file `.zip` archive
  /// (`<slug>/main.tona`, `<slug>/tracks/<id>.tona`, `<slug>/project.json`, `<slug>/samples/*`)
  /// that `tona-render` can compile and render directly (zipped or unzipped).
  Future<TonaProjectTreeExportResult> exportProjectTreeZip({
    String? title,
  }) async {
    _setIsExporting(true);
    try {
      final cleanTitle = (title ?? activePresetName).trim();
      final resp = await _executeExportBridgeCommand(<String, Object?>{
        'cmd': 'export_project_tree_zip',
        'code': _sourceCode,
        if (cleanTitle.isNotEmpty) 'title': cleanTitle,
      });
      final bytes = _extractBinaryBytes(resp['zip_bytes']);
      if (resp['status'] == 'project_tree_zip_exported' && bytes.isNotEmpty) {
        final rawEntries = resp['entry_names'];
        final entryNames =
            rawEntries is List<Object?>
                ? rawEntries
                    .map((Object? e) => e?.toString() ?? '')
                    .where((String s) => s.isNotEmpty)
                    .toList(growable: false)
                : const <String>[];
        final rootDir =
            resp['root_dir_name']?.toString().trim().isNotEmpty == true
                ? resp['root_dir_name'].toString().trim()
                : 'tona_project';
        final trackCount = (resp['track_count'] as num?)?.toInt() ?? 0;
        final sampleCount = (resp['sample_count'] as num?)?.toInt() ?? 0;
        _lastStatusBanner =
            'Exported $rootDir.zip (${entryNames.length} files · $trackCount tracks)';
        notifyStudioChanged();
        return TonaProjectTreeExportResult(
          zipBytes: bytes,
          entryNames: entryNames,
          rootDirName: rootDir,
          trackCount: trackCount,
          sampleCount: sampleCount,
        );
      }
      throw StateError(
        'Failed to export project tree ZIP: ${resp['message'] ?? resp['status']}',
      );
    } finally {
      _setIsExporting(false);
    }
  }

  /// Fetches the canonical Rust-exploded multi-file tree preview without mutating session state.
  Future<TonaProjectTreeSnapshot> fetchProjectTreeSnapshot({
    String? title,
  }) async {
    final cleanTitle = (title ?? activePresetName).trim();
    final resp = await _executeExportBridgeCommand(<String, Object?>{
      'cmd': 'get_project_tree_snapshot',
      'code': _sourceCode,
      if (cleanTitle.isNotEmpty) 'title': cleanTitle,
    });
    if (resp['status'] != 'project_tree_snapshot_ready') {
      throw StateError(
        'Failed to inspect project tree: ${resp['message'] ?? resp['status']}',
      );
    }
    final trackFiles = <String, String>{};
    final rawTracks = resp['track_files'];
    if (rawTracks is Map<Object?, Object?>) {
      for (final entry in rawTracks.entries) {
        final key = entry.key?.toString() ?? '';
        final val = entry.value?.toString() ?? '';
        if (key.isNotEmpty) trackFiles[key] = val;
      }
    }
    final rawSamples = resp['sample_paths'];
    final samplePaths =
        rawSamples is List<Object?>
            ? rawSamples
                .map((Object? e) => e?.toString() ?? '')
                .where((String s) => s.isNotEmpty)
                .toList(growable: false)
            : const <String>[];
    final rootDir =
        resp['root_dir_name']?.toString().trim().isNotEmpty == true
            ? resp['root_dir_name'].toString().trim()
            : 'tona_project';
    return TonaProjectTreeSnapshot(
      rootDirName: rootDir,
      mainSource: resp['main_source']?.toString() ?? _sourceCode,
      trackFiles: Map<String, String>.unmodifiable(trackFiles),
      manifestJson: resp['manifest_json']?.toString() ?? '{}',
      samplePaths: List<String>.unmodifiable(samplePaths),
    );
  }

  Future<Uint8List> exportAbletonAls({double? bpm}) {
    final effectiveBpm = bpm ?? _lens.bpm;
    return _exportBinaryArtifact(
      req: <String, dynamic>{
        'cmd': 'export_ableton_als',
        'code': _sourceCode,
        'bpm': effectiveBpm,
      },
      expectedStatus: 'ableton_als_exported',
      bytesKey: 'als_bytes',
      banner: 'Exported Live Set (.als)',
      errorSubject: 'Live Set (.als)',
    );
  }

  Future<Uint8List> exportMidiSmf({double? bpm}) {
    final effectiveBpm = bpm ?? _lens.bpm;
    return _exportBinaryArtifact(
      req: <String, dynamic>{
        'cmd': 'export_midi_smf',
        'code': _sourceCode,
        'bpm': effectiveBpm,
      },
      expectedStatus: 'midi_smf_exported',
      bytesKey: 'midi_bytes',
      banner: 'Exported MIDI Standard File (.mid)',
      errorSubject: 'Standard MIDI File',
    );
  }

  Future<Uint8List> exportVideo({
    String format = 'gif',
    int width = 1280,
    int height = 720,
    double fps = 30.0,
    int? sampleRate,
    StudioAudioNormalizationMode normalize = StudioAudioNormalizationMode.off,
    String? preset,
    double? durationSeconds,
    double? startBeat,
    double? endBeat,
    String? sectionName,
    List<double>? shaderParams,
  }) {
    final cleanSection =
        (sectionName != null && sectionName.trim().isNotEmpty)
            ? sectionName.trim()
            : null;
    final hasScope =
        startBeat != null || endBeat != null || cleanSection != null;
    final resolvedDuration =
        durationSeconds ??
        ((hasScope || masterTempoMap.length > 1)
            ? null
            : computeFullSongDurationSeconds());
    final cleanPreset =
        (preset != null && preset.trim().isNotEmpty) ? preset.trim() : null;
    final wsFiles = captureJjWorkspaceFiles();
    final hasMultiFile = wsFiles.keys.any(
      (String k) =>
          k != 'main.tona' &&
          k != 'main.vs' &&
          k != '.tona_project_meta.json' &&
          k != '.vibe_project_meta.json' &&
          k != 'project_meta.json',
    );
    return _exportBinaryArtifact(
      req: <String, Object?>{
        'cmd': 'export_video',
        'code': _sourceCode,
        'format': format,
        'width': width,
        'height': height,
        'fps': fps,
        if (sampleRate != null) 'sample_rate': sampleRate,
        if (normalize != StudioAudioNormalizationMode.off) ...<String, Object?>{
          'mode': normalize.wireSlug,
          'normalize': normalize.wireSlug,
        },
        if (hasMultiFile) 'workspace_files': wsFiles,
        if (cleanPreset != null) 'preset': cleanPreset,
        if (resolvedDuration != null) 'duration_seconds': resolvedDuration,
        if (startBeat != null) 'start_beat': startBeat,
        if (endBeat != null) 'end_beat': endBeat,
        if (cleanSection != null) 'section_name': cleanSection,
        if (shaderParams != null && shaderParams.isNotEmpty)
          'shader_params': shaderParams,
        'event': <String, Object?>{
          if (sampleRate != null) 'sample_rate': sampleRate,
          if (normalize != StudioAudioNormalizationMode.off)
            'normalize': normalize.wireSlug,
          if (hasMultiFile) 'workspace_files': wsFiles,
          if (cleanPreset != null) 'preset': cleanPreset,
          if (resolvedDuration != null) 'duration_seconds': resolvedDuration,
          if (startBeat != null) 'start_beat': startBeat,
          if (endBeat != null) 'end_beat': endBeat,
          if (cleanSection != null) 'section_name': cleanSection,
        },
      },
      expectedStatus: 'video_exported',
      bytesKey: 'video_bytes',
      banner:
          'Exported ${format.toUpperCase()} (${width}x$height @ ${fps.toInt()}fps)',
      errorSubject: 'video',
    );
  }

  Future<Uint8List?> renderVideoStageFrame({
    int width = 320,
    int height = 180,
    String? preset,
    List<double>? shaderParams,
  }) async {
    try {
      final resp = await _executeExportBridgeCommand(<String, dynamic>{
        'cmd': 'render_video_stage_frame',
        'width': width,
        'height': height,
        if (preset != null && preset.isNotEmpty) 'preset': preset,
        if (shaderParams != null) 'shader_params': shaderParams,
      });
      if (resp['status'] == 'video_stage_frame_rendered') {
        final bytes = _extractBinaryBytes(resp['rgba_bytes']);
        if (bytes.isNotEmpty) return bytes;
      }
    } on Object catch (err) {
      debugPrint('[renderVideoStageFrame] Frame render error: $err');
    }
    return null;
  }

  Future<bool> _importBinaryProjectAsset({
    required String tag,
    required Map<String, dynamic> req,
    required String banner,
  }) async {
    stopAllActiveRecordingsForProjectTransition();
    _setIsExporting(true);
    try {
      final resp = await _executeExportBridgeCommand(req);
      if (resp['status'] == 'error') {
        final msg = resp['message'] as String? ?? 'Unknown error';
        debugPrint('[$tag] Native import error: $msg');
        return false;
      }
      _selectedClipIds.clear();
      arrangerSelection.clearSelection();
      clearCollabSampleCasForProjectSwitch();
      clipWarpControllerHooksExpando[this]?.clearAll();
      _applyBridgeResponse(resp);
      _lastStatusBanner = banner;
      notifyStudioChanged();
      return true;
    } finally {
      _setIsExporting(false);
    }
  }

  /// Imports a Standard MIDI File (`.mid`), either replacing the session (or creating a new
  /// project when [openAsNewProject] is `true`) or non-destructively appending MIDI tracks
  /// into the active project when [appendToProject] is `true` (`M40.4`).
  Future<bool> importMidiSmf(
    List<int> bytes, {
    bool appendToProject = false,
    bool openAsNewProject = false,
    String? fileName,
  }) async {
    if (bytes.isEmpty) return false;
    final payload = bytes is Uint8List ? bytes : Uint8List.fromList(bytes);
    final wantsNew = !appendToProject && openAsNewProject;
    final cleanName =
        (fileName != null && fileName.trim().isNotEmpty)
            ? fileName.trim()
            : (wantsNew ? 'Imported MIDI.mid' : null);
    String derivedTitle = 'Imported MIDI';
    if (cleanName != null) {
      final lower = cleanName.toLowerCase();
      final stem =
          lower.endsWith('.midi')
              ? cleanName.substring(0, cleanName.length - 5)
              : (lower.endsWith('.mid')
                  ? cleanName.substring(0, cleanName.length - 4)
                  : cleanName);
      derivedTitle = _deriveTitleFromVsFileName(stem);
    }
    if (!appendToProject) {
      stopAllActiveRecordingsForProjectTransition();
    }
    _setIsExporting(true);
    try {
      final resp = await _executeExportBridgeCommand(<String, Object?>{
        'cmd': 'import_midi_bytes',
        'midi_bytes': payload,
        'append': appendToProject,
        'open_as_new_project': wantsNew,
        'mode': appendToProject ? 'append' : 'replace',
        if (cleanName != null) 'file_path': cleanName,
        'event': <String, Object?>{
          'append': appendToProject,
          'mode': appendToProject ? 'append' : 'replace',
          'open_as_new_project': wantsNew,
          if (cleanName != null) 'file_name': cleanName,
        },
      });
      if (resp['status'] == 'error') {
        final msg = resp['message'] as String? ?? 'Unknown error';
        debugPrint('[importMidiSmf] MIDI import error: $msg');
        return false;
      }
      final ps = _projectStore;
      if (resp['status'] == 'midi_project_imported') {
        _mergeBridgeProjectsList(resp['projects']);
        final remoteId = resp['active_project_id']?.toString().trim() ?? '';
        final projObj = resp['project'];
        final remoteTitle =
            projObj is Map<Object?, Object?> &&
                    (projObj['title']?.toString().trim().isNotEmpty == true)
                ? projObj['title']!.toString().trim()
                : derivedTitle;
        final remoteCode = resp['code']?.toString() ?? '';
        if (remoteId.isNotEmpty) {
          ps.activeProjectId = remoteId;
          webBridge?.setProjectId(remoteId);
          collab.createOrJoinSession(sessionHash: remoteId, title: remoteTitle);
        }
        _activePresetName = remoteTitle;
        if (remoteCode.isNotEmpty) {
          loadScript(remoteCode, isProjectSwitch: true);
        }
        _syncActiveProjectRecordInStore();
      } else {
        if (wantsNew) {
          _syncActiveProjectRecordInStore();
        }
        if (!appendToProject) {
          _selectedClipIds.clear();
          arrangerSelection.clearSelection();
          clearCollabSampleCasForProjectSwitch();
          clipWarpControllerHooksExpando[this]?.clearAll();
        }
        final prevRev = _revision;
        _applyBridgeResponse(resp);
        if (wantsNew) {
          final nextId = _slugifyProjectId(derivedTitle, ++ps.idCounter);
          ps.activeProjectId = nextId;
          webBridge?.setProjectId(nextId);
          collab.createOrJoinSession(sessionHash: nextId, title: derivedTitle);
          _activePresetName = derivedTitle;
        } else {
          broadcastLocalSourceEditOverWsIfNeeded(
            _sourceCode,
            baseRevision: prevRev,
          );
        }
        _syncActiveProjectRecordInStore();
      }
      _lastStatusBanner =
          appendToProject
              ? 'Appended MIDI Tracks (.mid)'
              : (wantsNew
                  ? 'Imported MIDI Project "$sessionTitle"'
                  : 'Imported Standard MIDI File (.mid)');
      notifyStudioChanged();
      return true;
    } finally {
      _setIsExporting(false);
    }
  }

  /// Opens the file picker for `.mid`/`.midi` and imports with [mode] (`M40.4`).
  Future<bool> pickAndImportMidiSmf({
    StudioMidiImportMode mode = StudioMidiImportMode.appendTracks,
    List<String> candidateDesktopPaths = const <String>[],
  }) async {
    final picked = await StudioExportFileSaver.pickFileWithMetadata(
      accept: '.mid,.midi,audio/midi',
      candidateDesktopPaths: candidateDesktopPaths,
    );
    if (picked == null || picked.bytes.isEmpty) return false;
    return importMidiSmf(
      picked.bytes,
      appendToProject: mode == StudioMidiImportMode.appendTracks,
      openAsNewProject: mode == StudioMidiImportMode.newProject,
      fileName: picked.name,
    );
  }

  Future<bool> importAbletonAls(List<int> bytes, {String? xml}) {
    final payload = bytes is Uint8List ? bytes : Uint8List.fromList(bytes);
    if (payload.isEmpty && (xml == null || xml.trim().isEmpty)) {
      return Future<bool>.value(false);
    }
    return _importBinaryProjectAsset(
      tag: 'importAbletonAls',
      req: <String, Object?>{
        'cmd': 'import_als_xml',
        if (payload.isNotEmpty) 'als_bytes': payload,
        if (xml != null) 'als_xml': xml,
      },
      banner: 'Imported Live Set (.als)',
    );
  }

  Future<bool> importTonaBundleV3(List<int> bytes) {
    if (bytes.isEmpty) return Future<bool>.value(false);
    final payload = bytes is Uint8List ? bytes : Uint8List.fromList(bytes);
    return _importBinaryProjectAsset(
      tag: 'importTonaBundleV3',
      req: <String, Object?>{
        'cmd': 'import_seekable_tona_bundle_v3',
        'bundle_bytes': payload,
      },
      banner: 'Imported .tona Bundle',
    );
  }

  Future<bool> importProjectBundle(List<int> bytes) =>
      importTonaBundleV3(bytes);

  /// Imports a plain-text multi-file project tree `.zip` (rooted or flat) and restores all
  /// track lanes and bundled audio samples into the active workspace.
  Future<bool> importProjectTreeZip(List<int> bytes) {
    if (bytes.isEmpty) return Future<bool>.value(false);
    final payload = bytes is Uint8List ? bytes : Uint8List.fromList(bytes);
    return _importBinaryProjectAsset(
      tag: 'importProjectTreeZip',
      req: <String, Object?>{
        'cmd': 'import_project_tree_zip',
        'zip_bytes': payload,
      },
      banner: 'Imported Project Tree (.zip)',
    );
  }
}

/// Result payload returned by [TonaStudioControllerProjectsInterchangeExt.exportProjectTreeZip].
@immutable
class TonaProjectTreeExportResult {
  const TonaProjectTreeExportResult({
    required this.zipBytes,
    required this.entryNames,
    required this.rootDirName,
    required this.trackCount,
    required this.sampleCount,
  });

  final Uint8List zipBytes;
  final List<String> entryNames;
  final String rootDirName;
  final int trackCount;
  final int sampleCount;
}

/// Read-only canonical multi-file tree preview returned by Rust SSOT.
@immutable
class TonaProjectTreeSnapshot {
  const TonaProjectTreeSnapshot({
    required this.rootDirName,
    required this.mainSource,
    required this.trackFiles,
    required this.manifestJson,
    required this.samplePaths,
  });

  final String rootDirName;
  final String mainSource;
  final Map<String, String> trackFiles;
  final String manifestJson;
  final List<String> samplePaths;
}
