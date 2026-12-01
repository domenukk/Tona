import 'dart:convert';

import 'package:flutter/foundation.dart';

/// Maximum 1-based physical input channels supported per audio interface (`M40.6`).
const int kMaxAudioInputChannels = 64;

/// Supported interface channel count presets offered in Audio Engine settings.
const List<int> kStandardInterfaceInputCounts = <int>[2, 4, 8, 16];

/// Strongly-typed physical hardware audio input route (`Stereo 1/2`, `3/4`, ..., `Mono 1..N`).
@immutable
sealed class AudioInputRoute {
  const AudioInputRoute();

  /// Canonical default stereo route (`Stereo 1/2`).
  static const AudioInputRoute defaultStereo = StereoAudioInputRoute(1, 2);

  /// Human-readable UI selector title (`"Stereo 1/2"`, `"Stereo 3/4"`, `"Mono 2"`).
  String get displayLabel;

  /// Compact canonical spec (`"1/2"`, `"3/4"`, `"1"`, `"2"`).
  String get shortSpec;

  /// Number of recorded audio channels (`1` for Mono, `2` for Stereo).
  int get channelCount;

  /// True when every referenced 1-based physical channel fits within [hardwareChannels].
  bool fitsHardwareChannels(int hardwareChannels);

  /// Extracts planar stereo monitor blocks `(left, right)` from interleaved multi-channel PCM,
  /// silencing out-of-range channels without throwing or silently substituting channel 1.
  ({Float32List left, Float32List right, bool channelAvailable})
  extractStereoBus({
    required List<double> interleavedHardware,
    required int hardwareChannels,
  });

  /// Enumerates all canonical routes for an interface with [inputChannelCount] inputs:
  /// stereo pairs (`Stereo 1/2`, `Stereo 3/4`, ...) followed by `Mono 1..=N`.
  static List<AudioInputRoute> enumerateForInterface(int inputChannelCount) {
    final capped = inputChannelCount.clamp(0, kMaxAudioInputChannels);
    final pairCount = capped ~/ 2;
    final routes = <AudioInputRoute>[
      for (int p = 0; p < pairCount; p++)
        StereoAudioInputRoute(p * 2 + 1, p * 2 + 2),
      for (int ch = 1; ch <= capped; ch++) MonoAudioInputRoute(ch),
    ];
    return List<AudioInputRoute>.unmodifiable(routes);
  }

  /// Strictly parses canonical UI and `.tona` route strings (`"Stereo 3/4"`, `"3/4"`, `"Mono 2"`, `"2"`).
  ///
  /// Throws [FormatException] for empty, 0-based, out-of-bounds, duplicate, or malformed strings.
  static AudioInputRoute parse(String raw) {
    final trimmed = raw.trim();
    if (trimmed.isEmpty) {
      throw const FormatException('Audio input route must not be empty');
    }
    final lower = trimmed.toLowerCase();
    if (lower == 'stereo') {
      return defaultStereo;
    }
    if (lower.startsWith('[') && lower.endsWith(']')) {
      final parts = lower.substring(1, lower.length - 1).split(',');
      if (parts.length != 2) {
        throw FormatException('Invalid bracketed stereo input route: $raw');
      }
      final a = _parseChannel(parts[0], raw);
      final b = _parseChannel(parts[1], raw);
      return StereoAudioInputRoute.validated(a, b);
    }

    final explicitStereo = lower.startsWith('stereo ');
    final explicitMono = lower.startsWith('mono ');
    String body = lower;
    for (final prefix in const <String>[
      'stereo ',
      'mono ',
      'input ',
      'in ',
      'ch ',
    ]) {
      if (lower.startsWith(prefix)) {
        body = lower.substring(prefix.length).trim();
        break;
      }
    }
    if (body == lower &&
        body.length > 2 &&
        (body.startsWith('in') || body.startsWith('ch')) &&
        _isAsciiDigits(body.substring(2))) {
      body = body.substring(2);
    }

    int sepIdx = body.indexOf('/');
    if (sepIdx < 0) sepIdx = body.indexOf('+');
    if (sepIdx < 0) sepIdx = body.indexOf('-');
    if (sepIdx >= 0) {
      if (explicitMono) {
        throw FormatException('Mono input route cannot specify a pair: $raw');
      }
      final lhs = body.substring(0, sepIdx);
      final rhs = body.substring(sepIdx + 1);
      final first = _parseChannel(lhs, raw);
      final second = _parseChannel(rhs, raw);
      return StereoAudioInputRoute.validated(first, second);
    }
    if (explicitStereo) {
      throw FormatException('Stereo input route requires a channel pair: $raw');
    }
    return MonoAudioInputRoute.validated(_parseChannel(body, raw));
  }

