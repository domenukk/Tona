part of 'studio_preferences_models.dart';

/// VST3/CLAP Sandboxing & 3-Tier Remote VST Bridge settings (`Track Group AF`).
class PluginAndVstPreferences {
  const PluginAndVstPreferences({
    this.sandboxCrashIsolation = true,
    this.enableRemoteVstBridge = true,
    this.preferredGuiStreamMode = 'Vector Controls + Live Plugin Window',
    this.vst3SearchPath = '/usr/lib/vst3:~/.vst3',
  });

  final bool sandboxCrashIsolation;
  final bool enableRemoteVstBridge;
  final String preferredGuiStreamMode;
  final String vst3SearchPath;

  PluginAndVstPreferences copyWith({
    bool? sandboxCrashIsolation,
    bool? enableRemoteVstBridge,
    String? preferredGuiStreamMode,
    String? vst3SearchPath,
  }) {
    return PluginAndVstPreferences(
      sandboxCrashIsolation:
          sandboxCrashIsolation ?? this.sandboxCrashIsolation,
      enableRemoteVstBridge:
          enableRemoteVstBridge ?? this.enableRemoteVstBridge,
      preferredGuiStreamMode:
          preferredGuiStreamMode ?? this.preferredGuiStreamMode,
      vst3SearchPath: vst3SearchPath ?? this.vst3SearchPath,
    );
  }

  Map<String, dynamic> toJson() => <String, dynamic>{
    'sandbox_crash_isolation': sandboxCrashIsolation,
    'enable_remote_vst_bridge': enableRemoteVstBridge,
    'preferred_gui_stream_mode': preferredGuiStreamMode,
    'vst3_search_path': vst3SearchPath,
  };

  factory PluginAndVstPreferences.fromJson(Map<String, dynamic> json) {
    return PluginAndVstPreferences(
      sandboxCrashIsolation: json['sandbox_crash_isolation'] as bool? ?? true,
      enableRemoteVstBridge: json['enable_remote_vst_bridge'] as bool? ?? true,
      preferredGuiStreamMode:
          (json['preferred_gui_stream_mode'] as String?)?.contains('YCoCg') ==
                  true
              ? 'Vector Controls + Live Plugin Window'
              : (json['preferred_gui_stream_mode'] as String? ??
                  'Vector Controls + Live Plugin Window'),
      vst3SearchPath:
          json['vst3_search_path'] as String? ?? '/usr/lib/vst3:~/.vst3',
    );
  }
}

/// 3 switchable collaboration/server backend modes (`Track AP.1`).
enum StudioBackendMode {
  localOfflineOnly('Offline Local', '100% Offline Local Engine (Zero Network)'),
  embeddedLanHost(
    'LAN Room Host',
    'Embedded LAN Room Host (mDNS / Tempo Link Sync)',
  ),
  customRemoteServer('Remote Server', 'Custom Remote Collaborative Server');

  const StudioBackendMode(this.displayName, this.description);
  final String displayName;
  final String description;
}

/// Capability-scoped session participant roles (`Track AP.2`).
enum SessionRole {
  readOnlyViewer(
    'Viewer',
    'Read-Only Viewer (Listen, Solo Cue & 1-Click Fork)',
    0,
  ),
  commentOnly(
    'Reviewer',
    'Comment-Only Reviewer (Pins + Cue Preview, Zero AST Writes)',
    1,
  ),
  producer(
    'Producer',
    'Producer (Full Multi-Track AST, Mixer & @Agent Access)',
    2,
  ),
  owner(
    'Owner',
    'Session Owner (Admin, Role Minting & Room Policy Control)',
    3,
  );

  const SessionRole(this.displayName, this.description, this.privilegeLevel);
  final String displayName;
  final String description;
  final int privilegeLevel;

  bool get canWriteAst => privilegeLevel >= 2;
  bool get canCreateCommentPin => privilegeLevel >= 1;
}

/// `@Agent` execution policy for collaborative rooms (`Track AP.2`).
enum AgentRoomPolicy {
  autoDraftOnProducerMention(
    'Auto-Draft on @Agent',
    'Auto-Draft on Producer/Owner @Agent Mention (Reviewers Passive)',
  ),
  manualExplicitOnly(
    'Manual Approval',
    'Manual Explicit Producer Approval Required',
  ),
  disabled('Disabled', 'Disabled Across Room');

