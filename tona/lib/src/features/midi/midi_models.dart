import 'dart:math' as math;

import 'package:flutter/foundation.dart';

/// Supported types of MIDI channel and system messages.
enum MidiMessageType {
  noteOff,
  noteOn,
  polyAftertouch,
  controlChange,
  programChange,
  channelAftertouch,
  pitchBend,
  clock,
  start,
  continuePlayback,
  stop,
  systemExclusive,
  unknown,
}

/// Supported hardware / software MIDI driver backends.
enum MidiDeviceType { webMidi, midirNative, virtual }

/// Immutable representation of a standardized MIDI message.
@immutable
class MidiMessage {
  const MidiMessage({
    required this.type,
    this.channel = 1,
    this.data1 = 0,
    this.data2 = 0,
    int? timestampMs,
    this.sourceDevice,
    this.rawBytes = const <int>[],
  }) : timestampMs = timestampMs ?? 0;

  final MidiMessageType type;

  /// 1-indexed MIDI channel (1..16). System realtime/common messages use channel 0.
  final int channel;

  /// Data byte 1: Note number (0..127) or CC number (0..127) or program number.
  final int data1;

  /// Data byte 2: Note velocity (0..127) or CC value (0..127) or pitch bend MSB.
  final int data2;

  final int timestampMs;
  final String? sourceDevice;
  final List<int> rawBytes;

  int get status {
    switch (type) {
      case MidiMessageType.noteOff:
        return 0x80 | ((channel - 1) & 0x0F);
      case MidiMessageType.noteOn:
        return 0x90 | ((channel - 1) & 0x0F);
      case MidiMessageType.polyAftertouch:
        return 0xA0 | ((channel - 1) & 0x0F);
      case MidiMessageType.controlChange:
        return 0xB0 | ((channel - 1) & 0x0F);
      case MidiMessageType.programChange:
        return 0xC0 | ((channel - 1) & 0x0F);
      case MidiMessageType.channelAftertouch:
        return 0xD0 | ((channel - 1) & 0x0F);
      case MidiMessageType.pitchBend:
        return 0xE0 | ((channel - 1) & 0x0F);
      case MidiMessageType.clock:
        return 0xF8;
      case MidiMessageType.start:
        return 0xFA;
      case MidiMessageType.continuePlayback:
        return 0xFB;
      case MidiMessageType.stop:
        return 0xFC;
      case MidiMessageType.systemExclusive:
        return rawBytes.isNotEmpty ? rawBytes.first : 0xF0;
      default:
        return 0;
    }
  }

  /// Serializes this [MidiMessage] into its canonical MIDI 1.0 wire byte sequence.
  List<int> toBytes() {
    if (rawBytes.isNotEmpty) {
      return List<int>.unmodifiable(rawBytes);
    }
    if (status >= 0xF8) {
      return <int>[status];
    }
    if (type == MidiMessageType.programChange ||
        type == MidiMessageType.channelAftertouch) {
      return <int>[status, data1.clamp(0, 127)];
    }
    if (type == MidiMessageType.systemExclusive) {
      return const <int>[0xF0, 0xF7];
    }
    return <int>[status, data1.clamp(0, 127), data2.clamp(0, 127)];
  }

  bool get isNoteOn => type == MidiMessageType.noteOn && data2 > 0;

  bool get isNoteOff =>
      type == MidiMessageType.noteOff ||
      (type == MidiMessageType.noteOn && data2 == 0);

  bool get isControlChange => type == MidiMessageType.controlChange;

  bool get isPitchBend => type == MidiMessageType.pitchBend;

  int get noteNumber => data1.clamp(0, 127);

  int get velocityInt => data2.clamp(0, 127);

  double get velocity => (velocityInt / 127.0).clamp(0.0, 1.0);

  int get ccNumber => data1.clamp(0, 127);

  int get ccValueInt => data2.clamp(0, 127);

  double get ccValueNormalized => (ccValueInt / 127.0).clamp(0.0, 1.0);

