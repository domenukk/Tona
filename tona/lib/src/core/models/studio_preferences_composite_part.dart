part of 'studio_preferences_models.dart';

/// Composite root Studio Preferences holding all 9 configuration tabs.
class StudioPreferences {
  static const StudioPreferences defaults = StudioPreferences();

  const StudioPreferences({
    this.display = const DisplayAndInputPreferences(),
    this.theme = const ThemeAndColorPreferences(),
    this.audio = const AudioEnginePreferences(),
    this.midi = const MidiAndLinkPreferences(),
    this.workspace = const WorkspaceAndFilePreferences(),
    this.plugins = const PluginAndVstPreferences(),
    this.warp = const RecordAndWarpPreferences(),
    this.collab = const CollaborationAndServerPreferences(),
    this.agent = const AiCoProducerPreferences(),
    DeviceConfig? device,
    UserPrefs? user,
    ProjectPrefs? project,
  }) : _device = device,
       _user = user,
       _project = project;

  final DisplayAndInputPreferences display;
  final ThemeAndColorPreferences theme;
  final AudioEnginePreferences audio;
  final MidiAndLinkPreferences midi;
  final WorkspaceAndFilePreferences workspace;
  final PluginAndVstPreferences plugins;
  final RecordAndWarpPreferences warp;
  final CollaborationAndServerPreferences collab;
  final AiCoProducerPreferences agent;
  final DeviceConfig? _device;
  final UserPrefs? _user;
  final ProjectPrefs? _project;

  DeviceConfig get device => _device ?? toDeviceConfig();
  UserPrefs get user => _user ?? toUserPrefs();
  ProjectPrefs get project => _project ?? toProjectPrefs();

  int get uiLayoutScalePercent => device.uiLayoutScalePercent;
  bool get autoDuckMasterOnClip => project.autoDuckMasterOnClip;
  String get defaultQuantizeGrid => project.defaultQuantizeGrid;
  bool get enableGpuShaderStage => device.enableGpuShaderStage;
  Map<String, String> get keyBindings => user.keyBindings;
  String get activeKeymapProfile => user.activeKeymapProfile;
  double get uiScale => device.uiScale;
  int get sampleRate => device.sampleRate;
  int get bufferSize => device.bufferSize;
  double get bpm => project.bpm;
  String get meter => project.meter;
  String get projectTitle => project.projectTitle;

  StudioPreferences applySyncPayload(Map<String, dynamic> payload) {
    final projJson =
        payload['project'] is Map<String, dynamic>
            ? payload['project'] as Map<String, dynamic>
            : payload;
    final updatedProj = ProjectPrefs.fromJson(projJson);
    return copyWith(
      project: updatedProj,
      warp: warp.copyWith(
        launchQuantization: updatedProj.defaultLaunchQuantize,
        defaultWarpAlgorithm: updatedProj.defaultWarpAlgorithm,
      ),
    );
  }

