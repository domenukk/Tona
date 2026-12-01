import 'dart:async';
import 'dart:convert';
import 'dart:math' as math;
import 'dart:typed_data';

import 'package:flutter/foundation.dart';
import 'package:flutter/painting.dart';

import '../../features/arranger/sample_timeline_clip_view.dart'
    hide AutomationCurveShape;
import '../../features/editor/autocomplete_trigger.dart';
import '../../features/live_arranger/live_command_parser.dart'
    show tokenizeLiveCommand;
import '../../features/live_arranger/live_syntax_parser.dart'
    show LiveSyntaxParser;
import '../../features/live_arranger/presentation/widgets/save_state_indicator.dart';
import '../../features/midi/midi.dart';
import '../../features/preferences/studio_export_file_saver.dart';
import '../../features/preferences/theme_manager.dart';
import '../../features/sequencer/piano_roll_and_drums_panel.dart';
import '../../features/studio/device_rack_controls.dart'
    show
        findDeviceParamSpec,
        findDeviceParamSpecByNameOrAlias,
        lookupDeviceParamSpecs,
        resolveSlotInCodeValues,
        sanitizeAlnum;
import '../../features/studio/docking_layout_engine.dart';
import '../../features/studio/timeline_ruler_and_markers.dart';
import '../../features/studio/web_embed_player_card.dart';
import '../../features/sync/live_sync_transport_panel.dart';
import '../../features/visualizers_and_collab/visualizers_and_collab_panel.dart';
import '../constants/app_constants.dart';
import '../input/keymap_controller.dart';
import '../models/studio_models.dart';
import '../models/studio_preferences_models.dart';
import '../protocol/studio_protocol.g.dart';
import '../store/studio_preferences_store.dart';
import '../store/studio_store.dart';
import '../view_models/view_models.dart';
import 'arrangement_models.dart';
import 'sample_waveform_decoder.dart';
import 'studio_bridge_web.dart';
import 'tona_rust_bridge.dart' show TonaRustBridge, TonaRustBridgeAsyncNative;
import 'tona_studio_collab_tracks_part.dart';
import 'tona_studio_deeplink_jj_part.dart';
import 'web_audio/web_audio_driver.dart';

export '../../features/arranger/in_place_arrangement_mixer.dart'
    show HardwareOutputBus;
export 'tona_rust_bridge.dart' show TonaRustBridgeAsyncNative;
export '../../features/arranger/sample_timeline_painters.dart'
    show MacroRackRoutingMode;
export '../../features/live_arranger/presentation/widgets/save_state_indicator.dart'
    show
        SaveState,
        SaveStateSaving,
        SaveStateSavedLocal,
        SaveStateSynced,
        SaveStateOfflinePending,
        SaveStateError;
export '../../features/sequencer/piano_roll_and_drums_panel.dart'
    show TonaStudioControllerPianoRollExpressiveExt;
export '../../features/sync/live_sync_transport_panel.dart'
    show
        SyncParticipationMode,
        LinkSyncTelemetry,
        RemotePeerPresence,
        SyncTransportMode;
export '../../features/visualizers_and_collab/visualizers_and_collab_panel.dart'
    show TonaVideoStageState;
export '../view_models/arranger_view_model.dart'
    show ArrangerViewModelClipsExt, ArrangerViewModelSyncExt;
export '../view_models/collab_view_model.dart' show CollabViewModelEventsExt;
export '../view_models/preferences_view_model.dart'
    show PreferencesViewModelActionsExt;
export 'arrangement_models.dart';
export 'tona_studio_collab_tracks_part.dart';
export 'tona_studio_controller_runtime_sync_part.dart';
export 'tona_studio_deeplink_jj_part.dart';
export 'tona_studio_slices_part.dart';

part 'tona_studio_controller_delegates.dart';
part 'tona_studio_controller_sequence_loop_part.dart';
part 'tona_studio_controller_arranger_delegates_part.dart';
part 'tona_studio_controller_detail_delegates.dart';
part 'tona_studio_controller_detail_sample_part.dart';
part 'tona_studio_controller_io_delegates.dart';
part 'tona_studio_controller_comping_part.dart';
part 'tona_studio_controller_io_script_part.dart';
part 'tona_studio_controller_export_part.dart';
part 'tona_studio_controller_projects_part.dart';
part 'tona_studio_controller_ast_delegates.dart';
part 'tona_studio_controller_store_sync_part.dart';
part 'tona_studio_controller_bridge_sync_part.dart';
part 'tona_studio_controller_intent_lowering_part.dart';
part 'tona_studio_controller_intent_lowering_mix_part.dart';
part 'tona_studio_controller_timeline_clips_part.dart';
part 'tona_studio_controller_command_dispatch_part.dart';
part 'tona_studio_controller_lens_sync_part.dart';
part 'tona_studio_controller_telemetry_render_part.dart';
part 'tona_studio_controller_projects_interchange_part.dart';
part 'tona_studio_controller_automation_part.dart';
part 'tona_studio_controller_multi_clip_part.dart';
part 'tona_studio_controller_live_commands_part.dart';