  const AgentRoomPolicy(this.displayName, this.description);
  final String displayName;
  final String description;
}

/// Collaboration, Server Backend & User Role settings (`Track Group AP`).
typedef StudioCollabPreferences = CollaborationAndServerPreferences;

class CollaborationAndServerPreferences {
  const CollaborationAndServerPreferences({
    this.backendMode = StudioBackendMode.localOfflineOnly,
    String? customServerHttpUrl,
    String? customServerWsUrl,
    String? serverAuthToken,
    this.defaultSessionRole = SessionRole.owner,
    this.agentRoomPolicy = AgentRoomPolicy.autoDraftOnProducerMention,
    this.autoForkOnReadOnlyEdit = true,
  }) : _customServerHttpUrl = customServerHttpUrl,
       _customServerWsUrl = customServerWsUrl,
       _serverAuthToken = serverAuthToken;

  final StudioBackendMode backendMode;
  final String? _customServerHttpUrl;
  final String? _customServerWsUrl;
  final String? _serverAuthToken;
  final SessionRole defaultSessionRole;
  final AgentRoomPolicy agentRoomPolicy;
  final bool autoForkOnReadOnlyEdit;

  /// Device-local API auth token (trimmed; never serialized into `.tona` project snapshots or share links).
  String get serverAuthToken => resolveAuthToken();

  String resolveAuthToken({Uri? baseUri}) {
    final explicit = _serverAuthToken;
    if (explicit != null) {
      return explicit.trim();
    }
    return AppConstants.resolveInitialServerAuthToken(baseUri: baseUri);
  }

  /// True when an explicit non-default HTTP or WS server URL was configured by the user.
  bool get hasCustomServerUrl =>
      (_customServerHttpUrl != null &&
          _customServerHttpUrl.trim().isNotEmpty &&
          !AppConstants.isLegacyDefaultServerUrl(_customServerHttpUrl)) ||
      (_customServerWsUrl != null &&
          _customServerWsUrl.trim().isNotEmpty &&
          !AppConstants.isLegacyDefaultServerUrl(_customServerWsUrl));

  String get customServerHttpUrl =>
      AppConstants.resolveEffectiveServerHttpUrl(_customServerHttpUrl);

  String get customServerWsUrl => resolveWsUrl();

  String resolveHttpUrl({Uri? baseUri}) =>
      AppConstants.resolveEffectiveServerHttpUrl(
        _customServerHttpUrl,
        baseUri: baseUri,
      );

  String resolveWsUrl({Uri? baseUri}) {
    final rawWs = _customServerWsUrl?.trim() ?? '';
    final rawHttp = _customServerHttpUrl?.trim() ?? '';
    final hasExplicitNonLegacyHttp =
        rawHttp.isNotEmpty && !AppConstants.isLegacyDefaultServerUrl(rawHttp);
    if (rawWs.isNotEmpty &&
        (!AppConstants.isLegacyDefaultServerUrl(rawWs) ||
            !hasExplicitNonLegacyHttp)) {
      return AppConstants.resolveEffectiveServerWsUrl(rawWs, baseUri: baseUri);
    }
    if (rawHttp.isNotEmpty) {
      return AppConstants.deriveWsBaseUrlFromServerUrl(
        resolveHttpUrl(baseUri: baseUri),
      );
    }
    return AppConstants.resolveEffectiveServerWsUrl(
      _customServerWsUrl,
      baseUri: baseUri,
    );
  }

  CollaborationAndServerPreferences copyWith({
    StudioBackendMode? backendMode,
    String? customServerHttpUrl,
    String? customServerWsUrl,
    String? serverAuthToken,
    SessionRole? defaultSessionRole,
    AgentRoomPolicy? agentRoomPolicy,
    bool? autoForkOnReadOnlyEdit,
  }) {
    final nextWsUrl =
        customServerWsUrl ??
        (customServerHttpUrl != null ? null : _customServerWsUrl);
    return CollaborationAndServerPreferences(
      backendMode: backendMode ?? this.backendMode,
      customServerHttpUrl: customServerHttpUrl ?? _customServerHttpUrl,
      customServerWsUrl: nextWsUrl,
      serverAuthToken:
          serverAuthToken != null ? serverAuthToken.trim() : _serverAuthToken,
      defaultSessionRole: defaultSessionRole ?? this.defaultSessionRole,
      agentRoomPolicy: agentRoomPolicy ?? this.agentRoomPolicy,
      autoForkOnReadOnlyEdit:
          autoForkOnReadOnlyEdit ?? this.autoForkOnReadOnlyEdit,
    );
  }

