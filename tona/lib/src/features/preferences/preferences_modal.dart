import 'dart:async';
import 'dart:convert';
import 'dart:io';

import 'package:flutter/foundation.dart';
import 'package:flutter/material.dart';
import 'package:flutter/services.dart';

import '../../core/bridge/tona_studio_controller.dart';
import '../../core/constants/app_constants.dart';
import '../../core/icons/tona_icons.dart';
import '../../core/input/keymap_controller.dart'
    hide KeymapController, KeymapProfile, KeymapConflict;
import '../../core/keymap/keymap_controller.dart';
import '../../core/models/studio_preferences_models.dart';
import '../../core/widgets/tactile_log_fader.dart';
import '../../core/widgets/tactile_rotary_knob.dart';
import '../export/export_studio_modal.dart'
    show renderStudioShaderVideoArtifact;
import '../midi/midi_hardware_service.dart';
import '../midi/midi_models.dart';
import '../palette/command_palette_modal.dart' show formatShortcutBadge;
import '../visualizers_and_collab/visualizers_and_collab_panel.dart'
    show TonaVideoScenePreset;
import 'studio_export_file_saver.dart';
import 'theme_manager.dart';
import 'wasm_plugin_browser_bridge_stub.dart'
    if (dart.library.js_interop) 'wasm_plugin_browser_bridge_web.dart'
    as wasm_plugin_bridge;

export '../../core/widgets/tactile_log_fader.dart';
export 'studio_export_file_saver.dart';

part 'preferences_modal_collab_tabs_part.dart';
part 'preferences_modal_keymap_part.dart';
part 'preferences_modal_audio_tabs_part.dart';
part 'preferences_modal_video_export_part.dart';
part 'preferences_modal_display_part.dart';
part 'preferences_modal_agent_plugins_part.dart';

const BoxDecoration _kPrefTransparentBadgeDeco = BoxDecoration(
  color: Colors.transparent,
  borderRadius: BorderRadius.all(Radius.circular(5.0)),
  border: Border.fromBorderSide(
    BorderSide(color: Colors.transparent, width: 0.8),
  ),
);

/// Comprehensive Preferences and Hardware Configuration Modal Dialog.
class PreferencesModal extends StatefulWidget {
  const PreferencesModal({
    super.key,
    required this.initialPreferences,
    required this.onSavePreferences,
    this.availableModels = const <String>['auto'],
    this.onPlayTestTone,
    this.httpGetOverride,
    this.controller,
    this.onClose,
    this.fileSaverOverride,
    this.importFileProvider,
    this.initialTabName,
    this.isWebOverride,
    this.wasmPluginFileProvider,
  });

  final StudioPreferences initialPreferences;
  final ValueChanged<StudioPreferences> onSavePreferences;
  final List<String> availableModels;
  final VoidCallback? onPlayTestTone;
  final Future<String> Function(String url)? httpGetOverride;
  final TonaStudioController? controller;
  final VoidCallback? onClose;
  final void Function(String filename, List<int> bytes, String mimeType)?
  fileSaverOverride;
  final Future<List<int>?> Function(String fileExtension)? importFileProvider;
  final String? initialTabName;
  final bool? isWebOverride;
  final Future<({String name, Uint8List bytes})?> Function()?
  wasmPluginFileProvider;

  static List<String> parseAgentStatusOrModelsJson(String responseBody) {
    try {
      final Object? decoded = jsonDecode(responseBody);
      if (decoded is Map<String, Object?> && decoded['models'] is List) {
        final rawList = decoded['models']! as List<Object?>;
        final parsed = <String>[
          for (final Object? item in rawList)
            if (item is String && item.trim().isNotEmpty) item.trim(),
        ];
        if (parsed.isNotEmpty) return parsed;
      }
    } on FormatException {
      // Fall through to StudioPreferences.parseModelsEndpointJson.
    }
    return StudioPreferences.parseModelsEndpointJson(responseBody);
  }

  static Future<StudioPreferences?> show(
    BuildContext context, {
    required StudioPreferences currentPreferences,
    required ValueChanged<StudioPreferences> onSavePreferences,
    List<String> availableModels = const <String>['auto'],
    VoidCallback? onPlayTestTone,
    Future<String> Function(String url)? httpGetOverride,
    TonaStudioController? controller,
    VoidCallback? onClose,
    void Function(String filename, List<int> bytes, String mimeType)?
    fileSaverOverride,
    Future<List<int>?> Function(String fileExtension)? importFileProvider,
    String? initialTabName,
    bool? isWebOverride,
  }) {
    if (Navigator.maybeOf(context) == null) {
      return Future<StudioPreferences?>.value();
    }
    final scoped = StudioThemeScope.maybeOf(context);
    return showDialog<StudioPreferences>(
      context: context,
      barrierDismissible: true,
      builder: (BuildContext context) {
        final modal = PreferencesModal(
          initialPreferences: currentPreferences,
          onSavePreferences: onSavePreferences,
          availableModels: availableModels,
          onPlayTestTone: onPlayTestTone,
          httpGetOverride: httpGetOverride,
          controller: controller,
          onClose: onClose,
          fileSaverOverride: fileSaverOverride,
          importFileProvider: importFileProvider,
          initialTabName: initialTabName,
          isWebOverride: isWebOverride,
        );
        if (scoped == null) return modal;
        return StudioThemeScope(
          theme: scoped.theme,
          themeManager: scoped.themeManager,
          child: modal,
        );
      },
    );
  }

