import 'dart:convert';
import 'dart:math' as math;

import 'package:flutter/foundation.dart';
import 'package:flutter/painting.dart';

import '../models/studio_models.dart';
import '../protocol/studio_protocol.g.dart';
import '../store/studio_store.dart';
import 'view_model_types.dart';

part 'device_chain_macros_and_presets_part.dart';

/// Focused ViewModel for Track Device Chains, Effects, ADSR, EQ, and Macro Racks (`Track MC.6`).
class DeviceChainViewModel extends ChangeNotifier {
  DeviceChainViewModel({
    required this.store,
    required this.dispatchIntent,
    required this.dispatchStudioEvent,
    required this.dispatchCommand,
  });

  final StudioStore store;
  final IntentDispatcher dispatchIntent;
  final StudioEventDispatcher dispatchStudioEvent;
  final CommandDispatcher dispatchCommand;

  final Set<String> _bypassedModuleIds = <String>{};
  final Map<String, List<PersistedUserDevicePresetEntry>>
  _userDevicePresetsByType = <String, List<PersistedUserDevicePresetEntry>>{};
  final List<UserMacroEntry> _userMacros = <UserMacroEntry>[];
  String _lastHydratedPrefsJson = '';
  MacroRackRoutingMode _activeMacroRackMode = MacroRackRoutingMode.parallelSum;

  /// Resolves the exact live audio node target (`<track>_fx_<n>` for FX slots, `<track>` for slot 0).
  static String resolveLiveDeviceNodeTarget(String trackId, int slotIndex) =>
      slotIndex > 0 ? '${trackId}_fx_$slotIndex' : trackId;

  List<UserMacroEntry> get userMacros =>
      List<UserMacroEntry>.unmodifiable(_userMacros);

  List<PersistedUserDevicePresetEntry> userDevicePresetsForType(
    String deviceType,
  ) {
    final prefsJson = store.preferencesSlice?.preferencesJson;
    if (prefsJson != null &&
        prefsJson.isNotEmpty &&
        prefsJson != _lastHydratedPrefsJson) {
      syncUserPresetsFromPreferencesJson(prefsJson);
    }
    final key = deviceType.trim().toLowerCase();
    return List<PersistedUserDevicePresetEntry>.unmodifiable(
      _userDevicePresetsByType[key] ?? const <PersistedUserDevicePresetEntry>[],
    );
  }

  void syncUserPresetsFromPreferencesJson(String preferencesJson) {
    _lastHydratedPrefsJson = preferencesJson;
    final grouped = _decodeUserDevicePresetsJson(preferencesJson);
    if (grouped != null) {
      _userDevicePresetsByType
        ..clear()
        ..addAll(grouped);
    }
  }

  /// Hydrates persisted user device presets directly from a bridge response list
  /// (`list_user_device_presets` / `save_user_device_preset` / `delete_user_device_preset`),
  /// ensuring Native/Android and Web stay 100% synchronized across restarts.
  void hydrateUserDevicePresetsFromList(List<dynamic> rawList) {
    final grouped = <String, List<PersistedUserDevicePresetEntry>>{};
    for (final Object? item in rawList) {
      if (item is Map<String, dynamic>) {
        final entry = PersistedUserDevicePresetEntry.fromJson(item);
        if (entry.name.isNotEmpty && entry.deviceType.isNotEmpty) {
          final bucket = entry.deviceType.trim().toLowerCase();
          grouped
              .putIfAbsent(bucket, () => <PersistedUserDevicePresetEntry>[])
              .add(entry);
        }
      }
    }
    _userDevicePresetsByType
      ..clear()
      ..addAll(grouped);
    notifyListeners();
  }

  void saveUserDevicePreset({
    required String name,
    required String deviceType,
    required String args,
  }) {
    final trimmedName = name.trim();
    final trimmedType = deviceType.trim();
    if (trimmedName.isEmpty || trimmedType.isEmpty) return;
    final bucket = trimmedType.toLowerCase();
    final list = List<PersistedUserDevicePresetEntry>.from(
      _userDevicePresetsByType[bucket] ??
          const <PersistedUserDevicePresetEntry>[],
    )..removeWhere(
      (PersistedUserDevicePresetEntry p) =>
          p.name.toLowerCase() == trimmedName.toLowerCase(),
    );
    list.insert(
      0,
      PersistedUserDevicePresetEntry(
        name: trimmedName,
        deviceType: trimmedType,
        args: args.trim(),
      ),
    );
    _userDevicePresetsByType[bucket] = list;
    dispatchCommand(<String, dynamic>{
      'cmd': 'save_user_device_preset',
      'preset': trimmedName,
      'module_type': trimmedType,
      'args_code': args.trim(),
    });
    notifyListeners();
  }

  void deleteUserDevicePreset({
    required String name,
    required String deviceType,
  }) {
    final bucket = deviceType.trim().toLowerCase();
    final list = _userDevicePresetsByType[bucket];
    if (list != null) {
      list.removeWhere(
        (PersistedUserDevicePresetEntry p) =>
            p.name.toLowerCase() == name.trim().toLowerCase(),
      );
    }
    dispatchCommand(<String, dynamic>{
      'cmd': 'delete_user_device_preset',
      'preset': name.trim(),
      'module_type': deviceType.trim(),
    });
    notifyListeners();
  }