  Map<String, dynamic> toJson() => <String, dynamic>{
    'backend_mode': backendMode.name,
    'custom_server_http_url': _customServerHttpUrl ?? '',
    'custom_server_ws_url': _customServerWsUrl ?? '',
    'default_session_role': defaultSessionRole.name,
    'agent_room_policy': agentRoomPolicy.name,
    'auto_fork_on_read_only_edit': autoForkOnReadOnlyEdit,
  };

  factory CollaborationAndServerPreferences.fromJson(
    Map<String, dynamic> json, {
    Uri? baseUri,
  }) {
    final parsedBackendMode = StudioBackendMode.values.firstWhere(
      (StudioBackendMode e) => e.name == json['backend_mode'],
      orElse: () => StudioBackendMode.localOfflineOnly,
    );
    final rawHttp = json['custom_server_http_url'] as String?;
    final rawWs = json['custom_server_ws_url'] as String?;
    final isExplicitRemoteMode =
        parsedBackendMode == StudioBackendMode.customRemoteServer;
    final effectiveRawHttp =
        isExplicitRemoteMode && rawHttp != null && rawHttp.trim().isNotEmpty
            ? rawHttp
            : null;
    final effectiveRawWs =
        isExplicitRemoteMode && rawWs != null && rawWs.trim().isNotEmpty
            ? rawWs
            : null;
    final uriToken =
        baseUri != null
            ? AppConstants.resolveInitialServerAuthToken(baseUri: baseUri)
            : '';
    return CollaborationAndServerPreferences(
      backendMode: parsedBackendMode,
      customServerHttpUrl:
          baseUri != null
              ? AppConstants.resolveEffectiveServerHttpUrl(
                effectiveRawHttp,
                baseUri: baseUri,
              )
              : effectiveRawHttp,
      customServerWsUrl:
          baseUri != null
              ? AppConstants.resolveEffectiveServerWsUrl(
                effectiveRawWs,
                baseUri: baseUri,
              )
              : effectiveRawWs,
      serverAuthToken: uriToken.isNotEmpty ? uriToken : null,
      defaultSessionRole: SessionRole.values.firstWhere(
        (SessionRole e) => e.name == json['default_session_role'],
        orElse: () => SessionRole.owner,
      ),
      agentRoomPolicy: AgentRoomPolicy.values.firstWhere(
        (AgentRoomPolicy e) => e.name == json['agent_room_policy'],
        orElse: () => AgentRoomPolicy.autoDraftOnProducerMention,
      ),
      autoForkOnReadOnlyEdit:
          json['auto_fork_on_read_only_edit'] as bool? ?? true,
    );
  }
}

/// Record and Warp settings.
class RecordAndWarpPreferences {
  const RecordAndWarpPreferences({
    this.defaultWarpAlgorithm = WarpAlgorithm.complexPro,
    this.metronomeVolumeDb = -6.0,
    this.countInBars = 1,
    this.launchQuantization = '1 Bar',
  });

  final WarpAlgorithm defaultWarpAlgorithm;
  final double metronomeVolumeDb;
  final int countInBars;
  final String launchQuantization;

  RecordAndWarpPreferences copyWith({
    WarpAlgorithm? defaultWarpAlgorithm,
    double? metronomeVolumeDb,
    int? countInBars,
    String? launchQuantization,
  }) {
    return RecordAndWarpPreferences(
      defaultWarpAlgorithm: defaultWarpAlgorithm ?? this.defaultWarpAlgorithm,
      metronomeVolumeDb: metronomeVolumeDb ?? this.metronomeVolumeDb,
      countInBars: countInBars ?? this.countInBars,
      launchQuantization: launchQuantization ?? this.launchQuantization,
    );
  }

