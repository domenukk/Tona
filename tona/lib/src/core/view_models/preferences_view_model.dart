import 'dart:convert';

import 'package:flutter/foundation.dart';
import 'package:flutter/material.dart';

import '../../features/midi/midi_hardware_service.dart';
import '../../features/midi/midi_learn_manager.dart';
import '../../features/preferences/theme_manager.dart';
import '../bridge/web_audio/web_audio_driver.dart';
import '../input/keymap_controller.dart';
import '../models/code_pad_modes.dart';
import '../models/studio_preferences_models.dart';
import '../store/studio_preferences_store.dart';
import '../store/studio_store.dart';
import '../widgets/tactile_log_fader.dart';
import '../widgets/tactile_rotary_knob.dart';
import 'view_model_types.dart';

part 'preferences_view_model_part.dart';

/// Focused ViewModel for Studio Preferences, Keymaps, Themes, Calibration, and Scoped Persistence (M6.1, M6.2).
class PreferencesViewModel extends ChangeNotifier {
  PreferencesViewModel({
    required this.store,
    required this.dispatchIntent,
    required this.dispatchStudioEvent,
    required this.dispatchCommand,
    StudioPreferencesStore? preferencesStore,
    StudioThemeManager? themeManager,
    MidiLearnManager? midiLearnManager,
    KeymapController? keymapController,
    WebAudioDriver? webAudioDriver,
  }) : preferencesStore = preferencesStore ?? StudioPreferencesStore(),
       themeManager = themeManager ?? StudioThemeManager(),
       midiLearnManager = midiLearnManager ?? MidiLearnManager.instance,
       keymapController = keymapController ?? KeymapController(),
       _webAudioDriver = webAudioDriver {
    _preferences = this.preferencesStore.toStudioPreferences();
    this.preferencesStore.addListener(_onStoreChanged);
    store.preferencesSliceNotifier.addListener(_onPreferencesSliceChanged);
    this.midiLearnManager.attachPreferencesStore(this.preferencesStore);
    if (store.preferencesSlice != null) {
      _applyPreferencesSlice(notify: false);
    }
    _syncAllToControllers();
  }

  final StudioStore store;
  final StudioPreferencesStore preferencesStore;
  final IntentDispatcher dispatchIntent;
  final StudioEventDispatcher dispatchStudioEvent;
  final CommandDispatcher dispatchCommand;
  final StudioThemeManager themeManager;
  final MidiLearnManager midiLearnManager;
  MidiHardwareService get midiBackend => MidiHardwareService.instance;
  final KeymapController keymapController;
  WebAudioDriver? _webAudioDriver;
  String _lastSyncedInputRoutingKey = '';
  int _lastAppliedPreferencesSliceVer = -1;
  final Set<String> _sessionMountedWasmPluginIds = <String>{};

  /// Plug-in IDs mounted with live `.wasm` bytes during the active session (`M40.8c`).
  Set<String> get sessionMountedWasmPluginIds =>
      Set<String>.unmodifiable(<String>{
        ..._sessionMountedWasmPluginIds,
        ...?_webAudioDriver?.sessionMountedWasmPluginIds,
      });

  /// Returns `true` when [pluginId] has live `.wasm` bytes loaded in this session (`M40.8c`).
  bool isWasmPluginSessionMounted(String pluginId) {
    final clean = pluginId.trim();
    if (clean.isEmpty) return false;
    return _sessionMountedWasmPluginIds.contains(clean) ||
        (_webAudioDriver?.isWasmPluginSessionMounted(clean) ?? false);
  }

  /// Marks [pluginId] as mounted or unmounted in the active browser/app session (`M40.8c`).
  void markWasmPluginSessionMounted(String pluginId, {required bool mounted}) {
    final clean = pluginId.trim();
    if (clean.isEmpty) return;
    final changed =
        mounted
            ? _sessionMountedWasmPluginIds.add(clean)
            : _sessionMountedWasmPluginIds.remove(clean);
    _webAudioDriver?.markWasmPluginSessionMounted(clean, mounted: mounted);
    if (changed) {
      _notify();
    }
  }