  @override
  State<PreferencesModal> createState() => _PreferencesModalState();
}

enum _PrefTab {
  display('Display & Input', 'Display', TonaIcon.monitor),
  theme('Theme & Colors', 'Theme', TonaIcon.palette),
  audio('Audio Engine', 'Audio', TonaIcon.equalizer),
  midi('MIDI & Link', 'MIDI', TonaIcon.piano),
  workspace('Files & Export', 'Files', TonaIcon.musicLibrary),
  plugins('Plugins & Remote VST', 'Plugins', TonaIcon.sliders),
  warp('Record & Warp', 'Warp', TonaIcon.waveform),
  video('Video & Stem Export', 'Video', TonaIcon.monitor),
  collab('Collaboration', 'Collab', TonaIcon.hub),
  agent('AI Co-Producer', 'AI', TonaIcon.sparkles),
  keymap('Shortcuts', 'Keys', TonaIcon.sliders);

  const _PrefTab(this.label, this.compactLabel, this.icon);
  final String label, compactLabel;
  final TonaIcon icon;
}

class _PreferencesModalState extends State<PreferencesModal> {
  late StudioPreferences _prefs;
  _PrefTab _activeTab = _PrefTab.audio;
  bool _isPlayingTestTone = false;
  late Set<String> _routingMatrix;
  List<String> _discoveredModels = const <String>[];
  String _modelDiscoveryStatus = 'Ready to discover models from /v1/models';
  String? _discoveryError;
  int _selectedBitDepth = 16;
  StudioAudioExportFormat _selectedAudioFormat = StudioAudioExportFormat.wav;
  int _selectedExportSampleRate = 44100;
  StudioAudioDitherMode _selectedExportDither = StudioAudioDitherMode.off;
  StudioAudioNormalizationMode _selectedExportNormalize =
      StudioAudioNormalizationMode.off;
  String _selectedExportRange = 'full';
  String _selectedExportTrack = 'all';
  bool _appendMidiOnImport = false;
  bool _isExporting = false;
  String? _lastExportStatus;
  String? _lastImportError;
  String? _wasmPluginError;
  late KeymapController _keymapEngine;
  TonaVideoExportAspectRatio _videoExportAspectRatio =
      TonaVideoExportAspectRatio.landscape16x9;
  int _videoExportFps = 30;
  TonaVideoScenePreset? _videoExportPreset;
  final Map<String, Timer> _pendingDoubleTapTimers = <String, Timer>{};
  final ScrollController _compactTabScrollController = ScrollController();
  double? _compactPhoneTabPitch;
  final Map<_PrefTab, GlobalKey> _compactTabKeys = <_PrefTab, GlobalKey>{
    for (final _PrefTab tab in _PrefTab.values)
      tab: GlobalKey(debugLabel: 'pref_compact_tab_anchor_${tab.name}'),
  };
  bool _wasCompactLayout = false;
  Animation<double>? _routeAnimation;

  StudioThemeMode? _initialThemeMode;
  KeymapProfilePreset? _initialKeymapPreset;
  Map<String, String> _initialCustomActionBindings = const <String, String>{};
  KnobDragMode _initialKnobDragMode = KnobDragMode.vertical;
  bool _initialDoubleClickReset = true;
  bool _initialEnableTouchGestures = true;
  bool _initialCalibrationTestTone = false;
  bool _initialAbletonLink = false;
  SessionRole _initialSessionRole = SessionRole.owner;

  static _PrefTab? _resolveTabFromName(String? name) {
    if (name == null) return null;
    if (name == 'video_export') return _PrefTab.video;
    for (final tab in _PrefTab.values) {
      if (tab.name == name) return tab;
    }
    return null;
  }

  void _scheduleScrollActiveCompactTabIntoView() {
    WidgetsBinding.instance.addPostFrameCallback((_) {
      if (!mounted || !_compactTabScrollController.hasClients) return;
      final tabCtx = _compactTabKeys[_activeTab]?.currentContext;
      if (tabCtx == null || !tabCtx.mounted) return;
      final scrollable = Scrollable.maybeOf(tabCtx);
      if (scrollable == null || !scrollable.mounted) return;
      final tabBox = tabCtx.findRenderObject();
      final scrollBox = scrollable.context.findRenderObject();
      if (tabBox is! RenderBox ||
          scrollBox is! RenderBox ||
          !tabBox.hasSize ||
          !scrollBox.hasSize) {
        return;
      }
      final tabLeft = tabBox.localToGlobal(Offset.zero, ancestor: scrollBox).dx;
      final tabWidth = tabBox.size.width;
      final tabRight = tabLeft + tabWidth;
      final viewportWidth = scrollBox.size.width;
      if (tabLeft >= -0.5 && tabRight <= viewportWidth + 0.5) {
        return;
      }
      final pos = _compactTabScrollController.position;
      final contentLeft = pos.pixels + tabLeft;
      final pitch = _compactPhoneTabPitch;
      double desired;
      if (pitch != null && pitch > 20.0) {
        if (tabLeft < 0.0) {
          desired = (contentLeft / pitch).floorToDouble() * pitch;
        } else {
          final rightAligned = contentLeft + tabWidth - viewportWidth;
          desired = (rightAligned / pitch).ceilToDouble() * pitch;
        }
      } else {
        desired =
            tabWidth <= viewportWidth
                ? contentLeft - (viewportWidth - tabWidth) * 0.5
                : contentLeft;
      }
      final clamped = desired.clamp(pos.minScrollExtent, pos.maxScrollExtent);
      if ((clamped - pos.pixels).abs() > 0.5) {
        pos.jumpTo(clamped);
      }
    });
  }

