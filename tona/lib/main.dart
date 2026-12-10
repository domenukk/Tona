import 'dart:math' as math;

import 'package:flutter/foundation.dart';
import 'package:flutter/material.dart';
import 'package:flutter/scheduler.dart';

import 'src/core/bridge/studio_bridge_web.dart'
    show
        configureWebBrowserUrlStrategy,
        preserveBrowserUrlFragment,
        stripAuthTokenFromBrowserUrl;
import 'src/core/bridge/tona_rust_bridge.dart';
import 'src/core/constants/app_constants.dart';
import 'src/core/models/code_pad_modes.dart';
import 'src/core/store/preferences_web_storage.dart'
    show webPreferencesSessionStorageRead, webPreferencesSessionStorageWrite;
import 'src/core/widgets/tona_loading_animation.dart';
import 'src/core/widgets/tona_scroll_behavior.dart';
import 'src/features/studio/live_studio_app_shell.dart';

export 'src/core/bridge/tona_rust_bridge.dart';
export 'src/core/constants/app_constants.dart';
export 'src/core/icons/tona_icons.dart';
export 'src/core/input/keymap_controller.dart';
export 'src/core/models/studio_models.dart';
export 'src/core/models/studio_preferences_models.dart';
export 'src/core/widgets/tactile_log_fader.dart';
export 'src/core/widgets/tona_loading_animation.dart';
export 'src/core/widgets/tona_scroll_behavior.dart';
export 'src/core/widgets/tona_zero_latency_tap.dart';
export 'src/features/arranger/in_place_arrangement_mixer.dart';
export 'src/features/arranger/session_clip_matrix_view.dart';
export 'src/features/editor/in_code_scrubber.dart';
export 'src/features/editor/tona_code_editor_panel.dart';
export 'src/features/export/export_studio_modal.dart';
export 'src/features/live_performance/live_arranger_fx_and_library_panel.dart';
export 'src/features/live_performance/remote_vst_viewport.dart';
export 'src/features/preferences/preferences_modal.dart';
export 'src/features/preferences/theme_manager.dart';
export 'src/features/sequencer/piano_roll_and_drums_panel.dart';
export 'src/features/sequencer/sampler_chop_panel.dart';
export 'src/features/studio/adaptive_studio_viewport.dart';
export 'src/features/studio/docking_layout_engine.dart';
export 'src/features/studio/live_studio_app_shell.dart';
export 'src/features/visualizers_and_collab/visualizers_collab_and_agent_panel.dart';

@visibleForTesting
String stripAuthParamsFromFragment(String rawFragment) =>
    _stripAuthParamsFromFragment(rawFragment);

/// Resolves whether Tondaw should boot directly into Code-First full-stage mode.
@visibleForTesting
bool resolveStartupCodeFirstMode(
  Uri uri, {
  required bool prefStartInCodeFirst,
  required bool isEmbedMode,
}) {
  if (isEmbedMode) return false;
  final params = _extractStartupParams(uri);
  final rawMode = params[CodePadConstants.queryParamMode]?.trim().toLowerCase();
  if (rawMode == CodePadConstants.queryModeCodeValue) {
    return true;
  }
  return prefStartInCodeFirst;
}

bool _isAuthParamKey(String rawKey) {
  final lower = rawKey.trim().toLowerCase();
  return lower == 'auth_token' || lower == 'token';
}

bool _hasAuthParamInUri(Uri uri) {
  if (uri.queryParameters.keys.any(_isAuthParamKey)) return true;
  final frag = uri.fragment.trim();
  if (frag.isEmpty) return false;
  final qIdx = frag.indexOf('?');
  final rawParams = qIdx >= 0 ? frag.substring(qIdx + 1) : frag;
  for (final part in rawParams.split('&')) {
    final eq = part.indexOf('=');
    final key = eq >= 0 ? part.substring(0, eq) : part;
    if (_isAuthParamKey(key)) return true;
  }
  return false;
}

String _stripAuthParamsFromFragment(String rawFragment) {
  final trimmed = rawFragment.trim();
  if (trimmed.isEmpty) return '';
  final withoutHash = trimmed.startsWith('#') ? trimmed.substring(1) : trimmed;
  final qIdx = withoutHash.indexOf('?');
  final prefix = qIdx >= 0 ? withoutHash.substring(0, qIdx) : '';
  final paramPart = qIdx >= 0 ? withoutHash.substring(qIdx + 1) : withoutHash;
  final kept = paramPart
      .split('&')
      .where((String part) {
        final eq = part.indexOf('=');
        final key = eq >= 0 ? part.substring(0, eq) : part;
        return key.trim().isNotEmpty && !_isAuthParamKey(key);
      })
      .join('&');
  if (qIdx >= 0) {
    if (kept.isEmpty) return prefix;
    return prefix.isEmpty ? kept : '$prefix?$kept';
  }
  return kept;
}

