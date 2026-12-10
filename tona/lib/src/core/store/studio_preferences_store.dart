import 'dart:convert';
import 'dart:io' as io show Directory, File, Platform;

import 'package:flutter/foundation.dart' show kIsWeb;
import 'package:flutter/material.dart';

import '../models/code_pad_modes.dart';
import '../models/studio_preferences_models.dart';
import 'preferences_web_storage.dart';

export 'preferences_web_storage.dart' show clearWebPreferencesLocalStorageStub;

part 'studio_preferences_store_part.dart';

/// Active code editor consumer configuration wired from [UserPrefs] (M6.2).
class StudioEditorConfig {
  const StudioEditorConfig({
    required this.fontSize,
    required this.enableLigatures,
    required this.showMinimap,
    required this.relativeLineNumbers,
    this.startInCodeFirstMode = false,
    this.inlinePlayhead = true,
    this.inlineVizMode = CodePadInlineVizMode.compact,
  });

  final double fontSize;
  final bool enableLigatures;
  final bool showMinimap;
  final bool relativeLineNumbers;
  final bool startInCodeFirstMode;
  final bool inlinePlayhead;
  final CodePadInlineVizMode inlineVizMode;
}

/// Device-local hardware and display configuration persisted to `device_config.json` (M6.1).
class DeviceConfig {
  const DeviceConfig({
    this.audioOutputDeviceId = 'default',
    this.audioInputDeviceId = 'default',
    this.sampleRate = 48000,
    this.bufferSize = 128,
    this.enabledOutputChannels = const <bool>[true, true, true, true],
    this.inputChannelCount = 4,
    this.inputRoute = AudioInputRoute.defaultStereo,
    this.trackInputRoutes = const <String, AudioInputRoute>{},
    this.loadedWasmPlugins = const <WasmDspPluginDescriptor>[],
    this.masterMonitorTrimDb = 0.0,
    this.midiInputDeviceId = 'default',
    this.midiOutputDeviceId = 'default',
    this.enableMpe = true,
    this.sendMidiClock = false,
    this.midiCcLearnTable = const <String, int>{},
    this.uiScale = 1.0,
    this.highContrastOledMode = false,
    this.enableGpuShaderStage = true,
    this.fpsCap = 60,
    this.localStoragePath = '~/TonaProjects',
    this.serverAuthToken = '',
  });

  final String audioOutputDeviceId;
  final String audioInputDeviceId;
  final String midiInputDeviceId;
  final String midiOutputDeviceId;
  final String localStoragePath;
  final String serverAuthToken;
  final int sampleRate;
  final int bufferSize;
  final int fpsCap;
  final double masterMonitorTrimDb;
  final double uiScale;
  final bool enableMpe;
  final bool sendMidiClock;
  final bool highContrastOledMode;
  final bool enableGpuShaderStage;
  final List<bool> enabledOutputChannels;
  final int inputChannelCount;
  final AudioInputRoute inputRoute;
  final Map<String, AudioInputRoute> trackInputRoutes;
  final List<WasmDspPluginDescriptor> loadedWasmPlugins;
  final Map<String, int> midiCcLearnTable;

  int get uiLayoutScalePercent => (uiScale * 100).round();