  void _selectTab(_PrefTab tab) {
    setState(() => _activeTab = tab);
    if (tab == _PrefTab.agent) {
      unawaited(_discoverEndpointModels());
    }
    _scheduleScrollActiveCompactTabIntoView();
  }

  VoidCallback _bindTapWithDoubleTap(
    String tapId, {
    required VoidCallback onTap,
    required VoidCallback onDoubleTap,
  }) => () {
    final existing = _pendingDoubleTapTimers.remove(tapId);
    if (existing != null && existing.isActive) {
      existing.cancel();
      onDoubleTap();
      return;
    }
    _pendingDoubleTapTimers[tapId] = Timer(
      const Duration(milliseconds: 280),
      () => _pendingDoubleTapTimers.remove(tapId),
    );
    onTap();
  };

  bool _didFinishModal = false;
  bool get _isWeb => widget.isWebOverride ?? kIsWeb;

  void _commitCurrentPreferences() {
    if (_didFinishModal) return;
    _didFinishModal = true;
    final mergedBindings = Map<String, String>.of(
      _keymapEngine.customActionBindings,
    );
    final enabledOutputs = List<bool>.generate(
      4,
      (int r) => List<int>.generate(
        4,
        (int c) => c,
      ).any((int c) => _routingMatrix.contains('${r}_$c')),
    );
    final canonicalProfileName = _keymapEngine.activeProfile.displayName;
    _prefs = _prefs.copyWith(
      audio: _prefs.audio.copyWith(
        channelRoutingMatrix: Set<String>.from(_routingMatrix),
        enabledOutputChannels: enabledOutputs,
      ),
      display: _prefs.display.copyWith(keymapProfile: canonicalProfileName),
      user: _prefs.user.copyWith(
        keymapProfile: canonicalProfileName,
        customKeyBindings: mergedBindings,
      ),
    );
    TactileRotaryKnob.activeDefaultDragMode = _prefs.display.knobDragMode;
    TactileRotaryKnob.activeDefaultDoubleClickReset =
        _prefs.display.doubleClickResetToDefault;
    TactileLogFader.activeDefaultDoubleClickReset =
        _prefs.display.doubleClickResetToDefault;
    TactileLogFader.activeDefaultEnableTouchGestures =
        _prefs.display.enableTouchGestures;
    final ctrl = widget.controller;
    if (ctrl != null) {
      final chosenMode =
          StudioThemeMode.values
              .where((m) => m.name == _prefs.theme.themePreset.name)
              .firstOrNull;
      if (chosenMode != null && ctrl.themeManager.theme.mode != chosenMode) {
        ctrl.setTheme(chosenMode);
      }
      ctrl.toggleLinkSync(_prefs.midi.enableAbletonLink);
      ctrl.setActiveSessionRole(_prefs.collab.defaultSessionRole);
      ctrl.keymapController.setProfile(_keymapEngine.activeProfile.toPreset);
      ctrl.updatePreferences(_prefs);
    }
    widget.onSavePreferences(_prefs);
  }

  void _handleCommitAndClose(BuildContext context) {
    _commitCurrentPreferences();
    final closeCb = widget.onClose;
    if (closeCb != null) {
      closeCb();
    } else {
      Navigator.maybeOf(context)?.maybePop(_prefs);
    }
  }

  void _handleCancelAndClose(BuildContext context) {
    _didFinishModal = true;
    TactileRotaryKnob.activeDefaultDragMode = _initialKnobDragMode;
    TactileRotaryKnob.activeDefaultDoubleClickReset = _initialDoubleClickReset;
    TactileLogFader.activeDefaultDoubleClickReset = _initialDoubleClickReset;
    TactileLogFader.activeDefaultEnableTouchGestures =
        _initialEnableTouchGestures;
    final ctrl = widget.controller;
    if (ctrl != null) {
      final initTheme = _initialThemeMode;
      if (initTheme != null && ctrl.themeManager.theme.mode != initTheme) {
        ctrl.setTheme(initTheme);
      }
      final km = ctrl.keymapController;
      for (final chord in km.customActionBindings.values.toList()) {
        km.unbindShortcut(chord);
      }
      final initKm = _initialKeymapPreset;
      if (initKm != null) {
        km.setProfile(initKm);
      }
      for (final entry in _initialCustomActionBindings.entries) {
        final act = StudioShortcutAction.fromActionId(entry.key);
        if (act != null && entry.value.trim().isNotEmpty) {
          km.bindCustomShortcut(entry.value.trim(), act);
        }
      }
      if (ctrl.calibrationTestToneActive != _initialCalibrationTestTone) {
        ctrl.toggleCalibrationTestTone();
      }
      ctrl.toggleLinkSync(_initialAbletonLink);
      ctrl.setActiveSessionRole(_initialSessionRole);
    }
    final closeCb = widget.onClose;
    if (closeCb != null) {
      closeCb();
    } else {
      Navigator.maybeOf(context)?.maybePop();
    }
  }