  /// Parses [raw] into an [AudioInputRoute], returning `null` if malformed.
  static AudioInputRoute? tryParse(String raw) {
    try {
      return parse(raw);
    } on FormatException {
      return null;
    }
  }

  static bool _isAsciiDigits(String s) {
    if (s.isEmpty) return false;
    for (int i = 0; i < s.length; i++) {
      final cu = s.codeUnitAt(i);
      if (cu < 0x30 || cu > 0x39) return false;
    }
    return true;
  }

  static int _parseChannel(String token, String fullRaw) {
    final t = token.trim();
    if (!_isAsciiDigits(t)) {
      throw FormatException('Invalid audio input channel in "$fullRaw"');
    }
    final value = int.tryParse(t);
    if (value == null || value > kMaxAudioInputChannels) {
      throw FormatException(
        'Audio input channel in "$fullRaw" exceeds $kMaxAudioInputChannels',
      );
    }
    if (value <= 0) {
      throw const FormatException(
        'Audio input channels are 1-based; channel 0 is invalid',
      );
    }
    return value;
  }
}

/// Single 1-based physical audio input channel (`Mono 1..=64`).
@immutable
final class MonoAudioInputRoute extends AudioInputRoute {
  const MonoAudioInputRoute(this.channel)
    : assert(channel >= 1 && channel <= kMaxAudioInputChannels);

  factory MonoAudioInputRoute.validated(int channel) {
    if (channel < 1 || channel > kMaxAudioInputChannels) {
      throw FormatException(
        'Mono input channel $channel out of range 1..$kMaxAudioInputChannels',
      );
    }
    return MonoAudioInputRoute(channel);
  }

  /// 1-based physical channel index.
  final int channel;

  @override
  String get displayLabel => 'Mono $channel';

  @override
  String get shortSpec => '$channel';

  @override
  int get channelCount => 1;

  @override
  bool fitsHardwareChannels(int hardwareChannels) =>
      channel <= hardwareChannels;

  @override
  ({Float32List left, Float32List right, bool channelAvailable})
  extractStereoBus({
    required List<double> interleavedHardware,
    required int hardwareChannels,
  }) {
    if (hardwareChannels <= 0) {
      return (
        left: Float32List(0),
        right: Float32List(0),
        channelAvailable: false,
      );
    }
    final frames = interleavedHardware.length ~/ hardwareChannels;
    final left = Float32List(frames);
    final right = Float32List(frames);
    final chIdx = channel - 1;
    if (chIdx >= hardwareChannels) {
      return (left: left, right: right, channelAvailable: false);
    }
    for (int f = 0; f < frames; f++) {
      final s = interleavedHardware[f * hardwareChannels + chIdx];
      left[f] = s;
      right[f] = s;
    }
    return (left: left, right: right, channelAvailable: true);
  }

  @override
  bool operator ==(Object other) =>
      identical(this, other) ||
      (other is MonoAudioInputRoute && other.channel == channel);

  @override
  int get hashCode => Object.hash('mono', channel);
}

/// Stereo pair of distinct 1-based physical audio input channels (`Stereo 1/2`, `3/4`, ...).
@immutable
final class StereoAudioInputRoute extends AudioInputRoute {
  const StereoAudioInputRoute(this.first, this.second)
    : assert(first >= 1 && first <= kMaxAudioInputChannels),
      assert(second >= 1 && second <= kMaxAudioInputChannels),
      assert(first != second);