  StudioPreferences copyWith({
    DisplayAndInputPreferences? display,
    ThemeAndColorPreferences? theme,
    AudioEnginePreferences? audio,
    MidiAndLinkPreferences? midi,
    WorkspaceAndFilePreferences? workspace,
    PluginAndVstPreferences? plugins,
    RecordAndWarpPreferences? warp,
    CollaborationAndServerPreferences? collab,
    AiCoProducerPreferences? agent,
    DeviceConfig? device,
    UserPrefs? user,
    ProjectPrefs? project,
  }) {
    final nextDisplay =
        display ??
        (device != null
            ? this.display.copyWith(
              uiScale: device.uiScale,
              enableHardwareAcceleration: device.enableGpuShaderStage,
            )
            : (user != null
                ? this.display.copyWith(keymapProfile: user.keymapProfile)
                : this.display));
    final nextTheme =
        theme ??
        (user != null
            ? this.theme.copyWith(themePreset: user.themePreset)
            : (device != null
                ? this.theme.copyWith(
                  highContrastText: device.highContrastOledMode,
                )
                : this.theme));
    final nextAudio =
        audio ??
        (device != null
            ? this.audio.copyWith(
              sampleRate: device.sampleRate,
              bufferSize: device.bufferSize,
              enabledOutputChannels: device.enabledOutputChannels,
              inputChannelCount: device.inputChannelCount,
              inputRoute: device.inputRoute,
              trackInputRoutes: device.trackInputRoutes,
              loadedWasmPlugins: device.loadedWasmPlugins,
            )
            : this.audio);
    final nextMidi =
        midi ??
        (device != null
            ? this.midi.copyWith(
              enableMpe: device.enableMpe,
              sendMidiClock: device.sendMidiClock,
            )
            : this.midi);
    final nextWorkspace =
        workspace ??
        (device != null
            ? this.workspace.copyWith(
              defaultProjectDirectory: device.localStoragePath,
            )
            : this.workspace);
    final nextWarp =
        warp ??
        (project != null
            ? this.warp.copyWith(
              launchQuantization: project.defaultLaunchQuantize,
              defaultWarpAlgorithm: project.defaultWarpAlgorithm,
            )
            : this.warp);
    final nextAgent =
        agent ??
        (user != null
            ? this.agent.copyWith(
              endpointUrl: user.agentEndpointUrl,
              modelName: user.agentModelName,
            )
            : this.agent);
    final nextCollab =
        collab ??
        (device != null
            ? this.collab.copyWith(serverAuthToken: device.serverAuthToken)
            : this.collab);
    return StudioPreferences(
      display: nextDisplay,
      theme: nextTheme,
      audio: nextAudio,
      midi: nextMidi,
      workspace: nextWorkspace,
      plugins: plugins ?? this.plugins,
      warp: nextWarp,
      collab: nextCollab,
      agent: nextAgent,
      device:
          device ??
          _device?.copyWith(
            sampleRate: nextAudio.sampleRate,
            bufferSize: nextAudio.bufferSize,
            enabledOutputChannels: nextAudio.enabledOutputChannels,
            inputChannelCount: nextAudio.inputChannelCount,
            inputRoute: nextAudio.inputRoute,
            trackInputRoutes: nextAudio.trackInputRoutes,
            loadedWasmPlugins: nextAudio.loadedWasmPlugins,
            enableMpe: nextMidi.enableMpe,
            sendMidiClock: nextMidi.sendMidiClock,
            uiScale: nextDisplay.uiScale,
            highContrastOledMode: nextTheme.highContrastText,
            enableGpuShaderStage: nextDisplay.enableHardwareAcceleration,
            fpsCap: nextDisplay.frameRate.targetFps,
            localStoragePath: nextWorkspace.defaultProjectDirectory,
            serverAuthToken: nextCollab.serverAuthToken,
          ),
      user:
          user ??
          _user?.copyWith(
            themePreset: nextTheme.themePreset,
            accentColor:
                theme != null && theme.themePreset != this.theme.themePreset
                    ? theme.themePreset.accentColor
                    : _user.accentColor,
            keymapProfile:
                display != null
                    ? migrateStudioKeymapProfileLabel(nextDisplay.keymapProfile)
                    : _user.keymapProfile,
            agentEndpointUrl: nextAgent.endpointUrl,
            agentModelName: nextAgent.modelName,
            autoGenerateAuditionSnippet: nextAgent.autoGenerateAuditionSnippet,
            streamTokenSpeed: nextAgent.streamTokenSpeed,
          ),
      project:
          project ??
          _project?.copyWith(
            defaultLaunchQuantize: nextWarp.launchQuantization,
            defaultWarpAlgorithm: nextWarp.defaultWarpAlgorithm,
          ),
    );
  }

  Map<String, dynamic> toJson() => {
    'display': display.toJson(),
    'theme': theme.toJson(),
    'audio': audio.toJson(),
    'midi': midi.toJson(),
    'workspace': workspace.toJson(),
    'plugins': plugins.toJson(),
    'warp': warp.toJson(),
    'collab': collab.toJson(),
    'agent': agent.toJson(),
  };

  String toJsonString() => jsonEncode(toJson());

  factory StudioPreferences.fromJsonString(String rawJson) {
    final decoded = jsonDecode(rawJson);
    if (decoded is! Map<String, dynamic>) {
      throw const FormatException('Expected JSON object for StudioPreferences');
    }
    return StudioPreferences.fromJson(decoded);
  }

