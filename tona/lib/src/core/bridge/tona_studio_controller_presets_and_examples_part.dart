part of 'tona_studio_controller.dart';

const String _kBundledExamplesCatalogAssetPath = 'assets/examples_catalog.json';

extension TonaStudioControllerPresetsAndExamplesExt on TonaStudioController {
  List<TonaPresetEntry> get examplePresets =>
      List<TonaPresetEntry>.unmodifiable(_examplePresets);

  List<TonaPresetEntry> get userSongPresets {
    final prefsJson = store.preferencesSlice?.preferencesJson;
    if (prefsJson != null &&
        prefsJson.isNotEmpty &&
        prefsJson != _lastHydratedSongPrefsJson) {
      syncUserSongPresetsFromPreferencesJson(prefsJson);
    }
    return List<TonaPresetEntry>.unmodifiable(_userSongPresets);
  }

  List<StdlibCatalogEntry> get stdlibCatalog {
    if (_stdlibCatalog.isEmpty && bridge.isNativeFfiBound) {
      final resp = bridge.executeNativeCommandSync(const <String, dynamic>{
        'cmd': 'get_module_catalog',
      });
      final rawLibrary =
          (resp['library'] as List<dynamic>?) ?? const <dynamic>[];
      if (rawLibrary.isNotEmpty) {
        _stdlibCatalog =
            rawLibrary
                .whereType<Map<String, dynamic>>()
                .map(StdlibCatalogEntry.fromJson)
                .where((StdlibCatalogEntry e) => e.name.isNotEmpty)
                .toList();
      }
    }
    return List<StdlibCatalogEntry>.unmodifiable(_stdlibCatalog);
  }

  /// Combined, deduplicated library of user-saved song presets, built-in starter compositions,
  /// and all bundled repository examples (including multi-file suites & GPU visual showcases).
  List<TonaPresetEntry> get allSongsAndPresets {
    final out = <TonaPresetEntry>[];
    final seenIds = <String>{};
    for (final TonaPresetEntry p in userSongPresets) {
      if (seenIds.add('u:${p.id.toLowerCase()}')) {
        out.add(p);
      }
    }
    for (final TonaPresetEntry p in _presets) {
      if (seenIds.add('p:${p.id.toLowerCase()}')) {
        out.add(p);
      }
    }
    for (final TonaPresetEntry p in _examplePresets) {
      if (seenIds.add('e:${p.id.toLowerCase()}')) {
        out.add(p);
      }
    }
    return List<TonaPresetEntry>.unmodifiable(out);
  }

  /// Loads `assets/examples_catalog.json` once into [_examplePresets] so all 94 repository
  /// examples and their companion `use` files are browsable and playable offline.
  Future<void> loadBundledExamplesCatalog() {
    if (_examplePresets.isNotEmpty) return Future<void>.value();
    return _examplesCatalogLoadFuture ??= _loadBundledExamplesCatalogOnce();
  }

  Future<void> _loadBundledExamplesCatalogOnce() async {
    try {
      final raw = await rootBundle.loadString(
        _kBundledExamplesCatalogAssetPath,
      );
      if (raw.trim().isEmpty || _isDisposed) return;
      final decoded = jsonDecode(raw);
      if (decoded is! Map<String, dynamic>) return;
      final sharedRaw = decoded['shared_files'];
      final sharedFiles = <String, String>{};
      if (sharedRaw is Map<Object?, Object?>) {
        for (final MapEntry<Object?, Object?> entry in sharedRaw.entries) {
          final k = entry.key?.toString() ?? '';
          final v = entry.value?.toString() ?? '';
          if (k.isNotEmpty && v.isNotEmpty) {
            sharedFiles[k] = v;
          }
        }
      }
      final rawExamples =
          (decoded['examples'] as List<dynamic>?) ?? const <dynamic>[];
      final parsed = <TonaPresetEntry>[];
      for (final Object? item in rawExamples) {
        if (item is Map<String, dynamic>) {
          final entry = TonaPresetEntry.fromJson(
            item,
            defaultSourceKind: TonaPresetSourceKind.example,
            sharedFiles: sharedFiles,
          );
          if (entry.code.trim().isNotEmpty) {
            parsed.add(entry);
          }
        }
      }
      if (parsed.isNotEmpty && !_isDisposed) {
        _examplePresets = parsed;
        notifyStudioChanged();
      }
    } on Object catch (err) {
      _examplesCatalogLoadFuture = null;
      debugPrint(
        '[TonaStudioController] Bundled examples catalog unavailable: $err',
      );
    }
  }