/// Central facade coordinating Tona Studio UI components, view models, and the Rust SSOT (`Track MC.6`).
class TonaStudioController extends ChangeNotifier {
  static const double beatsPerBar = 4.0;
  static const double defaultMorphBars = 4.0;
  static const Duration midiHardwareInitTimeout = Duration(milliseconds: 250);

  static String computeJjChangeId(String seed, int forkNum) =>
      '${seed.substring(0, math.min(seed.length, 6))}_$forkNum';

  TonaStudioController({
    required this.bridge,
    StudioBridgeWeb? webBridge,
    String initialScript = AppConstants.defaultStarterScript,
    this.localPeerId = 'peer_studio_live',
    this.localDisplayName = 'Live Producer',
    this.localColorHex = '#38BDF8',
    bool initialIsPlaying = true,
    WebAudioDriver? webAudioDriver,
    StudioPreferencesStore? preferencesStore,
    PreferencesViewModel? preferencesViewModel,
  }) : _sourceCode = initialScript,
       _hasCustomPreferencesStore =
           preferencesStore != null || preferencesViewModel != null,
       _webAudio = webAudioDriver ?? createWebAudioDriver(),
       webBridge =
           webBridge ??
           (kIsWeb
               ? StudioBridgeWeb(
                 projectId: resolveWebProjectIdFromUri(Uri.base),
               )
               : null) {
    store = StudioStore();
    transport = TransportViewModel(
      store: store,
      dispatchIntent: postIntent,
      dispatchStudioEvent: dispatchStudioEvent,
      dispatchCommand: _dispatchCommand,
      initialIsPlaying: initialIsPlaying,
    )..addListener(_onSubModelChanged);
    arranger = ArrangerViewModel(
      store: store,
      dispatchIntent: postIntent,
      dispatchStudioEvent: dispatchStudioEvent,
      dispatchCommand: _dispatchCommand,
      onMoveClip: ({
        required String trackId,
        required String clipId,
        required double newStartBar,
        String? targetTrackId,
      }) {
        dispatchStudioEvent(<String, Object?>{
          'event_kind': 'move_arrangement_clip',
          'track_id': trackId,
          'clip_id': clipId,
          'new_start_bar': newStartBar,
          if (targetTrackId != null && targetTrackId != trackId)
            'target_track_id': targetTrackId,
        });
      },
      onTrimClip: ({
        required String trackId,
        required String clipId,
        required double newStartBar,
        required double newLengthBars,
      }) {
        dispatchStudioEvent(<String, Object?>{
          'event_kind': 'trim_arrangement_clip',
          'track_id': trackId,
          'clip_id': clipId,
          'new_start_bar': newStartBar,
          'new_length_bars': newLengthBars,
        });
      },
      onSlipClip: ({
        required String trackId,
        required String clipId,
        required double newSlipOffsetBeats,
      }) {
        dispatchStudioEvent(<String, Object?>{
          'event_kind': 'slip_arrangement_clip',
          'track_id': trackId,
          'clip_id': clipId,
          'new_slip_offset_beats': newSlipOffsetBeats,
        });
      },
      onPasteClip: ({
        required String trackId,
        required String clipId,
        required double targetBeat,
        required double newStartBar,
        required String targetTrackId,
      }) {
        dispatchStudioEvent(<String, Object?>{
          'event_kind': 'paste_arrangement_clip',
          'track_id': trackId,
          'clip_id': clipId,
          'target_beat': targetBeat,
          'new_start_bar': newStartBar,
          'target_track_id': targetTrackId,
        });
      },
      onTracksReconciled: (Set<String> activeTrackIds) {
        final order = _ergonomics.trackOrderOverride;
        if (order.isNotEmpty &&
            (order.length != activeTrackIds.length ||
                !order.every(activeTrackIds.contains))) {
          order.clear();
        }
      },
    )..addListener(_onSubModelChanged);
    mixer = MixerViewModel(
      store: store,
      dispatchIntent: postIntent,
      dispatchStudioEvent: dispatchStudioEvent,
      dispatchCommand: _dispatchCommand,
    )..addListener(_onSubModelChanged);
    deviceChain = DeviceChainViewModel(
      store: store,
      dispatchIntent: postIntent,
      dispatchStudioEvent: dispatchStudioEvent,
      dispatchCommand: _dispatchCommand,
    )..addListener(_onSubModelChanged);
    detailEditor = DetailEditorViewModel(
      store: store,
      dispatchIntent: postIntent,
      dispatchStudioEvent: dispatchStudioEvent,
      dispatchCommand: _dispatchCommand,
      initialSampleChops: SampleChopLens.extractFromScript(initialScript),
    )..addListener(_onSubModelChanged);
    live = LiveViewModel(
      store: store,
      dispatchIntent: postIntent,
      dispatchStudioEvent: dispatchStudioEvent,
      dispatchCommand: _dispatchCommand,
    )..addListener(_onSubModelChanged);
    aiChat = AiChatViewModel(
      store: store,
      dispatchIntent: postIntent,
      dispatchStudioEvent: dispatchStudioEvent,
      dispatchCommand: _dispatchCommand,
    )..addListener(_onSubModelChanged);
    collab =
        CollabViewModel(
            store: store,
            dispatchIntent: postIntent,
            dispatchStudioEvent: dispatchStudioEvent,
            dispatchCommand: _dispatchCommand,
            localPeerId: localPeerId,
            localDisplayName: localDisplayName,
            localColorHex: localColorHex,
          )
          ..onCollabBridgeEvent = handleIncomingCollabBridgeEvent
          ..addListener(_onSubModelChanged);
    this.preferencesViewModel =
        (preferencesViewModel ??
              PreferencesViewModel(
                store: store,
                preferencesStore:
                    preferencesStore ??
                    (bridge.hasExplicitStorageDir
                        ? StudioPreferencesStore(
                          storageDirPath:
                              '${bridge.storageDirPath}/preferences',
                        )
                        : null),
                dispatchIntent: postIntent,
                dispatchStudioEvent: dispatchStudioEvent,
                dispatchCommand: _dispatchCommand,
                webAudioDriver: _webAudio,
              ))
          ..attachWebAudioDriver(_webAudio)
          ..addListener(_onSubModelChanged);
    _sessionHash = collab.sessionHash;
    bridge.activeSessionHash = collab.sessionHash;
    _syncBridgeServerUrlsFromPreferences();
    _lastObservedArrangerPxPerBeat = arranger.pxPerBeat;
    _lastObservedTransportPlaying = transport.isPlaying;
    zoomController.addListener(_onZoomControllerChanged);
    keymapController = this.preferencesViewModel.keymapController;
    if (this.webBridge != null) {
      bindWebBridgeCollabSampleCasEvents();
    }
    _bindHardwareMidiCallbacks();
    bridge.onMessage = _handleBridgeMessage;
    if (_sourceCode.isNotEmpty) {
      collab.jjOperationLog.add(
        JjOperationEntry(
          sourceSnapshot: _sourceCode,
          opId: _jjOpCount,
          changeId: collab.jjWorkingCopyChangeId,
          commitId: 'commit_$_jjOpCount',
          timestampUnixMs: DateTime.now().millisecondsSinceEpoch,
        ),
      );
    }
    _syncWorkspaceTrackFilesFromImports();
    _syncAllViewModelsFromLensAndSource();
    _applyParsedSongClipsToArranger(_sourceCode);
    syncStoreSlicesFromCurrentState();
    keymapController.onPopOutFloatingWindow =
        () => dockingEngine.popOutFloatingWindow(
          StudioPanelId.gpuVisualizerAndPunchInDeck,
        );
  }