  DeviceConfig copyWith({
    String? audioOutputDeviceId,
    String? audioInputDeviceId,
    int? sampleRate,
    int? bufferSize,
    List<bool>? enabledOutputChannels,
    int? inputChannelCount,
    AudioInputRoute? inputRoute,
    Map<String, AudioInputRoute>? trackInputRoutes,
    List<WasmDspPluginDescriptor>? loadedWasmPlugins,
    double? masterMonitorTrimDb,
    String? midiInputDeviceId,
    String? midiOutputDeviceId,
    bool? enableMpe,
    bool? sendMidiClock,
    Map<String, int>? midiCcLearnTable,
    double? uiScale,
    bool? highContrastOledMode,
    bool? enableGpuShaderStage,
    int? fpsCap,
    String? localStoragePath,
    String? serverAuthToken,
  }) => DeviceConfig(
    audioOutputDeviceId: audioOutputDeviceId ?? this.audioOutputDeviceId,
    audioInputDeviceId: audioInputDeviceId ?? this.audioInputDeviceId,
    sampleRate: sampleRate ?? this.sampleRate,
    bufferSize: bufferSize ?? this.bufferSize,
    enabledOutputChannels: enabledOutputChannels ?? this.enabledOutputChannels,
    inputChannelCount: inputChannelCount ?? this.inputChannelCount,
    inputRoute: inputRoute ?? this.inputRoute,
    trackInputRoutes: trackInputRoutes ?? this.trackInputRoutes,
    loadedWasmPlugins: loadedWasmPlugins ?? this.loadedWasmPlugins,
    masterMonitorTrimDb: masterMonitorTrimDb ?? this.masterMonitorTrimDb,
    midiInputDeviceId: midiInputDeviceId ?? this.midiInputDeviceId,
    midiOutputDeviceId: midiOutputDeviceId ?? this.midiOutputDeviceId,
    enableMpe: enableMpe ?? this.enableMpe,
    sendMidiClock: sendMidiClock ?? this.sendMidiClock,
    midiCcLearnTable: midiCcLearnTable ?? this.midiCcLearnTable,
    uiScale: uiScale ?? this.uiScale,
    highContrastOledMode: highContrastOledMode ?? this.highContrastOledMode,
    enableGpuShaderStage: enableGpuShaderStage ?? this.enableGpuShaderStage,
    fpsCap: fpsCap ?? this.fpsCap,
    localStoragePath: localStoragePath ?? this.localStoragePath,
    serverAuthToken:
        serverAuthToken != null ? serverAuthToken.trim() : this.serverAuthToken,
  );

  Map<String, dynamic> toJson() => <String, dynamic>{
    'audio_output_device_id': audioOutputDeviceId,
    'audio_input_device_id': audioInputDeviceId,
    'sample_rate': sampleRate,
    'buffer_size': bufferSize,
    'enabled_output_channels': enabledOutputChannels,
    'input_channel_count': inputChannelCount,
    'input_route': inputRoute.shortSpec,
    'track_input_routes': <String, String>{
      for (final entry in trackInputRoutes.entries)
        entry.key: entry.value.shortSpec,
    },
    'loaded_wasm_plugins': <Map<String, dynamic>>[
      for (final plugin in loadedWasmPlugins) plugin.toJson(),
    ],
    'master_monitor_trim_db': masterMonitorTrimDb,
    'midi_input_device_id': midiInputDeviceId,
    'midi_output_device_id': midiOutputDeviceId,
    'enable_mpe': enableMpe,
    'send_midi_clock': sendMidiClock,
    'midi_cc_learn_table': midiCcLearnTable,
    'ui_scale': uiScale,
    'high_contrast_oled_mode': highContrastOledMode,
    'enable_gpu_shader_stage': enableGpuShaderStage,
    'fps_cap': fpsCap,
    'local_storage_path': localStoragePath,
    'server_auth_token': serverAuthToken,
  };