  Future<void> _handleFileSave(
    String filename,
    List<int> bytes,
    String mimeType,
  ) async {
    final saver = widget.fileSaverOverride;
    if (saver != null) {
      saver(filename, bytes, mimeType);
      return;
    }
    await StudioExportFileSaver.saveOrDownload(
      filename: filename,
      bytes: bytes,
      mimeType: mimeType,
      desktopStorageDir: widget.controller?.bridge.storageDirPath,
    );
  }

  void updateState(VoidCallback fn) {
    if (mounted) {
      setState(fn);
    }
  }

  @override
  void initState() {
    super.initState();
    _prefs = widget.initialPreferences;
    _initialKnobDragMode = TactileRotaryKnob.activeDefaultDragMode;
    _initialDoubleClickReset = TactileRotaryKnob.activeDefaultDoubleClickReset;
    _initialEnableTouchGestures =
        widget.initialPreferences.display.enableTouchGestures;
    TactileLogFader.activeDefaultEnableTouchGestures =
        _initialEnableTouchGestures;
    _initialThemeMode =
        widget.controller?.themeManager.theme.mode ??
        StudioThemeMode.values
            .where(
              (m) => m.name == widget.initialPreferences.theme.themePreset.name,
            )
            .firstOrNull;
    _initialKeymapPreset = widget.controller?.keymapController.activeProfile;
    _initialCustomActionBindings = Map<String, String>.from(
      widget.controller?.keymapController.customActionBindings ??
          const <String, String>{},
    );
    _initialCalibrationTestTone =
        widget.controller?.calibrationTestToneActive ?? false;
    _initialAbletonLink = widget.initialPreferences.midi.enableAbletonLink;
    _initialSessionRole = widget.initialPreferences.collab.defaultSessionRole;
    _videoExportPreset = null;
    final initialResolved = _resolveTabFromName(widget.initialTabName);
    if (initialResolved != null) {
      _activeTab = initialResolved;
    }
    _routingMatrix = Set<String>.from(
      widget.initialPreferences.audio.channelRoutingMatrix,
    );
    _isPlayingTestTone = _initialCalibrationTestTone;
    _discoveredModels = widget.availableModels;
    final initialProfileName =
        widget.initialPreferences.user.keymapProfile.isNotEmpty
            ? widget.initialPreferences.user.keymapProfile
            : widget.initialPreferences.display.keymapProfile;
    _keymapEngine = KeymapController(
      initialProfile: KeymapProfile.fromName(initialProfileName),
    );
    for (final entry
        in widget.initialPreferences.user.customKeyBindings.entries) {
      final action =
          StudioShortcutAction.fromActionId(entry.key) ??
          (entry.key == 'split_clip'
              ? StudioShortcutAction.splitAtPlayhead
              : null);
      if (action != null && entry.value.trim().isNotEmpty) {
        _keymapEngine.bindShortcut(entry.value.trim(), action, notify: false);
        widget.controller?.keymapController.bindShortcut(
          entry.value.trim(),
          action,
          notify: false,
        );
      }
    }
    if (_activeTab == _PrefTab.agent) {
      WidgetsBinding.instance.addPostFrameCallback((_) {
        if (mounted) {
          unawaited(_discoverEndpointModels());
        }
      });
    }
    _scheduleScrollActiveCompactTabIntoView();
  }

  void _onRouteAnimationStatus(AnimationStatus status) {
    if (status == AnimationStatus.completed) {
      _schedulePostTransitionSemanticsSync();
    }
  }

  void _schedulePostTransitionSemanticsSync() {
    WidgetsBinding.instance.addPostFrameCallback((_) {
      if (!mounted) return;
      setState(() {});
      void markSubtree(RenderObject? ro) {
        if (ro == null) return;
        ro.markNeedsSemanticsUpdate();
        ro.visitChildren(markSubtree);
      }

      final rootRo = context.findRenderObject();
      markSubtree(rootRo);
      RenderObject? anc = rootRo?.parent;
      while (anc != null) {
        anc.markNeedsSemanticsUpdate();
        anc = anc.parent;
      }
      _scheduleScrollActiveCompactTabIntoView();
    });
  }

  @override
  void didChangeDependencies() {
    super.didChangeDependencies();
    final nextAnim = ModalRoute.of(context)?.animation;
    if (!identical(_routeAnimation, nextAnim)) {
      _routeAnimation?.removeStatusListener(_onRouteAnimationStatus);
      _routeAnimation = nextAnim;
      if (nextAnim != null) {
        nextAnim.addStatusListener(_onRouteAnimationStatus);
        if (nextAnim.status == AnimationStatus.completed) {
          _schedulePostTransitionSemanticsSync();
        }
      }
    }
  }

  @override
  void didUpdateWidget(covariant PreferencesModal oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (oldWidget.initialPreferences != widget.initialPreferences) {
      _prefs = widget.initialPreferences;
      _routingMatrix = Set<String>.from(
        widget.initialPreferences.audio.channelRoutingMatrix,
      );
    }
    if (oldWidget.availableModels != widget.availableModels) {
      _discoveredModels = widget.availableModels;
    }
    if (oldWidget.initialTabName != widget.initialTabName) {
      final nextTab = _resolveTabFromName(widget.initialTabName);
      if (nextTab != null) {
        _activeTab = nextTab;
      }
    }
    if (oldWidget.initialTabName != widget.initialTabName &&
        widget.initialTabName != null) {
      final resolved = _resolveTabFromName(widget.initialTabName);
      if (resolved != null) {
        _activeTab = resolved;
      }
      if (_activeTab == _PrefTab.agent) {
        unawaited(_discoverEndpointModels());
      }
      _scheduleScrollActiveCompactTabIntoView();
    }
  }