  final bool _hasCustomPreferencesStore;
  bool _isDisposed = false;

  /// Whether [dispose] has been called on this controller.
  bool get isDisposed => _isDisposed;
  bool _isSyncingZoom = false;
  bool _lastObservedTransportPlaying = false;
  double _lastObservedArrangerPxPerBeat = 28.0;
  VoidCallback? _pendingCodeEditorFlushCallback;
  String? _pendingSlidieBannerOverride;
  Duration _telemetryInterval = AppConstants.telemetryTickInterval;
  Duration get telemetryInterval => _telemetryInterval;
  Duration get telemetryTickInterval => _telemetryInterval;

  Duration _computeTelemetryInterval() {
    final fps = preferencesData.display.frameRate.fps.clamp(15, 120);
    return Duration(milliseconds: (1000 / fps).round());
  }

  int _lastWebTelemetrySeq = -1;
  int _lastWebTelemetryManifestSeq = -1;
  BinaryTelemetryManifest _cachedWebTelemetryManifest =
      BinaryTelemetryManifest.empty;
  int _spectralConsumerCount = 0;
  bool _appBackgroundPaused = false;
  int _postStopSettleTicksRemaining = 0;

  bool get hasActiveSpectralConsumer => _spectralConsumerCount > 0;

  void retainSpectralTelemetry() {
    _spectralConsumerCount += 1;
  }

  void releaseSpectralTelemetry() {
    if (_spectralConsumerCount > 0) _spectralConsumerCount -= 1;
  }

  void setAppBackgroundPaused(bool paused) {
    _appBackgroundPaused = paused;
  }

  void _syncTelemetryTimerFromPreferences({bool forceStart = false}) {
    final baseInterval = _computeTelemetryInterval();
    final nextInterval =
        kIsWeb && baseInterval.inMilliseconds < 32
            ? const Duration(milliseconds: 33)
            : baseInterval;
    final intervalChanged = nextInterval != _telemetryInterval;
    _telemetryInterval = nextInterval;
    if (forceStart || (_telemetryTimer != null && intervalChanged)) {
      _telemetryTimer?.cancel();
      _playbackStopwatch
        ..reset()
        ..start();
      if (isPlaying) {
        _webAudio.setPlaying(true, _lens.bpm);
      }
      _telemetryTimer = Timer.periodic(_telemetryInterval, (_) {
        _onPeriodicTelemetryTimerTick();
      });
    }
  }