  /// Extracts canonical `macro <name> = <val> { <target>: <min>..<max>, ... }` rows without `RegExp`.
  static List<UserMacroEntry> extractUserMacrosFromSource(String sourceCode) =>
      _parseUserMacrosFromSource(sourceCode);

  void scrubUserMacroLive(String name, double value) {
    final clamped = value.clamp(0.0, 1.0);
    final idx = _userMacros.indexWhere(
      (UserMacroEntry m) => m.name.toLowerCase() == name.toLowerCase(),
    );
    if (idx >= 0) {
      _userMacros[idx] = _userMacros[idx].copyWith(value: clamped);
    }
  }

  void upsertUserMacro(UserMacroEntry macro) {
    final idx = _userMacros.indexWhere(
      (UserMacroEntry m) => m.name.toLowerCase() == macro.name.toLowerCase(),
    );
    if (idx >= 0) {
      _userMacros[idx] = macro;
    } else {
      _userMacros.add(macro);
    }
    dispatchCommand(<String, dynamic>{
      'cmd': 'upsert_user_macro',
      'var_name': macro.name,
      'new_value': macro.value,
      'event': <String, dynamic>{
        'name': macro.name,
        'value': macro.value,
        'mappings': <Map<String, dynamic>>[
          for (final UserMacroMapping m in macro.mappings) m.toJson(),
        ],
      },
    });
    notifyListeners();
  }

  void renameUserMacro(String oldName, String newName) {
    final cleanNew = newName.trim();
    if (cleanNew.isEmpty) return;
    final idx = _userMacros.indexWhere(
      (UserMacroEntry m) => m.name.toLowerCase() == oldName.toLowerCase(),
    );
    if (idx >= 0) {
      _userMacros[idx] = _userMacros[idx].copyWith(name: cleanNew);
    }
    dispatchCommand(<String, dynamic>{
      'cmd': 'rename_user_macro',
      'var_name': oldName,
      'new_name': cleanNew,
      'event': <String, dynamic>{'old_name': oldName, 'new_name': cleanNew},
    });
    notifyListeners();
  }

  void removeUserMacro(String name) {
    _userMacros.removeWhere(
      (UserMacroEntry m) => m.name.toLowerCase() == name.toLowerCase(),
    );
    dispatchCommand(<String, dynamic>{
      'cmd': 'remove_user_macro',
      'var_name': name,
      'event': <String, dynamic>{'name': name},
    });
    notifyListeners();
  }

  String? _activeTrackId;
  int? _activeTrackOneBasedIndex;

  double _activeDeviceDrive = 0.25;
  double _activeDeviceResonance = 0.40;
  double _activeDeviceReverbMix = 0.30;
  double _activeTrackFilterCutoffHz = 3200.0;

  double _activeAdsrAttackNorm = 0.16;
  double _activeAdsrDecayNorm = 0.45;
  double _activeAdsrSustainNorm = 0.56;
  double _activeAdsrReleaseNorm = 0.76;

  double _activeEqLowShelfFreqNorm = 0.28;
  double _activeEqLowShelfGainNorm = 0.52;

  String _activeSynthWaveform = '#saw';
  double _activeSynthWavetablePos = 0.35;
  double _activeReverbDecaySec = 2.8;

  MacroRackRoutingMode get activeMacroRackMode => _activeMacroRackMode;
  double get activeDeviceDrive => _activeDeviceDrive;
  double get activeDeviceResonance => _activeDeviceResonance;
  double get activeDeviceReverbMix => _activeDeviceReverbMix;
  double get activeTrackFilterCutoffHz => _activeTrackFilterCutoffHz;

  double get activeAdsrAttackNorm => _activeAdsrAttackNorm;
  double get activeAdsrDecayNorm => _activeAdsrDecayNorm;
  double get activeAdsrSustainNorm => _activeAdsrSustainNorm;
  double get activeAdsrReleaseNorm => _activeAdsrReleaseNorm;
  int get activeAdsrAttackMs =>
      (math.pow(_activeAdsrAttackNorm, 2) * 5000).round();
  int get activeAdsrDecayMs =>
      (math.pow(_activeAdsrDecayNorm, 2) * 8000).round();
  double get activeAdsrSustainDb => (_activeAdsrSustainNorm * 48.0) - 48.0;
  int get activeAdsrReleaseMs =>
      (math.pow(_activeAdsrReleaseNorm, 2) * 10000).round();

  double get activeEqLowShelfFreqNorm => _activeEqLowShelfFreqNorm;
  double get activeEqLowShelfGainNorm => _activeEqLowShelfGainNorm;
  String get activeSynthWaveform => _activeSynthWaveform;
  double get activeSynthWavetablePos => _activeSynthWavetablePos;
  double get activeReverbDecaySec => _activeReverbDecaySec;

  bool isModuleBypassed(String deviceId) =>
      _bypassedModuleIds.contains(deviceId);

  void toggleModuleBypass(String deviceId) {
    if (_bypassedModuleIds.contains(deviceId)) {
      _bypassedModuleIds.remove(deviceId);
    } else {
      _bypassedModuleIds.add(deviceId);
    }
    notifyListeners();
  }