  @override
  void dispose() {
    _routeAnimation?.removeStatusListener(_onRouteAnimationStatus);
    _routeAnimation = null;
    for (final timer in _pendingDoubleTapTimers.values) {
      timer.cancel();
    }
    _pendingDoubleTapTimers.clear();
    _compactTabScrollController.dispose();
    _keymapEngine.dispose();
    super.dispose();
  }

  void _updatePrefs(StudioPreferences updated) {
    setState(() {
      _prefs = updated;
    });
  }

  void _resetAllPreferencesToDefaults() {
    updateState(() {
      _prefs = const StudioPreferences();
      _routingMatrix = Set<String>.from(_prefs.audio.channelRoutingMatrix);
      _isPlayingTestTone = false;
      _selectedBitDepth = 16;
      _selectedAudioFormat = StudioAudioExportFormat.wav;
      _selectedExportSampleRate = 44100;
      _selectedExportDither = StudioAudioDitherMode.off;
      _selectedExportNormalize = StudioAudioNormalizationMode.off;
      _selectedExportRange = 'full';
      _selectedExportTrack = 'all';
      _videoExportAspectRatio = TonaVideoExportAspectRatio.landscape16x9;
      _videoExportFps = 30;
      _videoExportPreset = null;
      _lastImportError = null;
      _lastExportStatus = null;
      TactileRotaryKnob.activeDefaultDragMode = _prefs.display.knobDragMode;
      TactileRotaryKnob.activeDefaultDoubleClickReset =
          _prefs.display.doubleClickResetToDefault;
      TactileLogFader.activeDefaultDoubleClickReset =
          _prefs.display.doubleClickResetToDefault;
      TactileLogFader.activeDefaultEnableTouchGestures =
          _prefs.display.enableTouchGestures;
      final km = widget.controller?.keymapController;
      if (km != null) {
        for (final chord in km.customActionBindings.values.toList()) {
          km.unbindShortcut(chord);
        }
        km.setProfile(
          KeymapProfile.fromName(_prefs.display.keymapProfile).toPreset,
        );
      }
      _keymapEngine.dispose();
      _keymapEngine = KeymapController(
        initialProfile: KeymapProfile.fromName(_prefs.display.keymapProfile),
      );
    });
  }

  StudioThemeData get _studioTheme {
    final ctrl = widget.controller;
    if (ctrl == null) {
      final chosenMode =
          StudioThemeMode.values
              .where((m) => m.name == _prefs.theme.themePreset.name)
              .firstOrNull;
      if (_prefs.theme.themePreset !=
              widget.initialPreferences.theme.themePreset &&
          chosenMode != null) {
        return chosenMode.themeData;
      }
      return StudioThemeScope.resolveEffective(
        context,
        fallbackPreset: _prefs.theme.themePreset,
      );
    }
    final resolved = StudioThemeScope.resolveEffective(
      context,
      fallbackPreset: _prefs.theme.themePreset,
      explicit: ctrl.themeManager.theme,
    );
    final userSwitchedThemeInModal =
        _prefs.theme.themePreset !=
            widget.initialPreferences.theme.themePreset &&
        ctrl.themeManager.theme.mode.name == _prefs.theme.themePreset.name;
    return userSwitchedThemeInModal ? ctrl.themeManager.theme : resolved;
  }

  Color get _activeCyan =>
      (_studioTheme.mode == StudioThemeMode.abletonLight ||
              _studioTheme.background.computeLuminance() > 0.45)
          ? const Color(0xFF075985)
          : _studioTheme.accentCyan;

