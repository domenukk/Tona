part of 'studio_preferences_store.dart';

/// Storage abstraction for reading and writing partitioned preference scopes (M6.1).
abstract class PreferencesStorageAdapter {
  Future<String?> read(String scopeKey);
  Future<void> write(String scopeKey, String content);
  Future<void> delete(String scopeKey);
}

/// Extension exposing `fps` alongside `targetFps` on [FrameRateTarget] (`M12.3`).
extension FrameRateTargetFpsExt on FrameRateTarget {
  int get fps => targetFps;
}

/// Default storage adapter writing to local storage directory on native platforms
/// or `window.localStorage` on web (`M6.1`, `M12.3`, `M40.8f`).
class DefaultPreferencesStorage implements PreferencesStorageAdapter {
  DefaultPreferencesStorage({
    String? storageDir,
    String? storageDirPath,
    bool? useWebLocalStorageOverride,
  }) : _useWebStorageOverride = useWebLocalStorageOverride,
       _storageDir =
           (useWebLocalStorageOverride ?? kIsWeb)
               ? ''
               : (storageDir ?? storageDirPath ?? _resolveDefaultDir());

  static const String webStorageKeyPrefix = 'tona_studio_prefs:';

  final String _storageDir;
  final bool? _useWebStorageOverride;
  final Map<String, String> _memoryCache = <String, String>{};

  bool get _usesWebStorage => _useWebStorageOverride ?? kIsWeb;

  static String _webKeyForScope(String scopeKey) =>
      '$webStorageKeyPrefix$scopeKey';

  String get storageDir => _storageDir;
  String get storageDirPath => _storageDir;

  static String? _resolveHomeDirectory() {
    if (kIsWeb) {
      return null;
    }
    try {
      final env = io.Platform.environment;
      final home = env['HOME'] ?? env['USERPROFILE'] ?? env['LOCALAPPDATA'];
      if (home != null && home.isNotEmpty) {
        return home;
      }
    } catch (err) {
      debugPrint(
        '[DefaultPreferencesStorage] Platform.environment probe: $err',
      );
    }
    if (!io.Platform.isAndroid) {
      try {
        final envFile = io.File('/proc/self/environ');
        if (envFile.existsSync()) {
          final raw = utf8.decode(
            envFile.readAsBytesSync(),
            allowMalformed: true,
          );
          for (final entry in raw.split('\u0000')) {
            if (entry.startsWith('HOME=') && entry.length > 5) {
              return entry.substring(5);
            }
          }
        }
      } catch (err) {
        debugPrint(
          '[DefaultPreferencesStorage] /proc/self/environ probe: $err',
        );
      }
    }
    try {
      final cwd = io.Directory.current.path;
      for (final marker in const <String>['/home/', '/Users/']) {
        final idx = cwd.indexOf(marker);
        if (idx >= 0) {
          final prefixEnd = idx + marker.length;
          final rest = cwd.substring(prefixEnd);
          final slashIdx = rest.indexOf('/');
          final user = slashIdx >= 0 ? rest.substring(0, slashIdx) : rest;
          if (user.isNotEmpty) {
            return '${cwd.substring(0, prefixEnd)}$user';
          }
        }
      }
    } catch (err) {
      debugPrint('[DefaultPreferencesStorage] Directory.current probe: $err');
    }
    return null;
  }

  static String _resolveDefaultDir() {
    if (kIsWeb) {
      return '';
    }
    try {
      final home = _resolveHomeDirectory() ?? io.Directory.systemTemp.path;
      final preferred = '$home/.local/share/tona_studio/preferences';
      final dir = io.Directory(preferred);
      if (!dir.existsSync()) {
        dir.createSync(recursive: true);
      }
      return preferred;
    } catch (e) {
      debugPrint('[DefaultPreferencesStorage] preferred dir fallback: $e');
      try {
        final fallback =
            '${io.Directory.systemTemp.path}/.local/share/tona_studio/preferences';
        final dir = io.Directory(fallback);
        if (!dir.existsSync()) {
          dir.createSync(recursive: true);
        }
        return fallback;
      } catch (fallbackErr) {
        debugPrint(
          '[DefaultPreferencesStorage] systemTemp subdir fallback: $fallbackErr',
        );
        try {
          return io.Directory.systemTemp.path;
        } catch (err) {
          debugPrint('[DefaultPreferencesStorage] systemTemp fallback: $err');
          return '';
        }
      }
    }
  }