  /// 14-bit pitch bend value normalized to [-1.0, 1.0], centered at 0.0 (8192).
  double get pitchBendNormalized {
    if (!isPitchBend) return 0.0;
    final raw14 = (data2 << 7) | data1;
    return ((raw14 - 8192) / 8192.0).clamp(-1.0, 1.0);
  }

  String get noteName => MidiNote.midiToNoteName(noteNumber);

  double get frequencyHz => MidiNote.midiToFrequency(noteNumber);

  static int parseNoteName(String name) => MidiNote.noteNameToMidi(name);

  factory MidiMessage.noteOn({
    int channel = 1,
    required int note,
    double velocity = 0.85,
    int? velocityInt,
    int? timestampMs,
    String? sourceDevice,
  }) {
    final vInt = velocityInt ?? (velocity.clamp(0.0, 1.0) * 127.0).round();
    final clampedNote = note.clamp(0, 127);
    final status = 0x90 | ((channel - 1).clamp(0, 15));
    return MidiMessage(
      type: MidiMessageType.noteOn,
      channel: channel.clamp(1, 16),
      data1: clampedNote,
      data2: vInt.clamp(0, 127),
      timestampMs: timestampMs,
      sourceDevice: sourceDevice,
      rawBytes: <int>[status, clampedNote, vInt.clamp(0, 127)],
    );
  }

  factory MidiMessage.noteOff({
    int channel = 1,
    required int note,
    double velocity = 0.0,
    int? velocityInt,
    int? timestampMs,
    String? sourceDevice,
  }) {
    final vInt = velocityInt ?? (velocity.clamp(0.0, 1.0) * 127.0).round();
    final clampedNote = note.clamp(0, 127);
    final status = 0x80 | ((channel - 1).clamp(0, 15));
    return MidiMessage(
      type: MidiMessageType.noteOff,
      channel: channel.clamp(1, 16),
      data1: clampedNote,
      data2: vInt.clamp(0, 127),
      timestampMs: timestampMs,
      sourceDevice: sourceDevice,
      rawBytes: <int>[status, clampedNote, vInt.clamp(0, 127)],
    );
  }

  factory MidiMessage.controlChange({
    int channel = 1,
    required int controller,
    int? value,
    double? normalizedValue,
    int? timestampMs,
    String? sourceDevice,
  }) {
    final vInt =
        value ?? ((normalizedValue ?? 0.0).clamp(0.0, 1.0) * 127.0).round();
    final cInt = controller.clamp(0, 127);
    final status = 0xB0 | ((channel - 1).clamp(0, 15));
    return MidiMessage(
      type: MidiMessageType.controlChange,
      channel: channel.clamp(1, 16),
      data1: cInt,
      data2: vInt.clamp(0, 127),
      timestampMs: timestampMs,
      sourceDevice: sourceDevice,
      rawBytes: <int>[status, cInt, vInt.clamp(0, 127)],
    );
  }

  factory MidiMessage.pitchBend({
    int channel = 1,
    required double normalizedValue,
    int? timestampMs,
    String? sourceDevice,
  }) {
    final raw14 = (8192 + normalizedValue.clamp(-1.0, 1.0) * 8191)
        .round()
        .clamp(0, 16383);
    final lsb = raw14 & 0x7F;
    final msb = (raw14 >> 7) & 0x7F;
    final status = 0xE0 | ((channel - 1).clamp(0, 15));
    return MidiMessage(
      type: MidiMessageType.pitchBend,
      channel: channel.clamp(1, 16),
      data1: lsb,
      data2: msb,
      timestampMs: timestampMs,
      sourceDevice: sourceDevice,
      rawBytes: <int>[status, lsb, msb],
    );
  }