  factory DeviceConfig.fromJson(Map<String, dynamic> json) {
    final rawRoute = json['input_route'] as String?;
    final parsedRoute =
        (rawRoute != null ? AudioInputRoute.tryParse(rawRoute) : null) ??
        AudioInputRoute.defaultStereo;
    final rawTrackMap = json['track_input_routes'];
    final parsedTracks = <String, AudioInputRoute>{};
    if (rawTrackMap is Map<String, dynamic>) {
      for (final entry in rawTrackMap.entries) {
        final spec = entry.value;
        if (spec is String) {
          final parsed = AudioInputRoute.tryParse(spec);
          if (parsed != null) {
            parsedTracks[entry.key] = parsed;
          }
        }
      }
    }
    final rawPlugins = json['loaded_wasm_plugins'];
    final parsedPlugins = <WasmDspPluginDescriptor>[
      if (rawPlugins is List<dynamic>)
        for (final item in rawPlugins)
          if (item is Map<String, dynamic>)
            WasmDspPluginDescriptor.fromJson(item),
    ];
    final rawInCh =
        (json['input_channel_count'] as num? ?? json['input_channels'] as num?)
            ?.toInt() ??
        4;
    return DeviceConfig(
      audioOutputDeviceId:
          json['audio_output_device_id'] as String? ?? 'default',
      audioInputDeviceId: json['audio_input_device_id'] as String? ?? 'default',
      sampleRate: json['sample_rate'] as int? ?? 48000,
      bufferSize: json['buffer_size'] as int? ?? 128,
      enabledOutputChannels:
          (json['enabled_output_channels'] as List<dynamic>?)
              ?.map((e) => e as bool)
              .toList() ??
          const <bool>[true, true, true, true],
      inputChannelCount: rawInCh.clamp(1, kMaxAudioInputChannels),
      inputRoute: parsedRoute,
      trackInputRoutes: Map<String, AudioInputRoute>.unmodifiable(parsedTracks),
      loadedWasmPlugins: List<WasmDspPluginDescriptor>.unmodifiable(
        parsedPlugins,
      ),
      masterMonitorTrimDb:
          (json['master_monitor_trim_db'] as num?)?.toDouble() ?? 0.0,
      midiInputDeviceId: json['midi_input_device_id'] as String? ?? 'default',
      midiOutputDeviceId: json['midi_output_device_id'] as String? ?? 'default',
      enableMpe: json['enable_mpe'] as bool? ?? true,
      sendMidiClock: json['send_midi_clock'] as bool? ?? false,
      midiCcLearnTable:
          (json['midi_cc_learn_table'] as Map<String, dynamic>?)?.map(
            (k, v) => MapEntry<String, int>(k, v as int),
          ) ??
          const <String, int>{},
      uiScale: (json['ui_scale'] as num?)?.toDouble() ?? 1.0,
      highContrastOledMode: json['high_contrast_oled_mode'] as bool? ?? false,
      enableGpuShaderStage: json['enable_gpu_shader_stage'] as bool? ?? true,
      fpsCap: json['fps_cap'] as int? ?? 60,
      localStoragePath:
          json['local_storage_path'] as String? ?? '~/TonaProjects',
      serverAuthToken: (json['server_auth_token'] as String?)?.trim() ?? '',
    );
  }
}

/// Default local OpenAI-compatible / Ollama endpoint URL (`11434`).
const String kDefaultLocalAgentEndpointUrl = 'http://127.0.0.1:11434';

/// User-local preferences persisted to `user_prefs.json` (M6.1).
class UserPrefs {
  const UserPrefs({
    this.themePreset = StudioThemePreset.nordicObsidian,
    this.accentColor = const Color(0xFF00E5FF),
    this.fontSize = 13.5,
    this.editorLigatures = true,
    this.editorMinimap = true,
    this.editorRelativeLineNumbers = false,
    this.startInCodeFirstMode = false,
    this.editorInlinePlayhead = true,
    this.editorInlineVizMode = CodePadInlineVizMode.compact,
    this.keymapProfile = kDefaultStudioKeymapProfile,
    this.customKeyBindings = const <String, String>{},
    this.displayName = 'Producer',
    this.avatar = 'default_avatar.png',
    this.agentEndpointUrl = '',
    this.agentModelName = 'auto',
    this.autoGenerateAuditionSnippet = true,
    this.streamTokenSpeed = 60,
  });

  final StudioThemePreset themePreset;
  final Color accentColor;
  final double fontSize;
  final bool editorLigatures;
  final bool editorMinimap;
  final bool editorRelativeLineNumbers;
  final bool startInCodeFirstMode;
  final bool editorInlinePlayhead;
  final CodePadInlineVizMode editorInlineVizMode;
  final bool autoGenerateAuditionSnippet;
  final String keymapProfile;
  final String displayName;
  final String avatar;
  final String agentEndpointUrl;
  final String agentModelName;
  final Map<String, String> customKeyBindings;
  final int streamTokenSpeed;

  String get activeKeymapProfile => keymapProfile;
  Map<String, String> get keyBindings => customKeyBindings;