  factory StereoAudioInputRoute.validated(int first, int second) {
    if (first < 1 ||
        first > kMaxAudioInputChannels ||
        second < 1 ||
        second > kMaxAudioInputChannels) {
      throw FormatException(
        'Stereo input channels $first/$second out of range 1..$kMaxAudioInputChannels',
      );
    }
    if (first == second) {
      throw FormatException(
        'Stereo input route requires distinct channels (got $first/$second)',
      );
    }
    return StereoAudioInputRoute(first, second);
  }

  /// 1-based physical channel routed to Left.
  final int first;

  /// 1-based physical channel routed to Right.
  final int second;

  @override
  String get displayLabel => 'Stereo $first/$second';

  @override
  String get shortSpec => '$first/$second';

  @override
  int get channelCount => 2;

  @override
  bool fitsHardwareChannels(int hardwareChannels) =>
      first <= hardwareChannels && second <= hardwareChannels;

  @override
  ({Float32List left, Float32List right, bool channelAvailable})
  extractStereoBus({
    required List<double> interleavedHardware,
    required int hardwareChannels,
  }) {
    if (hardwareChannels <= 0) {
      return (
        left: Float32List(0),
        right: Float32List(0),
        channelAvailable: false,
      );
    }
    final frames = interleavedHardware.length ~/ hardwareChannels;
    final left = Float32List(frames);
    final right = Float32List(frames);
    final leftIdx = first - 1;
    final rightIdx = second - 1;
    final leftOk = leftIdx < hardwareChannels;
    final rightOk = rightIdx < hardwareChannels;
    for (int f = 0; f < frames; f++) {
      final base = f * hardwareChannels;
      left[f] = leftOk ? interleavedHardware[base + leftIdx] : 0.0;
      right[f] = rightOk ? interleavedHardware[base + rightIdx] : 0.0;
    }
    return (left: left, right: right, channelAvailable: leftOk && rightOk);
  }

  @override
  bool operator ==(Object other) =>
      identical(this, other) ||
      (other is StereoAudioInputRoute &&
          other.first == first &&
          other.second == second);

  @override
  int get hashCode => Object.hash('stereo', first, second);
}

/// Validated metadata for a browser `WebAssembly.Instance` custom audio DSP plug-in (`M40.6`).
@immutable
class WasmDspPluginDescriptor {
  const WasmDspPluginDescriptor({
    required this.id,
    required this.name,
    required this.byteLength,
    this.hasInit = false,
    this.hasReset = false,
    this.hasSetParam = false,
    this.hasCustomAlloc = false,
    this.bypassed = false,
  });

  final String id;
  final String name;
  final int byteLength;
  final bool hasInit;
  final bool hasReset;
  final bool hasSetParam;
  final bool hasCustomAlloc;
  final bool bypassed;

  WasmDspPluginDescriptor copyWith({bool? bypassed}) => WasmDspPluginDescriptor(
    id: id,
    name: name,
    byteLength: byteLength,
    hasInit: hasInit,
    hasReset: hasReset,
    hasSetParam: hasSetParam,
    hasCustomAlloc: hasCustomAlloc,
    bypassed: bypassed ?? this.bypassed,
  );

  Map<String, dynamic> toJson() => <String, dynamic>{
    'id': id,
    'name': name,
    'byte_length': byteLength,
    'has_init': hasInit,
    'has_reset': hasReset,
    'has_set_param': hasSetParam,
    'has_custom_alloc': hasCustomAlloc,
    'bypassed': bypassed,
  };

