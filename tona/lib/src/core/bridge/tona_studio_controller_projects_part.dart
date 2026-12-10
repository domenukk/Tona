part of 'tona_studio_controller.dart';

/// Audio container formats supported by studio offline master & stem exports (`M39.9`).
enum StudioAudioExportFormat {
  wav('wav', 'WAV (PCM)', 'audio/wav'),
  flac('flac', 'FLAC (Lossless)', 'audio/flac');

  const StudioAudioExportFormat(this.wireSlug, this.label, this.mimeType);
  final String wireSlug;
  final String label;
  final String mimeType;
}

/// Peak / loudness normalization target applied during offline audio export (`M39.9`).
enum StudioAudioNormalizationMode {
  off('off', 'Off'),
  peakMinus1Dbtp('peak_minus_1', '-1.0 dBTP Peak'),
  lufsMinus14Streaming('lufs_minus_14', '-14.0 LUFS Streaming');

  const StudioAudioNormalizationMode(this.wireSlug, this.label);
  final String wireSlug;
  final String label;
}

/// Dither mode applied before 16-bit integer PCM quantization (`M39.9`).
enum StudioAudioDitherMode {
  off('off', 'Off'),
  tpdf16Bit('tpdf', 'TPDF (16-bit)');

  const StudioAudioDitherMode(this.wireSlug, this.label);
  final String wireSlug;
  final String label;
}

/// Supported export sample rates in Hz (`M39.9`).
const List<int> kStudioExportSampleRatesHz = <int>[44100, 48000, 96000];

/// Supported export bit depths (`M40.4`).
const List<int> kStudioExportBitDepths = <int>[16, 24, 32];

/// Import destination mode for Standard MIDI Files (`.mid`, `M40.4`).
enum StudioMidiImportMode {
  appendTracks('append', 'Append Tracks'),
  newProject('replace', 'New Project');

  const StudioMidiImportMode(this.wireSlug, this.label);
  final String wireSlug;
  final String label;
}

/// Durable metadata summary for a saved project in the Multi-Project Manager (`M39.9`).
class SavedProjectRecord {
  const SavedProjectRecord({
    required this.projectId,
    required this.title,
    required this.bpm,
    required this.updatedAtMs,
    required this.revision,
    required this.sourceCode,
    this.isActive = false,
  });

  final String projectId;
  final String title;
  final double bpm;
  final int updatedAtMs;
  final int revision;
  final String sourceCode;
  final bool isActive;

  SavedProjectRecord copyWith({
    String? projectId,
    String? title,
    double? bpm,
    int? updatedAtMs,
    int? revision,
    String? sourceCode,
    bool? isActive,
  }) => SavedProjectRecord(
    projectId: projectId ?? this.projectId,
    title: title ?? this.title,
    bpm: bpm ?? this.bpm,
    updatedAtMs: updatedAtMs ?? this.updatedAtMs,
    revision: revision ?? this.revision,
    sourceCode: sourceCode ?? this.sourceCode,
    isActive: isActive ?? this.isActive,
  );

  /// Human-friendly relative timestamp string — never raw ISO-8601 strings (`M39.9`).
  String formatRelativeUpdatedTime([DateTime? now]) {
    final currentMs = (now ?? DateTime.now()).millisecondsSinceEpoch;
    final diffSec = math.max(0, (currentMs - updatedAtMs) ~/ 1000);
    if (diffSec < 15) return 'Just now';
    if (diffSec < 60) return '${diffSec}s ago';
    final diffMin = diffSec ~/ 60;
    if (diffMin < 60) return '${diffMin}m ago';
    final diffHr = diffMin ~/ 60;
    if (diffHr < 24) return '${diffHr}h ago';
    final diffDays = diffHr ~/ 24;
    if (diffDays == 1) return 'Yesterday';
    return '${diffDays}d ago';
  }
}

class _ControllerProjectManagerStore {
  String activeProjectId = 'default_project';
  final Map<String, SavedProjectRecord> projects =
      <String, SavedProjectRecord>{};
  int idCounter = 0;
  bool isExporting = false;
  bool didInitialHydrate = false;
}

final Expando<_ControllerProjectManagerStore> _kProjectManagerStores =
    Expando<_ControllerProjectManagerStore>('tona_studio_project_stores');

Uint8List _extractBinaryBytes(Object? raw) {
  if (raw is Uint8List) return raw;
  if (raw is List<int>) return Uint8List.fromList(raw);
  if (raw is List<Object?>) {
    return Uint8List.fromList(
      raw.whereType<num>().map((num n) => n.toInt()).toList(growable: false),
    );
  }
  return Uint8List(0);
}