  @override
  Widget build(BuildContext context) {
    return ListenableBuilder(
      listenable: Listenable.merge(<Listenable?>[
        widget.controller,
        widget.controller?.themeManager,
        StudioThemeScope.maybeOf(context)?.themeManager,
      ]),
      builder: (BuildContext context, _) {
        final studioTheme = _studioTheme;
        final errorColor =
            (studioTheme.mode == StudioThemeMode.abletonLight ||
                    studioTheme.background.computeLuminance() > 0.45)
                ? const Color(0xFFB91C1C)
                : Colors.redAccent;
        final screenWidth = MediaQuery.sizeOf(context).width;
        return LayoutBuilder(
          builder: (BuildContext context, BoxConstraints constraints) {
            final isCompact =
                screenWidth < 760.0 ||
                (constraints.maxWidth.isFinite && constraints.maxWidth < 760.0);
            if (isCompact && !_wasCompactLayout) {
              _wasCompactLayout = true;
              _scheduleScrollActiveCompactTabIntoView();
            } else if (!isCompact && _wasCompactLayout) {
              _wasCompactLayout = false;
            }
            return PopScope<StudioPreferences>(
              onPopInvokedWithResult: (bool didPop, StudioPreferences? result) {
                if (didPop && result == null && !_didFinishModal) {
                  _commitCurrentPreferences();
                }
              },
              child: CallbackShortcuts(
                bindings: <ShortcutActivator, VoidCallback>{
                  const SingleActivator(LogicalKeyboardKey.escape):
                      () => _handleCommitAndClose(context),
                },
                child: Actions(
                  actions: <Type, Action<Intent>>{
                    DismissIntent: CallbackAction<DismissIntent>(
                      onInvoke: (_) {
                        _handleCommitAndClose(context);
                        return null;
                      },
                    ),
                  },
                  child: FocusTraversalGroup(
                    policy: WidgetOrderTraversalPolicy(),
                    child: Focus(
                      autofocus: true,
                      skipTraversal: true,
                      child: StudioThemeScope(
                        theme: studioTheme,
                        themeManager:
                            StudioThemeScope.maybeOf(context)?.themeManager ??
                            widget.controller?.themeManager,
                        child: Dialog(
                          backgroundColor: studioTheme.surface,
                          surfaceTintColor: Colors.transparent,
                          clipBehavior: Clip.antiAlias,
                          elevation: 16.0,
                          shadowColor: const Color(0x66000000),
                          shape: RoundedRectangleBorder(
                            borderRadius: BorderRadius.circular(10.0),
                            side: const BorderSide(
                              color: Colors.transparent,
                              width: 0.8,
                            ),
                          ),
                          insetPadding:
                              isCompact
                                  ? const EdgeInsets.symmetric(
                                    horizontal: 10,
                                    vertical: 16,
                                  )
                                  : const EdgeInsets.symmetric(
                                    horizontal: 40,
                                    vertical: 30,
                                  ),
                          child: Container(
                            key: const Key('preferences_modal_card'),
                            width: 880,
                            height: 660,
                            decoration: _kPrefTransparentBadgeDeco,
                            child: Material(
                              color: Colors.transparent,
                              child: Column(
                                children: <Widget>[
                                  _buildHeader(context, isCompact: isCompact),
                                  Divider(
                                    color: studioTheme.divider,
                                    height: 0.8,
                                    thickness: 0.8,
                                  ),
                                  if (_isExporting)
                                    LinearProgressIndicator(
                                      minHeight: 2,
                                      backgroundColor: studioTheme.card,
                                      valueColor: AlwaysStoppedAnimation<Color>(
                                        _activeCyan,
                                      ),
                                    ),
                                  if (_lastImportError != null)
                                    _buildModalBanner(
                                      bannerKey: const Key(
                                        'pref_import_error_banner',
                                      ),
                                      text: _lastImportError ?? '',
                                      fg: errorColor,
                                      bg: errorColor.withValues(alpha: 0.14),
                                      onDismiss:
                                          () => setState(
                                            () => _lastImportError = null,
                                          ),
                                    ),
                                  if (_lastExportStatus != null)
                                    _buildModalBanner(
                                      bannerKey: const Key(
                                        'pref_export_status_banner',
                                      ),
                                      text: _lastExportStatus ?? '',
                                      fg: _activeCyan,
                                      bg: _activeCyan.withValues(alpha: 0.12),
                                      onDismiss:
                                          () => setState(
                                            () => _lastExportStatus = null,
                                          ),
                                    ),
                                  if (isCompact) ...<Widget>[
                                    _buildCompactTabStrip(),
                                    Divider(
                                      color: studioTheme.divider,
                                      height: 0.8,
                                      thickness: 0.8,
                                    ),
                                    Expanded(
                                      child: _buildActiveTabContent(
                                        isCompact: isCompact,
                                      ),
                                    ),
                                  ] else
                                    Expanded(
                                      child: Row(
                                        children: <Widget>[
                                          _buildSidebar(),
                                          VerticalDivider(
                                            color: studioTheme.divider,
                                            width: 0.8,
                                            thickness: 0.8,
                                          ),
                                          Expanded(
                                            child: _buildActiveTabContent(),
                                          ),
                                        ],
                                      ),
                                    ),
                                  Divider(
                                    color: studioTheme.divider,
                                    height: 0.8,
                                    thickness: 0.8,
                                  ),
                                  _buildFooter(context, isCompact: isCompact),
                                ],
                              ),
                            ),
                          ),
                        ),
                      ),
                    ),
                  ),
                ),
              ),
            );
          },
        );
      },
    );
  }

  Widget _buildModalBanner({
    required Key bannerKey,
    required String text,
    required Color fg,
    required Color bg,
    required VoidCallback onDismiss,
  }) => GestureDetector(
    behavior: HitTestBehavior.opaque,
    onDoubleTap: onDismiss,
    child: Container(
      key: bannerKey,
      padding: const EdgeInsets.symmetric(horizontal: 16, vertical: 8),
      color: bg,
      child: Text(
        text,
        style: TextStyle(
          fontSize: 12,
          height: 1.0,
          color: fg,
          fontWeight: FontWeight.w600,
          fontFeatures: const <FontFeature>[FontFeature.tabularFigures()],
        ),
        textAlign: TextAlign.center,
      ),
    ),
  );