  @override
  Future<String?> read(String scopeKey) async {
    if (_memoryCache.containsKey(scopeKey)) {
      return _memoryCache[scopeKey];
    }
    if (_usesWebStorage) {
      final stored = webPreferencesLocalStorageRead(_webKeyForScope(scopeKey));
      if (stored != null) {
        _memoryCache[scopeKey] = stored;
      }
      return stored;
    }
    if (_storageDir.isEmpty) {
      return null;
    }
    try {
      final file = io.File('$_storageDir/$scopeKey');
      if (file.existsSync()) {
        final content = file.readAsStringSync();
        _memoryCache[scopeKey] = content;
        return content;
      }
    } catch (err) {
      debugPrint('[DefaultPreferencesStorage] Read error for $scopeKey: $err');
    }
    return null;
  }

  @override
  Future<void> write(String scopeKey, String content) async {
    _memoryCache[scopeKey] = content;
    if (_usesWebStorage) {
      webPreferencesLocalStorageWrite(_webKeyForScope(scopeKey), content);
      return;
    }
    if (_storageDir.isEmpty) {
      return;
    }
    try {
      final dir = io.Directory(_storageDir);
      if (!dir.existsSync()) {
        dir.createSync(recursive: true);
      }
      final file = io.File('$_storageDir/$scopeKey');
      file.writeAsStringSync(content);
    } catch (err) {
      debugPrint('[DefaultPreferencesStorage] Write error for $scopeKey: $err');
    }
  }

  @override
  Future<void> delete(String scopeKey) async {
    _memoryCache.remove(scopeKey);
    if (_usesWebStorage) {
      webPreferencesLocalStorageRemove(_webKeyForScope(scopeKey));
      return;
    }
    if (_storageDir.isEmpty) {
      return;
    }
    try {
      final file = io.File('$_storageDir/$scopeKey');
      if (file.existsSync()) {
        file.deleteSync();
      }
    } catch (err) {
      debugPrint(
        '[DefaultPreferencesStorage] Delete error for $scopeKey: $err',
      );
    }
  }
}

/// Central store for partitioned preference scopes:
/// - [DeviceConfig]: Device-local hardware, audio buffers, and display scaling (never synced).
/// - [UserPrefs]: User-local UI theme, font size, keymaps, and avatar (never synced to project).
/// - [ProjectPrefs]: Project-synced tempo, meter, root, scale, and quantize (synced to project).
class StudioPreferencesStore extends ChangeNotifier {
  StudioPreferencesStore({
    PreferencesStorageAdapter? storage,
    String? storageDirPath,
  }) : _storage =
           storage ?? DefaultPreferencesStorage(storageDirPath: storageDirPath);

  static const String deviceConfigFile = 'device_config.json';
  static const String userPrefsFile = 'user_prefs.json';
  static const String projectPrefsFile = 'project.json';
  static const String compositePrefsFile = 'studio_preferences.json';

  final PreferencesStorageAdapter _storage;
  PreferencesStorageAdapter get storage => _storage;

  bool _isInitialized = false;
  bool get isInitialized => _isInitialized;

  DeviceConfig _deviceConfig = const DeviceConfig();
  UserPrefs _userPrefs = const UserPrefs();
  ProjectPrefs _projectPrefs = const ProjectPrefs();
  StudioPreferences? _lastCompositePrefs;

  DeviceConfig get deviceConfig => _deviceConfig;
  UserPrefs get userPrefs => _userPrefs;
  ProjectPrefs get projectPrefs => _projectPrefs;

  /// Resets in-memory and persisted scopes back to factory defaults.
  Future<void> resetToDefaults() async {
    _deviceConfig = const DeviceConfig();
    _userPrefs = const UserPrefs();
    _projectPrefs = const ProjectPrefs();
    _lastCompositePrefs = null;
    await _storage.delete(deviceConfigFile);
    await _storage.delete(userPrefsFile);
    await _storage.delete(projectPrefsFile);
    await _storage.delete(compositePrefsFile);
    notifyListeners();
  }