Float32List _extractFloat32Pcm(Object? raw) {
  if (raw is Float32List) return raw;
  if (raw is List<Object?>) {
    return Float32List.fromList(
      raw.whereType<num>().map((num n) => n.toDouble()).toList(growable: false),
    );
  }
  return Float32List(0);
}

String _slugifyProjectId(String rawTitle, int suffix) {
  final lowered = rawTitle.trim().toLowerCase();
  final buf = StringBuffer();
  for (int i = 0; i < lowered.length && buf.length < 24; i++) {
    final c = lowered.codeUnitAt(i);
    if ((c >= 0x30 && c <= 0x39) || (c >= 0x61 && c <= 0x7A)) {
      buf.writeCharCode(c);
    } else if (buf.isNotEmpty) {
      buf.write('_');
    }
  }
  final clean = buf.toString().replaceAll('__', '_');
  final prefix = clean.isEmpty ? 'project' : clean;
  final ts = DateTime.now().millisecondsSinceEpoch;
  return '${prefix}_${ts}_$suffix';
}

String _deriveTitleFromVsFileName(String rawName) {
  final normalized = rawName.replaceAll('\\', '/').trim();
  final slash = normalized.lastIndexOf('/');
  final base = slash >= 0 ? normalized.substring(slash + 1) : normalized;
  final lower = base.toLowerCase();
  String stripped = base;
  for (final ext in const <String>['.tona', '.vs', '.txt']) {
    if (lower.endsWith(ext) && base.length > ext.length) {
      stripped = base.substring(0, base.length - ext.length);
      break;
    }
  }
  final cleaned = stripped
      .replaceAll('_', ' ')
      .replaceAll('-', ' ')
      .split(' ')
      .where((String s) => s.isNotEmpty)
      .join(' ');
  return cleaned.isEmpty ? 'Imported Project' : cleaned;
}

extension TonaStudioControllerProjectsExt on TonaStudioController {
  _ControllerProjectManagerStore get _projectStore {
    var existing = _kProjectManagerStores[this];
    if (existing == null) {
      existing = _ControllerProjectManagerStore();
      _kProjectManagerStores[this] = existing;
      final initId = webBridge?.projectId ?? 'default_project';
      existing.activeProjectId = initId;
      existing.projects[initId] = SavedProjectRecord(
        projectId: initId,
        title: collab.sessionTitle,
        bpm: transport.bpm,
        updatedAtMs: DateTime.now().millisecondsSinceEpoch,
        revision: _revision,
        sourceCode: _sourceCode,
        isActive: true,
      );
    }
    return existing;
  }

  /// Active project identifier in the Multi-Project Manager (`M39.9`).
  String get activeProjectId => _projectStore.activeProjectId;

  /// True while an async export or file import picker operation is active (`M39.9`).
  bool get isExporting => _projectStore.isExporting;

  void _setIsExporting(bool value) {
    if (_projectStore.isExporting == value) return;
    _projectStore.isExporting = value;
    notifyStudioChanged();
  }

  void _syncActiveProjectRecordInStore() {
    final ps = _projectStore;
    final id = ps.activeProjectId;
    final existing = ps.projects[id];
    final resolvedTitle =
        (existing != null && existing.title.trim().isNotEmpty)
            ? existing.title
            : collab.sessionTitle;
    ps.projects[id] = SavedProjectRecord(
      projectId: id,
      title: resolvedTitle,
      bpm: transport.bpm,
      updatedAtMs:
          existing?.sourceCode == _sourceCode
              ? existing!.updatedAtMs
              : DateTime.now().millisecondsSinceEpoch,
      revision: _revision,
      sourceCode: _sourceCode,
      isActive: true,
    );
  }

  /// All saved durable projects sorted newest-first (`M39.9`).
  List<SavedProjectRecord> get savedProjects {
    _syncActiveProjectRecordInStore();
    final ps = _projectStore;
    final list = ps.projects.values
        .map(
          (SavedProjectRecord r) =>
              r.copyWith(isActive: r.projectId == ps.activeProjectId),
        )
        .toList(growable: false)
      ..sort((SavedProjectRecord a, SavedProjectRecord b) {
        final cmp = b.updatedAtMs.compareTo(a.updatedAtMs);
        return cmp != 0 ? cmp : a.projectId.compareTo(b.projectId);
      });
    return list;
  }