  void _applyCatalogBridgeResponse(Map<String, dynamic> json) {
    final rawMods = (json['modules'] as List<dynamic>?) ?? const <dynamic>[];
    final rawScales = (json['scales'] as List<dynamic>?) ?? const <dynamic>[];
    final rawPresets = (json['presets'] as List<dynamic>?) ?? const <dynamic>[];
    final rawLibrary = (json['library'] as List<dynamic>?) ?? const <dynamic>[];
    _moduleCatalog =
        rawMods
            .whereType<Map<String, dynamic>>()
            .map(ModuleCatalogEntry.fromJson)
            .toList();
    _supportedScales = rawScales.map((e) => e.toString()).toList();
    _presets =
        rawPresets
            .whereType<Map<String, dynamic>>()
            .map(TonaPresetEntry.fromJson)
            .toList();
    _stdlibCatalog =
        rawLibrary
            .whereType<Map<String, dynamic>>()
            .map(StdlibCatalogEntry.fromJson)
            .where((StdlibCatalogEntry e) => e.name.isNotEmpty)
            .toList();
    if (!bridge.isNativeFfiBound && _moduleCatalog.isNotEmpty) {
      _completions = TonaStudioControllerDelegates.computeInstantCompletions(
        activeFileSourceCode,
        _cursorByteOffset,
        modules: _moduleCatalog,
        scales: _supportedScales,
        presets: _presets,
      );
    }
    notifyStudioChanged();
  }

  void _handlePresetBridgeResponse(Map<String, dynamic> json, String status) {
    final rawPresets = json['presets'];
    if (rawPresets is! List<dynamic>) return;
    if (status == 'user_song_presets') {
      hydrateUserSongPresetsFromList(rawPresets);
      return;
    }
    if (status == 'user_device_presets') {
      deviceChain.hydrateUserDevicePresetsFromList(rawPresets);
      return;
    }
    if (status == 'ok') {
      final looksLikeSongPreset = rawPresets.any(
        (Object? item) =>
            item is Map<String, dynamic> && item.containsKey('code'),
      );
      if (looksLikeSongPreset) {
        hydrateUserSongPresetsFromList(rawPresets);
      } else {
        deviceChain.hydrateUserDevicePresetsFromList(rawPresets);
      }
    }
  }

  void hydrateUserSongPresetsFromList(List<dynamic> rawList) {
    final parsed = <TonaPresetEntry>[];
    for (final Object? item in rawList) {
      if (item is Map<String, dynamic>) {
        final entry = TonaPresetEntry.fromJson(
          item,
          defaultSourceKind: TonaPresetSourceKind.userSaved,
        );
        if (entry.name.isNotEmpty && entry.code.trim().isNotEmpty) {
          parsed.add(
            TonaPresetEntry(
              id: entry.id,
              name: entry.name,
              genre: entry.genre,
              bpm: entry.bpm,
              description: entry.description,
              code: entry.code,
              sourceKind: TonaPresetSourceKind.userSaved,
              relPath: entry.relPath,
              workspaceFiles: entry.workspaceFiles,
            ),
          );
        }
      }
    }
    _userSongPresets = parsed;
    notifyStudioChanged();
  }

  void syncUserSongPresetsFromPreferencesJson(String preferencesJson) {
    _lastHydratedSongPrefsJson = preferencesJson;
    if (preferencesJson.trim().isEmpty) return;
    try {
      final decoded = jsonDecode(preferencesJson);
      if (decoded is! Map<String, dynamic>) return;
      final rawList = decoded['user_song_presets'];
      if (rawList is List<dynamic>) {
        hydrateUserSongPresetsFromList(rawList);
      }
    } on Object catch (err) {
      debugPrint(
        '[TonaStudioController] Failed parsing user_song_presets from preferences: $err',
      );
    }
  }