  factory WasmDspPluginDescriptor.fromJson(Map<String, dynamic> json) =>
      WasmDspPluginDescriptor(
        id: (json['id'] as String?)?.trim() ?? 'wasm_plugin',
        name: (json['name'] as String?)?.trim() ?? 'WASM Plug-In',
        byteLength: (json['byte_length'] as num?)?.toInt() ?? 0,
        hasInit: json['has_init'] as bool? ?? false,
        hasReset: json['has_reset'] as bool? ?? false,
        hasSetParam: json['has_set_param'] as bool? ?? false,
        hasCustomAlloc: json['has_custom_alloc'] as bool? ?? false,
        bypassed: json['bypassed'] as bool? ?? false,
      );
}

/// Pure binary WebAssembly section inspector verifying the `vibe.wasm.dsp.v1` AudioWorklet
/// plug-in ABI (`memory` + 5-argument `process`, zero external imports) prior to instantiation.
abstract final class WasmDspBinaryInspector {
  static const int maxPluginBytes = 16 * 1024 * 1024;
  static const int _i32ValType = 0x7F;

  static ({int value, int nextOffset})? _readUleb128(
    Uint8List bytes,
    int start,
    int limit,
  ) {
    int result = 0;
    int shift = 0;
    int offset = start;
    while (offset < limit && shift <= 28) {
      final byte = bytes[offset++];
      result |= (byte & 0x7F) << shift;
      if ((byte & 0x80) == 0) {
        return (value: result, nextOffset: offset);
      }
      shift += 7;
    }
    return null;
  }