  void setMacroRackMode({
    required String trackId,
    required MacroRackRoutingMode mode,
  }) {
    _activeMacroRackMode = mode;
    notifyListeners();
  }

  void insertEffect({
    required String instrumentId,
    String? effectId,
    String? effectModule,
    int? slotIndex,
  }) {
    final eff = effectId ?? effectModule ?? 'Delay';
    dispatchCommand(<String, dynamic>{
      'cmd': 'insert_effect',
      'instrument_id': instrumentId,
      'effect_module': eff,
      if (slotIndex != null) 'slot_index': slotIndex,
    });
    notifyListeners();
  }

  void insertEffectIntoTrack({
    required String trackId,
    String? effectId,
    String? effectModule,
    int slotIndex = -1,
  }) => insertEffect(
    instrumentId: trackId,
    effectId: effectId,
    effectModule: effectModule,
    slotIndex: slotIndex >= 0 ? slotIndex : null,
  );

  void removeEffect({
    required String instrumentId,
    required String effectId,
    int? slotIndex,
  }) {
    if (slotIndex == 0) return;
    dispatchCommand(<String, dynamic>{
      'cmd': 'remove_effect',
      'instrument_id': instrumentId,
      'effect_id': effectId,
      if (slotIndex != null && slotIndex > 0) 'slot_index': slotIndex,
    });
    notifyListeners();
  }

  void spawnInstrument({required String varName, required String moduleType}) {
    dispatchCommand(<String, dynamic>{
      'cmd': 'spawn_instrument',
      'var_name': varName,
      'module_type': moduleType,
    });
    notifyListeners();
  }

  void reorderDeviceInChain({
    String? trackId,
    String? instrumentId,
    required int fromIndex,
    required int toIndex,
  }) {
    final target = instrumentId ?? trackId;
    if (target != null &&
        target.isNotEmpty &&
        fromIndex >= 1 &&
        toIndex >= 1 &&
        fromIndex != toIndex) {
      dispatchCommand(<String, dynamic>{
        'cmd': 'reorder_device_in_chain',
        'instrument_id': target,
        'from_index': fromIndex - 1,
        'to_index': toIndex - 1,
      });
    }
    notifyListeners();
  }

  void updateActiveDeviceDriveLive(double val) {
    _activeDeviceDrive = val.clamp(0.0, 1.0);
  }

  void updateActiveDeviceDrive(double val) {
    _activeDeviceDrive = val.clamp(0.0, 1.0);
    notifyListeners();
  }

  void updateActiveDeviceResonanceLive(double val) {
    _activeDeviceResonance = val.clamp(0.0, 1.0);
  }

  void updateActiveDeviceResonance(double val) {
    _activeDeviceResonance = val.clamp(0.0, 1.0);
    notifyListeners();
  }

  void updateActiveDeviceReverbMixLive(double val) {
    _activeDeviceReverbMix = val.clamp(0.0, 1.0);
  }

  void updateActiveDeviceReverbMix(double val) {
    _activeDeviceReverbMix = val.clamp(0.0, 1.0);
    notifyListeners();
  }

  void updateActiveTrackFilterCutoffHzLive(double cutoffHz) {
    _activeTrackFilterCutoffHz = cutoffHz.clamp(20.0, 20000.0);
  }

  void updateActiveTrackFilterCutoffHz(double cutoffHz) {
    _activeTrackFilterCutoffHz = cutoffHz.clamp(20.0, 20000.0);
    notifyListeners();
  }

  void updateActiveAdsrHandle(int handleIndex, Offset deltaNorm) {
    switch (handleIndex) {
      case 0:
        _activeAdsrAttackNorm = (_activeAdsrAttackNorm + deltaNorm.dx).clamp(
          0.01,
          1.0,
        );
      case 1:
        _activeAdsrDecayNorm = (_activeAdsrDecayNorm + deltaNorm.dx).clamp(
          0.01,
          1.0,
        );
        _activeAdsrSustainNorm = (_activeAdsrSustainNorm - deltaNorm.dy).clamp(
          0.0,
          1.0,
        );
      case 2:
        _activeAdsrSustainNorm = (_activeAdsrSustainNorm - deltaNorm.dy).clamp(
          0.0,
          1.0,
        );
      case 3:
        _activeAdsrReleaseNorm = (_activeAdsrReleaseNorm + deltaNorm.dx).clamp(
          0.01,
          1.0,
        );
    }
    notifyListeners();
  }

  void updateActiveEqLowShelfNode(Offset deltaNorm) {
    _activeEqLowShelfFreqNorm = (_activeEqLowShelfFreqNorm + deltaNorm.dx)
        .clamp(0.05, 0.95);
    _activeEqLowShelfGainNorm = (_activeEqLowShelfGainNorm - deltaNorm.dy)
        .clamp(0.05, 0.95);
    notifyListeners();
  }

  void updateSelectedTrackEqLowShelf({
    required double freqHz,
    required double gainDb,
  }) {
    _activeEqLowShelfFreqNorm = (freqHz / 1000.0).clamp(0.05, 0.95);
    _activeEqLowShelfGainNorm = ((gainDb + 24.0) / 48.0).clamp(0.05, 0.95);
    notifyListeners();
  }

