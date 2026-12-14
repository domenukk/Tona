import 'dart:async';

import 'package:flutter/foundation.dart';

import '../../core/store/studio_preferences_store.dart';
import 'midi_hardware_service.dart';
import 'midi_models.dart';

/// Central MIDI Learn coordinator.
///
/// Binds incoming hardware/virtual MIDI Control Change (CC) messages
/// to parameter targets (volume faders, filter knobs, macro controls, etc.).
class MidiLearnManager extends ChangeNotifier {
  MidiLearnManager({
    MidiHardwareService? hardwareService,
    StudioPreferencesStore? preferencesStore,
  }) : _hardwareService = hardwareService ?? MidiHardwareService.instance {
    _midiSub = _hardwareService.onMessage.listen(handleMidiMessage);
    if (preferencesStore != null) {
      attachPreferencesStore(preferencesStore);
    }
  }

  static MidiLearnManager? _singletonInstance;

  static MidiLearnManager get instance =>
      _singletonInstance ??= MidiLearnManager();

  @visibleForTesting
  static void resetInstance([MidiLearnManager? testInstance]) {
    _singletonInstance?.dispose();
    _singletonInstance = testInstance;
  }

  final MidiHardwareService _hardwareService;
  StreamSubscription<MidiMessage>? _midiSub;
  StudioPreferencesStore? _preferencesStore;

  bool _isLearnModeActive = false;
  MidiLearnTarget? _selectedTarget;

  final Map<MidiBindingKey, MidiBinding> _bindings =
      <MidiBindingKey, MidiBinding>{};
  final Map<String, MidiLearnTarget> _targetsById = <String, MidiLearnTarget>{};

  /// Whether MIDI Learn overlay mode is currently active.
  bool get isLearnModeActive => _isLearnModeActive;

  /// The parameter target currently awaiting a hardware MIDI CC message.
  MidiLearnTarget? get selectedTarget => _selectedTarget;

  /// Read-only snapshot of all currently mapped MIDI bindings.
  Map<MidiBindingKey, MidiBinding> get bindings =>
      Map<MidiBindingKey, MidiBinding>.unmodifiable(_bindings);

  /// Callback fired whenever a new hardware CC binding is learned.
  void Function(MidiBinding binding, MidiLearnTarget target)? onBindingCreated;

  /// Callback fired whenever a bound parameter value is updated by an incoming CC.
  void Function(MidiBinding binding, double newValue)? onParameterUpdated;

  /// Callback fired when a hardware NoteOn message (`data2 > 0`) is received (`M12.3`).
  void Function(int noteNumber, double velocity, int channel)? onNoteOn;

  /// Callback fired when a hardware NoteOff message (or NoteOn with `data2 == 0`) is received (`M12.3`).
  void Function(int noteNumber, int channel)? onNoteOff;

  /// Optional timestamped NoteOn callback with exact hardware `timestampMs` (`M39.8`).
  void Function(int noteNumber, double velocity, int channel, int timestampMs)?
  onTimedNoteOn;

  /// Optional timestamped NoteOff callback with exact hardware `timestampMs` & held `durationMs` (`M39.8`).
  void Function(int noteNumber, int channel, int timestampMs, int durationMs)?
  onTimedNoteOff;

  final Map<int, int> _activeNoteOnTimestampsMs = <int, int>{};

  /// Read-only snapshot of active hardware NoteOn timestamps by MIDI pitch (`M39.8`).
  Map<int, int> get activeNoteOnTimestampsMs =>
      Map<int, int>.unmodifiable(_activeNoteOnTimestampsMs);

  /// Callback fired when a hardware PitchBend message is received (`pitchBendNormalized` in `[-1.0, 1.0]`) (`M12.3`).
  void Function(double pitchBendNormalized, int channel)? onPitchBend;

  /// Callback fired when hardware Sustain Pedal (CC64) state changes (`pressed: cc >= 64`).
  void Function(bool pressed, int channel)? onSustainPedal;

  /// Callback fired when hardware Mod Wheel (CC1) value changes (`normalized` in `[0.0, 1.0]`).
  void Function(double normalized, int channel)? onModWheel;

  /// Callback fired when an unbound Control Change message is received.
  void Function(int ccNumber, double normalized, int channel)? onControlChange;

  /// Toggles MIDI Learn mode on or off.
  void toggleLearnMode([bool? active]) {
    _isLearnModeActive = active ?? !_isLearnModeActive;
    if (!_isLearnModeActive) {
      _selectedTarget = null;
    }
    notifyListeners();
  }

  /// Sets MIDI Learn mode explicitly.
  void setLearnMode(bool active) {
    if (_isLearnModeActive != active) {
      _isLearnModeActive = active;
      if (!_isLearnModeActive) {
        _selectedTarget = null;
      }
      notifyListeners();
    }
  }