Map<String, String> _extractStartupParams(Uri uri) {
  final out = <String, String>{...uri.queryParameters};
  final frag = uri.fragment;
  if (frag.isNotEmpty) {
    final qIdx = frag.indexOf('?');
    final raw = qIdx >= 0 ? frag.substring(qIdx + 1) : frag;
    for (final part in raw.split('&')) {
      final eq = part.indexOf('=');
      if (eq > 0) {
        final k = Uri.decodeQueryComponent(part.substring(0, eq).trim());
        final v = Uri.decodeQueryComponent(part.substring(eq + 1).trim());
        if (k.isNotEmpty && v.isNotEmpty) {
          out[k] = v;
        }
      }
    }
  }
  return out;
}

Future<void> main() async {
  final startupUri = Uri.base;
  configureWebBrowserUrlStrategy();
  WidgetsFlutterBinding.ensureInitialized();
  if (kIsWeb && _hasAuthParamInUri(startupUri)) {
    stripAuthTokenFromBrowserUrl();
  }
  if (kIsWeb && startupUri.fragment.isNotEmpty) {
    final cleanFrag = _stripAuthParamsFromFragment(startupUri.fragment);
    if (cleanFrag.isNotEmpty) {
      preserveBrowserUrlFragment(cleanFrag);
    }
  }
  final params = _extractStartupParams(startupUri);
  final rng = math.Random();
  final seed = rng.nextInt(100000);
  const peerColors = <String>[
    '#00E5FF',
    '#FFAB00',
    '#FF5252',
    '#7C4DFF',
    '#00E676',
    '#FF4081',
  ];
  final storedPeerId = webPreferencesSessionStorageRead(
    AppConstants.storagePeerIdKey,
  );
  final storedPeerName = webPreferencesSessionStorageRead(
    AppConstants.storagePeerNameKey,
  );
  final storedPeerColor = webPreferencesSessionStorageRead(
    AppConstants.storagePeerColorKey,
  );
  final peerId =
      params['peer'] ??
      params['peer_id'] ??
      (storedPeerId != null && storedPeerId.isNotEmpty
          ? storedPeerId
          : 'peer_$seed');
  final displayName =
      params['name'] ??
      params['display_name'] ??
      (storedPeerName != null && storedPeerName.isNotEmpty
          ? storedPeerName
          : 'Producer ${seed % 1000}');
  final colorHex =
      params['color'] ??
      params['color_hex'] ??
      (storedPeerColor != null && storedPeerColor.isNotEmpty
          ? storedPeerColor
          : peerColors[rng.nextInt(peerColors.length)]);
  if (params['peer'] == null && params['peer_id'] == null) {
    webPreferencesSessionStorageWrite(AppConstants.storagePeerIdKey, peerId);
    webPreferencesSessionStorageWrite(
      AppConstants.storagePeerNameKey,
      displayName,
    );
    webPreferencesSessionStorageWrite(
      AppConstants.storagePeerColorKey,
      colorHex,
    );
  }
  final rawSession = params['s'] ?? params['session'];

  final bridge = TonaRustBridge.open();
  if (rawSession != null &&
      rawSession.trim().isNotEmpty &&
      rawSession.trim() != 'local') {
    bridge.activeSessionHash = rawSession.trim();
  }
  final controller = TonaStudioController(
    bridge: bridge,
    localPeerId: peerId,
    localDisplayName: displayName,
    localColorHex: colorHex,
    initialIsPlaying: false,
  );
  runApp(TonaStudioBootWrapper(controller: controller, startupUri: startupUri));
}

class TonaStudioBootWrapper extends StatefulWidget {
  const TonaStudioBootWrapper({
    required this.controller,
    this.startupUri,
    this.startTelemetryLoop = true,
    this.restoreFromDisk = true,
    this.isWebOverride,
    super.key,
  });

  final TonaStudioController controller;
  final Uri? startupUri;
  final bool startTelemetryLoop;
  final bool restoreFromDisk;
  final bool? isWebOverride;

  @override
  State<TonaStudioBootWrapper> createState() => _TonaStudioBootWrapperState();
}