  factory MidiMessage.fromBytes(
    List<int> bytes, {
    int? timestampMs,
    String? sourceDevice,
  }) {
    final frozenBytes = List<int>.unmodifiable(bytes);
    if (frozenBytes.isEmpty) {
      return MidiMessage(
        type: MidiMessageType.unknown,
        timestampMs: timestampMs,
        sourceDevice: sourceDevice,
        rawBytes: frozenBytes,
      );
    }

    final status = frozenBytes[0];
    final typeNibble = status & 0xF0;
    final channel = (status & 0x0F) + 1;
    final d1 = frozenBytes.length > 1 ? frozenBytes[1] : 0;
    final d2 = frozenBytes.length > 2 ? frozenBytes[2] : 0;

    switch (typeNibble) {
      case 0x80:
        return MidiMessage(
          type: MidiMessageType.noteOff,
          channel: channel,
          data1: d1,
          data2: d2,
          timestampMs: timestampMs,
          sourceDevice: sourceDevice,
          rawBytes: frozenBytes,
        );
      case 0x90:
        return MidiMessage(
          type: d2 == 0 ? MidiMessageType.noteOff : MidiMessageType.noteOn,
          channel: channel,
          data1: d1,
          data2: d2,
          timestampMs: timestampMs,
          sourceDevice: sourceDevice,
          rawBytes: frozenBytes,
        );
      case 0xA0:
        return MidiMessage(
          type: MidiMessageType.polyAftertouch,
          channel: channel,
          data1: d1,
          data2: d2,
          timestampMs: timestampMs,
          sourceDevice: sourceDevice,
          rawBytes: frozenBytes,
        );
      case 0xB0:
        return MidiMessage(
          type: MidiMessageType.controlChange,
          channel: channel,
          data1: d1,
          data2: d2,
          timestampMs: timestampMs,
          sourceDevice: sourceDevice,
          rawBytes: frozenBytes,
        );
      case 0xC0:
        return MidiMessage(
          type: MidiMessageType.programChange,
          channel: channel,
          data1: d1,
          data2: 0,
          timestampMs: timestampMs,
          sourceDevice: sourceDevice,
          rawBytes: frozenBytes,
        );
      case 0xD0:
        return MidiMessage(
          type: MidiMessageType.channelAftertouch,
          channel: channel,
          data1: d1,
          data2: 0,
          timestampMs: timestampMs,
          sourceDevice: sourceDevice,
          rawBytes: frozenBytes,
        );
      case 0xE0:
        return MidiMessage(
          type: MidiMessageType.pitchBend,
          channel: channel,
          data1: d1,
          data2: d2,
          timestampMs: timestampMs,
          sourceDevice: sourceDevice,
          rawBytes: frozenBytes,
        );
      case 0xF0:
        if (status == 0xF8) {
          return MidiMessage(
            type: MidiMessageType.clock,
            channel: 0,
            timestampMs: timestampMs,
            sourceDevice: sourceDevice,
            rawBytes: frozenBytes,
          );
        } else if (status == 0xFA) {
          return MidiMessage(
            type: MidiMessageType.start,
            channel: 0,
            timestampMs: timestampMs,
            sourceDevice: sourceDevice,
            rawBytes: frozenBytes,
          );
        } else if (status == 0xFB) {
          return MidiMessage(
            type: MidiMessageType.continuePlayback,
            channel: 0,
            timestampMs: timestampMs,
            sourceDevice: sourceDevice,
            rawBytes: frozenBytes,
          );
        } else if (status == 0xFC) {
          return MidiMessage(
            type: MidiMessageType.stop,
            channel: 0,
            timestampMs: timestampMs,
            sourceDevice: sourceDevice,
            rawBytes: frozenBytes,
          );
        }
        return MidiMessage(
          type: MidiMessageType.systemExclusive,
          channel: 0,
          data1: d1,
          data2: d2,
          timestampMs: timestampMs,
          sourceDevice: sourceDevice,
          rawBytes: frozenBytes,
        );
      default:
        return MidiMessage(
          type: MidiMessageType.unknown,
          channel: channel,
          data1: d1,
          data2: d2,
          timestampMs: timestampMs,
          sourceDevice: sourceDevice,
          rawBytes: frozenBytes,
        );
    }
  }

  @override
  String toString() =>
      'MidiMessage($type, ch:$channel, d1:$data1, d2:$data2, dev:$sourceDevice)';
}

/// Pitch, note name, and frequency calculation utilities for MIDI notes.
class MidiNote {
  const MidiNote({
    required this.noteNumber,
    required this.name,
    required this.frequencyHz,
  });

  final int noteNumber;
  final String name;
  final double frequencyHz;