  void _mergeBridgeProjectsList(Object? rawProjects) {
    if (rawProjects is! List<Object?>) return;
    final ps = _projectStore;
    for (final item in rawProjects) {
      if (item is! Map<Object?, Object?>) continue;
      final pid = item['project_id']?.toString().trim() ?? '';
      if (pid.isEmpty) continue;
      final existing = ps.projects[pid];
      ps.projects[pid] = SavedProjectRecord(
        projectId: pid,
        title:
            item['title']?.toString().trim().isNotEmpty == true
                ? item['title']!.toString().trim()
                : (existing?.title ?? pid),
        bpm: (item['bpm'] as num?)?.toDouble() ?? existing?.bpm ?? 120.0,
        updatedAtMs:
            (item['updated_at_ms'] as num?)?.toInt() ??
            existing?.updatedAtMs ??
            DateTime.now().millisecondsSinceEpoch,
        revision:
            (item['revision'] as num?)?.toInt() ?? existing?.revision ?? 1,
        sourceCode:
            pid == ps.activeProjectId
                ? _sourceCode
                : (existing?.sourceCode ?? ''),
        isActive: pid == ps.activeProjectId,
      );
    }
  }

  Future<Map<String, Object?>?> _executeProjectCrudBridgeCommand(
    Map<String, Object?> req,
  ) async {
    if (webBridge != null && !bridge.isNativeFfiBound) {
      return webBridge!.executeCommand(req);
    }
    if (bridge.isNativeFfiBound) {
      return bridge.executeNativeCommandSync(req);
    }
    return null;
  }

  static String _dedupHydratedTitle(String raw) {
    final t = raw.trim(), sep = t.indexOf(' · ');
    if (sep > 0) {
      final l = t.substring(0, sep).trim(), r = t.substring(sep + 3).trim();
      if (l.isNotEmpty && l.toLowerCase() == r.toLowerCase()) return l;
    }
    return t;
  }

  /// Hydrates saved project metadata once when the controller/worker is ready (`M40.5`).
  void ensureSavedProjectsHydratedOnce() {
    final ps = _projectStore;
    if (ps.didInitialHydrate) return;
    final ready =
        (webBridge != null && webBridge!.isWasmReady) ||
        (webBridge == null &&
            bridge.isNativeFfiBound &&
            bridge.hasExplicitStorageDir);
    if (!ready) return;
    ps.didInitialHydrate = true;
    Future<void>.microtask(() => unawaited(refreshSavedProjects()));
  }

  Future<List<SavedProjectRecord>> refreshSavedProjects() async {
    _projectStore.didInitialHydrate = true;
    _syncActiveProjectRecordInStore();
    final resp = await _executeProjectCrudBridgeCommand(<String, Object?>{
      'cmd': 'list_projects',
    });
    if (resp != null && resp['status'] == 'projects_listed') {
      final remoteActive = resp['active_project_id']?.toString().trim() ?? '';
      if (remoteActive.isNotEmpty) _projectStore.activeProjectId = remoteActive;
      final projObj = resp['project'];
      if (projObj is Map<Object?, Object?>) {
        final remoteTitle = _dedupHydratedTitle(
          projObj['title']?.toString() ?? '',
        );
        if (remoteTitle.isNotEmpty) {
          if (collab.sessionHash.isEmpty ||
              collab.sessionHash == 'local' ||
              collab.sessionHash == 'default_project') {
            collab.setSessionHash(_projectStore.activeProjectId);
          }
          final curTitle = collab.sessionTitle.trim();
          final isPlaceholder =
              remoteTitle == 'Untitled Project' ||
              remoteTitle == 'Live Studio Session' ||
              remoteTitle == 'default_project';
          if (!isPlaceholder ||
              curTitle.isEmpty ||
              curTitle == 'Live Studio Session') {
            collab.setSessionTitle(remoteTitle);
          }
          if (_activePresetName.trim().toLowerCase() ==
              remoteTitle.toLowerCase()) {
            _activePresetName = '';
          }
        }
      }
      _mergeBridgeProjectsList(resp['projects']);
    }
    notifyStudioChanged();
    return savedProjects;
  }

  Future<SavedProjectRecord> createNewProject({
    String? title,
    String? initialScript,
  }) async {
    stopAllActiveRecordingsForProjectTransition();
    _syncActiveProjectRecordInStore();
    final ps = _projectStore;
    final cleanTitle =
        (title != null && title.trim().isNotEmpty)
            ? title.trim()
            : 'Untitled Project ${ps.projects.length + 1}';
    final starterCode =
        (initialScript != null && initialScript.trim().isNotEmpty)
            ? initialScript
            : AppConstants.defaultStarterScript;
    var nextId = _slugifyProjectId(cleanTitle, ++ps.idCounter);
    final resp = await _executeProjectCrudBridgeCommand(<String, dynamic>{
      'cmd': 'create_project',
      'new_name': cleanTitle,
      'code': starterCode,
    });
    if (resp != null && resp['status'] == 'project_created') {
      final remoteId = resp['active_project_id']?.toString().trim() ?? '';
      if (remoteId.isNotEmpty) nextId = remoteId;
      _mergeBridgeProjectsList(resp['projects']);
    }
    ps.activeProjectId = nextId;
    webBridge?.setProjectId(nextId);
    collab.createOrJoinSession(sessionHash: nextId, title: cleanTitle);
    _activePresetName = cleanTitle;
    loadScript(starterCode, isProjectSwitch: true);
    final created = SavedProjectRecord(
      projectId: nextId,
      title: cleanTitle,
      bpm: transport.bpm,
      updatedAtMs: DateTime.now().millisecondsSinceEpoch,
      revision: _revision,
      sourceCode: _sourceCode,
      isActive: true,
    );
    ps.projects[nextId] = created;
    _lastStatusBanner = 'Created project "$cleanTitle"';
    notifyStudioChanged();
    return created;
  }