  /// Attached preferences store for bidirectional MIDI CC learn persistence (M6.2).
  StudioPreferencesStore? get preferencesStore => _preferencesStore;

  /// Attaches a [StudioPreferencesStore] to sync learned CC bindings bidirectionally (M6.2).
  void attachPreferencesStore(StudioPreferencesStore store) {
    if (_preferencesStore == store) return;
    _preferencesStore?.removeListener(_onPreferencesStoreChanged);
    _preferencesStore = store;
    _loadBindingsFromPreferences();
    _preferencesStore?.addListener(_onPreferencesStoreChanged);
  }

  /// Detaches the current [StudioPreferencesStore].
  void detachPreferencesStore([StudioPreferencesStore? store]) {
    if (store == null || _preferencesStore == store) {
      _preferencesStore?.removeListener(_onPreferencesStoreChanged);
      _preferencesStore = null;
    }
  }

  void _onPreferencesStoreChanged() {
    _loadBindingsFromPreferences();
  }

  void _loadBindingsFromPreferences() {
    final table = _preferencesStore?.deviceConfig.midiCcLearnTable;
    if (table == null) return;
    bool matches = _bindings.length == table.length;
    if (matches) {
      for (final entry in table.entries) {
        final existing = getBindingForTarget(entry.key);
        if (existing == null || existing.cc != entry.value) {
          matches = false;
          break;
        }
      }
    }
    if (matches) return;

    _bindings.clear();
    for (final entry in table.entries) {
      final target = _targetsById[entry.key];
      final binding = MidiBinding(
        channel: 0,
        cc: entry.value,
        targetId: entry.key,
        targetLabel: target?.label ?? entry.key,
        minValue: target?.minValue ?? 0.0,
        maxValue: target?.maxValue ?? 1.0,
      );
      _bindings[binding.key] = binding;
    }
    notifyListeners();
  }

  void _saveBindingsToPreferences() {
    final store = _preferencesStore;
    if (store == null) return;
    final table = <String, int>{
      for (final binding in _bindings.values) binding.targetId: binding.cc,
    };
    if (mapEquals(store.deviceConfig.midiCcLearnTable, table)) return;
    store.updateDeviceConfig(
      store.deviceConfig.copyWith(midiCcLearnTable: table),
    );
  }

  /// Explicitly loads bindings from a MIDI CC learn table (M6.2).
  void loadFromTable(Map<String, int> table) {
    _bindings.clear();
    for (final entry in table.entries) {
      final target = _targetsById[entry.key];
      final binding = MidiBinding(
        channel: 0,
        cc: entry.value,
        targetId: entry.key,
        targetLabel: target?.label ?? entry.key,
        minValue: target?.minValue ?? 0.0,
        maxValue: target?.maxValue ?? 1.0,
      );
      _bindings[binding.key] = binding;
    }
    _saveBindingsToPreferences();
    notifyListeners();
  }

  /// Registers an available parameter target in the manager.
  void registerTarget(MidiLearnTarget target) {
    _targetsById[target.id] = target;
    final existing = getBindingForTarget(target.id);
    if (existing != null &&
        (existing.targetLabel != target.label ||
            existing.minValue != target.minValue ||
            existing.maxValue != target.maxValue)) {
      final updated = MidiBinding(
        channel: existing.channel,
        cc: existing.cc,
        targetId: target.id,
        targetLabel: target.label,
        minValue: target.minValue,
        maxValue: target.maxValue,
      );
      _bindings[updated.key] = updated;
    }
  }

  /// Unregisters a parameter target when its widget disposes, only if [expectedTarget]
  /// (when supplied) still matches the active registration for [targetId].
  void unregisterTarget(String targetId, {MidiLearnTarget? expectedTarget}) {
    final current = _targetsById[targetId];
    if (current == null) return;
    if (expectedTarget != null && !identical(current, expectedTarget)) return;
    _targetsById.remove(targetId);
    if (_selectedTarget != null && _selectedTarget!.id == targetId) {
      _selectedTarget = null;
    }
  }

  /// Selects a parameter target as the active learn target.
  ///
  /// The next received MIDI CC message will bind to this target.
  void selectTarget(MidiLearnTarget target) {
    registerTarget(target);
    _selectedTarget = target;
    notifyListeners();
  }

  /// Deselects any pending learn target.
  void clearSelectedTarget() {
    if (_selectedTarget != null) {
      _selectedTarget = null;
      notifyListeners();
    }
  }

  /// Finds an existing binding for a specific target ID, if any.
  MidiBinding? getBindingForTarget(String targetId) {
    for (final binding in _bindings.values) {
      if (binding.targetId == targetId) {
        return binding;
      }
    }
    return null;
  }