  void _bindHardwareMidiCallbacks([MidiLearnManager? manager]) {
    final learn = manager ?? MidiLearnManager.instance;
    learn.attachPreferencesStore(preferencesViewModel.preferencesStore);
    learn.onNoteOn = (int note, double velocity, int channel) {
      if (_isDisposed) return;
      playPreviewNote(pitch: note, velocity: velocity);
    };
    learn.onNoteOff = (int note, int channel) {
      if (_isDisposed) return;
      stopPreviewNote(pitch: note);
    };
    learn.onPitchBend = (double bendNorm, int channel) {
      if (_isDisposed) return;
      final targetNode = resolveActiveTargetNodeName();
      setLiveNodeParameter(targetNode, 'pitch_bend', bendNorm);
    };
  }

  void playPreviewNote({
    required int pitch,
    double velocity = 0.85,
    String? noteName,
    double? freqHz,
  }) => TonaStudioMidiExtension(this).playPreviewNote(
    pitch: pitch,
    velocity: velocity,
    noteName: noteName,
    freqHz: freqHz,
  );

  void stopPreviewNote({required int pitch, String? noteName}) =>
      TonaStudioMidiExtension(
        this,
      ).stopPreviewNote(pitch: pitch, noteName: noteName);

  void triggerLivePad(int padIndex, {double velocity = 0.85}) =>
      TonaStudioMidiExtension(
        this,
      ).triggerLivePad(padIndex, velocity: velocity);

  /// Triggers a non-mutating Browser Instrument/Drum preview (`preview_instrument`) without
  /// colliding with user tracks of the same name (`M41.10b`).
  void previewBrowserInstrument(
    String slug, {
    String noteName = 'C4',
    double velocity = 0.85,
    double durationSec = 0.5,
  }) {
    final cleanSlug = slug.trim();
    if (cleanSlug.isEmpty) return;
    final cleanNote = noteName.trim().isEmpty ? 'C4' : noteName.trim();
    final clampedVel = velocity.clamp(0.05, 1.0).toDouble();
    final clampedDur = durationSec.clamp(0.05, 4.0).toDouble();
    transport.recordAuditionNote(cleanNote, clampedVel);
    _sequencer.previewInstrument(
      _webAudio,
      slug: cleanSlug,
      noteName: cleanNote,
      velocity: clampedVel,
      durationSec: clampedDur,
    );
    final isWebSinglePath =
        kIsWeb || (webBridge != null && _webAudio.usesLookaheadScheduler);
    if (isWebSinglePath) return;
    final payload = <String, dynamic>{
      'cmd': 'preview_instrument',
      'slug': cleanSlug,
      'note_name': cleanNote,
      'velocity': clampedVel,
      'duration_seconds': clampedDur,
    };
    if (webBridge != null) {
      unawaited(webBridge!.executeCommand(payload));
      return;
    }
    if (bridge.isNativeFfiBound) {
      bridge.executeNativeCommandSync(payload);
    } else {
      bridge.nativeExecutor.postCommand(payload);
    }
  }

  void _onSubModelChanged() {
    if (_isDisposed) return;
    final nowPlaying = transport.isPlaying;
    final transitionedToPlay = !_lastObservedTransportPlaying && nowPlaying;
    _lastObservedTransportPlaying = nowPlaying;
    if (transitionedToPlay) {
      flushPendingCodeEditorSync();
    }
    if (!_isSyncingZoom &&
        (arranger.pxPerBeat - _lastObservedArrangerPxPerBeat).abs() > 1e-4) {
      _lastObservedArrangerPxPerBeat = arranger.pxPerBeat;
      if (zoomController.pixelsPerBeat > 1e-6 &&
          (zoomController.pixelsPerBeat - arranger.pxPerBeat).abs() > 1e-4) {
        _isSyncingZoom = true;
        try {
          zoomController.zoomHorizontalAtCursor(
            cursorPixelX: 0.0,
            scaleFactor: arranger.pxPerBeat / zoomController.pixelsPerBeat,
          );
        } finally {
          _isSyncingZoom = false;
        }
      }
    }
    if (collab.sessionHash.isNotEmpty && collab.sessionHash != 'local') {
      bridge.activeSessionHash = collab.sessionHash;
    }
    _syncBridgeServerUrlsFromPreferences();
    _syncTelemetryTimerFromPreferences();
    notifyListeners();
  }

  void notifyStudioChanged() {
    final slidieBanner = _pendingSlidieBannerOverride;
    if (slidieBanner != null) {
      _lastStatusBanner = slidieBanner;
    }
    if (!_isDisposed) notifyListeners();
  }

  /// Registers a callback invoked synchronously before starting transport playback to flush
  /// any un-committed `<180 ms` code editor debounce buffer (`M41.10b`).
  void registerPendingCodeEditorSyncFlush(VoidCallback callback) {
    _pendingCodeEditorFlushCallback = callback;
  }