  void _syncInputRoutingToAudioDriver({bool force = false}) {
    final driver = _webAudioDriver;
    if (driver == null) return;
    final audioCfg = _preferences.audio;
    final routeSpec = audioCfg.inputRoute.shortSpec;
    final sortedTrackKeys = audioCfg.trackInputRoutes.keys.toList()..sort();
    final routeMap = <String, String>{
      for (final trackKey in sortedTrackKeys)
        trackKey: audioCfg.trackInputRoutes[trackKey]!.shortSpec,
    };
    final routesJson = routeMap.isEmpty ? '' : jsonEncode(routeMap);
    final dedupKey = '${audioCfg.inputChannelCount}|$routeSpec|$routesJson';
    if (!force && dedupKey == _lastSyncedInputRoutingKey) return;
    _lastSyncedInputRoutingKey = dedupKey;
    driver.setInputRouting(
      channelCount: audioCfg.inputChannelCount,
      inputRoute: routeSpec,
      trackRoutesJson: routesJson,
    );
  }

  void attachWebAudioDriver(WebAudioDriver driver) {
    _webAudioDriver = driver;
    final trim = preferencesStore.deviceConfig.masterMonitorTrimDb;
    driver.setMasterVolumeDb(trim);
    for (final pluginId in _sessionMountedWasmPluginIds) {
      driver.markWasmPluginSessionMounted(pluginId, mounted: true);
    }
    _syncInputRoutingToAudioDriver(force: true);
  }

  void attachKeymapController(KeymapController controller) {
    _syncKeymapProfileTo(controller, preferencesStore.userPrefs.keymapProfile);
    for (final entry in preferencesStore.userPrefs.customKeyBindings.entries) {
      _bindCustomKeyTo(controller, entry.key, entry.value);
    }
  }

  void _syncAllToControllers() {
    themeManager.setMode(themeMode);
    final presetAccent = preferencesStore.userPrefs.themePreset.accentColor;
    final userAccent = preferencesStore.userPrefs.accentColor;
    themeManager.setAccentColor(userAccent == presetAccent ? null : userAccent);
    themeManager.setHighContrastOled(
      preferencesStore.deviceConfig.highContrastOledMode,
    );
    TactileRotaryKnob.activeDefaultDragMode = _preferences.display.knobDragMode;
    TactileRotaryKnob.activeDefaultDoubleClickReset =
        _preferences.display.doubleClickResetToDefault;
    TactileLogFader.activeDefaultDoubleClickReset =
        _preferences.display.doubleClickResetToDefault;
    TactileLogFader.activeDefaultEnableTouchGestures =
        _preferences.display.enableTouchGestures;
    _syncKeymapProfileTo(
      keymapController,
      preferencesStore.userPrefs.keymapProfile,
    );
    for (final entry in preferencesStore.userPrefs.customKeyBindings.entries) {
      _bindCustomKeyTo(keymapController, entry.key, entry.value);
    }
    _syncInputRoutingToAudioDriver();
  }

  StudioPreferences _preferences = const StudioPreferences();
  bool _calibrationTestToneActive = false;
  bool _tripletGridEnabled = false;
  bool _magneticSnapEnabled = true;
  String _activeEditTool = 'pointer';
  String _activeHoverInfo = '';
  String _projectRootNote = 'C3';
  String _projectScale = '#minor';
  final ValueNotifier<String> hoverInfoNotifier = ValueNotifier<String>('');

  void _onStoreChanged() {
    if (_isDisposed) return;
    final scoped = preferencesStore.toStudioPreferences();
    _preferences = scoped.copyWith(
      collab: scoped.collab.copyWith(
        backendMode: _preferences.collab.backendMode,
        customServerHttpUrl: _preferences.collab.customServerHttpUrl,
        customServerWsUrl: _preferences.collab.customServerWsUrl,
        defaultSessionRole: _preferences.collab.defaultSessionRole,
        agentRoomPolicy: _preferences.collab.agentRoomPolicy,
        autoForkOnReadOnlyEdit: _preferences.collab.autoForkOnReadOnlyEdit,
        serverAuthToken:
            scoped.device.serverAuthToken.trim().isNotEmpty
                ? scoped.device.serverAuthToken
                : (_preferences.collab.serverAuthToken.trim().isNotEmpty
                    ? _preferences.collab.serverAuthToken
                    : null),
      ),
      warp: scoped.warp.copyWith(
        metronomeVolumeDb: _preferences.warp.metronomeVolumeDb,
        countInBars: _preferences.warp.countInBars,
        defaultWarpAlgorithm: scoped.project.defaultWarpAlgorithm,
        launchQuantization: scoped.project.defaultLaunchQuantize,
      ),
      plugins: scoped.plugins,
      workspace: scoped.workspace,
      audio: scoped.audio.copyWith(
        driver: _preferences.audio.driver,
        exclusiveMode: _preferences.audio.exclusiveMode,
        channelRoutingMatrix: _preferences.audio.channelRoutingMatrix,
        sampleRate: scoped.device.sampleRate,
        bufferSize: scoped.device.bufferSize,
        enabledOutputChannels: scoped.device.enabledOutputChannels,
        inputChannelCount: scoped.device.inputChannelCount,
        inputRoute: scoped.device.inputRoute,
        trackInputRoutes: scoped.device.trackInputRoutes,
        loadedWasmPlugins: scoped.device.loadedWasmPlugins,
      ),
      agent: scoped.agent,
    );
    _syncAllToControllers();
    _notify();
  }