  /// Persists the active studio song (including any companion multi-file `.tona` modules
  /// and `patches/*.tonarack.json` sidecars) as a reusable user song preset across reloads.
  void saveUserSongPreset({
    required String name,
    String genre = 'User Saved',
    String description = '',
  }) {
    final cleanName = name.trim();
    if (cleanName.isEmpty || _sourceCode.trim().isEmpty) return;
    final cleanGenre = genre.trim().isEmpty ? 'User Saved' : genre.trim();
    final cleanDesc =
        description.trim().isEmpty
            ? 'Saved studio song preset'
            : description.trim();
    final companionFiles = <String, String>{
      for (final MapEntry<String, String> e in _workspaceFileSources.entries)
        if (e.key != TonaStudioController.mainWorkspaceFile &&
            !e.key.startsWith(TonaStudioController.laneFileDirPrefix) &&
            e.value.trim().isNotEmpty)
          e.key: e.value,
    };
    final slugBuf = StringBuffer();
    for (int i = 0; i < cleanName.length; i++) {
      final cu = cleanName.codeUnitAt(i);
      final isAlnum =
          (cu >= 0x30 && cu <= 0x39) ||
          (cu >= 0x41 && cu <= 0x5A) ||
          (cu >= 0x61 && cu <= 0x7A);
      slugBuf.writeCharCode(
        isAlnum ? (cu >= 0x41 && cu <= 0x5A ? cu + 32 : cu) : 0x5F,
      );
    }
    final slug = slugBuf.toString().replaceAll('__', '_');
    final id = 'user_song_${slug.isEmpty ? 'custom' : slug}';
    final entry = TonaPresetEntry(
      id: id,
      name: cleanName,
      genre: cleanGenre,
      bpm: bpm,
      description: cleanDesc,
      code: _sourceCode,
      sourceKind: TonaPresetSourceKind.userSaved,
      workspaceFiles: Map<String, String>.unmodifiable(companionFiles),
    );
    _userSongPresets = <TonaPresetEntry>[
      entry,
      for (final TonaPresetEntry existing in _userSongPresets)
        if (existing.id.toLowerCase() != id.toLowerCase() &&
            existing.name.toLowerCase() != cleanName.toLowerCase())
          existing,
    ];
    _activePresetName = cleanName;
    _lastStatusBanner =
        'Saved song preset "$cleanName" (${bpm.toStringAsFixed(0)} BPM)';
    _dispatchCommand(<String, Object?>{
      'cmd': 'save_user_song_preset',
      'preset': cleanName,
      'bpm': bpm,
      'description': cleanDesc,
      'code': _sourceCode,
      if (companionFiles.isNotEmpty) 'workspace_files': companionFiles,
      'event': <String, Object?>{
        'id': id,
        'name': cleanName,
        'genre': cleanGenre,
        'bpm': bpm,
        'description': cleanDesc,
        'code': _sourceCode,
      },
    });
    notifyStudioChanged();
  }

  /// Deletes a persisted user song preset by id/name across both memory and durable storage.
  void deleteUserSongPreset({required String id, required String name}) {
    final cleanId = id.trim();
    final cleanName = name.trim();
    if (cleanId.isEmpty && cleanName.isEmpty) return;
    _userSongPresets = _userSongPresets
        .where(
          (TonaPresetEntry p) =>
              !((cleanId.isNotEmpty &&
                      p.id.toLowerCase() == cleanId.toLowerCase()) ||
                  (cleanName.isNotEmpty &&
                      p.name.toLowerCase() == cleanName.toLowerCase())),
        )
        .toList(growable: false);
    _dispatchCommand(<String, Object?>{
      'cmd': 'delete_user_song_preset',
      'preset': cleanName,
      'event': <String, Object?>{'id': cleanId, 'name': cleanName},
    });
    notifyStudioChanged();
  }
}