  void updateActiveEqCutoffResonanceNode(Offset deltaNorm) {
    final cutoffNorm =
        ((_activeTrackFilterCutoffHz - 20.0) / 19980.0) + deltaNorm.dx;
    _activeTrackFilterCutoffHz = (20.0 + cutoffNorm.clamp(0.0, 1.0) * 19980.0);
    _activeDeviceResonance = (_activeDeviceResonance - deltaNorm.dy).clamp(
      0.05,
      0.95,
    );
    notifyListeners();
  }

  void cycleActiveSynthWaveform() {
    const waves = ['#saw', '#square', '#triangle', '#sine', '#wavetable'];
    final idx = waves.indexOf(_activeSynthWaveform);
    _activeSynthWaveform = waves[(idx + 1) % waves.length];
    notifyListeners();
  }

  void scrubActiveWavetable2D(Offset deltaNorm) {
    _activeSynthWavetablePos = (_activeSynthWavetablePos + deltaNorm.dx).clamp(
      0.0,
      1.0,
    );
    _activeDeviceDrive = (_activeDeviceDrive - deltaNorm.dy).clamp(0.0, 1.0);
    notifyListeners();
  }

  void scrubActiveReverbSpectrum2D(Offset deltaNorm) {
    _activeReverbDecaySec = (_activeReverbDecaySec + deltaNorm.dx * 5.0).clamp(
      0.2,
      12.0,
    );
    _activeDeviceReverbMix = (_activeDeviceReverbMix - deltaNorm.dy).clamp(
      0.0,
      1.0,
    );
    notifyListeners();
  }

  double modulationDepthForParam(String paramId, {double fallback = 0.0}) {
    final lower = paramId.trim().toLowerCase();
    final trackDevices = store.devicesSlice?.trackDevices;
    if (trackDevices != null && trackDevices.isNotEmpty) {
      TrackDevicesEntry? entry;
      if (_activeTrackId != null && _activeTrackId!.isNotEmpty) {
        final resolvedTrackId =
            store.tracksMixerSlice?.tracks
                .where((t) => t.name == _activeTrackId)
                .firstOrNull
                ?.id ??
            (_activeTrackOneBasedIndex != null
                ? TrackId(_activeTrackOneBasedIndex!)
                : null);
        if (resolvedTrackId != null) {
          entry =
              trackDevices
                  .where((t) => t.trackId == resolvedTrackId)
                  .firstOrNull;
        }
      }
      entry ??= trackDevices.firstOrNull;
      if (entry != null && entry.modulators.isNotEmpty) {
        ParamId? targetParamId;
        if (lower.contains('cutoff') || lower.contains('freq')) {
          targetParamId = const ParamId(1);
        } else if (lower.contains('resonance') ||
            lower == 'res' ||
            lower == 'q') {
          targetParamId = const ParamId(2);
        } else if (lower.contains('drive') || lower.contains('distort')) {
          targetParamId = const ParamId(3);
        } else if (lower.contains('mix') || lower.contains('reverb')) {
          targetParamId = const ParamId(4);
        } else {
          final parsedId = int.tryParse(lower);
          if (parsedId != null) {
            targetParamId = ParamId(parsedId);
          }
        }
        if (targetParamId != null) {
          final mod =
              entry.modulators
                  .where((m) => m.targetParamId == targetParamId)
                  .firstOrNull;
          if (mod != null) {
            return mod.depth.clamp(0.0, 1.0);
          }
        }
      }
    }
    return fallback;
  }

  double modulationExcursionForParam(String paramId) {
    final depth = modulationDepthForParam(paramId);
    return depth * 0.25;
  }