  void _onPreferencesSliceChanged() => _applyPreferencesSlice(notify: true);

  void _applyPreferencesSlice({required bool notify}) {
    if (_isDisposed) return;
    final slice = store.preferencesSlice;
    if (slice == null ||
        slice.sliceVersion.value == _lastAppliedPreferencesSliceVer) {
      return;
    }
    _lastAppliedPreferencesSliceVer = slice.sliceVersion.value;
    final preservedToken = preferencesStore.deviceConfig.serverAuthToken;
    var changed = false;
    final rawJson = slice.preferencesJson.trim();
    if (rawJson.isNotEmpty) {
      try {
        final decoded = jsonDecode(rawJson);
        if (decoded is Map<String, dynamic>) {
          if (decoded.containsKey('display') ||
              decoded.containsKey('theme') ||
              decoded.containsKey('warp') ||
              decoded.containsKey('collab')) {
            final hydrated = StudioPreferences.fromJson(decoded);
            _preferences = _preferences.copyWith(
              warp: hydrated.warp,
              plugins: hydrated.plugins,
              collab: hydrated.collab.copyWith(
                serverAuthToken:
                    preservedToken.isNotEmpty
                        ? preservedToken
                        : hydrated.collab.serverAuthToken,
              ),
              project: _preferences.project.copyWith(
                defaultLaunchQuantize: hydrated.warp.launchQuantization,
                defaultWarpAlgorithm: hydrated.warp.defaultWarpAlgorithm,
              ),
            );
            changed = true;
          } else {
            _preferences = _preferences.applySyncPayload(decoded);
            changed = true;
          }
        }
      } on Object catch (err) {
        debugPrint(
          '[PreferencesViewModel] PreferencesSlice JSON parse skipped: $err',
        );
      }
    }
    final rawTheme = slice.theme.trim();
    if (rawTheme.isNotEmpty &&
        rawTheme != 'dark' &&
        rawTheme != 'light' &&
        !preferencesStore.isInitialized) {
      final preset = StudioThemePreset.fromName(rawTheme);
      if (preset != _preferences.theme.themePreset) {
        _preferences = _preferences.copyWith(
          theme: _preferences.theme.copyWith(themePreset: preset),
          user: _preferences.user.copyWith(themePreset: preset),
        );
        changed = true;
      }
    }
    if (changed) {
      _syncAllToControllers();
      if (notify) _notify();
    }
  }

  StudioPreferences get preferences => _preferences;
  StudioThemeMode get themeMode {
    switch (preferencesStore.userPrefs.themePreset) {
      case StudioThemePreset.arcadePop:
        return StudioThemeMode.arcadePop;
      case StudioThemePreset.abletonLight:
        return StudioThemeMode.abletonLight;
      case StudioThemePreset.abletonDark:
        return StudioThemeMode.abletonDark;
      case StudioThemePreset.cyberpunkSynthwave:
        return StudioThemeMode.cyberpunkSynthwave;
      case StudioThemePreset.studioVintage:
        return StudioThemeMode.studioVintage;
      case StudioThemePreset.nordicObsidian:
        return StudioThemeMode.nordicObsidian;
    }
  }

  bool get calibrationTestToneActive => _calibrationTestToneActive;
  bool get tripletGridEnabled => _tripletGridEnabled;
  bool get magneticSnapEnabled => _magneticSnapEnabled;
  String get activeEditTool => _activeEditTool;
  String get activeHoverInfo => _activeHoverInfo;
  String get projectRootNote => _projectRootNote;
  String get projectScale => _projectScale;
  String get storageBackend => kIsWeb ? 'OPFS' : 'Native WAL';
  bool get isOfflineSession =>
      _preferences.collab.backendMode == StudioBackendMode.localOfflineOnly;

