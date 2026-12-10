import 'package:flutter/foundation.dart';

/// Canonical diagnostic message markers emitted by `tonalang` (`SPEC.md` §21.2–§21.3).
abstract final class MissingCapabilityDiagnosticMarkers {
  static const String inactiveExternalIoSuffix =
      'is inactive on this host runtime';
  static const String neuralVoiceConstructorPrefix = 'Voice(model:';
  static const String playingFrozenStemPrefix = "playing the frozen stem for '";
  static const String staleFrozenStemMarker = ' is stale ';
  static const String damagedFrozenStemMarker = 'failed SHA-256 check';
  static const String missingFrozenStemMarker = ' is missing at ';

  static bool isStaleOrDamagedStemMessage(String message) =>
      message.contains(staleFrozenStemMarker) ||
      message.contains(damagedFrozenStemMarker) ||
      message.contains(missingFrozenStemMarker);
}

/// Machine-readable compiler diagnostic category (`DiagnosticCode` in Rust).
enum DiagnosticCodeKind {
  modelNotInstalled('ModelNotInstalled'),
  hostCapabilityUnavailable('HostCapabilityUnavailable'),
  other('');

  const DiagnosticCodeKind(this.wireValue);

  final String wireValue;

  static DiagnosticCodeKind fromWire(String? raw, {String message = ''}) {
    final trimmed = raw?.trim() ?? '';
    for (final kind in DiagnosticCodeKind.values) {
      if (kind != DiagnosticCodeKind.other && kind.wireValue == trimmed) {
        return kind;
      }
    }
    if (message.startsWith('ModelNotInstalled:')) {
      return DiagnosticCodeKind.modelNotInstalled;
    }
    if (message.startsWith('HostCapabilityUnavailable:') ||
        message.startsWith('W011:')) {
      return DiagnosticCodeKind.hostCapabilityUnavailable;
    }
    return DiagnosticCodeKind.other;
  }

  bool get isMissingCapability => switch (this) {
    DiagnosticCodeKind.modelNotInstalled ||
    DiagnosticCodeKind.hostCapabilityUnavailable => true,
    DiagnosticCodeKind.other => false,
  };
}

/// Studio & CLI policy for unresolved missing neural models and native plugins (`SPEC.md` §21.2).
enum MissingCapabilityPolicy {
  error(
    wireValue: 'error',
    label: 'Strict',
    actionLabel: 'Strict',
    description: 'Reject missing models and plugins',
  ),
  ignore(
    wireValue: 'ignore',
    label: 'Ignored (Silent)',
    actionLabel: 'Ignore',
    description: 'Mute missing tracks and effects',
  ),
  replace(
    wireValue: 'replace',
    label: 'Replaced',
    actionLabel: 'Replace',
    description: 'Substitute built-in synth or formant voice',
  );

  const MissingCapabilityPolicy({
    required this.wireValue,
    required this.label,
    required this.actionLabel,
    required this.description,
  });

  final String wireValue;
  final String label;
  final String actionLabel;
  final String description;

  static MissingCapabilityPolicy fromWire(String? raw) {
    if (raw == null || raw.trim().isEmpty) {
      return MissingCapabilityPolicy.error;
    }
    final clean = raw.trim().toLowerCase();
    for (final policy in MissingCapabilityPolicy.values) {
      if (policy.wireValue == clean) {
        return policy;
      }
    }
    throw FormatException('Unknown MissingCapabilityPolicy "$raw"');
  }
}

/// Canonical downloadable neural vocal model identifier (`VocalModelKind` in Rust).
enum VocalModelKindId {
  pocketTts(
    wireValue: 'pocket_tts',
    displayName: 'PocketTTS',
    approxMegabytes: 229,
  ),
  techsingerSvs(
    wireValue: 'techsinger_svs',
    displayName: 'TechSinger SVS',
    approxMegabytes: 393,
  );

  const VocalModelKindId({
    required this.wireValue,
    required this.displayName,
    required this.approxMegabytes,
  });

  final String wireValue;
  final String displayName;
  final int approxMegabytes;

  static VocalModelKindId? tryFromWire(String? raw) {
    if (raw == null) return null;
    final clean = raw.trim().toLowerCase();
    for (final id in VocalModelKindId.values) {
      if (id.wireValue == clean) return id;
    }
    return null;
  }

  static VocalModelKindId inferFromDiagnosticMessage(String message) {
    if (message.contains('#flm_rvq') || message.contains('#edge0')) {
      return VocalModelKindId.techsingerSvs;
    }
    return VocalModelKindId.pocketTts;
  }
}

/// Summary of one missing vocal model reported by Rust `RequiredCapabilities`.
@immutable
class MissingVocalModelSummary {
  const MissingVocalModelSummary({
    required this.kind,
    required this.requestedTag,
    required this.installed,
    required this.approxBytes,
  });

  factory MissingVocalModelSummary.fromJson(Map<String, dynamic> json) {
    final rawKind = (json['kind_id'] as String?) ?? 'pocket_tts';
    final kind =
        VocalModelKindId.tryFromWire(rawKind) ?? VocalModelKindId.pocketTts;
    return MissingVocalModelSummary(
      kind: kind,
      requestedTag: (json['requested_tag'] as String?) ?? '#pocket_tts',
      installed: (json['installed'] as bool?) ?? false,
      approxBytes:
          (json['approx_bytes'] as num?)?.toInt() ??
          (kind.approxMegabytes * 1024 * 1024),
    );
  }

  final VocalModelKindId kind;
  final String requestedTag;
  final bool installed;
  final int approxBytes;

  int get approxMegabytes =>
      (approxBytes / (1024 * 1024)).round().clamp(1, 99999);
}

/// Structured host capability report returned by `get_missing_capabilities`.
@immutable
class MissingCapabilitiesReport {
  const MissingCapabilitiesReport({
    required this.policy,
    required this.vocalModels,
    required this.unavailablePluginPaths,
    required this.canDownloadModels,
  });

  factory MissingCapabilitiesReport.fromJson(Map<String, dynamic> json) {
    final caps =
        (json['capabilities'] as Map<String, dynamic>?) ??
        const <String, dynamic>{};
    final rawModels =
        (caps['vocal_models'] as List<dynamic>?) ?? const <dynamic>[];
    final rawPlugins = (caps['plugins'] as List<dynamic>?) ?? const <dynamic>[];
    final models = <MissingVocalModelSummary>[
      for (final item in rawModels)
        if (item is Map<String, dynamic>)
          MissingVocalModelSummary.fromJson(item),
    ];
    final unavailablePlugins = <String>[
      for (final item in rawPlugins)
        if (item is Map<String, dynamic> &&
            (item['available'] as bool?) == false)
          (item['path'] as String?) ?? '',
    ];
    return MissingCapabilitiesReport(
      policy: MissingCapabilityPolicy.fromWire(
        json['missing_policy'] as String?,
      ),
      vocalModels: models,
      unavailablePluginPaths: unavailablePlugins,
      canDownloadModels: (json['can_download_models'] as bool?) ?? true,
    );
  }

  final MissingCapabilityPolicy policy;
  final List<MissingVocalModelSummary> vocalModels;
  final List<String> unavailablePluginPaths;
  final bool canDownloadModels;

  List<MissingVocalModelSummary> get missingVocalModels =>
      <MissingVocalModelSummary>[
        for (final m in vocalModels)
          if (!m.installed) m,
      ];
}