  /// Synchronizes active device parameters, filter cutoff/resonance, ADSR, EQ, and waveform from `.tona` AST lens and source.
  void syncFromLensAndSource(
    TonaDocumentLens lens,
    String sourceCode, {
    String? selectedTrackId,
  }) {
    final hasExplicitSelection =
        selectedTrackId != null && selectedTrackId.isNotEmpty;
    final targetTrack =
        hasExplicitSelection
            ? selectedTrackId
            : (lens.instruments.isNotEmpty
                ? lens.instruments.first.instrumentId
                : null);
    final prevTrackId = _activeTrackId;
    _activeTrackId = targetTrack;
    if (targetTrack != null) {
      final instIdx = lens.instruments.indexWhere(
        (i) => i.instrumentId == targetTrack,
      );
      _activeTrackOneBasedIndex = instIdx >= 0 ? instIdx + 1 : null;
    } else {
      _activeTrackOneBasedIndex = null;
    }
    if (hasExplicitSelection && targetTrack != prevTrackId) {
      _activeSynthWaveform = '#saw';
    }

    // 1. Filter Lens (cutoffHz & resonance)
    final trackFilterLens =
        targetTrack != null
            ? lens.filterLenses
                .where((f) => f.trackId == targetTrack && f.exists)
                .firstOrNull
            : null;
    final filterLens =
        hasExplicitSelection
            ? trackFilterLens
            : (trackFilterLens ??
                lens.filterLenses.where((f) => f.exists).firstOrNull);
    if (filterLens != null) {
      _activeTrackFilterCutoffHz = filterLens.cutoffHz.clamp(20.0, 20000.0);
      _activeDeviceResonance = filterLens.resonance.clamp(0.0, 1.0);
    } else if (hasExplicitSelection) {
      _activeTrackFilterCutoffHz = 1000.0;
      _activeDeviceResonance = 0.0;
    }

    // 2. ADSR Lens
    final trackAdsrLens =
        targetTrack != null
            ? lens.adsrLenses
                .where((a) => a.trackId == targetTrack && a.exists)
                .firstOrNull
            : null;
    final adsrLens =
        hasExplicitSelection
            ? trackAdsrLens
            : (trackAdsrLens ??
                lens.adsrLenses.where((a) => a.exists).firstOrNull);
    if (adsrLens != null) {
      _activeAdsrAttackNorm = math
          .sqrt((adsrLens.attackMs / 5000.0).clamp(0.0, 1.0))
          .clamp(0.01, 1.0);
      _activeAdsrDecayNorm = math
          .sqrt((adsrLens.decayMs / 8000.0).clamp(0.0, 1.0))
          .clamp(0.01, 1.0);
      _activeAdsrSustainNorm = adsrLens.sustain.clamp(0.0, 1.0);
      _activeAdsrReleaseNorm = math
          .sqrt((adsrLens.releaseMs / 10000.0).clamp(0.0, 1.0))
          .clamp(0.01, 1.0);
    } else if (hasExplicitSelection) {
      _activeAdsrAttackNorm = 0.16;
      _activeAdsrDecayNorm = 0.45;
      _activeAdsrSustainNorm = 0.56;
      _activeAdsrReleaseNorm = 0.76;
    }

    // 3. EQ Lens
    final trackEqLens =
        targetTrack != null
            ? lens.eqLenses
                .where((e) => e.trackId == targetTrack && e.exists)
                .firstOrNull
            : null;
    final eqLens =
        hasExplicitSelection
            ? trackEqLens
            : (trackEqLens ?? lens.eqLenses.where((e) => e.exists).firstOrNull);
    if (eqLens != null && eqLens.bands.isNotEmpty) {
      final lowBand = eqLens.bands.first;
      _activeEqLowShelfFreqNorm = (lowBand.freqHz / 1000.0).clamp(0.05, 0.95);
      _activeEqLowShelfGainNorm = ((lowBand.gainDb + 24.0) / 48.0).clamp(
        0.05,
        0.95,
      );
    } else if (hasExplicitSelection) {
      _activeEqLowShelfFreqNorm = 0.28;
      _activeEqLowShelfGainNorm = 0.52;
    }

    // 4. In-Code Values for target track (or fallback to any track)
    if (targetTrack != null) {
      _activeDeviceDrive = 0.0;
      _activeDeviceReverbMix = 0.0;
    }
    final trackValues =
        targetTrack != null
            ? lens.inCodeValues
                .where((v) => _valueBelongsToTrack(lens, v, targetTrack))
                .toList()
            : lens.inCodeValues;
    final valuesToScan =
        hasExplicitSelection
            ? trackValues
            : (trackValues.isNotEmpty ? trackValues : lens.inCodeValues);
    for (final v in valuesToScan) {
      final p = v.paramName.toLowerCase();
      final numVal = v.numericValue;
      if (numVal != null) {
        if (p.contains('cutoff') || p == 'lpf' || p == 'hpf') {
          final hz =
              TonaUnit.parse(v.unit) == TonaUnit.khz
                  ? numVal * TonaUnit.khzToHzScale
                  : numVal;
          _activeTrackFilterCutoffHz = hz.clamp(20.0, 20000.0);
        } else if (p.contains('resonance') || p == 'res' || p == 'q') {
          _activeDeviceResonance = numVal.clamp(0.0, 1.0);
        } else if (p.contains('drive') ||
            p.contains('distort') ||
            p.contains('sat')) {
          _activeDeviceDrive = numVal.clamp(0.0, 1.0);
        } else if (p == 'reverb' || p == 'reverb_mix' || p == 'mix') {
          _activeDeviceReverbMix = numVal.clamp(0.0, 1.0);
        } else if (p == 'decay' && numVal <= 20.0) {
          _activeReverbDecaySec = numVal.clamp(0.2, 12.0);
        }
      } else if (v.rawText.isNotEmpty) {
        final rawLower = v.rawText.trim().toLowerCase();
        final tag = rawLower.startsWith('#') ? rawLower : '#$rawLower';
        if (const <String>[
          '#saw',
          '#square',
          '#triangle',
          '#sine',
          '#wavetable',
        ].contains(tag)) {
          _activeSynthWaveform = tag;
        }
      }
    }

    // 5. Direct source fallback for the selected track (or full script) so pure-Dart tests & live edits sync immediately
    final trackSnippet = _extractTrackSnippet(
      sourceCode,
      targetTrack,
      hasExplicitSelection: hasExplicitSelection,
    );
    final attackMatch = _extractNamedOrCallNumber(trackSnippet, const <String>[
      'attack',
    ]);
    if (attackMatch != null) {
      final (val, unit) = attackMatch;
      final parsedUnit = TonaUnit.parse(unit);
      final ms =
          (parsedUnit == TonaUnit.ms || (unit == null && val > 5.0))
              ? val
              : val * TonaUnit.secondsToMsScale;
      _activeAdsrAttackNorm = math
          .sqrt((ms / 5000.0).clamp(0.0, 1.0))
          .clamp(0.01, 1.0);
    }
    final decayMatch = _extractNamedOrCallNumber(trackSnippet, const <String>[
      'decay',
    ]);
    if (decayMatch != null) {
      final (val, unit) = decayMatch;
      final parsedUnit = TonaUnit.parse(unit);
      final ms =
          (parsedUnit == TonaUnit.ms || (unit == null && val > 10.0))
              ? val
              : val * TonaUnit.secondsToMsScale;
      _activeAdsrDecayNorm = math
          .sqrt((ms / 8000.0).clamp(0.0, 1.0))
          .clamp(0.01, 1.0);
    }
    final sustainMatch = _extractNamedOrCallNumber(trackSnippet, const <String>[
      'sustain',
    ]);
    if (sustainMatch != null && sustainMatch.$1 <= 1.0) {
      _activeAdsrSustainNorm = sustainMatch.$1.clamp(0.0, 1.0);
    }
    final releaseMatch = _extractNamedOrCallNumber(trackSnippet, const <String>[
      'release',
    ]);
    if (releaseMatch != null) {
      final (val, unit) = releaseMatch;
      final parsedUnit = TonaUnit.parse(unit);
      final ms =
          (parsedUnit == TonaUnit.ms || (unit == null && val > 10.0))
              ? val
              : val * TonaUnit.secondsToMsScale;
      _activeAdsrReleaseNorm = math
          .sqrt((ms / 10000.0).clamp(0.0, 1.0))
          .clamp(0.01, 1.0);
    }
    final cutoffMatch = _extractNamedOrCallNumber(
      trackSnippet,
      const <String>['cutoff'],
      callMethods: const <String>[
        '.lpf',
        '.hpf',
        '.bpf',
        '.ladder',
        'lpf',
        'hpf',
        'bpf',
        'ladder',
      ],
      optionalCallArgNames: const <String>['cutoff'],
    );
    if (cutoffMatch != null) {
      final (val, unit) = cutoffMatch;
      final hz =
          TonaUnit.parse(unit) == TonaUnit.khz
              ? val * TonaUnit.khzToHzScale
              : val;
      _activeTrackFilterCutoffHz = hz.clamp(20.0, 20000.0);
    }
    final resMatch = _extractNamedOrCallNumber(trackSnippet, const <String>[
      'res',
      'resonance',
      'q',
    ]);
    if (resMatch != null) {
      _activeDeviceResonance = resMatch.$1.clamp(0.0, 1.0);
    }
    final driveMatch = _extractNamedOrCallNumber(
      trackSnippet,
      const <String>['drive'],
      callMethods: const <String>['.drive', '.distortion', 'distortion'],
      optionalCallArgNames: const <String>['amount', 'drive'],
    );
    if (driveMatch != null) {
      _activeDeviceDrive = driveMatch.$1.clamp(0.0, 1.0);
    }
    final reverbMatch = _extractNamedOrCallNumber(
      trackSnippet,
      const <String>['reverb_mix', 'mix'],
      callMethods: const <String>['.reverb', 'reverb'],
      optionalCallArgNames: const <String>['mix'],
    );
    if (reverbMatch != null && reverbMatch.$1 <= 1.0) {
      _activeDeviceReverbMix = reverbMatch.$1.clamp(0.0, 1.0);
    }
    final waveTag = _extractWaveformTag(trackSnippet);
    if (waveTag != null) {
      _activeSynthWaveform = waveTag;
    }

    // 6. Sync bypassed devices from lens.deviceChains
    for (final chain in lens.deviceChains) {
      for (final dev in chain.devices) {
        final key = '${chain.trackName}_${dev.slotIndex}';
        if (dev.isBypassed) {
          _bypassedModuleIds.add(key);
        } else {
          _bypassedModuleIds.remove(key);
        }
      }
    }

    // 7. Sync user macros & persisted user device presets
    _userMacros
      ..clear()
      ..addAll(extractUserMacrosFromSource(sourceCode));
    final prefsJson = store.preferencesSlice?.preferencesJson;
    if (prefsJson != null &&
        prefsJson.isNotEmpty &&
        prefsJson != _lastHydratedPrefsJson) {
      syncUserPresetsFromPreferencesJson(prefsJson);
    }

    notifyListeners();
  }