  // DeviceConfig Consumer Getters (M6.2)
  TextScaler get effectiveTextScaler =>
      TextScaler.linear(preferencesStore.deviceConfig.uiScale);
  double get uiScale => preferencesStore.deviceConfig.uiScale;
  String get audioOutputDeviceId =>
      preferencesStore.deviceConfig.audioOutputDeviceId;
  String get audioInputDeviceId =>
      preferencesStore.deviceConfig.audioInputDeviceId;
  int get audioSampleRate => preferencesStore.deviceConfig.sampleRate;
  int get audioBufferSize => preferencesStore.deviceConfig.bufferSize;
  List<bool> get enabledOutputChannels =>
      preferencesStore.deviceConfig.enabledOutputChannels;
  double get masterMonitorTrimDb =>
      preferencesStore.deviceConfig.masterMonitorTrimDb;
  String get midiInputDeviceId =>
      preferencesStore.deviceConfig.midiInputDeviceId;
  String get midiOutputDeviceId =>
      preferencesStore.deviceConfig.midiOutputDeviceId;
  bool get isMpeEnabled => preferencesStore.deviceConfig.enableMpe;
  bool get isMidiClockSyncEnabled =>
      preferencesStore.deviceConfig.sendMidiClock;
  Map<String, int> get midiCcLearnTable =>
      preferencesStore.deviceConfig.midiCcLearnTable;
  bool get isHighContrastOled =>
      preferencesStore.deviceConfig.highContrastOledMode;
  bool get isGpuShaderStageEnabled =>
      preferencesStore.deviceConfig.enableGpuShaderStage;
  int get activeFpsCap => preferencesStore.deviceConfig.fpsCap;
  String get resolvedStoragePath =>
      preferencesStore.deviceConfig.localStoragePath;
  String get serverAuthToken => preferencesStore.deviceConfig.serverAuthToken;

  // UserPrefs Consumer Getters (M6.2)
  StudioThemePreset get themePreset => preferencesStore.userPrefs.themePreset;
  Color get effectiveAccentColor => preferencesStore.userPrefs.accentColor;
  double get editorFontSize => preferencesStore.userPrefs.fontSize;
  bool get editorLigaturesEnabled => preferencesStore.userPrefs.editorLigatures;
  bool get editorMinimapEnabled => preferencesStore.userPrefs.editorMinimap;
  bool get editorRelativeLineNumbers =>
      preferencesStore.userPrefs.editorRelativeLineNumbers;
  bool get startInCodeFirstMode =>
      preferencesStore.userPrefs.startInCodeFirstMode;
  bool get editorInlinePlayhead =>
      preferencesStore.userPrefs.editorInlinePlayhead;
  CodePadInlineVizMode get editorInlineVizMode =>
      preferencesStore.userPrefs.editorInlineVizMode;
  StudioEditorConfig get activeEditorConfig => StudioEditorConfig(
    fontSize: editorFontSize,
    enableLigatures: editorLigaturesEnabled,
    showMinimap: editorMinimapEnabled,
    relativeLineNumbers: editorRelativeLineNumbers,
    startInCodeFirstMode: startInCodeFirstMode,
    inlinePlayhead: editorInlinePlayhead,
    inlineVizMode: editorInlineVizMode,
  );
  String get activeKeymapProfile => preferencesStore.userPrefs.keymapProfile;
  Map<String, String> get customKeyBindings =>
      preferencesStore.userPrefs.customKeyBindings;
  List<KeymapConflict> get keymapConflicts =>
      keymapController.detectConflicts();
  String get displayName => preferencesStore.userPrefs.displayName;
  String get avatar => preferencesStore.userPrefs.avatar;
  String get agentEndpointUrl => preferencesStore.userPrefs.agentEndpointUrl;
  String get agentModelName => preferencesStore.userPrefs.agentModelName;
  bool get autoGenerateAuditionSnippet =>
      preferencesStore.userPrefs.autoGenerateAuditionSnippet;
  int get agentStreamTokenSpeed => preferencesStore.userPrefs.streamTokenSpeed;