  Map<String, dynamic> toJson() => {
    'default_warp_algorithm': defaultWarpAlgorithm.name,
    'metronome_volume_db': metronomeVolumeDb,
    'count_in_bars': countInBars,
    'launch_quantization': launchQuantization,
  };

  factory RecordAndWarpPreferences.fromJson(Map<String, dynamic> json) {
    return RecordAndWarpPreferences(
      defaultWarpAlgorithm: WarpAlgorithm.values.firstWhere(
        (e) => e.name == json['default_warp_algorithm'],
        orElse: () => WarpAlgorithm.complexPro,
      ),
      metronomeVolumeDb:
          (json['metronome_volume_db'] as num?)?.toDouble() ?? -6.0,
      countInBars: json['count_in_bars'] as int? ?? 1,
      launchQuantization: json['launch_quantization'] as String? ?? '1 Bar',
    );
  }
}

/// AI Co-Producer settings (models discovered dynamically from proxy `/v1/models`).
class AiCoProducerPreferences {
  const AiCoProducerPreferences({
    this.endpointUrl = '',
    this.modelName = 'auto',
    this.autoGenerateAuditionSnippet = true,
    this.streamTokenSpeed = 60,
  });

  final String endpointUrl;
  final String modelName;
  final bool autoGenerateAuditionSnippet;
  final int streamTokenSpeed;

  AiCoProducerPreferences copyWith({
    String? endpointUrl,
    String? modelName,
    bool? autoGenerateAuditionSnippet,
    int? streamTokenSpeed,
  }) {
    return AiCoProducerPreferences(
      endpointUrl: endpointUrl ?? this.endpointUrl,
      modelName: modelName ?? this.modelName,
      autoGenerateAuditionSnippet:
          autoGenerateAuditionSnippet ?? this.autoGenerateAuditionSnippet,
      streamTokenSpeed: streamTokenSpeed ?? this.streamTokenSpeed,
    );
  }

  Map<String, dynamic> toJson() => <String, dynamic>{
    'endpoint_url': endpointUrl,
    'model_name': modelName,
    'auto_generate_audition_snippet': autoGenerateAuditionSnippet,
    'stream_token_speed': streamTokenSpeed,
  };

  factory AiCoProducerPreferences.fromJson(Map<String, dynamic> json) {
    return AiCoProducerPreferences(
      endpointUrl: json['endpoint_url'] as String? ?? '',
      modelName: json['model_name'] as String? ?? 'auto',
      autoGenerateAuditionSnippet:
          json['auto_generate_audition_snippet'] as bool? ?? true,
      streamTokenSpeed: json['stream_token_speed'] as int? ?? 60,
    );
  }
}

/// Dynamically resolves the default AI Proxy Endpoint URL (M6.3).
///
/// On non-web platforms, checks `Platform.environment['TONA_AI_PROXY_URL']`,
/// `Platform.environment['OPENAI_BASE_URL']`, and `Platform.environment['GEMINI_API_BASE_URL']`.
/// On web platforms, resolves the host origin from `Uri.base`.
/// Returns an empty string when no endpoint is explicitly configured so callers
/// prompt for configuration instead of probing a hardcoded loopback port.
String resolveDefaultAiProxyUrl({
  Map<String, String>? environmentOverride,
  Uri? webUriOverride,
}) {
  if (kIsWeb || webUriOverride != null) {
    final base = webUriOverride ?? Uri.base;
    if (base.host.isNotEmpty) {
      final portPart =
          (base.hasPort && base.port != 80 && base.port != 443)
              ? ':${base.port}'
              : '';
      final scheme = base.scheme.isNotEmpty ? base.scheme : 'http';
      return '$scheme://${base.host}$portPart';
    }
    return '';
  }
  try {
    final env = environmentOverride ?? Platform.environment;
    for (final key in const <String>[
      'TONA_AI_PROXY_URL',
      'OPENAI_BASE_URL',
      'GEMINI_API_BASE_URL',
    ]) {
      final proxyUrl = env[key]?.trim();
      if (proxyUrl != null && proxyUrl.isNotEmpty) {
        return proxyUrl;
      }
    }
  } catch (e) {
    debugPrint('[resolveDefaultAiProxyUrl] Platform.environment fallback: $e');
  }
  return '';
}