  Widget _buildCompactTabStrip() {
    final studioTheme = _studioTheme;
    return Container(
      key: const Key('pref_compact_tab_strip'),
      height: 40,
      color: studioTheme.background,
      padding: const EdgeInsets.symmetric(horizontal: 6, vertical: 4),
      child: LayoutBuilder(
        builder: (BuildContext context, BoxConstraints stripBox) {
          final isNarrowPhone =
              stripBox.maxWidth.isFinite && stripBox.maxWidth < 480.0;
          final double? phoneSlotExactW =
              (isNarrowPhone && stripBox.maxWidth > 180.0)
                  ? ((stripBox.maxWidth - 12.0) / 4.0)
                  : null;
          _compactPhoneTabPitch =
              phoneSlotExactW != null ? phoneSlotExactW + 4.0 : null;
          final visibleTabs = _PrefTab.values
              .where((_PrefTab t) => !_isWeb || t != _PrefTab.plugins)
              .toList(growable: false);
          return ClipRect(
            key: const Key('pref_compact_tab_clip'),
            child: SingleChildScrollView(
              controller: _compactTabScrollController,
              scrollDirection: Axis.horizontal,
              clipBehavior: Clip.hardEdge,
              padding:
                  phoneSlotExactW != null
                      ? EdgeInsets.zero
                      : const EdgeInsets.only(right: 6),
              child: Row(
                children: <Widget>[
                  for (int idx = 0; idx < visibleTabs.length; idx++)
                    () {
                      final tab = visibleTabs[idx];
                      final isSelected = tab == _activeTab;
                      final isLast = idx == visibleTabs.length - 1;
                      final tabButton = InkWell(
                        key: Key('pref_tab_${tab.name}'),
                        borderRadius: BorderRadius.circular(5.0),
                        onTap: _bindTapWithDoubleTap(
                          'compact_tab_${tab.name}',
                          onTap: () => _selectTab(tab),
                          onDoubleTap: () => _selectTab(_PrefTab.audio),
                        ),
                        child: Container(
                          key: Key('pref_tab_compact_${tab.name}'),
                          width: phoneSlotExactW,
                          constraints: const BoxConstraints(minHeight: 28.0),
                          padding: EdgeInsets.symmetric(
                            horizontal: isNarrowPhone ? 4 : 7,
                            vertical: 4,
                          ),
                          decoration: BoxDecoration(
                            color:
                                isSelected
                                    ? studioTheme.card
                                    : Colors.transparent,
                            borderRadius: BorderRadius.circular(5.0),
                          ),
                          child: Row(
                            mainAxisSize: MainAxisSize.min,
                            mainAxisAlignment: MainAxisAlignment.center,
                            children: <Widget>[
                              TonaSvgIcon(
                                tab.icon,
                                size: isNarrowPhone ? 12 : 13,
                                color:
                                    isSelected
                                        ? _activeCyan
                                        : studioTheme.secondaryText,
                              ),
                              SizedBox(width: isNarrowPhone ? 3.5 : 5),
                              Flexible(
                                child: Text(
                                  isNarrowPhone ? tab.compactLabel : tab.label,
                                  maxLines: 1,
                                  softWrap: false,
                                  overflow: TextOverflow.clip,
                                  style: TextStyle(
                                    fontSize: 11,
                                    height: 1.0,
                                    fontWeight:
                                        isSelected
                                            ? FontWeight.w600
                                            : FontWeight.w400,
                                    fontFeatures: const <FontFeature>[
                                      FontFeature.tabularFigures(),
                                    ],
                                    color:
                                        isSelected
                                            ? studioTheme.primaryText
                                            : studioTheme.secondaryText,
                                  ),
                                ),
                              ),
                            ],
                          ),
                        ),
                      );
                      final keyedTabButton = KeyedSubtree(
                        key: _compactTabKeys[tab],
                        child:
                            tab == _PrefTab.video
                                ? KeyedSubtree(
                                  key: const Key('pref_tab_video_export'),
                                  child: tabButton,
                                )
                                : tabButton,
                      );
                      return Padding(
                        key: Key('pref_compact_tab_${tab.name}'),
                        padding: EdgeInsets.only(right: isLast ? 0.0 : 4.0),
                        child: keyedTabButton,
                      );
                    }(),
                ],
              ),
            ),
          );
        },
      ),
    );
  }