  Future<void> setUiScale(double scale) async {
    await preferencesStore.updateDeviceConfig(
      preferencesStore.deviceConfig.copyWith(uiScale: scale),
    );
    if (_isDisposed) return;
    _preferences = preferencesStore.toStudioPreferences();
    _notify();
  }

  Future<void> setTheme(StudioThemeMode mode) async {
    final preset = switch (mode) {
      StudioThemeMode.arcadePop => StudioThemePreset.arcadePop,
      StudioThemeMode.abletonLight => StudioThemePreset.abletonLight,
      StudioThemeMode.abletonDark => StudioThemePreset.abletonDark,
      StudioThemeMode.cyberpunkSynthwave =>
        StudioThemePreset.cyberpunkSynthwave,
      StudioThemeMode.studioVintage => StudioThemePreset.studioVintage,
      StudioThemeMode.nordicObsidian => StudioThemePreset.nordicObsidian,
    };
    await preferencesStore.updateUserPrefs(
      preferencesStore.userPrefs.copyWith(
        themePreset: preset,
        accentColor: preset.accentColor,
      ),
    );
    if (_isDisposed) return;
    _preferences = preferencesStore.toStudioPreferences();
    themeManager.setMode(mode);
    themeManager.setAccentColor(null);
    _notify();
  }

  Future<void> setCustomAccentColor(Color color) async {
    await preferencesStore.updateUserPrefs(
      preferencesStore.userPrefs.copyWith(accentColor: color),
    );
    if (_isDisposed) return;
    _preferences = preferencesStore.toStudioPreferences();
    themeManager.setAccentColor(color);
    _notify();
  }

  Future<void> setHighContrastOledMode(bool enabled) async {
    await preferencesStore.updateDeviceConfig(
      preferencesStore.deviceConfig.copyWith(highContrastOledMode: enabled),
    );
    if (_isDisposed) return;
    _preferences = preferencesStore.toStudioPreferences();
    themeManager.setHighContrastOled(enabled);
    _notify();
  }

  Future<void> updateEditorPreferences({
    double? fontSize,
    bool? ligatures,
    bool? minimap,
    bool? relativeLineNumbers,
    bool? startInCodeFirstMode,
    bool? inlinePlayhead,
    CodePadInlineVizMode? inlineVizMode,
  }) async {
    await preferencesStore.updateUserPrefs(
      preferencesStore.userPrefs.copyWith(
        fontSize: fontSize,
        editorLigatures: ligatures,
        editorMinimap: minimap,
        editorRelativeLineNumbers: relativeLineNumbers,
        startInCodeFirstMode: startInCodeFirstMode,
        editorInlinePlayhead: inlinePlayhead,
        editorInlineVizMode: inlineVizMode,
      ),
    );
    if (_isDisposed) return;
    _preferences = preferencesStore.toStudioPreferences();
    _notify();
  }