  Future<SavedProjectRecord?> switchToProject(String projectId) async {
    final targetId = projectId.trim();
    if (targetId.isEmpty) return null;
    stopAllActiveRecordingsForProjectTransition();
    _syncActiveProjectRecordInStore();
    final ps = _projectStore;
    String? restoredCode = ps.projects[targetId]?.sourceCode;
    String restoredTitle = ps.projects[targetId]?.title ?? targetId;
    final resp = await _executeProjectCrudBridgeCommand(<String, dynamic>{
      'cmd': 'switch_project',
      'target_id': targetId,
    });
    if (resp != null && resp['status'] == 'project_switched') {
      final remoteCode = resp['code']?.toString() ?? '';
      if (remoteCode.isNotEmpty) restoredCode = remoteCode;
      final projObj = resp['project'];
      if (projObj is Map<Object?, Object?>) {
        final t = projObj['title']?.toString().trim() ?? '';
        if (t.isNotEmpty) restoredTitle = t;
      }
      _mergeBridgeProjectsList(resp['projects']);
    }
    if (restoredCode == null || restoredCode.isEmpty) {
      if (!ps.projects.containsKey(targetId)) return null;
      restoredCode = AppConstants.defaultStarterScript;
    }
    ps.activeProjectId = targetId;
    webBridge?.setProjectId(targetId);
    collab.createOrJoinSession(sessionHash: targetId, title: restoredTitle);
    _activePresetName = restoredTitle;
    loadScript(restoredCode, isProjectSwitch: true);
    final switched = SavedProjectRecord(
      projectId: targetId,
      title: restoredTitle,
      bpm: transport.bpm,
      updatedAtMs: DateTime.now().millisecondsSinceEpoch,
      revision: _revision,
      sourceCode: _sourceCode,
      isActive: true,
    );
    ps.projects[targetId] = switched;
    _lastStatusBanner = 'Opened project "$restoredTitle"';
    notifyStudioChanged();
    return switched;
  }

  Future<SavedProjectRecord> saveProjectAs(String newTitle) async {
    final cleanTitle = newTitle.trim();
    if (cleanTitle.isEmpty) {
      throw ArgumentError('Save As project title cannot be empty');
    }
    _syncActiveProjectRecordInStore();
    final ps = _projectStore;
    final clonedSource = _sourceCode;
    var nextId = _slugifyProjectId(cleanTitle, ++ps.idCounter);
    final resp = await _executeProjectCrudBridgeCommand(<String, dynamic>{
      'cmd': 'save_project_as',
      'new_name': cleanTitle,
      'code': clonedSource,
    });
    if (resp != null && resp['status'] == 'project_saved_as') {
      final remoteId = resp['active_project_id']?.toString().trim() ?? '';
      if (remoteId.isNotEmpty) nextId = remoteId;
      _mergeBridgeProjectsList(resp['projects']);
    }
    ps.activeProjectId = nextId;
    webBridge?.setProjectId(nextId);
    collab.createOrJoinSession(sessionHash: nextId, title: cleanTitle);
    _activePresetName = cleanTitle;
    final dup = SavedProjectRecord(
      projectId: nextId,
      title: cleanTitle,
      bpm: transport.bpm,
      updatedAtMs: DateTime.now().millisecondsSinceEpoch,
      revision: _revision,
      sourceCode: clonedSource,
      isActive: true,
    );
    ps.projects[nextId] = dup;
    _lastStatusBanner = 'Saved copy "$cleanTitle"';
    notifyStudioChanged();
    return dup;
  }