class _TonaStudioBootWrapperState extends State<TonaStudioBootWrapper> {
  static const String _kWebStudioReadyNodeSignal = '__tona_studio_ready__';
  static const String _kWebStudioReadyParamSignal = 'ready';

  bool _ready = false;
  bool _firstFrameDeferred = false;
  bool _webReadySignalScheduled = false;

  Uri get _effectiveStartupUri => widget.startupUri ?? Uri.base;
  bool get _isWeb => widget.isWebOverride ?? kIsWeb;

  void _releaseFirstFrameIfNeeded() {
    if (_firstFrameDeferred) {
      _firstFrameDeferred = false;
      WidgetsBinding.instance.allowFirstFrame();
    }
  }

  @override
  void initState() {
    super.initState();
    WidgetsBinding.instance.deferFirstFrame();
    _firstFrameDeferred = true;
    if (kIsWeb && _effectiveStartupUri.fragment.isNotEmpty) {
      final cleanFrag = _stripAuthParamsFromFragment(
        _effectiveStartupUri.fragment,
      );
      if (cleanFrag.isNotEmpty) {
        preserveBrowserUrlFragment(cleanFrag);
      }
    }
    _bootStudio();
  }

  @override
  void dispose() {
    _releaseFirstFrameIfNeeded();
    super.dispose();
  }

  Future<void> _bootStudio() async {
    try {
      final initFuture = _runFullInitialization();
      if (_isWeb) {
        await initFuture.timeout(
          const Duration(milliseconds: 6000),
          onTimeout: () {
            debugPrint(
              '[TonaStudioBoot] Web initialization continuing in background after 6000ms budget.',
            );
          },
        );
      } else {
        await initFuture;
      }
    } on Object catch (error, stackTrace) {
      debugPrint('[TonaStudioBoot] Initialization error: $error\n$stackTrace');
    } finally {
      if (kIsWeb && _hasAuthParamInUri(_effectiveStartupUri)) {
        stripAuthTokenFromBrowserUrl();
      }
      if (kIsWeb && _effectiveStartupUri.fragment.isNotEmpty) {
        final cleanFrag = _stripAuthParamsFromFragment(
          _effectiveStartupUri.fragment,
        );
        if (cleanFrag.isNotEmpty) {
          preserveBrowserUrlFragment(cleanFrag);
        }
      }
      if (mounted) {
        setState(() => _ready = true);
        _releaseFirstFrameIfNeeded();
        if (_isWeb &&
            SchedulerBinding.instance.schedulerPhase == SchedulerPhase.idle) {
          WidgetsBinding.instance.scheduleWarmUpFrame();
        }
        WidgetsBinding.instance.scheduleFrame();
      } else {
        _releaseFirstFrameIfNeeded();
      }
    }
  }