  static bool _valueBelongsToTrack(
    TonaDocumentLens lens,
    InCodeValueLens v,
    String targetTrack,
  ) {
    if (v.ownerId == targetTrack) return true;
    final inst =
        lens.instruments
            .where((i) => i.instrumentId == targetTrack)
            .firstOrNull;
    final chain =
        lens.deviceChains.where((c) => c.trackName == targetTrack).firstOrNull;
    if (inst != null) {
      if (inst.declarationSpan.line > 0 &&
          v.span.line == inst.declarationSpan.line) {
        return true;
      }
      if (inst.declarationSpan.endByte > inst.declarationSpan.startByte &&
          v.span.startByte >= inst.declarationSpan.startByte &&
          v.span.endByte <= inst.declarationSpan.endByte) {
        return true;
      }
      final pipe = inst.pipeSpan;
      if (pipe != null) {
        if (pipe.endByte > pipe.startByte &&
            v.span.startByte >= pipe.startByte &&
            v.span.endByte <= pipe.endByte) {
          return true;
        }
        if (pipe.line > 0 && v.span.line == pipe.line) {
          return true;
        }
      }
      if (inst.effects.any(
        (fx) =>
            (fx.hopSpan.endByte > fx.hopSpan.startByte && v.span.endByte > 0)
                ? (v.span.startByte >= fx.hopSpan.startByte &&
                    v.span.endByte <= fx.hopSpan.endByte)
                : (fx.hopSpan.line > 0 && v.span.line == fx.hopSpan.line),
      )) {
        return true;
      }
    }
    if (chain != null) {
      if ((chain.baseSpan.endByte > chain.baseSpan.startByte &&
              v.span.endByte > 0 &&
              v.span.startByte >= chain.baseSpan.startByte &&
              v.span.endByte <= chain.baseSpan.endByte) ||
          (chain.baseSpan.line > 0 && v.span.line == chain.baseSpan.line)) {
        return true;
      }
      if (chain.devices.any(
        (d) =>
            (d.span.endByte > d.span.startByte && v.span.endByte > 0)
                ? (v.span.startByte >= d.span.startByte &&
                    v.span.endByte <= d.span.endByte)
                : (d.span.line > 0 && v.span.line == d.span.line),
      )) {
        return true;
      }
    }
    return false;
  }

