import 'package:flutter/foundation.dart';

/// Active audio execution backend reported by the browser or native audio engine (`M41.14`).
enum WebAudioBackendMode {
  audioWorklet('audio_worklet', 'AudioWorklet'),
  scheduledBufferFallback('scheduled_buffer_fallback', 'Scheduled WebAudio'),
  native('native', 'Native Audio'),
  uninitialized('uninitialized', 'Initializing');

  const WebAudioBackendMode(this.wireName, this.displayLabel);

  /// Canonical wire identifier emitted by `TonbandBridge.getAudioHealthStats().audioBackendMode`.
  final String wireName;

  /// Human-readable label rendered in preferences diagnostics.
  final String displayLabel;

  /// True when the browser is running on the real-time AudioWorklet thread.
  bool get isAudioWorklet => this == WebAudioBackendMode.audioWorklet;

  /// True when the browser fell back to the hardware-clock `AudioBufferSourceNode` scheduler.
  bool get isScheduledFallback =>
      this == WebAudioBackendMode.scheduledBufferFallback;

  /// Parses [raw] from `TonbandBridge.getAudioHealthStats().audioBackendMode`.
  static WebAudioBackendMode fromWire(String? raw) {
    final normalized = raw?.trim().toLowerCase() ?? '';
    return switch (normalized) {
      'audio_worklet' || 'audioworklet' => WebAudioBackendMode.audioWorklet,
      'scheduled_buffer_fallback' ||
      'scheduledbufferfallback' ||
      'scheduled_webaudio' => WebAudioBackendMode.scheduledBufferFallback,
      'native' => WebAudioBackendMode.native,
      _ => WebAudioBackendMode.uninitialized,
    };
  }
}

/// Active GPU compute backend reported by `TonbandBridge.probeWebGpuCompute()` (`M41.14`).
enum WebGpuComputeBackend {
  webgpu('webgpu', 'WebGPU'),
  webgl2Fallback('webgl2_fallback', 'WebGL2 Fallback'),
  native('native', 'Native GPU'),
  unavailable('unavailable', 'Unavailable');

  const WebGpuComputeBackend(this.wireName, this.displayLabel);

  /// Canonical wire identifier emitted by `TonbandBridge.probeWebGpuCompute().backend`.
  final String wireName;

  /// Clean human-readable label for UI display.
  final String displayLabel;

  /// Parses [raw] from `TonbandBridge.probeWebGpuCompute().backend`.
  static WebGpuComputeBackend fromWire(String? raw) {
    final normalized = raw?.trim().toLowerCase() ?? '';
    return switch (normalized) {
      'webgpu' => WebGpuComputeBackend.webgpu,
      'webgl2_fallback' || 'webgl2' => WebGpuComputeBackend.webgl2Fallback,
      'native' => WebGpuComputeBackend.native,
      _ => WebGpuComputeBackend.unavailable,
    };
  }
}

/// Strongly-typed WebGPU compute adapter diagnostics surfaced from `TonbandBridge` (`M41.14`).
@immutable
final class WebGpuComputeDiagnostics {
  const WebGpuComputeDiagnostics({
    required this.backend,
    required this.supported,
    required this.available,
    this.adapterName = '',
    this.architecture = '',
    this.maxStorageBufferBindingSize = 0,
    this.maxComputeInvocationsPerWorkgroup = 0,
    this.reason,
  });

  /// Default pre-probe diagnostics before `probeWebGpuCompute()` executes.
  static const WebGpuComputeDiagnostics unprobed = WebGpuComputeDiagnostics(
    backend: WebGpuComputeBackend.unavailable,
    supported: false,
    available: false,
    reason: 'WebGPU compute probe not yet executed',
  );

  /// Diagnostics reported on native desktop targets outside the browser runtime.
  static const WebGpuComputeDiagnostics nativeDesktop =
      WebGpuComputeDiagnostics(
        backend: WebGpuComputeBackend.native,
        supported: false,
        available: false,
        reason: 'Native desktop GPU pipeline active',
      );

  /// Explicit fallback message used whenever `!available` and the wire payload omitted a reason.
  static const String kDefaultUnavailableReason =
      'WebGPU compute adapter unavailable';

  /// Constructs an unavailable diagnostics record with an explicit non-empty [reason].
  factory WebGpuComputeDiagnostics.unavailable({
    bool supported = false,
    WebGpuComputeBackend backend = WebGpuComputeBackend.unavailable,
    required String reason,
  }) {
    final cleanReason = reason.trim();
    return WebGpuComputeDiagnostics(
      backend: backend,
      supported: supported,
      available: false,
      reason: cleanReason.isNotEmpty ? cleanReason : kDefaultUnavailableReason,
    );
  }