  /// Dynamically parses a `/v1/models` JSON response into discovered model IDs.
  ///
  /// Throws a descriptive [FormatException] when the payload is empty, malformed,
  /// or contains zero models (never falling back to hardcoded model codenames).
  static List<String> parseModelsEndpointJson(String jsonBody) {
    final trimmed = jsonBody.trim();
    if (trimmed.isEmpty) {
      throw const FormatException(
        'Empty /v1/models response from proxy endpoint',
      );
    }
    final Object? decoded;
    try {
      decoded = jsonDecode(trimmed);
    } on FormatException catch (err) {
      throw FormatException(
        'Malformed /v1/models JSON payload: ${err.message}',
      );
    }
    if (decoded is! Map<String, dynamic>) {
      throw const FormatException(
        'Invalid /v1/models response: expected top-level JSON object',
      );
    }
    final Object? raw = decoded['data'] ?? decoded['models'];
    if (raw == null || raw is! List || raw.isEmpty) {
      throw const FormatException(
        'No models discovered in /v1/models response',
      );
    }
    final rawList = raw;
    final discovered = <String>[];
    for (final entry in rawList) {
      if (entry is Map<String, dynamic>) {
        var id = (entry['id'] ?? entry['name'])?.toString().trim() ?? '';
        if (id.startsWith('models/')) {
          id = id.substring('models/'.length);
        }
        if (id.isNotEmpty) {
          discovered.add(id);
        }
      } else if (entry is String && entry.trim().isNotEmpty) {
        discovered.add(entry.trim());
      }
    }
    if (discovered.isEmpty) {
      throw const FormatException(
        'No valid model IDs found in /v1/models response',
      );
    }
    return List<String>.unmodifiable(discovered);
  }

  /// Dynamically resolves the AI Proxy Endpoint URL from environment variables
  /// (`$TONA_AI_PROXY_URL`, `$OPENAI_BASE_URL`, or `$GEMINI_API_BASE_URL`) or defaults to local host (M6.3).
  static String resolveAiProxyUrl({
    String? configuredUrl,
    String? environmentUrl,
    String? hostOrigin,
  }) {
    if (environmentUrl != null && environmentUrl.trim().isNotEmpty) {
      return environmentUrl.trim();
    }
    if (configuredUrl != null &&
        configuredUrl.trim().isNotEmpty &&
        configuredUrl != 'auto') {
      return configuredUrl.trim();
    }
    if (hostOrigin != null && hostOrigin.trim().isNotEmpty) {
      return hostOrigin.trim();
    }
    return resolveDefaultAiProxyUrl();
  }

  static const String _openAiV1Suffix = '/v1';
  static const String _openAiV1ChatCompletionsSuffix = '/v1/chat/completions';
  static const String _openAiV1ModelsSuffix = '/v1/models';
  static const String _openAiModelsSegment = '/models';

  /// Resolves the canonical `/v1/models` discovery URL without duplicating `/v1` when
  /// [endpointUrl] already points at `/v1`, `/v1/chat/completions`, or `/v1/models`
  /// (e.g. `flm serve` at `http://127.0.0.1:8080/v1`).
  static String resolveModelsEndpointUrl(String endpointUrl) {
    var base = endpointUrl.trim();
    while (base.endsWith('/')) {
      base = base.substring(0, base.length - 1);
    }
    if (base.isEmpty) {
      return _openAiV1ModelsSuffix;
    }
    if (base.endsWith(_openAiV1ModelsSuffix)) {
      return base;
    }
    if (base.endsWith(_openAiV1ChatCompletionsSuffix)) {
      final root = base.substring(
        0,
        base.length - _openAiV1ChatCompletionsSuffix.length,
      );
      return '$root$_openAiV1ModelsSuffix';
    }
    if (base.endsWith(_openAiV1Suffix)) {
      return '$base$_openAiModelsSegment';
    }
    return '$base$_openAiV1ModelsSuffix';
  }