  /// Renames a project's title without touching or replacing its song source (`M39.9`).
  Future<SavedProjectRecord> renameProject(
    String newTitle, {
    String? projectId,
  }) async {
    final cleanTitle = newTitle.trim();
    if (cleanTitle.isEmpty) {
      throw ArgumentError('Project title cannot be empty');
    }
    _syncActiveProjectRecordInStore();
    final ps = _projectStore;
    final targetId =
        (projectId != null && projectId.trim().isNotEmpty)
            ? projectId.trim()
            : ps.activeProjectId;
    final resp = await _executeProjectCrudBridgeCommand(<String, dynamic>{
      'cmd': 'rename_project',
      'target_id': targetId,
      'new_name': cleanTitle,
    });
    if (resp != null && resp['status'] == 'project_renamed') {
      _mergeBridgeProjectsList(resp['projects']);
    }
    final existing = ps.projects[targetId];
    final updated = (existing ??
            SavedProjectRecord(
              projectId: targetId,
              title: cleanTitle,
              bpm: transport.bpm,
              updatedAtMs: DateTime.now().millisecondsSinceEpoch,
              revision: _revision,
              sourceCode: _sourceCode,
              isActive: targetId == ps.activeProjectId,
            ))
        .copyWith(
          title: cleanTitle,
          updatedAtMs: DateTime.now().millisecondsSinceEpoch,
        );
    ps.projects[targetId] = updated;
    if (targetId == ps.activeProjectId) {
      collab.createOrJoinSession(sessionHash: targetId, title: cleanTitle);
      collab.setSessionTitle(cleanTitle);
      _activePresetName = cleanTitle;
    }
    _lastStatusBanner = 'Renamed project to "$cleanTitle"';
    notifyStudioChanged();
    return updated;
  }

  Future<SavedProjectRecord?> deleteProject(String projectId) async {
    final targetId = projectId.trim();
    if (targetId.isEmpty) return null;
    final ps = _projectStore;
    if (ps.activeProjectId == targetId) {
      stopAllActiveRecordingsForProjectTransition();
    }
    final resp = await _executeProjectCrudBridgeCommand(<String, dynamic>{
      'cmd': 'delete_project',
      'target_id': targetId,
    });
    if (resp != null && resp['status'] == 'project_deleted') {
      _mergeBridgeProjectsList(resp['projects']);
    }
    ps.projects.remove(targetId);
    if (ps.activeProjectId == targetId) {
      final remoteNextId =
          (resp != null && resp['status'] == 'project_deleted')
              ? (resp['active_project_id']?.toString().trim() ?? '')
              : '';
      if (remoteNextId.isNotEmpty && remoteNextId != targetId) {
        final remoteCode = resp!['code']?.toString() ?? '';
        final projObj = resp['project'];
        final remoteTitle =
            projObj is Map<Object?, Object?> &&
                    (projObj['title']?.toString().trim().isNotEmpty == true)
                ? projObj['title']!.toString().trim()
                : (ps.projects[remoteNextId]?.title ?? 'Untitled Project');
        ps.activeProjectId = remoteNextId;
        webBridge?.setProjectId(remoteNextId);
        collab.createOrJoinSession(
          sessionHash: remoteNextId,
          title: remoteTitle,
        );
        _activePresetName = remoteTitle;
        if (remoteCode.isNotEmpty) {
          loadScript(remoteCode, isProjectSwitch: true);
        }
        _syncActiveProjectRecordInStore();
        _lastStatusBanner = 'Deleted project';
        notifyStudioChanged();
        return ps.projects[remoteNextId];
      }
      if (ps.projects.isNotEmpty) {
        final next = savedProjects.first;
        return switchToProject(next.projectId);
      }
      return createNewProject(title: 'Untitled Project');
    }
    _lastStatusBanner = 'Deleted project';
    notifyStudioChanged();
    return ps.projects[ps.activeProjectId];
  }