  /// Parses a JSON/JS-derived map emitted by `TonbandBridge.getWebGpuStatus()` or
  /// `TonbandBridge.probeWebGpuCompute()`.
  factory WebGpuComputeDiagnostics.fromJson(Map<String, Object?> raw) {
    final backend = WebGpuComputeBackend.fromWire(
      raw['backend'] is String ? raw['backend'] as String : null,
    );
    final supported = raw['supported'] == true;
    final available = raw['available'] == true;
    final adapterName =
        raw['adapterName'] is String
            ? (raw['adapterName'] as String).trim()
            : '';
    final architecture =
        raw['architecture'] is String
            ? (raw['architecture'] as String).trim()
            : '';
    final maxStorage = _parseNonNegativeInt(raw['maxStorageBufferBindingSize']);
    final maxInvocations = _parseNonNegativeInt(
      raw['maxComputeInvocationsPerWorkgroup'],
    );
    final rawReason =
        raw['reason'] is String ? (raw['reason'] as String).trim() : '';
    final String? resolvedReason;
    if (available) {
      resolvedReason = rawReason.isNotEmpty ? rawReason : null;
    } else {
      resolvedReason =
          rawReason.isNotEmpty ? rawReason : kDefaultUnavailableReason;
    }
    return WebGpuComputeDiagnostics(
      backend: backend,
      supported: supported,
      available: available,
      adapterName: adapterName,
      architecture: architecture,
      maxStorageBufferBindingSize: maxStorage,
      maxComputeInvocationsPerWorkgroup: maxInvocations,
      reason: resolvedReason,
    );
  }

  final WebGpuComputeBackend backend;
  final bool supported;
  final bool available;
  final String adapterName;
  final String architecture;
  final int maxStorageBufferBindingSize;
  final int maxComputeInvocationsPerWorkgroup;
  final String? reason;

  static int _parseNonNegativeInt(Object? raw) {
    if (raw is int) return raw > 0 ? raw : 0;
    if (raw is num && raw.isFinite && raw > 0) return raw.round();
    if (raw is String) {
      final parsed = num.tryParse(raw.trim());
      if (parsed != null && parsed.isFinite && parsed > 0) {
        return parsed.round();
      }
    }
    return 0;
  }

  static String _formatStorageLimit(int bytes) {
    const int kMiB = 1024 * 1024;
    if (bytes >= kMiB) {
      final mib = bytes / kMiB;
      final isWhole = (mib - mib.roundToDouble()).abs() < 0.05;
      return isWhole ? '${mib.round()} MB' : '${mib.toStringAsFixed(1)} MB';
    }
    if (bytes >= 1024) {
      return '${(bytes / 1024).round()} KB';
    }
    return '$bytes B';
  }

  /// Concise borderless status line for the preferences GPU Compute row.
  String get statusSummary {
    if (available) {
      if (adapterName.isNotEmpty && architecture.isNotEmpty) {
        return '${backend.displayLabel} · $adapterName ($architecture)';
      }
      if (adapterName.isNotEmpty) {
        return '${backend.displayLabel} · $adapterName';
      }
      return '${backend.displayLabel} Ready';
    }
    return switch (backend) {
      WebGpuComputeBackend.webgpu => 'WebGPU Unavailable',
      WebGpuComputeBackend.webgl2Fallback => 'WebGL2 Fallback',
      WebGpuComputeBackend.native => 'Native GPU',
      WebGpuComputeBackend.unavailable => 'Unavailable',
    };
  }

  /// Secondary line surfacing compute limits when active, or the explicit unavailable reason.
  String? get detailSubtitle {
    if (available) {
      final parts = <String>[];
      if (maxStorageBufferBindingSize > 0) {
        parts.add(
          '${_formatStorageLimit(maxStorageBufferBindingSize)} storage',
        );
      }
      if (maxComputeInvocationsPerWorkgroup > 0) {
        parts.add('$maxComputeInvocationsPerWorkgroup invocations/workgroup');
      }
      return parts.isEmpty ? null : parts.join(' · ');
    }
    final cleanReason = reason?.trim() ?? '';
    return cleanReason.isNotEmpty ? cleanReason : kDefaultUnavailableReason;
  }

  Map<String, Object?> toJson() => <String, Object?>{
    'backend': backend.wireName,
    'supported': supported,
    'available': available,
    'adapterName': adapterName,
    'architecture': architecture,
    'maxStorageBufferBindingSize': maxStorageBufferBindingSize,
    'maxComputeInvocationsPerWorkgroup': maxComputeInvocationsPerWorkgroup,
    'reason': reason,
  };

  @override
  bool operator ==(Object other) =>
      identical(this, other) ||
      other is WebGpuComputeDiagnostics &&
          backend == other.backend &&
          supported == other.supported &&
          available == other.available &&
          adapterName == other.adapterName &&
          architecture == other.architecture &&
          maxStorageBufferBindingSize == other.maxStorageBufferBindingSize &&
          maxComputeInvocationsPerWorkgroup ==
              other.maxComputeInvocationsPerWorkgroup &&
          reason == other.reason;

  @override
  int get hashCode => Object.hash(
    backend,
    supported,
    available,
    adapterName,
    architecture,
    maxStorageBufferBindingSize,
    maxComputeInvocationsPerWorkgroup,
    reason,
  );

  @override
  String toString() =>
      'WebGpuComputeDiagnostics(backend: ${backend.wireName}, '
      'supported: $supported, available: $available, '
      'adapterName: "$adapterName", architecture: "$architecture", '
      'maxStorageBufferBindingSize: $maxStorageBufferBindingSize, '
      'maxComputeInvocationsPerWorkgroup: $maxComputeInvocationsPerWorkgroup, '
      'reason: $reason)';
}