  /// Removes a previously registered code editor debounce flush callback (`M41.10b`).
  void unregisterPendingCodeEditorSyncFlush(VoidCallback callback) {
    if (identical(_pendingCodeEditorFlushCallback, callback)) {
      _pendingCodeEditorFlushCallback = null;
    }
  }

  /// Synchronously flushes any pending debounced code editor edits before transport starts (`M41.10b`).
  void flushPendingCodeEditorSync() {
    _pendingCodeEditorFlushCallback?.call();
  }

  static bool _hasUnbalancedTonaDelimiters(String source) {
    final stack = <int>[];
    bool inString = false;
    bool inTripleString = false;
    bool inLineComment = false;
    for (int i = 0; i < source.length; i++) {
      final cu = source.codeUnitAt(i);
      if (inLineComment) {
        if (cu == 0x0A) {
          inLineComment = false;
        }
        continue;
      }
      if (inTripleString) {
        if (cu == 0x5C && i + 1 < source.length) {
          i++;
          continue;
        }
        if (cu == 0x22 &&
            i + 2 < source.length &&
            source.codeUnitAt(i + 1) == 0x22 &&
            source.codeUnitAt(i + 2) == 0x22) {
          inTripleString = false;
          i += 2;
        }
        continue;
      }
      if (inString) {
        if (cu == 0x0A) {
          return true;
        }
        if (cu == 0x5C && i + 1 < source.length) {
          i++;
          continue;
        }
        if (cu == 0x22) {
          inString = false;
        }
        continue;
      }
      if (cu == 0x2F &&
          i + 1 < source.length &&
          source.codeUnitAt(i + 1) == 0x2F) {
        inLineComment = true;
        i++;
        continue;
      }
      if (cu == 0x22) {
        if (i + 2 < source.length &&
            source.codeUnitAt(i + 1) == 0x22 &&
            source.codeUnitAt(i + 2) == 0x22) {
          inTripleString = true;
          i += 2;
        } else {
          inString = true;
        }
        continue;
      }
      if (cu == 0x28 || cu == 0x5B || cu == 0x7B) {
        stack.add(cu);
      } else if (cu == 0x29 || cu == 0x5D || cu == 0x7D) {
        final expected = cu == 0x29 ? 0x28 : (cu == 0x5D ? 0x5B : 0x7B);
        if (stack.isEmpty || stack.last != expected) {
          return true;
        }
        stack.removeLast();
      }
    }
    return inString || inTripleString || stack.isNotEmpty;
  }

  /// Returns `true` when the active `.tona` buffer currently has compile or syntax errors.
  bool get hasActiveCompileErrors {
    if (_holdingLastKnownGood) {
      return true;
    }
    if (_lens.diagnostics.any((TonaDiagnostic d) => d.isError)) {
      return true;
    }
    return _hasUnbalancedTonaDelimiters(activeFileSourceCode);
  }

  /// Runs canonical Rust `format_script` before persisting on manual Save,
  /// strictly guarded on zero compile errors so invalid draft code is never mangled.
  Future<void> _autoFormatBeforeSave() async {
    flushPendingCodeEditorSync();
    if (webBridge != null && !bridge.isNativeFfiBound) {
      await awaitInFlightBridgeMutations();
    }
    if (activeFileSourceCode.trim().isEmpty) {
      return;
    }
    if (_activeTrackFile == mainWorkspaceFile &&
        bridge.isNativeFfiBound &&
        _lastBridgeSyncedSource != _sourceCode) {
      _dispatchCommand(<String, Object?>{
        'cmd': 'load_script',
        'code': _sourceCode,
        'quantized': true,
      });
    }
    if (hasActiveCompileErrors) {
      return;
    }
    if (bridge.isNativeFfiBound) {
      formatScript();
      return;
    }
    final isLane = _activeTrackFile != mainWorkspaceFile;
    if (isLane) {
      _pendingLaneFormatFile = _activeTrackFile;
      _stemBufferMainSnapshots.remove(_activeTrackFile);
    }
    final request = <String, Object?>{
      'cmd': 'format_script',
      if (isLane) 'relative_path': _activeTrackFile,
    };
    _recordStudioEvent(const <String, Object?>{'event_kind': 'format_script'});
    if (webBridge != null) {
      final resp = await webBridge!.executeCommand(request);
      if (resp['status'] == 'document_updated') {
        _applyBridgeResponse(_normalizeBridgeResponse(resp));
      } else {
        _pendingLaneFormatFile = null;
      }
      return;
    }
    final resp = await bridge.executeCommand(request);
    if (resp['status'] == 'document_updated') {
      _applyBridgeResponse(_normalizeBridgeResponse(resp));
    } else {
      _pendingLaneFormatFile = null;
    }
  }