  static bool _isIdentChar(int cu) =>
      (cu >= 0x41 && cu <= 0x5A) ||
      (cu >= 0x61 && cu <= 0x7A) ||
      (cu >= 0x30 && cu <= 0x39) ||
      cu == 0x5F;

  static int _skipWs(String s, int idx) {
    while (idx < s.length && s.codeUnitAt(idx) <= 0x20) {
      idx++;
    }
    return idx;
  }

  static int _charDelta(String s, int openCu, int closeCu) {
    int delta = 0;
    for (int k = 0; k < s.length; k++) {
      final cu = s.codeUnitAt(k);
      if (cu == openCu) {
        delta++;
      } else if (cu == closeCu) {
        delta--;
      }
    }
    return delta;
  }

  static String _extractTrackSnippet(
    String sourceCode,
    String? targetTrack, {
    bool hasExplicitSelection = false,
  }) {
    if (targetTrack == null || targetTrack.isEmpty) return sourceCode;
    final lines = sourceCode.split('\n');
    final segments = <String>[];
    for (int i = 0; i < lines.length; i++) {
      final line = lines[i];
      String trimmed = line.trimLeft();
      for (final kw in const <String>['let ', 'synth ', 'drum ', 'effect ']) {
        if (trimmed.startsWith(kw)) {
          trimmed = trimmed.substring(kw.length).trimLeft();
          break;
        }
      }
      if (trimmed.startsWith(targetTrack)) {
        final afterTrack = trimmed.substring(targetTrack.length).trimLeft();
        if (afterTrack.startsWith('=') && !afterTrack.startsWith('==')) {
          final rhs = afterTrack.substring(1).trimLeft();
          if (line.contains('{')) {
            final blockLines = <String>[line];
            int braceDepth = _charDelta(line, 0x7B, 0x7D);
            while (braceDepth > 0 && i + 1 < lines.length) {
              i++;
              blockLines.add(lines[i]);
              braceDepth += _charDelta(lines[i], 0x7B, 0x7D);
            }
            segments.add(blockLines.join('\n'));
          } else {
            final declLines = <String>[rhs];
            int parenDepth = _charDelta(line, 0x28, 0x29);
            while (i + 1 < lines.length) {
              final nextTrimmed = lines[i + 1].trimLeft();
              final continues =
                  parenDepth > 0 ||
                  nextTrimmed.startsWith('|>') ||
                  nextTrimmed.startsWith('.') ||
                  declLines.last.trimRight().endsWith('|>');
              if (!continues) break;
              i++;
              declLines.add(lines[i]);
              parenDepth += _charDelta(lines[i], 0x28, 0x29);
              if (parenDepth < 0) parenDepth = 0;
            }
            segments.add(declLines.join('\n'));
          }
          continue;
        }
      }
      if (trimmed.startsWith('$targetTrack.')) {
        final stmtLines = <String>[trimmed];
        int parenDepth = _charDelta(line, 0x28, 0x29);
        while (i + 1 < lines.length) {
          final nextTrimmed = lines[i + 1].trimLeft();
          final continues =
              parenDepth > 0 ||
              nextTrimmed.startsWith('|>') ||
              nextTrimmed.startsWith('.') ||
              stmtLines.last.trimRight().endsWith('|>');
          if (!continues) break;
          i++;
          stmtLines.add(lines[i]);
          parenDepth += _charDelta(lines[i], 0x28, 0x29);
          if (parenDepth < 0) parenDepth = 0;
        }
        segments.add(stmtLines.join('\n'));
      }
    }
    if (segments.isNotEmpty) {
      return segments.join('\n');
    }
    return hasExplicitSelection ? '' : sourceCode;
  }