  /// Loads persisted scopes from their respective storage locations.
  Future<void> initialize() async {
    try {
      final compJsonStr = await _storage.read(compositePrefsFile);
      if (compJsonStr != null && compJsonStr.isNotEmpty) {
        final decoded = jsonDecode(compJsonStr);
        if (decoded is Map<String, dynamic>) {
          _lastCompositePrefs = StudioPreferences.fromJson(decoded);
        }
      }
    } catch (err) {
      debugPrint('[StudioPreferencesStore] Composite load error: $err');
    }

    try {
      final devJsonStr = await _storage.read(deviceConfigFile);
      if (devJsonStr != null && devJsonStr.isNotEmpty) {
        final decoded = jsonDecode(devJsonStr);
        if (decoded is Map<String, dynamic>) {
          _deviceConfig = DeviceConfig.fromJson(decoded);
        }
      }
    } catch (err) {
      debugPrint('[StudioPreferencesStore] DeviceConfig load error: $err');
    }

    try {
      final userJsonStr = await _storage.read(userPrefsFile);
      if (userJsonStr != null && userJsonStr.isNotEmpty) {
        final decoded = jsonDecode(userJsonStr);
        if (decoded is Map<String, dynamic>) {
          _userPrefs = UserPrefs.fromJson(decoded);
        }
      }
    } catch (err) {
      debugPrint('[StudioPreferencesStore] UserPrefs load error: $err');
    }

    try {
      final projJsonStr = await _storage.read(projectPrefsFile);
      if (projJsonStr != null && projJsonStr.isNotEmpty) {
        final decoded = jsonDecode(projJsonStr);
        if (decoded is Map<String, dynamic>) {
          _projectPrefs = ProjectPrefs.fromJson(decoded);
        }
      }
    } catch (err) {
      debugPrint('[StudioPreferencesStore] ProjectPrefs load error: $err');
    }

    _isInitialized = true;
    notifyListeners();
  }

  /// Updates device-scoped configuration. Writes strictly to [deviceConfigFile].
  Future<void> updateDeviceConfig(DeviceConfig updated) async {
    _deviceConfig = updated;
    await _storage.write(deviceConfigFile, jsonEncode(updated.toJson()));
    notifyListeners();
  }

  /// Updates user-scoped preferences. Writes strictly to [userPrefsFile].
  Future<void> updateUserPrefs(UserPrefs updated) async {
    _userPrefs = updated;
    await _storage.write(userPrefsFile, jsonEncode(updated.toJson()));
    notifyListeners();
  }

  /// Updates project-scoped preferences. Writes strictly to [projectPrefsFile].
  Future<void> updateProjectPrefs(ProjectPrefs updated) async {
    _projectPrefs = updated;
    await _storage.write(projectPrefsFile, jsonEncode(updated.toJson()));
    notifyListeners();
  }

  /// Exports project-synced properties for peer collaboration payloads.
  /// Strictly isolates and excludes all device-local and user-local fields.
  Map<String, dynamic> createProjectSyncPayload() {
    return _projectPrefs.toJson();
  }

  /// Ingests project-synced payload received from peer envelope or project tree.
  Future<void> applyProjectSyncPayload(Map<String, dynamic> payload) async {
    _projectPrefs = ProjectPrefs.fromJson(payload);
    await _storage.write(projectPrefsFile, jsonEncode(_projectPrefs.toJson()));
    notifyListeners();
  }