  /// Finds an existing binding for a given MIDI channel and CC number.
  MidiBinding? getBindingForCc(int channel, int cc) {
    return _bindings[MidiBindingKey(channel: channel, cc: cc)] ??
        _bindings[MidiBindingKey(channel: 0, cc: cc)];
  }

  /// Binds a parameter target to a CC mapping directly.
  void bindManually({
    int channel = 0,
    required int cc,
    required MidiLearnTarget target,
  }) {
    registerTarget(target);
    _bindings.removeWhere((_, MidiBinding b) => b.targetId == target.id);
    final binding = MidiBinding(
      channel: channel,
      cc: cc,
      targetId: target.id,
      targetLabel: target.label,
      minValue: target.minValue,
      maxValue: target.maxValue,
    );
    _bindings[binding.key] = binding;
    _saveBindingsToPreferences();
    notifyListeners();
  }

  /// Removes any binding for the given channel and CC number.
  bool unbind(int channel, int cc) {
    final removed =
        _bindings.remove(MidiBindingKey(channel: channel, cc: cc)) != null ||
        _bindings.remove(MidiBindingKey(channel: 0, cc: cc)) != null;
    if (removed) {
      _saveBindingsToPreferences();
      notifyListeners();
    }
    return removed;
  }

  /// Removes all bindings for a given parameter target ID.
  void unbindTarget(String targetId) {
    final prevCount = _bindings.length;
    _bindings.removeWhere((key, b) => b.targetId == targetId);
    if (_bindings.length != prevCount) {
      _saveBindingsToPreferences();
      notifyListeners();
    }
  }

  /// Clears all stored MIDI CC bindings.
  void clearAllBindings() {
    if (_bindings.isNotEmpty) {
      _bindings.clear();
      _saveBindingsToPreferences();
      notifyListeners();
    }
  }

  static int _valueToCc7Bit(double value, double min, double max) {
    final span = (max - min).abs() > 1e-6 ? (max - min) : 1.0;
    final norm = ((value - min) / span).clamp(0.0, 1.0);
    return (norm * 127.0).round().clamp(0, 127);
  }

  int _bindingValueToCc7Bit(MidiBinding b, double value) {
    final target = _targetsById[b.targetId];
    if (target != null && target.valueToNormalizedMapper != null) {
      return (target.normalizeValue(value) * 127.0).round().clamp(0, 127);
    }
    return _valueToCc7Bit(value, b.minValue, b.maxValue);
  }

  /// Sends 7-bit MIDI CC controller feedback for [targetId] if bound.
  bool sendFeedbackForTarget(String targetId, double currentValue) {
    final needle = targetId.toLowerCase();
    bool sent = false;
    final nowMs = DateTime.now().millisecondsSinceEpoch;
    for (final b in _bindings.values) {
      if (b.targetId.toLowerCase() == needle) {
        final ccVal7 = _bindingValueToCc7Bit(b, currentValue);
        _hardwareService.sendMessage(
          MidiMessage(
            type: MidiMessageType.controlChange,
            channel: b.channel > 0 ? b.channel : 1,
            data1: b.cc & 0x7F,
            data2: ccVal7,
            timestampMs: nowMs,
            sourceDevice: 'StudioControllerFeedback',
          ),
        );
        sent = true;
      }
    }
    return sent;
  }

  /// Sends 7-bit MIDI CC controller feedback for [nodeName].[paramName] across matching bindings.
  int sendFeedbackForParam(
    String nodeName,
    String paramName,
    double currentValue,
  ) {
    final nodeLower = nodeName.trim().toLowerCase();
    final paramLower = paramName.trim().toLowerCase();
    final isVol =
        paramLower == 'gain_db' ||
        paramLower == 'volume_db' ||
        paramLower == 'volume';
    final isBpm = paramLower == 'bpm' || paramLower == 'tempo';
    final isCutoff =
        paramLower == 'cutoff' ||
        paramLower == 'filter_cutoff' ||
        paramLower == 'lpf.cutoff';
    final candidates = <String>{
      '$nodeLower.$paramLower',
      '${nodeLower}_$paramLower',
      '$nodeLower:$paramLower',
      'track:$nodeLower:$paramLower',
      paramLower,
      if (isVol) ...<String>{
        '$nodeLower.volume',
        '$nodeLower.gain_db',
        '$nodeLower.volume_db',
        '${nodeLower}_volume',
        '$nodeLower:volume',
        '$nodeLower:gain_db',
        '$nodeLower:volume_db',
        'track:$nodeLower:volume',
        'track:$nodeLower:gain_db',
        'track:$nodeLower:volume_db',
        'fader:$nodeLower',
        if (nodeLower == 'master') 'master:volume',
      },
      if (isBpm) ...<String>{
        'transport:bpm',
        'transport:$paramLower',
        'master:bpm',
      },
      if (isCutoff) ...<String>{
        'master:filter_cutoff',
        '$nodeLower:cutoff',
        '$nodeLower:filter_cutoff',
        'track:$nodeLower:cutoff',
      },
    };
    int count = 0;
    final nowMs = DateTime.now().millisecondsSinceEpoch;
    for (final b in _bindings.values) {
      if (candidates.contains(b.targetId.toLowerCase())) {
        final ccVal7 = _bindingValueToCc7Bit(b, currentValue);
        _hardwareService.sendMessage(
          MidiMessage(
            type: MidiMessageType.controlChange,
            channel: b.channel > 0 ? b.channel : 1,
            data1: b.cc & 0x7F,
            data2: ccVal7,
            timestampMs: nowMs,
            sourceDevice: 'StudioControllerFeedback',
          ),
        );
        count++;
      }
    }
    return count;
  }