  static (double, String?)? _parseNumAndUnitAt(String lower, int startIdx) {
    final i = _skipWs(lower, startIdx);
    if (i >= lower.length) return null;
    int end = i;
    bool hasDot = false;
    while (end < lower.length) {
      final cu = lower.codeUnitAt(end);
      if (cu >= 0x30 && cu <= 0x39) {
        end++;
      } else if (cu == 0x2E &&
          !hasDot &&
          end + 1 < lower.length &&
          lower.codeUnitAt(end + 1) >= 0x30 &&
          lower.codeUnitAt(end + 1) <= 0x39) {
        hasDot = true;
        end++;
      } else {
        break;
      }
    }
    if (end == i) return null;
    final val = double.tryParse(lower.substring(i, end));
    if (val == null) return null;
    final uIdx = _skipWs(lower, end);
    String? unit;
    for (final u in const <String>[
      'khz',
      '.khz',
      'hz',
      '.hz',
      'ms',
      '.ms',
      's',
      '.s',
    ]) {
      if (lower.startsWith(u, uIdx) &&
          (uIdx + u.length == lower.length ||
              !_isIdentChar(lower.codeUnitAt(uIdx + u.length)))) {
        unit = u.startsWith('.') ? u.substring(1) : u;
        break;
      }
    }
    return (val, unit);
  }

  static (double, String?)? _extractNamedOrCallNumber(
    String snippet,
    List<String> namedKeys, {
    List<String> callMethods = const <String>[],
    List<String> optionalCallArgNames = const <String>[],
  }) {
    final lower = snippet.toLowerCase();
    for (final key in namedKeys) {
      int pos = 0;
      while (pos < lower.length) {
        final idx = lower.indexOf(key, pos);
        if (idx < 0) break;
        pos = idx + key.length;
        if (idx > 0 && _isIdentChar(lower.codeUnitAt(idx - 1))) continue;
        if (pos < lower.length && _isIdentChar(lower.codeUnitAt(pos))) continue;
        final colonIdx = _skipWs(lower, pos);
        if (colonIdx < lower.length && lower.codeUnitAt(colonIdx) == 0x3A) {
          final parsed = _parseNumAndUnitAt(lower, colonIdx + 1);
          if (parsed != null) return parsed;
        }
      }
    }
    for (final method in callMethods) {
      int pos = 0;
      while (pos < lower.length) {
        final idx = lower.indexOf(method, pos);
        if (idx < 0) break;
        pos = idx + method.length;
        if (!method.startsWith('.') &&
            idx > 0 &&
            _isIdentChar(lower.codeUnitAt(idx - 1))) {
          continue;
        }
        if (pos < lower.length && _isIdentChar(lower.codeUnitAt(pos))) continue;
        final parenIdx = _skipWs(lower, pos);
        if (parenIdx >= lower.length || lower.codeUnitAt(parenIdx) != 0x28) {
          continue;
        }
        int argIdx = _skipWs(lower, parenIdx + 1);
        for (final argName in optionalCallArgNames) {
          if (lower.startsWith(argName, argIdx)) {
            final afterArg = _skipWs(lower, argIdx + argName.length);
            if (afterArg < lower.length && lower.codeUnitAt(afterArg) == 0x3A) {
              argIdx = _skipWs(lower, afterArg + 1);
              break;
            }
          }
        }
        final parsed = _parseNumAndUnitAt(lower, argIdx);
        if (parsed != null) return parsed;
      }
    }
    return null;
  }

  static String? _extractWaveformTag(String snippet) {
    final lower = snippet.toLowerCase();
    int bestTagPos = lower.length + 1;
    String? bestTag;
    for (final tag in const <String>[
      '#saw',
      '#square',
      '#triangle',
      '#sine',
      '#wavetable',
    ]) {
      int pos = 0;
      while (pos < lower.length) {
        final idx = lower.indexOf(tag, pos);
        if (idx < 0) break;
        final end = idx + tag.length;
        if (end == lower.length || !_isIdentChar(lower.codeUnitAt(end))) {
          if (idx < bestTagPos) {
            bestTagPos = idx;
            bestTag = tag;
          }
          break;
        }
        pos = end;
      }
    }
    if (bestTag != null) return bestTag;
    const ctors = <(String, String)>[
      ('Square', '#square'),
      ('Sine', '#sine'),
      ('Triangle', '#triangle'),
      ('Wavetable', '#wavetable'),
      ('Saw', '#saw'),
    ];
    for (final (ctor, wave) in ctors) {
      int pos = 0;
      while (pos < snippet.length) {
        final idx = snippet.indexOf(ctor, pos);
        if (idx < 0) break;
        pos = idx + ctor.length;
        if (idx > 0 && _isIdentChar(snippet.codeUnitAt(idx - 1))) continue;
        final parenIdx = _skipWs(snippet, pos);
        if (parenIdx < snippet.length && snippet.codeUnitAt(parenIdx) == 0x28) {
          return wave;
        }
      }
    }
    return null;
  }
}