  Future<void> configureAudioEngine({
    String? outputDeviceId,
    String? inputDeviceId,
    int? sampleRate,
    int? bufferSize,
    double? masterMonitorTrimDb,
    List<bool>? enabledOutputChannels,
    bool? exclusiveMode,
    int? inputChannelCount,
    AudioInputRoute? inputRoute,
    Map<String, AudioInputRoute>? trackInputRoutes,
    List<WasmDspPluginDescriptor>? loadedWasmPlugins,
  }) async {
    final updatedAudio = _preferences.audio.copyWith(
      sampleRate: sampleRate,
      bufferSize: bufferSize,
      enabledOutputChannels: enabledOutputChannels,
      exclusiveMode: exclusiveMode,
      inputChannelCount: inputChannelCount,
      inputRoute: inputRoute,
      trackInputRoutes: trackInputRoutes,
      loadedWasmPlugins: loadedWasmPlugins,
    );
    final updated = preferencesStore.deviceConfig.copyWith(
      audioOutputDeviceId: outputDeviceId,
      audioInputDeviceId: inputDeviceId,
      sampleRate: updatedAudio.sampleRate,
      bufferSize: updatedAudio.bufferSize,
      masterMonitorTrimDb: masterMonitorTrimDb,
      enabledOutputChannels: updatedAudio.enabledOutputChannels,
      inputChannelCount: updatedAudio.inputChannelCount,
      inputRoute: updatedAudio.inputRoute,
      trackInputRoutes: updatedAudio.trackInputRoutes,
      loadedWasmPlugins: updatedAudio.loadedWasmPlugins,
    );
    _preferences = _preferences.copyWith(device: updated, audio: updatedAudio);
    dispatchStudioEvent(<String, dynamic>{
      'event_kind': 'configure_audio_device',
      'output_device_id': updated.audioOutputDeviceId,
      'input_device_id': updated.audioInputDeviceId,
      'sample_rate': updated.sampleRate,
      'buffer_size': updated.bufferSize,
      'monitor_trim_db': updated.masterMonitorTrimDb,
      'enabled_output_channels': updated.enabledOutputChannels,
      'input_channel_count': updated.inputChannelCount,
      'input_route': updated.inputRoute.shortSpec,
      'track_input_routes': <String, String>{
        for (final entry in updated.trackInputRoutes.entries)
          entry.key: entry.value.shortSpec,
      },
      'loaded_wasm_plugins': <Map<String, dynamic>>[
        for (final plugin in updated.loadedWasmPlugins) plugin.toJson(),
      ],
    });
    if (exclusiveMode != null) {
      dispatchStudioEvent(<String, dynamic>{
        'event_kind': 'set_exclusive_audio_mode',
        'exclusive_mode': exclusiveMode,
      });
    }
    if (masterMonitorTrimDb != null) {
      _webAudioDriver?.setMasterVolumeDb(masterMonitorTrimDb);
    }
    if (inputChannelCount != null ||
        inputRoute != null ||
        trackInputRoutes != null) {
      _syncInputRoutingToAudioDriver(force: true);
    }
    if (loadedWasmPlugins != null) {
      final keptIds = <String>{for (final p in loadedWasmPlugins) p.id};
      final removedIds = <String>[
        for (final id in sessionMountedWasmPluginIds)
          if (!keptIds.contains(id)) id,
      ];
      for (final id in removedIds) {
        _sessionMountedWasmPluginIds.remove(id);
        _webAudioDriver?.markWasmPluginSessionMounted(id, mounted: false);
      }
    }
    _notify();
    final savedExclusive = updatedAudio.exclusiveMode;
    await preferencesStore.updateDeviceConfig(updated);
    if (_isDisposed) return;
    final hydrated = preferencesStore.toStudioPreferences();
    _preferences = hydrated.copyWith(
      audio: hydrated.audio.copyWith(exclusiveMode: savedExclusive),
      collab: _preferences.collab,
      warp: _preferences.warp,
      plugins: _preferences.plugins,
      workspace: _preferences.workspace,
      agent: _preferences.agent,
    );
    _notify();
  }

  bool _isDisposed = false;

  void _notify() {
    if (!_isDisposed) notifyListeners();
  }

  static void _syncKeymapProfileTo(
    KeymapController controller,
    String profile,
  ) {
    final resolved = KeymapProfilePreset.tryFromName(profile);
    if (resolved != null) {
      controller.setProfile(resolved);
    }
  }

  static void _bindCustomKeyTo(
    KeymapController controller,
    String action,
    String chord,
  ) {
    final trimmedChord = chord.trim();
    final shortcutAction =
        action == 'split_clip'
            ? StudioShortcutAction.splitAtPlayhead
            : (StudioShortcutAction.fromActionId(action) ??
                StudioShortcutAction.values
                    .where((a) => a.name == action)
                    .firstOrNull);
    if (shortcutAction != null) {
      if (trimmedChord.isEmpty) {
        controller.unbindAction(shortcutAction);
      } else {
        controller.bindCustomShortcut(trimmedChord, shortcutAction);
      }
      return;
    }
    final studioAction =
        action == 'action.split'
            ? StudioAction.toolRazorSplit
            : StudioAction.values
                .where((a) => a.actionId == action || a.name == action)
                .firstOrNull;
    if (studioAction != null) {
      if (trimmedChord.isNotEmpty) {
        controller.bindCustomShortcut(trimmedChord, studioAction);
      }
      return;
    }
    debugPrint(
      '[PreferencesViewModel] Ignoring unknown custom key binding action: $action',
    );
  }

  @override
  void dispose() {
    _isDisposed = true;
    store.preferencesSliceNotifier.removeListener(_onPreferencesSliceChanged);
    preferencesStore.removeListener(_onStoreChanged);
    midiLearnManager.detachPreferencesStore(preferencesStore);
    hoverInfoNotifier.dispose();
    themeManager.dispose();
    super.dispose();
  }
}