  /// Records a human-unit formatted collaborator knob/slidie status banner (`M41.10b`).
  void recordFormattedSlidieBanner(String formattedBanner) {
    _lastStatusBanner = formattedBanner;
    _pendingSlidieBannerOverride = formattedBanner;
    scheduleMicrotask(() {
      if (_pendingSlidieBannerOverride == formattedBanner) {
        _pendingSlidieBannerOverride = null;
      }
    });
  }

  final TonaRustBridge bridge;
  final StudioBridgeWeb? webBridge;
  StreamSubscription<ServerEnvelope>? _nativeBridgeSub;
  StreamSubscription<ServerEnvelope>? _webBridgeSub;
  final String localPeerId;
  final String localDisplayName;
  final String localColorHex;
  final WebAudioDriver _webAudio;
  WebAudioDriver get webAudio => _webAudio;
  final WebAudioStepSequencer _sequencer = WebAudioStepSequencer();

  late final StudioStore store;
  late final TransportViewModel transport;
  late final ArrangerViewModel arranger;
  late final MixerViewModel mixer;
  late final DeviceChainViewModel deviceChain;
  late final DetailEditorViewModel detailEditor;
  late final LiveViewModel live;
  late final AiChatViewModel aiChat;
  late final CollabViewModel collab;
  late final PreferencesViewModel preferencesViewModel;
  PreferencesViewModel get preferencesVm => preferencesViewModel;
  StudioPreferences get preferences => preferencesViewModel.preferences;
  bool get enableTouchGestures => preferences.display.enableTouchGestures;
  bool get autoSnapshotJjWorkingCopy =>
      preferences.workspace.autoSnapshotJjWorkingCopy;
  AgentRoomPolicy get agentRoomPolicy => preferences.collab.agentRoomPolicy;
  bool get autoForkOnReadOnlyEdit => preferences.collab.autoForkOnReadOnlyEdit;

  String? _errorMessage;
  String? get errorMessage => _errorMessage;
  int _bridgeApplyGeneration = 0;

  String? _activeOpenCommentPinId;
  String? get activeOpenCommentPinId => _activeOpenCommentPinId;

  bool _isEmbedMode = false;
  bool? _explicitEmbedModeOverride;
  bool get isEmbedMode => _explicitEmbedModeOverride ?? _isEmbedMode;
  bool get hasExplicitEmbedModeExit => _explicitEmbedModeOverride == false;
  void setEmbedMode(bool enabled) {
    if (_explicitEmbedModeOverride == enabled && _isEmbedMode == enabled) {
      return;
    }
    _explicitEmbedModeOverride = enabled;
    _isEmbedMode = enabled;
    notifyListeners();
  }

  String _sessionHash = 'local';
  String get sessionHash => _sessionHash;

  TonaVideoStageState _videoStageState = TonaVideoStageState.initial;
  bool _visualizerDeckExpanded = true;
  bool _videoSubsystemEnabled = true;

  TonaVideoStageState get videoStageState => _videoStageState;
  bool get visualizerDeckExpanded => _visualizerDeckExpanded;
  bool get videoSubsystemEnabled => _videoSubsystemEnabled;

  StudioThemeManager get themeManager => preferencesViewModel.themeManager;
  late final KeymapController keymapController;
  final ViewportZoomController zoomController = ViewportZoomController();
  final DockingLayoutEngine dockingEngine = DockingLayoutEngine();
  final ValueNotifier<RuntimeTelemetryFrame> telemetryNotifier =
      ValueNotifier<RuntimeTelemetryFrame>(RuntimeTelemetryFrame.idle);
  final ValueNotifier<SaveState> saveStateNotifier = ValueNotifier<SaveState>(
    const SaveState.synced(rev: 0, peers: 1),
  );
  ValueNotifier<SaveState> get saveStatusListenable => saveStateNotifier;
  SaveState get saveState => saveStateNotifier.value;
  SaveState get saveStatus => saveStateNotifier.value;

  String _sourceCode;
  int _revision = 1;
  String _sha256Hex = '';
  TonaDocumentLens _lens = TonaDocumentLens.empty;
  RuntimeTelemetryFrame _telemetry = RuntimeTelemetryFrame.idle;
  String? _lastWebTelemetryJson;
  List<TouchCompletionItem> _completions = const <TouchCompletionItem>[];
  List<ModuleCatalogEntry> _moduleCatalog = const <ModuleCatalogEntry>[];
  List<String> _supportedScales = const <String>[];
  List<TonaPresetEntry> _presets = const <TonaPresetEntry>[];
  String _activePresetName = 'Starter Groove';
  String _lastLoadedPresetName = 'Starter Groove';
  String get activePresetName => _activePresetName;
  VoidCallback? _pendingEditorFlushCallback;

  /// Registers the active code editor's pending debounce-compile flush hook (`M40.10`).
  void registerPendingEditorFlush(VoidCallback? callback) {
    _pendingEditorFlushCallback = callback;
  }

  /// Synchronously flushes any pending debounced code editor edits before transport start (`M40.10`).
  void flushPendingEditorChanges() {
    _pendingEditorFlushCallback?.call();
  }