  /// Imports a `.tona` script from disk (or provided [sourceCode]) into a new or current project.
  /// Always clears [isExporting] in a `finally` block even when the browser picker is cancelled (`M39.9`).
  Future<SavedProjectRecord?> importTonaFile({
    String? fileName,
    String? sourceCode,
    bool openAsNewProject = true,
  }) async {
    _setIsExporting(true);
    try {
      String resolvedName = fileName?.trim() ?? '';
      String? resolvedSource = sourceCode;
      if (resolvedSource == null) {
        final picked = await StudioExportFileSaver.pickFileWithMetadata(
          accept: '.tona,.txt',
        );
        if (picked == null || picked.bytes.isEmpty) {
          return null;
        }
        resolvedName = picked.name;
        if (isBinaryTonaBundleBytes(picked.bytes)) {
          final ok = await importTonaBundleV3(picked.bytes);
          if (!ok) {
            throw StateError(
              'Invalid or corrupted binary .tona bundle: $resolvedName',
            );
          }
          return _projectStore.projects[_projectStore.activeProjectId];
        }
        try {
          resolvedSource = utf8.decode(picked.bytes, allowMalformed: false);
        } on FormatException catch (err) {
          throw StateError(
            'Could not decode $resolvedName as UTF-8 text script: ${err.message}',
          );
        }
      }
      if (resolvedSource.trim().isEmpty) {
        return null;
      }
      stopAllActiveRecordingsForProjectTransition();
      if (resolvedName.isEmpty) {
        resolvedName = 'imported.tona';
      }
      final derivedTitle = _deriveTitleFromVsFileName(resolvedName);
      final ps = _projectStore;
      final resp = await _executeProjectCrudBridgeCommand(<String, dynamic>{
        'cmd': 'import_tona_file',
        'file_path': resolvedName,
        'code': resolvedSource,
        'open_as_new_project': openAsNewProject,
        'event': <String, Object?>{'open_as_new_project': openAsNewProject},
      });
      if (resp != null && resp['status'] == 'tona_imported') {
        _mergeBridgeProjectsList(resp['projects']);
        final remoteId = resp['active_project_id']?.toString().trim() ?? '';
        if (openAsNewProject && remoteId.isNotEmpty) {
          ps.activeProjectId = remoteId;
          webBridge?.setProjectId(remoteId);
          collab.createOrJoinSession(
            sessionHash: remoteId,
            title: derivedTitle,
          );
          _activePresetName = derivedTitle;
          loadScript(resolvedSource, isProjectSwitch: true);
          _syncActiveProjectRecordInStore();
          _lastStatusBanner = 'Imported $resolvedName';
          notifyStudioChanged();
          return ps.projects[remoteId];
        }
      } else if (openAsNewProject) {
        return await createNewProject(
          title: derivedTitle,
          initialScript: resolvedSource,
        );
      }
      if (openAsNewProject) {
        final nextId = _slugifyProjectId(derivedTitle, ++ps.idCounter);
        ps.activeProjectId = nextId;
        webBridge?.setProjectId(nextId);
        collab.createOrJoinSession(sessionHash: nextId, title: derivedTitle);
        _activePresetName = derivedTitle;
      }
      loadScript(resolvedSource, isProjectSwitch: true);
      _syncActiveProjectRecordInStore();
      _lastStatusBanner = 'Imported $resolvedName';
      notifyStudioChanged();
      return _projectStore.projects[_projectStore.activeProjectId];
    } finally {
      _setIsExporting(false);
    }
  }

  /// Renders offline master/stem WAV or lossless FLAC with sample-rate, TPDF dither & normalization (`M39.9`).
  Future<Uint8List> exportMasterAudio({
    StudioAudioExportFormat format = StudioAudioExportFormat.wav,
    int bitDepth = 16,
    double? durationSeconds,
    int sampleRate = 44100,
    double? startBeat,
    double? endBeat,
    String? sectionName,
    String? trackId,
    StudioAudioDitherMode dither = StudioAudioDitherMode.off,
    StudioAudioNormalizationMode normalize = StudioAudioNormalizationMode.off,
  }) async {
    _setIsExporting(true);
    try {
      final hasRangeWindow =
          startBeat != null ||
          endBeat != null ||
          (sectionName != null && sectionName.isNotEmpty);
      final dur =
          durationSeconds ??
          ((hasRangeWindow || masterTempoMap.length > 1)
              ? null
              : computeFullSongDurationSeconds());
      final isFlac = format == StudioAudioExportFormat.flac;
      final resp = await _executeExportBridgeCommand(<String, dynamic>{
        'cmd': isFlac ? 'export_flac_audio' : 'render_offline_audio',
        'code': _sourceCode,
        'format': format.wireSlug,
        if (dur != null) 'duration_seconds': dur,
        'sample_rate': sampleRate,
        'bit_depth': bitDepth,
        'include_wav': true,
        'include_pcm': false,
        if (trackId != null && trackId.isNotEmpty) 'track_id': trackId,
        if (startBeat != null) 'start_beat': startBeat,
        if (endBeat != null) 'end_beat': endBeat,
        if (sectionName != null && sectionName.isNotEmpty)
          'section_name': sectionName,
        'mode': normalize.wireSlug,
        'event': <String, Object?>{
          'format': format.wireSlug,
          'dither': dither.wireSlug,
          'normalize': normalize.wireSlug,
        },
      });
      final expectedStatus =
          isFlac ? 'flac_audio_exported' : 'offline_audio_rendered';
      if (resp['status'] != expectedStatus &&
          resp['status'] != 'offline_audio_rendered') {
        final detail = (resp['message'] ?? resp['status']).toString().trim();
        _errorMessage = detail;
        notifyStudioChanged();
        throw StateError(
          detail.isEmpty ? 'Offline audio render failed' : detail,
        );
      }
      final bytes = _extractBinaryBytes(
        isFlac
            ? (resp['flac_bytes'] ?? resp['audio_bytes'])
            : (resp['wav_bytes'] ?? resp['audio_bytes']),
      );
      if (bytes.isEmpty) {
        throw StateError(
          'Offline ${isFlac ? "FLAC" : "WAV"} render returned 0 bytes',
        );
      }
      final resDur =
          (resp['duration_seconds'] as num?)?.toDouble() ??
          dur ??
          computeFullSongDurationSeconds();
      final fmtLabel = isFlac ? 'FLAC' : 'WAV';
      final scopeLabel =
          sectionName != null && sectionName.isNotEmpty
              ? 'Section #$sectionName'
              : (startBeat != null && endBeat != null)
              ? 'Range ${startBeat.toStringAsFixed(1)}..${endBeat.toStringAsFixed(1)}b'
              : (trackId != null && trackId.isNotEmpty
                  ? 'Stem $trackId'
                  : '$fmtLabel Master');
      _lastStatusBanner =
          'Exported $scopeLabel ($bitDepth-bit, ${(sampleRate / 1000.0).toStringAsFixed(1)} kHz, ${resDur.toStringAsFixed(1)}s)';
      notifyStudioChanged();
      return bytes;
    } finally {
      _setIsExporting(false);
    }
  }