  static const List<String> sharpNoteNames = <String>[
    'C',
    'C#',
    'D',
    'D#',
    'E',
    'F',
    'F#',
    'G',
    'G#',
    'A',
    'A#',
    'B',
  ];

  static const List<String> flatNoteNames = <String>[
    'C',
    'Db',
    'D',
    'Eb',
    'E',
    'F',
    'Gb',
    'G',
    'Ab',
    'A',
    'Bb',
    'B',
  ];

  /// Converts a MIDI note number (0..127) to an English note name like 'C4' or 'F#4'.
  static String midiToNoteName(int noteNumber, {bool sharp = true}) {
    final clamped = noteNumber.clamp(0, 127);
    final noteIndex = clamped % 12;
    final octave = (clamped ~/ 12) - 1;
    final nameList = sharp ? sharpNoteNames : flatNoteNames;
    return '${nameList[noteIndex]}$octave';
  }

  /// Converts standard or Tona note name like 'C4', 'A4', 'Bb3', 'F#5', 'Cs4', 'Fs3' to MIDI note number (0..127).
  static int noteNameToMidi(String name) {
    final trimmed = name.trim();
    if (trimmed.length < 2) return 60;

    final c0 = trimmed.codeUnitAt(0);
    final upper = (c0 >= 0x61 && c0 <= 0x67) ? (c0 - 32) : c0;
    if (upper < 0x41 || upper > 0x47) return 60;

    int idx = 1;
    String acc = '';
    final c1 = trimmed.codeUnitAt(1);
    if (c1 == 0x23 ||
        c1 == 0x62 ||
        c1 == 0x73 ||
        c1 == 0x53 ||
        c1 == 0x266F ||
        c1 == 0x266D) {
      acc = String.fromCharCode(c1);
      idx = 2;
    }
    if (idx >= trimmed.length) return 60;
    int dStart = idx;
    if (trimmed.codeUnitAt(dStart) == 0x2D) {
      dStart++;
    }
    if (dStart >= trimmed.length) return 60;
    for (int i = dStart; i < trimmed.length; i++) {
      final d = trimmed.codeUnitAt(i);
      if (d < 0x30 || d > 0x39) return 60;
    }

    final letter = String.fromCharCode(upper);
    final octave = int.tryParse(trimmed.substring(idx)) ?? 4;

    int semitone;
    switch (letter) {
      case 'C':
        semitone = 0;
        break;
      case 'D':
        semitone = 2;
        break;
      case 'E':
        semitone = 4;
        break;
      case 'F':
        semitone = 5;
        break;
      case 'G':
        semitone = 7;
        break;
      case 'A':
        semitone = 9;
        break;
      case 'B':
        semitone = 11;
        break;
      default:
        semitone = 0;
    }

    if (acc == '#' || acc == 's' || acc == 'S' || acc == '♯') {
      semitone += 1;
    } else if (acc == 'b' || acc == '♭') {
      semitone -= 1;
    }

    final midi = (octave + 1) * 12 + semitone;
    return midi.clamp(0, 127);
  }

  /// Converts MIDI note number (e.g. 69 = A440) to frequency in Hertz.
  static double midiToFrequency(int noteNumber) {
    return 440.0 * math.pow(2.0, (noteNumber - 69) / 12.0);
  }
}

/// Represents a connected MIDI input or output device endpoint.
@immutable
class MidiDevice {
  const MidiDevice({
    required this.id,
    required this.name,
    this.manufacturer = 'Generic',
    this.isInput = true,
    this.isOutput = false,
    this.isConnected = true,
    this.type = MidiDeviceType.virtual,
  });

  final String id;
  final String name;
  final String manufacturer;
  final bool isInput;
  final bool isOutput;
  final bool isConnected;
  final MidiDeviceType type;

  MidiDevice copyWith({
    String? id,
    String? name,
    String? manufacturer,
    bool? isInput,
    bool? isOutput,
    bool? isConnected,
    MidiDeviceType? type,
  }) {
    return MidiDevice(
      id: id ?? this.id,
      name: name ?? this.name,
      manufacturer: manufacturer ?? this.manufacturer,
      isInput: isInput ?? this.isInput,
      isOutput: isOutput ?? this.isOutput,
      isConnected: isConnected ?? this.isConnected,
      type: type ?? this.type,
    );
  }