  /// Queries `/v1/models` from the configured AI proxy endpoint.
  /// Fails loudly with an explicit diagnostic if the endpoint is unreachable (M6.3).
  static Future<List<String>> fetchModelsFromEndpoint(
    String endpointUrl, {
    Future<String> Function(String url)? httpGetOverride,
  }) async {
    var base = endpointUrl.trim();
    while (base.endsWith('/')) {
      base = base.substring(0, base.length - 1);
    }
    if (base.isEmpty) {
      throw const FormatException(
        'Cannot discover models: endpoint URL is empty',
      );
    }
    final modelsUrl = resolveModelsEndpointUrl(base);
    final String body;
    if (httpGetOverride != null) {
      try {
        body = await httpGetOverride(modelsUrl);
      } catch (err) {
        throw HttpException(
          'Failed to query models from $modelsUrl: $err',
          uri: Uri.tryParse(modelsUrl),
        );
      }
    } else {
      final client =
          HttpClient()..connectionTimeout = const Duration(seconds: 3);
      try {
        final req = await client.getUrl(Uri.parse(modelsUrl));
        final resp = await req.close().timeout(const Duration(seconds: 3));
        if (resp.statusCode != 200) {
          throw HttpException(
            'HTTP ${resp.statusCode} from $modelsUrl',
            uri: Uri.tryParse(modelsUrl),
          );
        }
        body = await resp.transform(utf8.decoder).join();
      } on SocketException catch (e) {
        throw SocketException(
          'Proxy endpoint unreachable at $modelsUrl: ${e.message}',
          osError: e.osError,
          address: e.address,
          port: e.port,
        );
      } finally {
        client.close(force: true);
      }
    }
    return parseModelsEndpointJson(body);
  }

  factory StudioPreferences.fromJson(Map<String, dynamic> json) {
    return StudioPreferences(
      display:
          json['display'] != null
              ? DisplayAndInputPreferences.fromJson(
                json['display'] as Map<String, dynamic>,
              )
              : const DisplayAndInputPreferences(),
      theme:
          json['theme'] != null
              ? ThemeAndColorPreferences.fromJson(
                json['theme'] as Map<String, dynamic>,
              )
              : const ThemeAndColorPreferences(),
      audio:
          json['audio'] != null
              ? AudioEnginePreferences.fromJson(
                json['audio'] as Map<String, dynamic>,
              )
              : const AudioEnginePreferences(),
      midi:
          json['midi'] != null
              ? MidiAndLinkPreferences.fromJson(
                json['midi'] as Map<String, dynamic>,
              )
              : const MidiAndLinkPreferences(),
      workspace:
          json['workspace'] != null
              ? WorkspaceAndFilePreferences.fromJson(
                json['workspace'] as Map<String, dynamic>,
              )
              : const WorkspaceAndFilePreferences(),
      plugins:
          json['plugins'] != null
              ? PluginAndVstPreferences.fromJson(
                json['plugins'] as Map<String, dynamic>,
              )
              : const PluginAndVstPreferences(),
      warp:
          json['warp'] != null
              ? RecordAndWarpPreferences.fromJson(
                json['warp'] as Map<String, dynamic>,
              )
              : const RecordAndWarpPreferences(),
      collab:
          json['collab'] != null
              ? CollaborationAndServerPreferences.fromJson(
                json['collab'] as Map<String, dynamic>,
              )
              : const CollaborationAndServerPreferences(),
      agent:
          json['agent'] != null
              ? AiCoProducerPreferences.fromJson(
                json['agent'] as Map<String, dynamic>,
              )
              : const AiCoProducerPreferences(),
    );
  }

  /// Converts this composite preferences object into a [DeviceConfig] (M6.1).
  DeviceConfig toDeviceConfig() => DeviceConfig(
    sampleRate: audio.sampleRate,
    bufferSize: audio.bufferSize,
    enabledOutputChannels: audio.enabledOutputChannels,
    inputChannelCount: audio.inputChannelCount,
    inputRoute: audio.inputRoute,
    trackInputRoutes: audio.trackInputRoutes,
    loadedWasmPlugins: audio.loadedWasmPlugins,
    enableMpe: midi.enableMpe,
    sendMidiClock: midi.sendMidiClock,
    uiScale: display.uiScale,
    highContrastOledMode: theme.highContrastText,
    enableGpuShaderStage: display.enableHardwareAcceleration,
    fpsCap: display.frameRate.targetFps,
    localStoragePath: workspace.defaultProjectDirectory,
    serverAuthToken: collab.serverAuthToken,
  );

  /// Converts this composite preferences object into [UserPrefs] (M6.1).
  UserPrefs toUserPrefs() => UserPrefs(
    themePreset: theme.themePreset,
    accentColor: theme.themePreset.accentColor,
    keymapProfile: migrateStudioKeymapProfileLabel(display.keymapProfile),
    agentEndpointUrl: agent.endpointUrl,
    agentModelName: agent.modelName,
    autoGenerateAuditionSnippet: agent.autoGenerateAuditionSnippet,
    streamTokenSpeed: agent.streamTokenSpeed,
  );

