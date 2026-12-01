part of 'preferences_view_model.dart';

extension PreferencesViewModelActionsExt on PreferencesViewModel {
  Future<void> configureMidi({
    String? inputDeviceId,
    String? outputDeviceId,
    bool? enableMpe,
    bool? sendMidiClock,
    Map<String, int>? ccLearnTable,
  }) async {
    final updated = preferencesStore.deviceConfig.copyWith(
      midiInputDeviceId: inputDeviceId,
      midiOutputDeviceId: outputDeviceId,
      enableMpe: enableMpe,
      sendMidiClock: sendMidiClock,
      midiCcLearnTable: ccLearnTable,
    );
    await preferencesStore.updateDeviceConfig(updated);
    if (_isDisposed) return;
    _preferences = preferencesStore.toStudioPreferences();
    if (ccLearnTable != null) {
      midiLearnManager.loadFromTable(ccLearnTable);
    }
    _notify();
  }

  int? resolveMidiCcForParam(String paramName) {
    final learned = midiLearnManager.getBindingForTarget(paramName);
    if (learned != null) {
      return learned.cc;
    }
    return preferencesStore.deviceConfig.midiCcLearnTable[paramName];
  }

  Future<void> setGpuShaderStageEnabled(bool enabled) async {
    await preferencesStore.updateDeviceConfig(
      preferencesStore.deviceConfig.copyWith(enableGpuShaderStage: enabled),
    );
    if (_isDisposed) return;
    _preferences = preferencesStore.toStudioPreferences();
    _notify();
  }

  Future<void> setFpsCap(int fps) async {
    await preferencesStore.updateDeviceConfig(
      preferencesStore.deviceConfig.copyWith(fpsCap: fps),
    );
    if (_isDisposed) return;
    _preferences = preferencesStore.toStudioPreferences();
    _notify();
  }

  Future<void> setLocalStoragePath(String path) async {
    await preferencesStore.updateDeviceConfig(
      preferencesStore.deviceConfig.copyWith(localStoragePath: path),
    );
    if (_isDisposed) return;
    _preferences = preferencesStore.toStudioPreferences();
    _notify();
  }

  Future<void> updateUserProfile({String? displayName, String? avatar}) async {
    await preferencesStore.updateUserPrefs(
      preferencesStore.userPrefs.copyWith(
        displayName: displayName,
        avatar: avatar,
      ),
    );
    if (_isDisposed) return;
    _preferences = preferencesStore.toStudioPreferences();
    _notify();
  }

  Future<void> setKeymapProfile(String profile) async {
    await preferencesStore.updateUserPrefs(
      preferencesStore.userPrefs.copyWith(keymapProfile: profile),
    );
    if (_isDisposed) return;
    _preferences = preferencesStore.toStudioPreferences();
    PreferencesViewModel._syncKeymapProfileTo(keymapController, profile);
    _notify();
  }

  Future<void> setCustomKeyBinding(String action, String chord) async {
    final updated = Map<String, String>.from(
      preferencesStore.userPrefs.customKeyBindings,
    )..[action] = chord;
    await preferencesStore.updateUserPrefs(
      preferencesStore.userPrefs.copyWith(customKeyBindings: updated),
    );
    if (_isDisposed) return;
    _preferences = preferencesStore.toStudioPreferences();
    PreferencesViewModel._bindCustomKeyTo(keymapController, action, chord);
    _notify();
  }

  String? resolveCustomKeyBinding(String action) {
    return preferencesStore.userPrefs.customKeyBindings[action];
  }

  Future<void> configureAiAgent({
    String? endpointUrl,
    String? modelName,
    bool? autoGenerateAuditionSnippet,
    int? streamTokenSpeed,
  }) async {
    await preferencesStore.updateUserPrefs(
      preferencesStore.userPrefs.copyWith(
        agentEndpointUrl: endpointUrl,
        agentModelName: modelName,
        autoGenerateAuditionSnippet: autoGenerateAuditionSnippet,
        streamTokenSpeed: streamTokenSpeed,
      ),
    );
    if (_isDisposed) return;
    _preferences = preferencesStore.toStudioPreferences();
    _notify();
  }