  /// Processes an incoming MIDI message.
  ///
  /// Routes NoteOn, NoteOff, and PitchBend messages to their respective callbacks.
  /// If MIDI Learn mode is active and a target is selected, binds the incoming CC.
  /// Otherwise, if the CC is bound to a target, updates that parameter's value.
  void handleMidiMessage(MidiMessage message) {
    if (message.isNoteOn) {
      if (message.sourceDevice != 'MusicalTypingKeyboard') {
        final ts =
            message.timestampMs > 0
                ? message.timestampMs
                : DateTime.now().millisecondsSinceEpoch;
        _activeNoteOnTimestampsMs[message.noteNumber] = ts;
        onTimedNoteOn?.call(
          message.noteNumber,
          message.velocity,
          message.channel,
          ts,
        );
        onNoteOn?.call(message.noteNumber, message.velocity, message.channel);
        notifyListeners();
      }
      return;
    }
    if (message.isNoteOff) {
      if (message.sourceDevice != 'MusicalTypingKeyboard') {
        final ts =
            message.timestampMs > 0
                ? message.timestampMs
                : DateTime.now().millisecondsSinceEpoch;
        final started = _activeNoteOnTimestampsMs.remove(message.noteNumber);
        final heldMs = started != null ? (ts - started).clamp(1, 30000) : 125;
        onTimedNoteOff?.call(message.noteNumber, message.channel, ts, heldMs);
        onNoteOff?.call(message.noteNumber, message.channel);
        notifyListeners();
      }
      return;
    }
    if (message.isPitchBend) {
      onPitchBend?.call(message.pitchBendNormalized, message.channel);
      notifyListeners();
      return;
    }
    if (!message.isControlChange) return;

    final channel = message.channel;
    final cc = message.ccNumber;
    final normValue = message.ccValueNormalized;

    // Learn Mode: bind CC to selected target
    if (_isLearnModeActive && _selectedTarget != null) {
      final target = _selectedTarget!;
      _bindings.removeWhere((_, MidiBinding b) => b.targetId == target.id);
      final binding = MidiBinding(
        channel: channel,
        cc: cc,
        targetId: target.id,
        targetLabel: target.label,
        minValue: target.minValue,
        maxValue: target.maxValue,
      );

      _bindings[MidiBindingKey(channel: channel, cc: cc)] = binding;
      _selectedTarget = null;
      _saveBindingsToPreferences();

      // Apply initial CC value to parameter
      target.applyNormalized(normValue);
      final newValue = target.currentValue;

      onBindingCreated?.call(binding, target);
      onParameterUpdated?.call(binding, newValue);
      notifyListeners();
      return;
    }

    // Normal Playback: route CC to bound parameter, or standard CC64 / CC1 / unbound CC callbacks
    final binding = getBindingForCc(channel, cc);
    if (binding != null) {
      final target = _targetsById[binding.targetId];
      if (target != null) {
        target.applyNormalized(normValue);
        final newValue = target.currentValue;
        onParameterUpdated?.call(binding, newValue);
        notifyListeners();
        return;
      }
    }
    if (cc == 64) {
      onSustainPedal?.call(normValue >= 0.5, channel);
      notifyListeners();
      return;
    }
    if (cc == 1) {
      onModWheel?.call(normValue, channel);
      notifyListeners();
      return;
    }
    if (onControlChange != null) {
      onControlChange!.call(cc, normValue, channel);
      notifyListeners();
    }
  }

  @override
  void dispose() {
    _preferencesStore?.removeListener(_onPreferencesStoreChanged);
    _midiSub?.cancel();
    super.dispose();
  }
}