  Future<void> _runFullInitialization() async {
    try {
      final effectiveUri = _effectiveStartupUri;
      final startupLink = TonaDeepLink.parse(effectiveUri.toString());
      final incomingIsSongTarget =
          startupLink.hasEmbeddedSong ||
          (startupLink.sessionHash.isNotEmpty &&
              startupLink.sessionHash != 'local');
      final existingLocalSong =
          widget.restoreFromDisk
              ? TonaStudioIncomingUrlExt.findPersistedExistingLocalSong()
              : null;
      final bool hasDifferentExistingSong =
          incomingIsSongTarget &&
          existingLocalSong != null &&
          (startupLink.hasEmbeddedSong ||
              startupLink.sessionHash != existingLocalSong.projectId);

      if (hasDifferentExistingSong) {
        final prevId = existingLocalSong.projectId;
        if (prevId != 'default_project' && prevId != 'local') {
          widget.controller.collab.setSessionHash(prevId);
          widget.controller.bridge.activeSessionHash = prevId;
        }
        widget.controller.webBridge?.setProjectId(prevId);
      } else if (startupLink.sessionHash.isNotEmpty &&
          startupLink.sessionHash != 'local') {
        widget.controller.collab.setSessionHash(startupLink.sessionHash);
        widget.controller.bridge.activeSessionHash = startupLink.sessionHash;
        widget.controller.webBridge?.setProjectId(startupLink.sessionHash);
      } else if (existingLocalSong != null) {
        final prevId = existingLocalSong.projectId;
        if (prevId != 'default_project' && prevId != 'local') {
          widget.controller.collab.setSessionHash(prevId);
          widget.controller.bridge.activeSessionHash = prevId;
        }
        widget.controller.webBridge?.setProjectId(prevId);
      }
      final startupParams = _extractStartupParams(effectiveUri);
      String startupAuthToken = '';
      for (final entry in startupParams.entries) {
        if (_isAuthParamKey(entry.key) && entry.value.trim().isNotEmpty) {
          startupAuthToken = entry.value.trim();
          break;
        }
      }
      if (startupAuthToken.isNotEmpty) {
        widget.controller.collab.setAuthToken(startupAuthToken);
        widget.controller.bridge.applyCustomServerUrls(
          authToken: startupAuthToken,
        );
      }
      await widget.controller.initialize(
        startTelemetryLoop: widget.startTelemetryLoop,
        restoreFromDisk: widget.restoreFromDisk,
      );
      if (startupAuthToken.isNotEmpty) {
        widget.controller.collab.setAuthToken(startupAuthToken);
        widget.controller.bridge.applyCustomServerUrls(
          authToken: startupAuthToken,
        );
        widget.controller.webBridge?.transport.postMessage(<String, Object?>{
          'type': 'set_collab_auth',
          'authToken': startupAuthToken,
        });
      }
      if (kIsWeb && _hasAuthParamInUri(effectiveUri)) {
        stripAuthTokenFromBrowserUrl();
      }
      if (kIsWeb && effectiveUri.fragment.isNotEmpty) {
        final cleanFrag = _stripAuthParamsFromFragment(effectiveUri.fragment);
        if (cleanFrag.isNotEmpty) {
          preserveBrowserUrlFragment(cleanFrag);
        }
      }
      if (startupLink.hasActionableTarget) {
        await widget.controller.handleIncomingUrlTarget(
          effectiveUri,
          promptIfReplacingExisting: hasDifferentExistingSong,
        );
      }
    } on Object catch (error, stackTrace) {
      debugPrint(
        '[TonaStudioBoot] Background initialization error: $error\n$stackTrace',
      );
    }
  }

  Route<void> _buildBootLoadingRoute(RouteSettings settings) {
    final isWeb = _isWeb;
    return MaterialPageRoute<void>(
      settings: settings,
      builder:
          (_) => Scaffold(
            backgroundColor: AppConstants.workbenchBackground,
            body:
                isWeb
                    ? const SizedBox.expand(
                      key: Key('tona_studio_web_boot_backdrop'),
                    )
                    : const Center(
                      child: TonaLoadingAnimation(
                        key: Key('tona_studio_boot_loading_animation'),
                        size: 56.0,
                        label: 'Tona · Loading Studio...',
                      ),
                    ),
          ),
    );
  }

  @override
  Widget build(BuildContext context) {
    if (_ready) {
      if (!_webReadySignalScheduled) {
        _webReadySignalScheduled = true;
        WidgetsBinding.instance.addPostFrameCallback((_) {
          if (!mounted) return;
          _releaseFirstFrameIfNeeded();
          WidgetsBinding.instance.scheduleFrame();
          WidgetsBinding.instance.addPostFrameCallback((_) {
            if (!mounted) return;
            if (_isWeb) {
              widget.controller.webAudio.setNodeParameter(
                _kWebStudioReadyNodeSignal,
                _kWebStudioReadyParamSignal,
                1.0,
              );
            }
          });
        });
      }
      final startupParams = _extractStartupParams(_effectiveStartupUri);
      final wantCodeFirst = resolveStartupCodeFirstMode(
        _effectiveStartupUri,
        prefStartInCodeFirst:
            widget.controller.preferencesVm.startInCodeFirstMode,
        isEmbedMode: widget.controller.isEmbedMode,
      );
      final wantCodeOnStartup =
          wantCodeFirst ||
          startupParams['code'] == '1' ||
          startupParams['view'] == 'code';
      return TonaLiveStudioApp(
        controller: widget.controller,
        embedMode: widget.controller.isEmbedMode,
        initialShowCodeEditor:
            !widget.controller.isEmbedMode && wantCodeOnStartup,
        initialCodeFirstMode: wantCodeFirst,
      );
    }
    return MaterialApp(
      debugShowCheckedModeBanner: false,
      scrollBehavior: const TonaStudioScrollBehavior(),
      onGenerateInitialRoutes:
          (String initialRoute) => <Route<void>>[
            _buildBootLoadingRoute(RouteSettings(name: initialRoute)),
          ],
      onGenerateRoute: _buildBootLoadingRoute,
    );
  }
}