  /// Validates [bytes] against the zero-allocation browser DSP plug-in ABI contract.
  static ({WasmDspPluginDescriptor? descriptor, String? error}) inspect(
    Uint8List bytes, {
    required String id,
    required String name,
  }) {
    if (bytes.length < 8) {
      return (
        descriptor: null,
        error: 'WebAssembly binary is too short (${bytes.length} bytes)',
      );
    }
    if (bytes.length > maxPluginBytes) {
      return (
        descriptor: null,
        error: 'WebAssembly binary exceeds 16 MiB limit',
      );
    }
    if (bytes[0] != 0x00 ||
        bytes[1] != 0x61 ||
        bytes[2] != 0x73 ||
        bytes[3] != 0x6D ||
        bytes[4] != 0x01 ||
        bytes[5] != 0x00 ||
        bytes[6] != 0x00 ||
        bytes[7] != 0x00) {
      return (descriptor: null, error: 'Invalid WebAssembly v1 binary header');
    }

    final funcParamSignatures = <List<int>>[];
    final funcTypeIndices = <int>[];
    bool exportsMemory = false;
    int? exportedProcessFuncIdx;
    bool hasInit = false;
    bool hasReset = false;
    bool hasSetParam = false;
    bool hasAlloc = false;

    int cursor = 8;
    while (cursor < bytes.length) {
      final sectionId = bytes[cursor++];
      final sizePair = _readUleb128(bytes, cursor, bytes.length);
      if (sizePair == null ||
          sizePair.nextOffset + sizePair.value > bytes.length) {
        return (
          descriptor: null,
          error: 'Truncated WebAssembly section $sectionId',
        );
      }
      final secStart = sizePair.nextOffset;
      final secEnd = secStart + sizePair.value;
      cursor = secEnd;

      if (sectionId == 1) {
        // Type section
        final count = _readUleb128(bytes, secStart, secEnd);
        if (count == null) {
          return (
            descriptor: null,
            error: 'Malformed WebAssembly type section',
          );
        }
        int p = count.nextOffset;
        for (int t = 0; t < count.value; t++) {
          if (p >= secEnd || bytes[p++] != 0x60) {
            return (descriptor: null, error: 'Unsupported non-function type');
          }
          final paramCount = _readUleb128(bytes, p, secEnd);
          if (paramCount == null ||
              paramCount.nextOffset + paramCount.value > secEnd) {
            return (descriptor: null, error: 'Malformed function parameters');
          }
          p = paramCount.nextOffset;
          funcParamSignatures.add(
            bytes.sublist(p, p + paramCount.value).toList(growable: false),
          );
          p += paramCount.value;
          final retCount = _readUleb128(bytes, p, secEnd);
          if (retCount == null ||
              retCount.nextOffset + retCount.value > secEnd) {
            return (descriptor: null, error: 'Malformed function results');
          }
          p = retCount.nextOffset + retCount.value;
        }
      } else if (sectionId == 2) {
        // Import section: plug-ins must be 100% self-contained.
        final count = _readUleb128(bytes, secStart, secEnd);
        if (count != null && count.value > 0) {
          return (
            descriptor: null,
            error:
                'Sandboxed audio plug-in must be self-contained (${count.value} external imports rejected)',
          );
        }
      } else if (sectionId == 3) {
        // Function section
        final count = _readUleb128(bytes, secStart, secEnd);
        if (count == null) {
          return (
            descriptor: null,
            error: 'Malformed WebAssembly function section',
          );
        }
        int p = count.nextOffset;
        for (int f = 0; f < count.value; f++) {
          final typeIdx = _readUleb128(bytes, p, secEnd);
          if (typeIdx == null) {
            return (descriptor: null, error: 'Malformed function type index');
          }
          funcTypeIndices.add(typeIdx.value);
          p = typeIdx.nextOffset;
        }
      } else if (sectionId == 7) {
        // Export section
        final count = _readUleb128(bytes, secStart, secEnd);
        if (count == null) {
          return (
            descriptor: null,
            error: 'Malformed WebAssembly export section',
          );
        }
        int p = count.nextOffset;
        for (int e = 0; e < count.value; e++) {
          final nameLen = _readUleb128(bytes, p, secEnd);
          if (nameLen == null || nameLen.nextOffset + nameLen.value >= secEnd) {
            return (descriptor: null, error: 'Malformed export entry');
          }
          final exportName = utf8.decode(
            bytes.sublist(
              nameLen.nextOffset,
              nameLen.nextOffset + nameLen.value,
            ),
            allowMalformed: true,
          );
          p = nameLen.nextOffset + nameLen.value;
          final kind = bytes[p++];
          final idxPair = _readUleb128(bytes, p, secEnd);
          if (idxPair == null) {
            return (descriptor: null, error: 'Malformed export target index');
          }
          p = idxPair.nextOffset;
          if (exportName == 'memory' && kind == 0x02) {
            exportsMemory = true;
          } else if (exportName == 'process' && kind == 0x00) {
            exportedProcessFuncIdx = idxPair.value;
          } else if (exportName == 'init' && kind == 0x00) {
            hasInit = true;
          } else if (exportName == 'reset' && kind == 0x00) {
            hasReset = true;
          } else if (exportName == 'set_param' && kind == 0x00) {
            hasSetParam = true;
          } else if (exportName == 'alloc' && kind == 0x00) {
            hasAlloc = true;
          }
        }
      }
    }

    if (!exportsMemory) {
      return (descriptor: null, error: 'Plug-in must export linear memory');
    }
    if (exportedProcessFuncIdx == null) {
      return (
        descriptor: null,
        error: 'Plug-in must export process(in_l, in_r, out_l, out_r, frames)',
      );
    }
    if (exportedProcessFuncIdx < funcTypeIndices.length) {
      final typeIdx = funcTypeIndices[exportedProcessFuncIdx];
      if (typeIdx < funcParamSignatures.length) {
        final params = funcParamSignatures[typeIdx];
        final validSig =
            params.length == 5 && params.every((int t) => t == _i32ValType);
        if (!validSig) {
          return (
            descriptor: null,
            error:
                'Plug-in process export must accept 5 i32 arguments (got ${params.length})',
          );
        }
      }
    }

    return (
      descriptor: WasmDspPluginDescriptor(
        id: id.trim().isEmpty ? 'wasm_plugin' : id.trim(),
        name: name.trim().isEmpty ? 'Custom WASM DSP' : name.trim(),
        byteLength: bytes.length,
        hasInit: hasInit,
        hasReset: hasReset,
        hasSetParam: hasSetParam,
        hasCustomAlloc: hasAlloc,
      ),
      error: null,
    );
  }
}