  /// Converts this composite preferences object into [ProjectPrefs] (M6.1).
  ProjectPrefs toProjectPrefs() => ProjectPrefs(
    defaultLaunchQuantize: warp.launchQuantization,
    defaultWarpAlgorithm: warp.defaultWarpAlgorithm,
  );

  /// Composes a [StudioPreferences] instance from scoped preference models (M6.1).
  factory StudioPreferences.fromScoped({
    DeviceConfig? device,
    UserPrefs? user,
    ProjectPrefs? project,
  }) {
    final dev = device ?? const DeviceConfig();
    final u = user ?? const UserPrefs();
    final p = project ?? const ProjectPrefs();
    return StudioPreferences(
      display: DisplayAndInputPreferences(
        uiScale: dev.uiScale,
        enableHardwareAcceleration: dev.enableGpuShaderStage,
        keymapProfile: u.keymapProfile,
        frameRate: FrameRateTarget.values.firstWhere(
          (f) => f.targetFps == dev.fpsCap,
          orElse: () => FrameRateTarget.fps60,
        ),
      ),
      theme: ThemeAndColorPreferences(
        themePreset: u.themePreset,
        highContrastText: dev.highContrastOledMode,
      ),
      audio: AudioEnginePreferences(
        sampleRate: dev.sampleRate,
        bufferSize: dev.bufferSize,
        enabledOutputChannels: dev.enabledOutputChannels,
        inputChannelCount: dev.inputChannelCount,
        inputRoute: dev.inputRoute,
        trackInputRoutes: dev.trackInputRoutes,
        loadedWasmPlugins: dev.loadedWasmPlugins,
      ),
      midi: MidiAndLinkPreferences(
        enableMpe: dev.enableMpe,
        sendMidiClock: dev.sendMidiClock,
      ),
      workspace: WorkspaceAndFilePreferences(
        defaultProjectDirectory: dev.localStoragePath,
      ),
      warp: RecordAndWarpPreferences(
        defaultWarpAlgorithm: p.defaultWarpAlgorithm,
        launchQuantization: p.defaultLaunchQuantize,
      ),
      collab: CollaborationAndServerPreferences(
        serverAuthToken:
            dev.serverAuthToken.isNotEmpty ? dev.serverAuthToken : null,
      ),
      agent: AiCoProducerPreferences(
        endpointUrl: u.agentEndpointUrl,
        modelName: u.agentModelName,
        autoGenerateAuditionSnippet: u.autoGenerateAuditionSnippet,
        streamTokenSpeed: u.streamTokenSpeed,
      ),
      device: dev,
      user: u,
      project: p,
    );
  }
}

/// Marker widget wrapping studio text-editing surfaces so [TextFocusPolicy]
/// recognizes focused descendants even when custom focus wrappers are used.
class StudioTextInputRegion extends InheritedWidget {
  const StudioTextInputRegion({required super.child, super.key});

  static bool isWithin(BuildContext context) {
    return context.widget is StudioTextInputRegion ||
        context.findAncestorWidgetOfExactType<StudioTextInputRegion>() != null;
  }

  @override
  bool updateShouldNotify(covariant StudioTextInputRegion oldWidget) => false;
}

/// Policy helper inspecting [FocusManager.instance.primaryFocus] to determine
/// whether a text input currently holds focus (`M0.1`, `M0.2`).
class TextFocusPolicy {
  const TextFocusPolicy._();

  /// Returns `true` when [FocusManager.instance.primaryFocus] (or [overrideContext])
  /// belongs to an [EditableText] widget, has an [EditableText] ancestor/state,
  /// or sits inside a [StudioTextInputRegion].
  static bool isTextInputFocused([BuildContext? overrideContext]) {
    final BuildContext? context =
        overrideContext ?? FocusManager.instance.primaryFocus?.context;
    if (context == null) {
      return false;
    }
    return context.widget is EditableText ||
        context.findAncestorWidgetOfExactType<EditableText>() != null ||
        context.findAncestorStateOfType<EditableTextState>() != null ||
        StudioTextInputRegion.isWithin(context);
  }

  /// Returns `true` when Control or Meta (Command) is held down.
  static bool hasCommandOrControlModifier() {
    return HardwareKeyboard.instance.isControlPressed ||
        HardwareKeyboard.instance.isMetaPressed;
  }
}