  StudioWorkbenchTab _activeTab = StudioWorkbenchTab.pianoRoll;
  int _selectedMelodicSequenceIndex = 0, _selectedDrumPatternIndex = 0;
  String? _pinnedMelodicInstrumentId, _pinnedMelodicSectionName;
  String? _pinnedDrumInstrumentId, _pinnedDrumSectionName;
  String? _selectedInstrumentId, _lastStatusBanner;
  int _cursorByteOffset = 0, _activeLineNumber = 1;
  int _explicitFocusScriptSeq = 0;
  int get explicitFocusScriptSeq => _explicitFocusScriptSeq;
  bool _scaleLockEnabled = true, _inCodeLineFilterEnabled = false;

  /// The canonical full song source shown by default in the Code view.
  static const String mainWorkspaceFile = 'main.tona';

  /// Directory prefix of lane files (`tracks/<id>.tona`) a song may `use`.
  static const String laneFileDirPrefix = 'tracks/';

  /// File extension shared by `main.tona` and lane files.
  static const String tonaScriptFileExtension = '.tona';

  String _activeTrackFile = mainWorkspaceFile;
  final Map<String, String> _workspaceFileSources = <String, String>{};

  /// `main.tona` source right after a user-edited lane buffer was applied.
  /// While `main.tona` still equals this snapshot, the user's literal lane buffer
  /// is authoritative.
  final Map<String, String> _stemBufferMainSnapshots = <String, String>{};

  /// Whether the user's literal buffer for [path] is still in sync with `main.tona`.
  bool _isUserStemBufferCurrent(String path) =>
      _workspaceFileSources.containsKey(path) &&
      _stemBufferMainSnapshots[path] == _sourceCode;

  /// Stores a workspace lane source unless the user's literal buffer for
  /// [path] is still current (see [_stemBufferMainSnapshots]).
  void _storeProjectedTrackSource(String path, String projected) {
    if (_isUserStemBufferCurrent(path)) return;
    _stemBufferMainSnapshots.remove(path);
    _workspaceFileSources[path] = projected;
  }

  final List<String> _workspaceTrackFiles = <String>['main.tona'];
  bool _dualStackedDetailVisible = false, _codeDrawerVisible = true;
  Timer? _telemetryTimer;
  final Stopwatch _playbackStopwatch = Stopwatch();
  double _anchorBeat = 0.0;
  int _totalRealtimeMicros = 0;
  int _clientMutationSeq = 0, _acknowledgedMutationSeq = 0, _jjOpCount = 1;
  int _lastLoadScriptClientSeq = 0;
  int _inFlightBridgeMutations = 0;
  Completer<void>? _inFlightBridgeDrainCompleter;
  Future<void> _pendingWebMutationDrain = Future<void>.value();
  final List<int> _jjRedoOpStack = <int>[];
  bool _metronomeEnabled = false;
  final Set<String> _selectedClipIds = <String>{};
  String? _handledClipActionInTurn, _pendingLaneFormatFile;
  bool _holdingLastKnownGood = false;
  String? _lastBridgeSyncedSource;
  final Set<String> _pendingEditedStemFiles = <String>{};
  bool _isApplyingStudioIntentLocally = false;
  final List<Map<String, dynamic>> _studioEventLog = <Map<String, dynamic>>[];
  Map<String, dynamic>? _lastSyncedJjKeyframeBundle;

  static Map<String, dynamic> _normalizeBridgeResponse(
    Map<String, dynamic> resp,
  ) {
    if (resp['status'] == 'module_catalog_loaded') {
      return <String, dynamic>{...resp, 'status': 'catalog'};
    }
    if (resp['code_changed'] == true &&
        resp['status'] != 'document_updated' &&
        resp['status'] != 'workspace_updated') {
      return <String, dynamic>{...resp, 'status': 'document_updated'};
    }
    return resp;
  }

  void _handleBridgeMessage(Map<String, dynamic> resp) {
    if (_isDisposed) return;
    _applyBridgeResponse(_normalizeBridgeResponse(resp));
  }

  // Public Properties
  String get sourceCode => _sourceCode;
  int get revision => _revision;
  String get sha256Hex => _sha256Hex;
  TonaDocumentLens get lens => _lens;
  RuntimeTelemetryFrame get telemetry => _telemetry;
  List<TouchCompletionItem> get completions => _completions;
  List<ModuleCatalogEntry> get moduleCatalog => _moduleCatalog;
  List<String> get supportedScales => _supportedScales;
  List<TonaPresetEntry> get presets => _presets;
  StudioWorkbenchTab get activeTab => _activeTab;
  int get selectedMelodicSequenceIndex => _selectedMelodicSequenceIndex;
  int get selectedDrumPatternIndex => _selectedDrumPatternIndex;
  String? get selectedInstrumentId => _selectedInstrumentId;
  String? get selectedArrangementTrackId =>
      (_selectedInstrumentId != null &&
              arrangementTrackStrips.any(
                (t) => t.trackId == _selectedInstrumentId,
              ))
          ? _selectedInstrumentId
          : (arrangementTrackStrips.isNotEmpty
              ? arrangementTrackStrips.first.trackId
              : null);
  int get cursorByteOffset => _cursorByteOffset;
  int get activeLineNumber => _activeLineNumber;
  bool get scaleLockEnabled => _scaleLockEnabled;
  bool get inCodeLineFilterEnabled => _inCodeLineFilterEnabled;
  String? get lastStatusBanner => _lastStatusBanner;
  void setStatusBanner(String? value) {
    _pendingSlidieBannerOverride = null;
    _lastStatusBanner = value;
    notifyStudioChanged();
  }