  /// Auto-fixes `ProgressionLoopsInSection` diagnostics via Rust SSoT (`* N` repeat multiplier).
  Future<bool> fixProgressionLoopsInScript() async {
    final resp = await _executeExportBridgeCommand(const <String, dynamic>{
      'cmd': 'fix_progression_loops',
    });
    final normalized = TonaStudioController._normalizeBridgeResponse(resp);
    if (normalized['status'] == 'error') {
      return false;
    }
    _applyBridgeResponse(normalized);
    final updatedCode = normalized['code'];
    if (updatedCode is String && updatedCode.isNotEmpty && webBridge != null) {
      browserStorageSetItem(
        studioStorageCodeKeyForProject(webBridge!.projectId),
        updatedCode,
      );
    }
    syncStoreSlicesFromCurrentState();
    notifyStudioChanged();
    return true;
  }

  /// Exports lossless FLAC (`fLaC` magic header) master or track stem (`M39.9`).
  Future<Uint8List> exportFlacMaster({
    int bitDepth = 16,
    int sampleRate = 44100,
    double? durationSeconds,
    double? startBeat,
    double? endBeat,
    String? sectionName,
    String? trackId,
    StudioAudioDitherMode dither = StudioAudioDitherMode.off,
    StudioAudioNormalizationMode normalize = StudioAudioNormalizationMode.off,
  }) => exportMasterAudio(
    format: StudioAudioExportFormat.flac,
    bitDepth: bitDepth,
    sampleRate: sampleRate,
    durationSeconds: durationSeconds,
    startBeat: startBeat,
    endBeat: endBeat,
    sectionName: sectionName,
    trackId: trackId,
    dither: dither,
    normalize: normalize,
  );

  /// Renders all tracks + master into a single standard `.zip` stems archive (`M39.9`).
  Future<({Uint8List zipBytes, List<String> entryNames})>
  exportStemsZipArchive({
    StudioAudioExportFormat format = StudioAudioExportFormat.wav,
    int bitDepth = 16,
    int sampleRate = 44100,
    double? durationSeconds,
    double? startBeat,
    double? endBeat,
    String? sectionName,
    StudioAudioDitherMode dither = StudioAudioDitherMode.off,
    StudioAudioNormalizationMode normalize = StudioAudioNormalizationMode.off,
  }) async {
    _setIsExporting(true);
    try {
      final hasRangeWindow =
          startBeat != null ||
          endBeat != null ||
          (sectionName != null && sectionName.isNotEmpty);
      final dur =
          durationSeconds ??
          ((hasRangeWindow || masterTempoMap.length > 1)
              ? null
              : computeFullSongDurationSeconds());
      final resp = await _executeExportBridgeCommand(<String, dynamic>{
        'cmd': 'export_stems_zip',
        'code': _sourceCode,
        'format': format.wireSlug,
        if (dur != null) 'duration_seconds': dur,
        'sample_rate': sampleRate,
        'bit_depth': bitDepth,
        if (startBeat != null) 'start_beat': startBeat,
        if (endBeat != null) 'end_beat': endBeat,
        if (sectionName != null && sectionName.isNotEmpty)
          'section_name': sectionName,
        'mode': normalize.wireSlug,
        'event': <String, Object?>{
          'format': format.wireSlug,
          'dither': dither.wireSlug,
          'normalize': normalize.wireSlug,
        },
      });
      if (resp['status'] != 'stems_zip_exported') {
        throw StateError(
          'Stems ZIP export failed: ${resp['message'] ?? resp['status']}',
        );
      }
      final zipBytes = _extractBinaryBytes(resp['zip_bytes']);
      if (zipBytes.isEmpty) {
        throw StateError('Stems ZIP export returned 0 bytes');
      }
      final rawEntries = resp['entry_names'];
      final entryNames =
          rawEntries is List<Object?>
              ? rawEntries.map((Object? e) => e.toString()).toList()
              : const <String>[];
      _lastStatusBanner =
          'Exported Stems Archive (${entryNames.length} files, ${format.wireSlug.toUpperCase()})';
      notifyStudioChanged();
      return (zipBytes: zipBytes, entryNames: entryNames);
    } finally {
      _setIsExporting(false);
    }
  }