  @override
  bool operator ==(Object other) =>
      identical(this, other) ||
      other is MidiDevice && runtimeType == other.runtimeType && id == other.id;

  @override
  int get hashCode => id.hashCode;

  @override
  String toString() => 'MidiDevice($name [$id], input:$isInput, type:$type)';
}

/// Key identifying a hardware MIDI CC binding: (channel, ccNumber).
/// Channel 0 signifies "Omni" / any incoming channel.
@immutable
class MidiBindingKey {
  const MidiBindingKey({this.channel = 0, required this.cc});

  final int channel;
  final int cc;

  @override
  bool operator ==(Object other) =>
      identical(this, other) ||
      other is MidiBindingKey &&
          runtimeType == other.runtimeType &&
          channel == other.channel &&
          cc == other.cc;

  @override
  int get hashCode => Object.hash(channel, cc);

  @override
  String toString() => 'MidiBindingKey(ch:$channel, cc:$cc)';
}

/// Target parameter descriptor bindable via MIDI Learn.
class MidiLearnTarget {
  MidiLearnTarget({
    required this.id,
    required this.label,
    this.category = 'Parameter',
    this.minValue = 0.0,
    this.maxValue = 1.0,
    this.defaultValue = 0.5,
    required this.onValueChanged,
    this.currentValueGetter,
    this.normalizedToValueMapper,
    this.valueToNormalizedMapper,
  });

  final String id;
  final String label;
  final String category;
  final double minValue;
  final double maxValue;
  final double defaultValue;
  final void Function(double value) onValueChanged;
  final double Function()? currentValueGetter;
  final double Function(double normalized0to1)? normalizedToValueMapper;
  final double Function(double value)? valueToNormalizedMapper;

  double get currentValue =>
      currentValueGetter != null ? currentValueGetter!() : defaultValue;

  void applyNormalized(double normalized0to1) {
    final clampedNorm = normalized0to1.clamp(0.0, 1.0);
    final mapped =
        normalizedToValueMapper != null
            ? normalizedToValueMapper!(clampedNorm).clamp(minValue, maxValue)
            : minValue + clampedNorm * (maxValue - minValue);
    onValueChanged(mapped);
  }

  double normalizeValue(double value) {
    if (valueToNormalizedMapper != null) {
      return valueToNormalizedMapper!(value).clamp(0.0, 1.0);
    }
    final span =
        (maxValue - minValue).abs() > 1e-6 ? (maxValue - minValue) : 1.0;
    return ((value - minValue) / span).clamp(0.0, 1.0);
  }

  void applyRawCc(int ccValue0to127) {
    applyNormalized(ccValue0to127.clamp(0, 127) / 127.0);
  }
}

/// Persistent record of a bound MIDI CC mapping to a target parameter.
@immutable
class MidiBinding {
  const MidiBinding({
    required this.channel,
    required this.cc,
    required this.targetId,
    required this.targetLabel,
    this.minValue = 0.0,
    this.maxValue = 1.0,
  });

  final int channel;
  final int cc;
  final String targetId;
  final String targetLabel;
  final double minValue;
  final double maxValue;

  MidiBindingKey get key => MidiBindingKey(channel: channel, cc: cc);

  Map<String, dynamic> toJson() => <String, dynamic>{
    'channel': channel,
    'cc': cc,
    'target_id': targetId,
    'target_label': targetLabel,
    'min_value': minValue,
    'max_value': maxValue,
  };

  factory MidiBinding.fromJson(Map<String, dynamic> json) {
    return MidiBinding(
      channel: (json['channel'] as num?)?.toInt() ?? 0,
      cc: (json['cc'] as num?)?.toInt() ?? 0,
      targetId: (json['target_id'] as String?) ?? '',
      targetLabel: (json['target_label'] as String?) ?? '',
      minValue: (json['min_value'] as num?)?.toDouble() ?? 0.0,
      maxValue: (json['max_value'] as num?)?.toDouble() ?? 1.0,
    );
  }
}