  Future<void> updatePreferences(
    StudioPreferences updated, {
    bool skipCommandForward = false,
  }) async {
    if (_isDisposed) return;
    _preferences = updated;
    final resolvedMode = switch (updated.theme.themePreset) {
      StudioThemePreset.arcadePop => StudioThemeMode.arcadePop,
      StudioThemePreset.abletonLight => StudioThemeMode.abletonLight,
      StudioThemePreset.abletonDark => StudioThemeMode.abletonDark,
      StudioThemePreset.cyberpunkSynthwave =>
        StudioThemeMode.cyberpunkSynthwave,
      StudioThemePreset.studioVintage => StudioThemeMode.studioVintage,
      StudioThemePreset.nordicObsidian => StudioThemeMode.nordicObsidian,
    };
    themeManager.setMode(resolvedMode);
    final currentUserPrefs = preferencesStore.userPrefs;
    final prelimAccent =
        updated.user.accentColor != updated.theme.themePreset.accentColor
            ? updated.user.accentColor
            : (updated.theme.themePreset == currentUserPrefs.themePreset
                ? currentUserPrefs.accentColor
                : updated.theme.themePreset.accentColor);
    themeManager.setAccentColor(
      prelimAccent == updated.theme.themePreset.accentColor
          ? null
          : prelimAccent,
    );
    themeManager.setHighContrastOled(
      updated.theme.highContrastText || updated.device.highContrastOledMode,
    );
    _preferences = updated;
    TactileRotaryKnob.activeDefaultDragMode = updated.display.knobDragMode;
    TactileRotaryKnob.activeDefaultDoubleClickReset =
        updated.display.doubleClickResetToDefault;
    TactileLogFader.activeDefaultDoubleClickReset =
        updated.display.doubleClickResetToDefault;
    TactileLogFader.activeDefaultEnableTouchGestures =
        updated.display.enableTouchGestures;
    _webAudioDriver?.setMasterVolumeDb(updated.device.masterMonitorTrimDb);
    if (!_isDisposed) {
      keymapController.replaceCustomBindings(
        updated.user.customKeyBindings,
        notify: false,
      );
      PreferencesViewModel._syncKeymapProfileTo(
        keymapController,
        updated.user.keymapProfile,
      );
    }
    _notify();
    await preferencesStore.applyStudioPreferences(updated);
    if (_isDisposed) return;
    final presetAccent = updated.theme.themePreset.accentColor;
    final effectiveAccent = preferencesStore.userPrefs.accentColor;
    themeManager.setAccentColor(
      effectiveAccent == presetAccent ? null : effectiveAccent,
    );
    _preferences = preferencesStore.toStudioPreferences().copyWith(
      collab: updated.collab,
      warp: updated.warp,
      plugins: updated.plugins,
      workspace: updated.workspace,
      audio: updated.audio,
      agent: updated.agent,
    );
    dispatchStudioEvent(<String, dynamic>{
      'event_kind': 'save_preferences',
      'preferences_json': jsonEncode(updated.toJson()),
      'theme': updated.theme.themePreset.name,
      'launch_quantization': updated.warp.launchQuantization,
      'default_warp_algorithm': updated.warp.defaultWarpAlgorithm.name,
      if (skipCommandForward) '_command_already_forwarded': true,
    });
    _notify();
  }

  void toggleCalibrationTestTone() {
    if (_calibrationTestToneActive) {
      stopCalibrationTestTone();
    } else {
      playCalibrationTestTone();
    }
  }

  void playCalibrationTestTone({
    double frequencyHz = 440.0,
    double levelDb = -12.0,
    String driver = 'Default',
  }) {
    _calibrationTestToneActive = true;
    _webAudioDriver?.setCalibrationTestTone(
      true,
      frequencyHz: frequencyHz,
      levelDb: levelDb,
    );
    dispatchCommand(<String, dynamic>{
      'cmd': 'set_calibration_test_tone',
      'enabled': true,
      'frequency_hz': frequencyHz,
      'level_db': levelDb,
    });
    _notify();
  }

  void stopCalibrationTestTone() {
    _calibrationTestToneActive = false;
    _webAudioDriver?.setCalibrationTestTone(false);
    dispatchCommand(const <String, dynamic>{
      'cmd': 'set_calibration_test_tone',
      'enabled': false,
    });
    _notify();
  }

  static const List<String> _supportedProjectScales = <String>[
    '#minor',
    '#major',
    '#dorian',
    '#phrygian',
    '#lydian',
    '#mixolydian',
  ];

  void setProjectRootNote(String noteName) {
    final clean = noteName.trim();
    if (clean.isNotEmpty) {
      _projectRootNote = clean;
    }
    _notify();
  }

  void selectMusicalScale(String scale) {
    final clean = scale.trim();
    if (clean.isNotEmpty) {
      _projectScale = clean.startsWith('#') ? clean : '#$clean';
    }
    _notify();
  }

  void cycleProjectScale() {
    final idx = _supportedProjectScales.indexOf(_projectScale);
    _projectScale =
        _supportedProjectScales[(idx + 1) % _supportedProjectScales.length];
    selectMusicalScale(_projectScale);
  }

  Future<void> assignMidiCcMapping(String paramName, int cc) async {
    final updatedTable = Map<String, int>.from(
      preferencesStore.deviceConfig.midiCcLearnTable,
    )..[paramName] = cc;
    await configureMidi(ccLearnTable: updatedTable);
    if (_isDisposed) return;
    dispatchStudioEvent(<String, dynamic>{
      'event_kind': 'save_preferences',
      'preferences_json': jsonEncode(_preferences.toJson()),
      'midi_cc_learn_table': updatedTable,
    });
  }

  Future<void> removeMidiCcMapping(String paramName) async {
    final updatedTable = Map<String, int>.from(
      preferencesStore.deviceConfig.midiCcLearnTable,
    )..remove(paramName);
    await configureMidi(ccLearnTable: updatedTable);
    if (_isDisposed) return;
    dispatchStudioEvent(<String, dynamic>{
      'event_kind': 'save_preferences',
      'preferences_json': jsonEncode(_preferences.toJson()),
      'midi_cc_learn_table': updatedTable,
    });
  }

  void toggleTripletGridMode() {
    _tripletGridEnabled = !_tripletGridEnabled;
    _notify();
  }

  void toggleMagneticSnapMode() {
    _magneticSnapEnabled = !_magneticSnapEnabled;
    _notify();
  }

  void selectEditTool(String toolId) {
    _activeEditTool = toolId;
    _notify();
  }

  void setHoverInfo(String info) {
    if (_activeHoverInfo == info) return;
    _activeHoverInfo = info;
    hoverInfoNotifier.value = info;
    // Do NOT call _notify() so hover text updates never rebuild MaterialApp or TonaStudioController!
  }
}