  Widget _buildHeader(BuildContext context, {bool isCompact = false}) {
    final studioTheme = _studioTheme;
    return Container(
      padding: EdgeInsets.symmetric(
        horizontal: isCompact ? 10 : 20,
        vertical: isCompact ? 10 : 14,
      ),
      decoration: BoxDecoration(
        color: studioTheme.card,
        borderRadius: const BorderRadius.only(
          topLeft: Radius.circular(10.0),
          topRight: Radius.circular(10.0),
        ),
      ),
      child: Row(
        children: <Widget>[
          GestureDetector(
            key: const Key('pref_modal_brand_mark'),
            behavior: HitTestBehavior.opaque,
            onDoubleTap: _resetAllPreferencesToDefaults,
            child: const TonaBrandMark(size: 22.0),
          ),
          SizedBox(width: isCompact ? 6 : 10),
          Expanded(
            child: Align(
              alignment: Alignment.centerLeft,
              child: GestureDetector(
                behavior: HitTestBehavior.opaque,
                onDoubleTap: _resetAllPreferencesToDefaults,
                child: Container(
                  key: const Key('pref_modal_title_badge'),
                  height: 28.0,
                  padding: EdgeInsets.symmetric(
                    horizontal: isCompact ? 6.0 : 10.0,
                  ),
                  decoration: _kPrefTransparentBadgeDeco,
                  child: Center(
                    widthFactor: 1.0,
                    child: Text(
                      'Preferences',
                      maxLines: 1,
                      style: TextStyle(
                        fontFamily: AppConstants.monoFontFamily,
                        fontSize: isCompact ? 10.0 : 13.0,
                        letterSpacing: isCompact ? -0.35 : 0.0,
                        height: 1.0,
                        fontWeight: FontWeight.w700,
                        color: studioTheme.primaryText,
                        fontFeatures: const <FontFeature>[
                          FontFeature.tabularFigures(),
                        ],
                      ),
                      overflow: TextOverflow.ellipsis,
                    ),
                  ),
                ),
              ),
            ),
          ),
          const SizedBox(width: 8.0),
          InkWell(
            key: const Key('pref_close_btn'),
            borderRadius: BorderRadius.circular(5.0),
            onTap: () => _handleCommitAndClose(context),
            child: Container(
              key: const Key('pref_modal_close_btn'),
              width: 28.0,
              height: 28.0,
              alignment: Alignment.center,
              decoration: BoxDecoration(
                color: studioTheme.interactiveSurface,
                borderRadius: BorderRadius.circular(5.0),
              ),
              child: TonaSvgIcon(
                TonaIcon.close,
                color: studioTheme.secondaryText,
                size: 15,
              ),
            ),
          ),
        ],
      ),
    );
  }

  Widget _buildSidebar() {
    final studioTheme = _studioTheme;
    return Container(
      key: const Key('pref_left_sidebar'),
      width: 238,
      color: studioTheme.background,
      padding: const EdgeInsets.symmetric(vertical: 8),
      child: ListView(
        children:
            _PrefTab.values
                .where((_PrefTab t) => !_isWeb || t != _PrefTab.plugins)
                .map((_PrefTab tab) {
                  final isSelected = tab == _activeTab;
                  return Padding(
                    key:
                        tab == _PrefTab.video
                            ? const Key('pref_tab_video_export')
                            : null,
                    padding: const EdgeInsets.symmetric(
                      horizontal: 8,
                      vertical: 2,
                    ),
                    child: InkWell(
                      key: Key('pref_tab_${tab.name}'),
                      borderRadius: BorderRadius.circular(5.0),
                      onTap: _bindTapWithDoubleTap(
                        'sidebar_tab_${tab.name}',
                        onTap: () => _selectTab(tab),
                        onDoubleTap: () => _selectTab(_PrefTab.audio),
                      ),
                      child: Container(
                        key: Key('pref_sidebar_tab_${tab.name}'),
                        constraints: const BoxConstraints(minHeight: 32.0),
                        padding: const EdgeInsets.symmetric(
                          horizontal: 8,
                          vertical: 8,
                        ),
                        decoration: BoxDecoration(
                          color:
                              isSelected
                                  ? studioTheme.card
                                  : Colors.transparent,
                          borderRadius: BorderRadius.circular(5.0),
                        ),
                        child: Row(
                          children: <Widget>[
                            TonaSvgIcon(
                              tab.icon,
                              size: 14,
                              color:
                                  isSelected
                                      ? _activeCyan
                                      : studioTheme.secondaryText,
                            ),
                            const SizedBox(width: 6),
                            Expanded(
                              child: Text(
                                tab.label,
                                maxLines: 1,
                                style: TextStyle(
                                  fontSize: tab.label.length > 22 ? 10.5 : 11.5,
                                  letterSpacing:
                                      tab.label.length > 22 ? -0.45 : -0.15,
                                  height: 1.0,
                                  fontWeight:
                                      isSelected
                                          ? FontWeight.w600
                                          : FontWeight.w400,
                                  fontFeatures: const <FontFeature>[
                                    FontFeature.tabularFigures(),
                                  ],
                                  color:
                                      isSelected
                                          ? studioTheme.primaryText
                                          : studioTheme.secondaryText,
                                ),
                                overflow: TextOverflow.ellipsis,
                              ),
                            ),
                          ],
                        ),
                      ),
                    ),
                  );
                })
                .toList(),
      ),
    );
  }

  Widget _buildActiveTabContent({bool isCompact = false}) {
    final studioTheme = _studioTheme;
    return Container(
      color: studioTheme.surface,
      padding: EdgeInsets.symmetric(
        horizontal: isCompact ? 12 : 24,
        vertical: isCompact ? 8 : 10,
      ),
      child: switch (_activeTab) {
        _PrefTab.display => _buildDisplayTab(),
        _PrefTab.theme => _buildThemeTab(),
        _PrefTab.audio => _buildAudioTab(),
        _PrefTab.midi => _buildMidiTab(),
        _PrefTab.workspace => _buildWorkspaceTab(),
        _PrefTab.plugins => _isWeb ? _buildWebPluginsTab() : _buildPluginsTab(),
        _PrefTab.warp => _buildWarpTab(),
        _PrefTab.video => ListView(
          primary: false,
          padding: const EdgeInsets.only(bottom: 12),
          children: <Widget>[
            _buildAudioExportMasteringSection(),
            const SizedBox(height: 8),
            _buildVideoExportSettingsSection(),
          ],
        ),
        _PrefTab.collab => _buildCollabTab(),
        _PrefTab.agent => _buildAgentTab(),
        _PrefTab.keymap => _buildKeymapTab(),
      },
    );
  }
}