  /// Integrates [masterTempoMap] across `[startBeat, endBeat]` in seconds (`M41.10`).
  double computeBeatWindowDurationSeconds(double startBeat, double endBeat) {
    final fallbackBpm =
        _lens.bpm > 0.0
            ? _lens.bpm
            : (transport.bpm > 0.0 ? transport.bpm : 120.0);
    final s = math.max(0.0, startBeat);
    final e = math.max(s, endBeat);
    final spanBeats = e - s;
    if (spanBeats <= 1.0e-9) return 0.1;
    final nodes = masterTempoMap;
    if (nodes.length <= 1) {
      final constBpm =
          nodes.isNotEmpty && nodes.first.bpm > 0.0
              ? nodes.first.bpm
              : fallbackBpm;
      return math.max(0.1, spanBeats * (60.0 / math.max(20.0, constBpm)));
    }
    final sorted = List<TempoAutomationNode>.from(nodes)
      ..sort((a, b) => a.beat.compareTo(b.beat));
    double bpmAt(double beat, int segIdx) {
      final cur = sorted[segIdx];
      final b0 = math.max(20.0, cur.bpm);
      if (segIdx + 1 >= sorted.length || !cur.isRamp) return b0;
      final nxt = sorted[segIdx + 1];
      final segSpan = nxt.beat - cur.beat;
      if (segSpan <= 1.0e-9) return math.max(20.0, nxt.bpm);
      final t = ((beat - cur.beat) / segSpan).clamp(0.0, 1.0);
      return math.max(20.0, b0 + (nxt.bpm - b0) * t);
    }

    double segSecs(double a, double b, double bpmA, double bpmB, bool ramp) {
      final dBeats = b - a;
      if (dBeats <= 1.0e-9) return 0.0;
      if (!ramp || (bpmB - bpmA).abs() <= 1.0e-6) {
        return dBeats * (60.0 / math.max(20.0, bpmA));
      }
      return (60.0 * dBeats * math.log(bpmB / bpmA)) / (bpmB - bpmA);
    }

    double totalSecs = 0.0;
    final firstBeat = sorted.first.beat;
    if (s < firstBeat) {
      final preEnd = math.min(e, firstBeat);
      totalSecs += (preEnd - s) * (60.0 / math.max(20.0, sorted.first.bpm));
    }
    for (int i = 0; i < sorted.length; i++) {
      final segStart = sorted[i].beat;
      final segEnd =
          (i + 1 < sorted.length) ? sorted[i + 1].beat : double.infinity;
      final a = math.max(s, segStart);
      final b = math.min(e, segEnd);
      if (b <= a) continue;
      final isFiniteRamp = sorted[i].isRamp && segEnd.isFinite;
      final bA = isFiniteRamp ? bpmAt(a, i) : math.max(20.0, sorted[i].bpm);
      final bB = isFiniteRamp ? bpmAt(b, i) : bA;
      totalSecs += segSecs(a, b, bA, bB, isFiniteRamp);
    }
    return math.max(0.1, totalSecs);
  }

  /// Computes the true unclipped full-song export duration in seconds (`> 120s` supported, `M40.4`, `M41.10`).
  double computeFullSongDurationSeconds() {
    double maxEndBeat = 0.0;
    for (final sec in _lens.sections) {
      final end = sec.startBeat + sec.durationBeats;
      if (end > maxEndBeat) maxEndBeat = end;
    }
    for (final clip in arrangementClips) {
      final end = clip.startBeat + clip.durationBeats;
      if (end > maxEndBeat) maxEndBeat = end;
    }
    final teleLoop = telemetryNotifier.value.loopLengthBeats;
    if (teleLoop.isFinite && teleLoop > maxEndBeat) {
      maxEndBeat = teleLoop;
    }
    final effectiveBeats = maxEndBeat > 0.0 ? maxEndBeat : 16.0;
    return computeBeatWindowDurationSeconds(0.0, effectiveBeats);
  }
}