  UserPrefs copyWith({
    StudioThemePreset? themePreset,
    Color? accentColor,
    double? fontSize,
    bool? editorLigatures,
    bool? editorMinimap,
    bool? editorRelativeLineNumbers,
    bool? startInCodeFirstMode,
    bool? editorInlinePlayhead,
    CodePadInlineVizMode? editorInlineVizMode,
    String? keymapProfile,
    Map<String, String>? customKeyBindings,
    String? displayName,
    String? avatar,
    String? agentEndpointUrl,
    String? agentModelName,
    bool? autoGenerateAuditionSnippet,
    int? streamTokenSpeed,
  }) => UserPrefs(
    themePreset: themePreset ?? this.themePreset,
    accentColor: accentColor ?? this.accentColor,
    fontSize: fontSize ?? this.fontSize,
    editorLigatures: editorLigatures ?? this.editorLigatures,
    editorMinimap: editorMinimap ?? this.editorMinimap,
    editorRelativeLineNumbers:
        editorRelativeLineNumbers ?? this.editorRelativeLineNumbers,
    startInCodeFirstMode: startInCodeFirstMode ?? this.startInCodeFirstMode,
    editorInlinePlayhead: editorInlinePlayhead ?? this.editorInlinePlayhead,
    editorInlineVizMode: editorInlineVizMode ?? this.editorInlineVizMode,
    keymapProfile: keymapProfile ?? this.keymapProfile,
    customKeyBindings: customKeyBindings ?? this.customKeyBindings,
    displayName: displayName ?? this.displayName,
    avatar: avatar ?? this.avatar,
    agentEndpointUrl: agentEndpointUrl ?? this.agentEndpointUrl,
    agentModelName: agentModelName ?? this.agentModelName,
    autoGenerateAuditionSnippet:
        autoGenerateAuditionSnippet ?? this.autoGenerateAuditionSnippet,
    streamTokenSpeed: streamTokenSpeed ?? this.streamTokenSpeed,
  );

  Map<String, dynamic> toJson() => <String, dynamic>{
    'theme_preset': themePreset.name,
    'accent_color': accentColor.toARGB32(),
    'font_size': fontSize,
    'editor_ligatures': editorLigatures,
    'editor_minimap': editorMinimap,
    'editor_relative_line_numbers': editorRelativeLineNumbers,
    CodePadConstants.prefKeyStartInCodeFirstMode: startInCodeFirstMode,
    CodePadConstants.prefKeyInlinePlayhead: editorInlinePlayhead,
    CodePadConstants.prefKeyInlineVizMode: editorInlineVizMode.wireValue,
    'keymap_profile': keymapProfile,
    'custom_key_bindings': customKeyBindings,
    'display_name': displayName,
    'avatar': avatar,
    'agent_endpoint_url': agentEndpointUrl,
    'agent_model_name': agentModelName,
    'auto_generate_audition_snippet': autoGenerateAuditionSnippet,
    'stream_token_speed': streamTokenSpeed,
  };

  factory UserPrefs.fromJson(Map<String, dynamic> json) => UserPrefs(
    themePreset:
        json['theme_preset'] is String
            ? StudioThemePreset.fromName(json['theme_preset'] as String)
            : StudioThemePreset.nordicObsidian,
    accentColor:
        json['accent_color'] != null
            ? Color(json['accent_color'] as int)
            : const Color(0xFF00E5FF),
    fontSize: (json['font_size'] as num?)?.toDouble() ?? 13.5,
    editorLigatures: json['editor_ligatures'] as bool? ?? true,
    editorMinimap: json['editor_minimap'] as bool? ?? true,
    editorRelativeLineNumbers:
        json['editor_relative_line_numbers'] as bool? ?? false,
    startInCodeFirstMode:
        json[CodePadConstants.prefKeyStartInCodeFirstMode] as bool? ?? false,
    editorInlinePlayhead:
        json[CodePadConstants.prefKeyInlinePlayhead] as bool? ?? true,
    editorInlineVizMode: CodePadInlineVizMode.fromWire(
      json[CodePadConstants.prefKeyInlineVizMode] as String?,
    ),
    keymapProfile: migrateStudioKeymapProfileLabel(
      json['keymap_profile'] as String?,
    ),
    customKeyBindings:
        (json['custom_key_bindings'] as Map<String, dynamic>?)?.map(
          (k, v) => MapEntry<String, String>(k, v.toString()),
        ) ??
        const <String, String>{},
    displayName: json['display_name'] as String? ?? 'Producer',
    avatar: json['avatar'] as String? ?? 'default_avatar.png',
    agentEndpointUrl: json['agent_endpoint_url'] as String? ?? '',
    agentModelName: json['agent_model_name'] as String? ?? 'auto',
    autoGenerateAuditionSnippet:
        json['auto_generate_audition_snippet'] as bool? ?? true,
    streamTokenSpeed: json['stream_token_speed'] as int? ?? 60,
  );
}