  String get activeTrackFile => _activeTrackFile;
  List<String> get workspaceTrackFiles =>
      List<String>.unmodifiable(_workspaceTrackFiles);
  Map<String, String> get trackFileSources =>
      Map<String, String>.unmodifiable(_workspaceFileSources);
  String get activeFileSourceCode => trackFileSource(_activeTrackFile);
  bool get dualStackedDetailVisible => _dualStackedDetailVisible;
  bool get codeDrawerVisible => _codeDrawerVisible;
  bool _leftBrowserVisible = false;
  bool get leftBrowserVisible => _leftBrowserVisible;
  void toggleLeftBrowser() {
    _leftBrowserVisible = !_leftBrowserVisible;
    notifyListeners();
  }

  void updateSaveState(SaveState state) {
    saveStateNotifier.value = state;
    notifyListeners();
  }

  int get outboxCount =>
      saveState is SaveStateOfflinePending
          ? (saveState as SaveStateOfflinePending).outboxCount
          : 0;
  String get storageBackend => preferencesViewModel.storageBackend;
  bool get isOfflineSession => preferencesViewModel.isOfflineSession;
  DateTime? _lastServerSyncAt;
  DateTime? get lastServerSyncTimestamp => _lastServerSyncAt;
  String get lastServerSyncFormatted {
    final ts = _lastServerSyncAt;
    if (ts == null) return 'Never';
    final elapsed = DateTime.now().difference(ts);
    if (elapsed.inSeconds < 10) return 'Just now';
    if (elapsed.inSeconds < 60) return '${elapsed.inSeconds}s ago';
    if (elapsed.inMinutes < 60) return '${elapsed.inMinutes}m ago';
    return '${elapsed.inHours}h ago';
  }

  void recordServerSync([DateTime? timestamp]) {
    _lastServerSyncAt = timestamp ?? DateTime.now();
  }

  bool get isCollabConnected => isWsSessionConnected || collab.isWsConnected;
  void sendSliderSlidie(String p, double v, [String u = '']) =>
      collab.sendSliderSlidie(p, v, u);

  ValueListenable<double> get playheadBeatNotifier =>
      transport.playheadBeatNotifier;

  static bool _isStaleLegacyStarterCode(String? code) {
    if (code == null || code.isEmpty) return false;
    final trimmed = code.trimLeft();
    if (trimmed.startsWith('// Track file:')) return true;
    return trimmed.contains('#intro 4.bars') &&
        (trimmed.contains('[x . . .') ||
            trimmed.contains('[C2 . C2 .') ||
            trimmed.contains('.clip(id: #'));
  }

  // Initialization & Execution
  Future<void> initialize({
    bool startTelemetryLoop = false,
    String? initialSessionHash,
    bool restoreFromDisk = false,
  }) => _initializeController(
    startTelemetryLoop: startTelemetryLoop,
    initialSessionHash: initialSessionHash,
    restoreFromDisk: restoreFromDisk,
  );

  bool postIntent(StudioIntent intent, {ClientSeq? clientSeq}) =>
      _postIntentImpl(intent, clientSeq: clientSeq);

  bool postCommand(StudioCommand command, {ClientSeq? clientSeq}) {
    if (command case StudioCommandTransport(:final command)) {
      if (command is TransportCommandPlay ||
          (command is TransportCommandTogglePlay && !isPlaying)) {
        flushPendingCodeEditorSync();
      }
    }
    return _postCommandImpl(command, clientSeq: clientSeq);
  }

  void dispatchStudioEvent(Map<String, dynamic> rawEventPayload) =>
      _dispatchStudioEventImpl(rawEventPayload);

  @override
  void dispose() {
    _isDisposed = true;
    _releaseInFlightBridgeMutations();
    stopSixtyFpsTelemetry();
    telemetryNotifier.dispose();
    saveStateNotifier.dispose();
    keymapController.dispose();
    zoomController.dispose();
    dockingEngine.dispose();
    store.dispose();
    transport.dispose();
    arranger.dispose();
    mixer.dispose();
    deviceChain.dispose();
    detailEditor.dispose();
    live.dispose();
    aiChat.dispose();
    collab.dispose();
    preferencesViewModel.dispose();
    _nativeBridgeSub?.cancel();
    _webBridgeSub?.cancel();
    disposeCollabSampleCasBindings();
    webBridge?.dispose();
    bridge.dispose();
    super.dispose();
  }
}