  /// Composes a backwards-compatible [StudioPreferences] representation.
  StudioPreferences toStudioPreferences() {
    final scoped = StudioPreferences.fromScoped(
      device: _deviceConfig,
      user: _userPrefs,
      project: _projectPrefs,
    );
    final comp = _lastCompositePrefs;
    if (comp == null) return scoped;
    return comp.copyWith(
      display: comp.display.copyWith(
        uiScale: _deviceConfig.uiScale,
        enableHardwareAcceleration: _deviceConfig.enableGpuShaderStage,
        frameRate: FrameRateTarget.values.firstWhere(
          (f) => f.targetFps == _deviceConfig.fpsCap,
          orElse: () => comp.display.frameRate,
        ),
      ),
      theme: comp.theme.copyWith(
        themePreset: _userPrefs.themePreset,
        highContrastText: _deviceConfig.highContrastOledMode,
      ),
      audio: comp.audio.copyWith(
        sampleRate: _deviceConfig.sampleRate,
        bufferSize: _deviceConfig.bufferSize,
        enabledOutputChannels: _deviceConfig.enabledOutputChannels,
        inputChannelCount: _deviceConfig.inputChannelCount,
        inputRoute: _deviceConfig.inputRoute,
        trackInputRoutes: _deviceConfig.trackInputRoutes,
        loadedWasmPlugins: _deviceConfig.loadedWasmPlugins,
      ),
      midi: comp.midi.copyWith(
        enableMpe: _deviceConfig.enableMpe,
        sendMidiClock: _deviceConfig.sendMidiClock,
      ),
      workspace: comp.workspace.copyWith(
        defaultProjectDirectory: _deviceConfig.localStoragePath,
      ),
      warp: comp.warp.copyWith(
        defaultWarpAlgorithm: _projectPrefs.defaultWarpAlgorithm,
        launchQuantization: _projectPrefs.defaultLaunchQuantize,
      ),
      collab: comp.collab.copyWith(
        serverAuthToken: _deviceConfig.serverAuthToken,
      ),
      agent: comp.agent.copyWith(
        endpointUrl: _userPrefs.agentEndpointUrl,
        modelName: _userPrefs.agentModelName,
        autoGenerateAuditionSnippet: _userPrefs.autoGenerateAuditionSnippet,
        streamTokenSpeed: _userPrefs.streamTokenSpeed,
      ),
      device: _deviceConfig,
      user: _userPrefs,
      project: _projectPrefs,
    );
  }

  /// Partitions and updates all three scopes from a composite [StudioPreferences].
  Future<void> applyStudioPreferences(StudioPreferences prefs) async {
    _lastCompositePrefs = prefs;
    final resolvedAccent =
        prefs.user.accentColor != prefs.theme.themePreset.accentColor
            ? prefs.user.accentColor
            : (prefs.theme.themePreset == _userPrefs.themePreset
                ? _userPrefs.accentColor
                : prefs.theme.themePreset.accentColor);
    final nextDevice = prefs.toDeviceConfig().copyWith(
      audioOutputDeviceId: _deviceConfig.audioOutputDeviceId,
      audioInputDeviceId: _deviceConfig.audioInputDeviceId,
      masterMonitorTrimDb: _deviceConfig.masterMonitorTrimDb,
      midiInputDeviceId: _deviceConfig.midiInputDeviceId,
      midiOutputDeviceId: _deviceConfig.midiOutputDeviceId,
      midiCcLearnTable: _deviceConfig.midiCcLearnTable,
    );
    final nextUser = prefs.toUserPrefs().copyWith(
      accentColor: resolvedAccent,
      customKeyBindings: Map<String, String>.of(prefs.user.customKeyBindings),
      fontSize: _userPrefs.fontSize,
      editorLigatures: _userPrefs.editorLigatures,
      editorMinimap: _userPrefs.editorMinimap,
      editorRelativeLineNumbers: _userPrefs.editorRelativeLineNumbers,
      startInCodeFirstMode: _userPrefs.startInCodeFirstMode,
      editorInlinePlayhead: _userPrefs.editorInlinePlayhead,
      editorInlineVizMode: _userPrefs.editorInlineVizMode,
      displayName: _userPrefs.displayName,
      avatar: _userPrefs.avatar,
    );
    final nextProject = prefs.toProjectPrefs().copyWith(
      bpm: _projectPrefs.bpm,
      meter: _projectPrefs.meter,
      root: _projectPrefs.root,
      scale: _projectPrefs.scale,
      groove: _projectPrefs.groove,
      projectTitle: _projectPrefs.projectTitle,
      autoDuckMasterOnClip: _projectPrefs.autoDuckMasterOnClip,
    );
    _deviceConfig = nextDevice;
    _userPrefs = nextUser;
    _projectPrefs = nextProject;
    await _storage.write(compositePrefsFile, jsonEncode(prefs.toJson()));
    await _storage.write(deviceConfigFile, jsonEncode(_deviceConfig.toJson()));
    await _storage.write(userPrefsFile, jsonEncode(_userPrefs.toJson()));
    await _storage.write(projectPrefsFile, jsonEncode(_projectPrefs.toJson()));
    notifyListeners();
  }
}