/// Project-scoped preferences persisted to `project.json` and synced to collaborators (M6.1).
class ProjectPrefs {
  const ProjectPrefs({
    this.bpm = 128.0,
    this.meter = '4/4',
    this.root = 'C',
    this.scale = 'minor',
    this.groove = 'straight',
    this.defaultLaunchQuantize = '1 Bar',
    this.defaultWarpAlgorithm = WarpAlgorithm.complexPro,
    this.projectTitle = 'Untitled',
    this.autoDuckMasterOnClip = false,
  });

  final double bpm;
  final String meter;
  final String root;
  final String scale;
  final String groove;
  final String defaultLaunchQuantize;
  final WarpAlgorithm defaultWarpAlgorithm;
  final String projectTitle;
  final bool autoDuckMasterOnClip;

  String get defaultQuantizeGrid => defaultLaunchQuantize;

  ProjectPrefs copyWith({
    double? bpm,
    String? meter,
    String? root,
    String? scale,
    String? groove,
    String? defaultLaunchQuantize,
    WarpAlgorithm? defaultWarpAlgorithm,
    String? projectTitle,
    bool? autoDuckMasterOnClip,
  }) => ProjectPrefs(
    bpm: bpm ?? this.bpm,
    meter: meter ?? this.meter,
    root: root ?? this.root,
    scale: scale ?? this.scale,
    groove: groove ?? this.groove,
    defaultLaunchQuantize: defaultLaunchQuantize ?? this.defaultLaunchQuantize,
    defaultWarpAlgorithm: defaultWarpAlgorithm ?? this.defaultWarpAlgorithm,
    projectTitle: projectTitle ?? this.projectTitle,
    autoDuckMasterOnClip: autoDuckMasterOnClip ?? this.autoDuckMasterOnClip,
  );

  Map<String, dynamic> toJson() => <String, dynamic>{
    'bpm': bpm,
    'meter': meter,
    'root': root,
    'scale': scale,
    'groove': groove,
    'default_launch_quantize': defaultLaunchQuantize,
    'default_warp_algorithm': defaultWarpAlgorithm.name,
    'project_title': projectTitle,
    'auto_duck_master_on_clip': autoDuckMasterOnClip,
  };

  factory ProjectPrefs.fromJson(Map<String, dynamic> json) => ProjectPrefs(
    bpm: (json['bpm'] as num?)?.toDouble() ?? 128.0,
    meter: json['meter'] as String? ?? '4/4',
    root: json['root'] as String? ?? 'C',
    scale: json['scale'] as String? ?? 'minor',
    groove: json['groove'] as String? ?? 'straight',
    defaultLaunchQuantize:
        json['default_launch_quantize'] as String? ?? '1 Bar',
    defaultWarpAlgorithm: WarpAlgorithm.values.firstWhere(
      (w) => w.name == json['default_warp_algorithm'],
      orElse: () => WarpAlgorithm.complexPro,
    ),
    projectTitle: json['project_title'] as String? ?? 'Untitled',
    autoDuckMasterOnClip: json['auto_duck_master_on_clip'] as bool? ?? false,
  );
}
