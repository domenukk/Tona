import 'dart:async';
import 'dart:math' as math;
import 'dart:ui' as ui;

import 'package:flutter/foundation.dart' show kIsWeb;
import 'package:flutter/gestures.dart'
    show PointerScrollEvent, PointerSignalEvent;
import 'package:flutter/material.dart';
import 'package:flutter/services.dart' show HardwareKeyboard;

import '../../core/bridge/tona_rust_bridge.dart';
import '../../core/constants/app_constants.dart';
import '../../core/models/studio_models.dart';
import '../../core/view_models/arranger_view_model.dart';
import '../../core/widgets/tactile_capsule_slider_shapes.dart';
import '../export/export_studio_modal.dart'
    show renderStudioShaderVideoArtifact;
import '../preferences/studio_export_file_saver.dart';
import '../preferences/theme_manager.dart';
import '../visualizers_and_collab/visualizers_and_collab_panel.dart';
import 'bottom_detail_tray.dart';
import 'web_gpu_shader_canvas.dart';
import 'package:tona/src/core/widgets/tona_zero_latency_tap.dart';

export 'web_gpu_shader_canvas.dart';

part 'video_stage_panel_controls_part.dart';

/// Single scheduled video scene or shader on the video timeline (`SPEC.md` §15).
class VideoTimelineEntry {
  const VideoTimelineEntry({
    required this.startBeat,
    required this.durationBeats,
    required this.source,
    this.fadeInBeats = 0.0,
    this.transition = 'crossfade',
  });

  final double startBeat;
  final double durationBeats;
  final String source;
  final double fadeInBeats;
  final String transition;

  double get endBeat => startBeat + durationBeats;
}

/// Instantaneous evaluated visual scene state at a given beat (`SPEC.md` §15).
class ActiveVideoSceneEvaluation {
  const ActiveVideoSceneEvaluation({
    required this.currentScene,
    this.previousScene,
    this.blendWeight = 1.0,
    this.transition = 'crossfade',
  });

  final String currentScene;
  final String? previousScene;
  final double blendWeight;
  final String transition;
}

/// Read-only access to track clips on [ArrangerViewModel] for [VideoTimelineSchedule] resolution.
extension VideoArrangerViewModelClipsExt on ArrangerViewModel {
  Map<String, List<ArrangementClipBlock>> get trackClips =>
      <String, List<ArrangementClipBlock>>{
        'visuals': clipsForTrack('visuals'),
        'video': clipsForTrack('video'),
      };
}

/// Schedules video timeline rows across arrangement clips and sections (`SPEC.md` §15).
class VideoTimelineSchedule {
  const VideoTimelineSchedule({required this.entries});

  final List<VideoTimelineEntry> entries;

  bool get hasEntries => entries.isNotEmpty;

  /// Diagnostic counter tracking invocations of schedule resolution.
  static int parseCallCount = 0;

  /// Resets [parseCallCount] for testing assertions.
  static void resetParseCallCount() {
    parseCallCount = 0;
  }

  /// Builds a [VideoTimelineSchedule] from the controller's structured arrangement clips or sections (`SPEC.md` §15).
  static VideoTimelineSchedule fromController(TonaStudioController controller) {
    parseCallCount++;

    // 1. First priority: controller arrangement clips
    final controllerClips =
        controller.clipsForTrack('visuals').isNotEmpty
            ? controller.clipsForTrack('visuals')
            : controller.clipsForTrack('video');
    if (controllerClips.isNotEmpty) {
      return fromArrangementClips(controllerClips);
    }

    // 2. Second priority: arranger track clips
    final visualsArranger = controller.arranger.trackClips['visuals'];
    final videoArranger = controller.arranger.trackClips['video'];
    final arrangerClips =
        (visualsArranger != null && visualsArranger.isNotEmpty)
            ? visualsArranger
            : (videoArranger ?? const <ArrangementClipBlock>[]);
    if (arrangerClips.isNotEmpty) {
      return fromArrangementClips(arrangerClips);
    }

    // 3. Third priority: structured arrangement sections from DocumentLens
    final sections = controller.lens.sections;
    if (sections.isNotEmpty) {
      return fromSections(sections);
    }

    // 4. Fourth priority: read-only query of Rust SSOT metadata via native bridge
    if (controller.bridge.isNativeFfiBound) {
      try {
        final res = controller.bridge.executeNativeCommandSync(
          const <String, dynamic>{'cmd': 'get_studio_state'},
        );
        if (res['studio_state'] is Map<String, dynamic>) {
          final state = res['studio_state'] as Map<String, dynamic>;
          final meta = state['metadata'];
          if (meta is Map<String, dynamic>) {
            final sched = fromTimelineMetadata(meta);
            if (sched.hasEntries) {
              return sched;
            }
          }
        }
      } catch (e) {
        debugPrint('[VideoTimelineSchedule] FFI inspection fallback: $e');
      }
    }

    // 5. Empty schedule fallback
    return const VideoTimelineSchedule(entries: <VideoTimelineEntry>[]);
  }

  /// Builds a [VideoTimelineSchedule] from structured arrangement clips.
  static VideoTimelineSchedule fromArrangementClips(
    List<ArrangementClipBlock> clips,
  ) {
    final entries =
        clips.map((ArrangementClipBlock c) {
            return VideoTimelineEntry(
              startBeat: c.startBeat,
              durationBeats: c.durationBeats,
              source: c.label.isNotEmpty ? c.label : '#cyberpunk_default',
              fadeInBeats: c.fadeInBeats,
              transition:
                  c.polymeterBadge.isNotEmpty ? c.polymeterBadge : 'crossfade',
            );
          }).toList()
          ..sort((a, b) => a.startBeat.compareTo(b.startBeat));
    return VideoTimelineSchedule(
      entries: List<VideoTimelineEntry>.unmodifiable(entries),
    );
  }

  /// Builds a [VideoTimelineSchedule] from structured arrangement sections.
  static VideoTimelineSchedule fromSections(List<SectionLens> sections) {
    final entries =
        sections.map((SectionLens s) {
            final name = s.name.startsWith('#') ? s.name : '#${s.name}';
            return VideoTimelineEntry(
              startBeat: s.startBeat,
              durationBeats: s.durationBeats,
              source: name,
            );
          }).toList()
          ..sort((a, b) => a.startBeat.compareTo(b.startBeat));
    return VideoTimelineSchedule(
      entries: List<VideoTimelineEntry>.unmodifiable(entries),
    );
  }

  /// Builds a [VideoTimelineSchedule] from Rust studio state metadata.
  static VideoTimelineSchedule fromTimelineMetadata(
    Map<String, dynamic> metadata,
  ) {
    final arrangementClips = parseArrangementClipsFromMetadata(
      metadata['arrangement_clips'],
    );
    final videoClips =
        arrangementClips?['visuals'] ??
        arrangementClips?['video'] ??
        const <ArrangementClipBlock>[];
    if (videoClips.isNotEmpty) {
      return fromArrangementClips(videoClips);
    }
    return const VideoTimelineSchedule(entries: <VideoTimelineEntry>[]);
  }

  /// Bridge-backed evaluation from Tona source code via the native Rust compiler.
  ///
  /// Eliminates custom regex parsing in Flutter by delegating compilation to Rust SSOT.
  static VideoTimelineSchedule parseFromScript(
    String code, {
    TonaRustBridge? bridge,
  }) {
    parseCallCount++;
    if (bridge != null && bridge.isNativeFfiBound) {
      try {
        final res = bridge.executeNativeCommandSync(<String, dynamic>{
          'cmd': 'load_script',
          'code': code,
          'quantized': false,
        });
        if (res['studio_state'] is Map<String, dynamic>) {
          final state = res['studio_state'] as Map<String, dynamic>;
          final meta = state['metadata'];
          if (meta is Map<String, dynamic>) {
            final sched = fromTimelineMetadata(meta);
            if (sched.hasEntries) return sched;
          }
        }
        if (res['lens'] is Map<String, dynamic>) {
          final lens = TonaDocumentLens.fromJson(
            res['lens'] as Map<String, dynamic>,
          );
          if (lens.sections.isNotEmpty) {
            return fromSections(lens.sections);
          }
        }
      } catch (e) {
        debugPrint('[VideoTimelineSchedule] FFI schedule fallback: $e');
      }
    }
    return const VideoTimelineSchedule(entries: <VideoTimelineEntry>[]);
  }

  /// Evaluates the active visual scene and transition blend weight at [beat].
  ActiveVideoSceneEvaluation evaluateAtBeat(double beat) {
    if (entries.isEmpty) {
      return const ActiveVideoSceneEvaluation(
        currentScene: '#cyberpunk_default',
      );
    }

    final sorted = List<VideoTimelineEntry>.of(entries)
      ..sort((a, b) => a.startBeat.compareTo(b.startBeat));

    int? candidateIdx;
    for (int i = 0; i < sorted.length; i++) {
      if (beat >= sorted[i].startBeat - 1e-6) {
        candidateIdx = i;
      }
    }

    final idx = candidateIdx ?? 0;
    final current = sorted[idx];
    final elapsed = (beat - current.startBeat).clamp(0.0, double.infinity);

    if (current.fadeInBeats > 1e-6 && elapsed < current.fadeInBeats) {
      final t = (elapsed / current.fadeInBeats).clamp(0.0, 1.0);
      final prev = idx > 0 ? sorted[idx - 1].source : null;
      return ActiveVideoSceneEvaluation(
        currentScene: current.source,
        previousScene: prev,
        blendWeight: t,
        transition: current.transition,
      );
    }

    return ActiveVideoSceneEvaluation(
      currentScene: current.source,
      previousScene: null,
      blendWeight: 1.0,
      transition: current.transition,
    );
  }
}

/// Mounted Video Track & Shader Stage view panel for the Bottom Detail Tray (`M5.5`).
class VideoStagePanel extends StatefulWidget {
  const VideoStagePanel({required this.controller, super.key});

  final TonaStudioController controller;

  @override
  State<VideoStagePanel> createState() => _VideoStagePanelState();
}

class _VideoStagePanelState extends State<VideoStagePanel> {
  final List<double> _shaderParams = List<double>.of(kDefaultVideoShaderParams);
  late final ValueNotifier<List<double>> _shaderParamsNotifier;
  late final ValueNotifier<VideoShaderUniforms> _liveUniformsNotifier;
  bool _isFullscreenStage = false;
  bool _showAdvancedShaderFx = true;
  String? _cachedSourceCode;
  int _cachedClipsSignature = 0;
  VideoTimelineSchedule _cachedSchedule = const VideoTimelineSchedule(
    entries: <VideoTimelineEntry>[],
  );
  ui.Image? _liveGpuFrame;
  String? _lastRenderedSceneId;
  bool _isFetchingFrame = false;
  bool _pendingFrameRepoll = false;
  Timer? _framePollTimer;
  bool _isExporting = false;
  ExtractedTonaShaderSource _cachedExtractedShader =
      ExtractedTonaShaderSource.presetDefault;
  ShaderCompileStatus? _shaderCompileStatus;

  void _handleShaderCompileStatus(ShaderCompileStatus status) {
    if (!mounted || _shaderCompileStatus == status) return;
    setState(() => _shaderCompileStatus = status);
  }

  void _toggleAdvancedShaderFx() =>
      setState(() => _showAdvancedShaderFx = !_showAdvancedShaderFx);

  VideoShaderUniforms _computeLiveUniforms({
    TonaVideoStageState? stageOverride,
    RuntimeTelemetryFrame? telemetryOverride,
  }) {
    final stage = stageOverride ?? widget.controller.videoStageState;
    final tele = telemetryOverride ?? widget.controller.telemetryNotifier.value;
    final effectiveBeat = math.max(
      tele.currentBeat,
      widget.controller.telemetry.currentBeat,
    );
    final effectivePeakL = math.max(
      tele.peakL,
      widget.controller.telemetry.peakL,
    );
    final effectivePeakR = math.max(
      tele.peakR,
      widget.controller.telemetry.peakR,
    );
    final effectiveSpectrum =
        tele.spectrumBins.isNotEmpty
            ? tele.spectrumBins
            : widget.controller.telemetry.spectrumBins;
    final isLightMode = _isLightControlTheme(
      widget.controller.themeManager.theme,
    );
    return VideoShaderUniforms.fromTelemetry(
      beat: effectiveBeat,
      bpm: widget.controller.bpm,
      peakL: effectivePeakL,
      peakR: effectivePeakR,
      bloom: stage.bloom,
      strobe: stage.strobe,
      sceneIndex: stage.scene.index,
      themeColor: _resolveStageAccentColor(
        stage.colorTheme,
        isLightMode: isLightMode,
      ),
      spectrumBins: effectiveSpectrum,
      spectrumModeIndex: stage.spectrumMode.index,
      scopeModeIndex: stage.scopeMode.index,
      mirrorModeIndex: stage.mirrorMode.index,
      shaderParams: List<double>.unmodifiable(_shaderParams),
    );
  }

  void _syncLiveUniforms({
    TonaVideoStageState? stageOverride,
    RuntimeTelemetryFrame? telemetryOverride,
  }) {
    _liveUniformsNotifier.value = _computeLiveUniforms(
      stageOverride: stageOverride,
      telemetryOverride: telemetryOverride,
    );
  }

  void _publishShaderParams() {
    _shaderParamsNotifier.value = List<double>.unmodifiable(_shaderParams);
    _syncLiveUniforms();
  }

  void _onVideoStageNotifierChanged() {
    if (!mounted) return;
    final stage = widget.controller.videoStageNotifier.value;
    final nextBloom = stage.bloom.clamp(0.0, 1.0);
    final nextStrobe = stage.strobe.clamp(0.0, 1.0);
    bool paramsChanged = false;
    if ((_shaderParams[VideoShaderParamIndices.bloom] - nextBloom).abs() >
        1e-6) {
      _shaderParams[VideoShaderParamIndices.bloom] = nextBloom;
      paramsChanged = true;
    }
    if ((_shaderParams[VideoShaderParamIndices.strobe] - nextStrobe).abs() >
        1e-6) {
      _shaderParams[VideoShaderParamIndices.strobe] = nextStrobe;
      paramsChanged = true;
    }
    if (paramsChanged) {
      _shaderParamsNotifier.value = List<double>.unmodifiable(_shaderParams);
    }
    _syncLiveUniforms(stageOverride: stage);
  }

  void _onTelemetryNotifierChanged() {
    if (!mounted) return;
    _syncLiveUniforms(
      telemetryOverride: widget.controller.telemetryNotifier.value,
    );
  }

  void _requestPausedNativeFramePoll() {
    if (kIsWeb || !mounted) return;
    if (_isFetchingFrame) {
      _pendingFrameRepoll = true;
      return;
    }
    _pollGpuFrame();
  }

  void _updateStageState(VoidCallback fn) {
    setState(fn);
    _requestPausedNativeFramePoll();
  }

  void _resetAllVideoAndShaderParams() {
    for (int i = 0; i < _shaderParams.length; i++) {
      _shaderParams[i] = kDefaultVideoShaderParams[i];
    }
    widget.controller.updateVideoOutStage(
      TonaVideoStageState.initial.copyWith(
        bloom: kDefaultVideoShaderParams[VideoShaderParamIndices.bloom],
        strobe: kDefaultVideoShaderParams[VideoShaderParamIndices.strobe],
      ),
    );
    _publishShaderParams();
    _updateStageState(() {});
  }

  int _computeVideoClipsSignature() {
    final clips =
        widget.controller.clipsForTrack('visuals').isNotEmpty
            ? widget.controller.clipsForTrack('visuals')
            : widget.controller.clipsForTrack('video');
    if (clips.isEmpty) return 0;
    return Object.hashAll(
      clips.map(
        (ArrangementClipBlock c) => Object.hash(
          c.clipId,
          c.startBeat,
          c.durationBeats,
          c.fadeInBeats,
          c.label,
        ),
      ),
    );
  }

  @override
  void initState() {
    super.initState();
    widget.controller.retainSpectralTelemetry();
    _hydrateShaderParamsFromController();
    _shaderParamsNotifier = ValueNotifier<List<double>>(
      List<double>.unmodifiable(_shaderParams),
    );
    _liveUniformsNotifier = ValueNotifier<VideoShaderUniforms>(
      _computeLiveUniforms(),
    );
    widget.controller.videoStageNotifier.addListener(
      _onVideoStageNotifierChanged,
    );
    widget.controller.telemetryNotifier.addListener(
      _onTelemetryNotifierChanged,
    );
    WidgetsBinding.instance.addPostFrameCallback((_) {
      if (mounted) {
        widget.controller.setVideoSubsystemEnabled(true);
        _startLiveFrameLoop();
      }
    });
  }

  @override
  void dispose() {
    widget.controller.videoStageNotifier.removeListener(
      _onVideoStageNotifierChanged,
    );
    widget.controller.telemetryNotifier.removeListener(
      _onTelemetryNotifierChanged,
    );
    _shaderParamsNotifier.dispose();
    _liveUniformsNotifier.dispose();
    widget.controller.releaseSpectralTelemetry();
    _framePollTimer?.cancel();
    _liveGpuFrame?.dispose();
    final ctrl = widget.controller;
    WidgetsBinding.instance.addPostFrameCallback((_) {
      ctrl.setVideoSubsystemEnabled(false);
    });
    super.dispose();
  }

  void _startLiveFrameLoop() {
    if (kIsWeb) return;
    _framePollTimer = Timer.periodic(const Duration(milliseconds: 100), (_) {
      if (mounted && widget.controller.transport.isPlaying) {
        _pollGpuFrame();
      }
    });
    _pollGpuFrame();
  }

  Future<void> _pollGpuFrame() async {
    if (kIsWeb || !mounted || _isFetchingFrame) return;
    _isFetchingFrame = true;
    _pendingFrameRepoll = false;
    try {
      final stage = widget.controller.videoStageState;
      _lastRenderedSceneId = stage.scene.id;
      final rgba = await widget.controller.renderVideoStageFrame(
        width: 160,
        height: 90,
        preset: stage.scene.id,
        shaderParams: _shaderParams,
      );
      if (rgba != null && mounted) {
        ui.decodeImageFromPixels(rgba, 160, 90, ui.PixelFormat.rgba8888, (
          ui.Image img,
        ) {
          if (mounted) {
            setState(() {
              _liveGpuFrame?.dispose();
              _liveGpuFrame = img;
            });
          } else {
            img.dispose();
          }
        });
      }
    } catch (e) {
      debugPrint('[VideoStagePanel] poll frame error: $e');
    } finally {
      _isFetchingFrame = false;
      if (_pendingFrameRepoll && mounted && !kIsWeb) {
        _pendingFrameRepoll = false;
        unawaited(_pollGpuFrame());
      }
    }
  }

  Future<void> _exportVideoFromStage() async {
    if (_isExporting) return;
    setState(() => _isExporting = true);
    try {
      final stage = widget.controller.videoStageState;
      final String filename;
      final int exportedByteLen;
      if (kIsWeb) {
        final artifact = await renderStudioShaderVideoArtifact(
          controller: widget.controller,
          preferredFormat: 'webm',
          width: 1280,
          height: 720,
          fps: 30.0,
          sampleRate: 48000,
        );
        exportedByteLen = artifact.bytes.length;
        filename =
            'tona_stage_${DateTime.now().millisecondsSinceEpoch}.${artifact.extension}';
        await StudioExportFileSaver.saveOrDownload(
          filename: filename,
          bytes: artifact.bytes,
          mimeType: artifact.mimeType,
          desktopStorageDir: widget.controller.bridge.storageDirPath,
        );
      } else {
        final bytes = await widget.controller.exportVideo(
          format: 'mp4',
          width: 1280,
          height: 720,
          fps: 30.0,
          preset: stage.scene.id,
        );
        exportedByteLen = bytes.length;
        filename = 'tona_stage_${DateTime.now().millisecondsSinceEpoch}.mp4';
        StudioExportFileSaver.saveExportedBytes(
          filename,
          bytes,
          mimeType: 'video/mp4',
        );
      }
      if (mounted) {
        final theme = _effectiveStudioTheme;
        final isLight =
            theme.mode == StudioThemeMode.abletonLight ||
            theme.background.computeLuminance() > 0.45;
        ScaffoldMessenger.of(context).showSnackBar(
          SnackBar(
            content: Text(
              'Video exported (${(exportedByteLen / 1024).toStringAsFixed(1)} KB)',
              style: const TextStyle(
                fontFeatures: <FontFeature>[FontFeature.tabularFigures()],
              ),
            ),
            backgroundColor:
                isLight ? const Color(0xFF0369A1) : AppConstants.accentCyan,
          ),
        );
      }
    } catch (e) {
      if (mounted) {
        final theme = _effectiveStudioTheme;
        final isLight =
            theme.mode == StudioThemeMode.abletonLight ||
            theme.background.computeLuminance() > 0.45;
        ScaffoldMessenger.of(context).showSnackBar(
          SnackBar(
            content: Text(
              'Failed to export video: $e',
              style: const TextStyle(
                fontFeatures: <FontFeature>[FontFeature.tabularFigures()],
              ),
            ),
            backgroundColor:
                isLight ? const Color(0xFFB91C1C) : AppConstants.statusError,
          ),
        );
      }
    } finally {
      if (mounted) setState(() => _isExporting = false);
    }
  }

  void _hydrateShaderParamsFromController() {
    final stage = widget.controller.videoStageState;
    _shaderParams[0] = stage.bloom.clamp(0.0, 1.0);
    _shaderParams[15] = stage.strobe.clamp(0.0, 1.0);
    for (final lv in widget.controller.lens.inCodeValues) {
      if (lv.numericValue == null) continue;
      final owner = lv.ownerId.toLowerCase();
      if (owner == 'video' ||
          owner == 'visuals' ||
          owner == 'videoout' ||
          owner.isEmpty) {
        final pName = lv.paramName.toLowerCase();
        final canonicalIdx = _VideoStagePanelControlsExt._kShaderParamNames
            .indexOf(pName);
        if (canonicalIdx >= 0 && canonicalIdx < _shaderParams.length) {
          _shaderParams[canonicalIdx] = lv.numericValue!.clamp(0.0, 1.0);
        } else if (pName.startsWith('p') && pName.length > 1) {
          final idx = int.tryParse(pName.substring(1));
          if (idx != null && idx >= 0 && idx < _shaderParams.length) {
            _shaderParams[idx] = lv.numericValue!.clamp(0.0, 1.0);
          }
        }
      }
    }
  }

  @override
  void didUpdateWidget(covariant VideoStagePanel oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (oldWidget.controller != widget.controller) {
      oldWidget.controller.videoStageNotifier.removeListener(
        _onVideoStageNotifierChanged,
      );
      oldWidget.controller.telemetryNotifier.removeListener(
        _onTelemetryNotifierChanged,
      );
      oldWidget.controller.setVideoSubsystemEnabled(false);
      widget.controller.setVideoSubsystemEnabled(true);
      widget.controller.videoStageNotifier.addListener(
        _onVideoStageNotifierChanged,
      );
      widget.controller.telemetryNotifier.addListener(
        _onTelemetryNotifierChanged,
      );
      _cachedSourceCode = widget.controller.sourceCode;
      _cachedSchedule = VideoTimelineSchedule.fromController(widget.controller);
      _hydrateShaderParamsFromController();
      WidgetsBinding.instance.addPostFrameCallback((_) {
        if (mounted) _publishShaderParams();
      });
    }
  }

  BuildContext? _innerScopeContext;
  bool _inInnerScopeBuild = false;

  @override
  BuildContext get context =>
      (_inInnerScopeBuild && _innerScopeContext != null)
          ? _innerScopeContext!
          : super.context;

  StudioThemeData _resolveStageTheme(BuildContext outerCtx) {
    final scope = StudioThemeScope.maybeOf(outerCtx);
    final scopeMgrTheme = scope?.themeManager?.theme;
    final scoped = scope?.theme;
    final mgrTheme = widget.controller.themeManager.theme;
    if (scopeMgrTheme != null &&
        (scopeMgrTheme.mode == StudioThemeMode.abletonLight ||
            scopeMgrTheme.background.computeLuminance() > 0.45 ||
            (scoped != null &&
                scoped.background.computeLuminance() <= 0.45 &&
                mgrTheme.background.computeLuminance() <= 0.45))) {
      return scopeMgrTheme;
    }
    if (scoped != null &&
        (scoped.mode == StudioThemeMode.abletonLight ||
            scoped.background.computeLuminance() > 0.45 ||
            scoped.mode != mgrTheme.mode) &&
        mgrTheme.background.computeLuminance() <= 0.45) {
      return scoped;
    }
    return mgrTheme;
  }

  @override
  Widget build(BuildContext outerContext) {
    return ListenableBuilder(
      listenable: Listenable.merge(<Listenable?>[
        widget.controller,
        widget.controller.themeManager,
        StudioThemeScope.maybeOf(outerContext)?.themeManager,
      ]),
      builder: (BuildContext outerCtx, _) {
        final resolvedTheme = _resolveStageTheme(outerCtx);
        final effectiveThemeManager =
            StudioThemeScope.maybeOf(outerCtx)?.themeManager ??
            widget.controller.themeManager;
        final stage = widget.controller.videoStageState;
        final currentSource = widget.controller.sourceCode;
        final currentClipsSig = _computeVideoClipsSignature();
        if (currentSource != _cachedSourceCode ||
            currentClipsSig != _cachedClipsSignature) {
          final sourceChanged = currentSource != _cachedSourceCode;
          _cachedSourceCode = currentSource;
          _cachedClipsSignature = currentClipsSig;
          _cachedSchedule = VideoTimelineSchedule.fromController(
            widget.controller,
          );
          if (sourceChanged) {
            _cachedExtractedShader = extractTonaShaderSource(currentSource);
            _shaderCompileStatus = compileAndValidateTonaShader(
              _cachedExtractedShader,
              targetBackend:
                  _shaderCompileStatus?.backend ??
                  (_liveGpuFrame != null
                      ? VideoShaderBackend.nativeGpu
                      : VideoShaderBackend.canvas2dFallback),
            );
            _hydrateShaderParamsFromController();
            WidgetsBinding.instance.addPostFrameCallback((_) {
              if (mounted) _publishShaderParams();
            });
          }
        }
        final nextBloom = stage.bloom.clamp(0.0, 1.0);
        final nextStrobe = stage.strobe.clamp(0.0, 1.0);
        if ((_shaderParams[0] - nextBloom).abs() > 1e-6 ||
            (_shaderParams[15] - nextStrobe).abs() > 1e-6) {
          _shaderParams[0] = nextBloom;
          _shaderParams[15] = nextStrobe;
          WidgetsBinding.instance.addPostFrameCallback((_) {
            if (mounted) _publishShaderParams();
          });
        }

        if (!kIsWeb &&
            _lastRenderedSceneId != stage.scene.id &&
            !_isFetchingFrame) {
          WidgetsBinding.instance.addPostFrameCallback((_) {
            if (mounted) _pollGpuFrame();
          });
        }
        return StudioThemeScope(
          theme: resolvedTheme,
          themeManager: effectiveThemeManager,
          child: Builder(
            builder: (BuildContext innerCtx) {
              _innerScopeContext = innerCtx;
              _inInnerScopeBuild = true;
              try {
                const double tallStageMinHeight = 340.0;
                const double splitStackMaxWidth = 860.0;
                const int stackedPreviewFlex = 55;
                const int stackedControlsFlex = 45;
                const int wideStagePreviewFlex = 5;
                const int wideStageControlsFlex = 5;
                const int trayPreviewFlex = 4;
                const int trayControlsFlex = 6;
                return LayoutBuilder(
                  builder: (BuildContext _, BoxConstraints constraints) {
                    final isTallStage =
                        constraints.maxHeight >= tallStageMinHeight;
                    final stackVertically =
                        !_isFullscreenStage &&
                        isTallStage &&
                        constraints.maxWidth < splitStackMaxWidth;
                    if (stackVertically) {
                      return Column(
                        crossAxisAlignment: CrossAxisAlignment.stretch,
                        children: <Widget>[
                          Expanded(
                            flex: stackedPreviewFlex,
                            child: RepaintBoundary(
                              child: _buildVideoStagePreview(stage),
                            ),
                          ),
                          Container(height: 0.8, color: resolvedTheme.divider),
                          Expanded(
                            flex: stackedControlsFlex,
                            child: _buildVideoControlsAndParams(stage),
                          ),
                        ],
                      );
                    }
                    return Row(
                      crossAxisAlignment: CrossAxisAlignment.stretch,
                      children: <Widget>[
                        Expanded(
                          flex:
                              _isFullscreenStage
                                  ? 10
                                  : (isTallStage
                                      ? wideStagePreviewFlex
                                      : trayPreviewFlex),
                          child: RepaintBoundary(
                            child: _buildVideoStagePreview(stage),
                          ),
                        ),
                        if (!_isFullscreenStage) ...<Widget>[
                          Container(width: 0.8, color: resolvedTheme.divider),
                          Expanded(
                            flex:
                                isTallStage
                                    ? wideStageControlsFlex
                                    : trayControlsFlex,
                            child: _buildVideoControlsAndParams(stage),
                          ),
                        ],
                      ],
                    );
                  },
                );
              } finally {
                _inInnerScopeBuild = false;
              }
            },
          ),
        );
      },
    );
  }

  Widget _buildVideoStagePreview(TonaVideoStageState stage) {
    final hasVideoClips =
        widget.controller.clipsForTrack('visuals').isNotEmpty ||
        widget.controller.clipsForTrack('video').isNotEmpty ||
        (widget.controller.arranger.trackClips['visuals']?.isNotEmpty ??
            false) ||
        (widget.controller.arranger.trackClips['video']?.isNotEmpty ?? false) ||
        widget.controller.sourceCode.contains('VideoOut');

    final studioTheme = _effectiveStudioTheme;
    final isLightMode = _isLightControlTheme(studioTheme);
    final previewSurface =
        isLightMode ? const Color(0xFFF1F5F9) : const Color(0xFF080B10);
    final pillSurface =
        isLightMode
            ? Colors.white.withValues(alpha: 0.90)
            : const Color(0xFF141923).withValues(alpha: 0.85);
    final pillBorder =
        isLightMode ? const Color(0xFFCBD5E1) : const Color(0xFF1E293B);
    final activeCyan =
        isLightMode ? const Color(0xFF0369A1) : AppConstants.accentCyan;

    return Container(
      key: BottomDetailTrayKeys.videoStagePreview,
      margin: const EdgeInsets.all(6.0),
      decoration: BoxDecoration(
        color: previewSurface,
        borderRadius: BorderRadius.circular(5.0),
      ),
      child: Stack(
        children: <Widget>[
          Positioned.fill(
            child: ClipRRect(
              borderRadius: BorderRadius.circular(5.0),
              child: WebGpuShaderCanvas(
                key: const Key('video_stage_web_gpu_canvas'),
                extractedShader: _cachedExtractedShader,
                scene: stage.scene,
                colorTheme: stage.colorTheme,
                uniforms: _liveUniformsNotifier.value,
                uniformsListenable: _liveUniformsNotifier,
                onCompileStatusChanged: _handleShaderCompileStatus,
                fallbackChild:
                    _liveGpuFrame != null
                        ? RawImage(image: _liveGpuFrame!, fit: BoxFit.cover)
                        : ValueListenableBuilder<VideoShaderUniforms>(
                          valueListenable: _liveUniformsNotifier,
                          builder: (
                            BuildContext _,
                            VideoShaderUniforms liveU,
                            _,
                          ) {
                            final tele =
                                widget.controller.telemetryNotifier.value;
                            final effectiveBeat = math.max(
                              tele.currentBeat,
                              widget.controller.telemetry.currentBeat,
                            );
                            final effectivePeakL = math.max(
                              tele.peakL,
                              widget.controller.telemetry.peakL,
                            );
                            final effectivePeakR = math.max(
                              tele.peakR,
                              widget.controller.telemetry.peakR,
                            );
                            final effectiveSpectrum =
                                tele.spectrumBins.isNotEmpty
                                    ? tele.spectrumBins
                                    : widget.controller.telemetry.spectrumBins;
                            final activeEval =
                                _cachedSchedule.hasEntries
                                    ? _cachedSchedule.evaluateAtBeat(
                                      effectiveBeat,
                                    )
                                    : null;
                            return CustomPaint(
                              painter: _VideoStagePreviewPainter(
                                scene: stage.scene,
                                theme: stage.colorTheme,
                                bloom: liveU.bloom,
                                strobe: liveU.strobe,
                                spectrumMode: stage.spectrumMode,
                                scopeMode: stage.scopeMode,
                                mirrorMode: stage.mirrorMode,
                                currentBeat: effectiveBeat,
                                peakL: effectivePeakL,
                                peakR: effectivePeakR,
                                activeEval: activeEval,
                                spectrumBins: effectiveSpectrum,
                                shaderParams: liveU.shaderParams,
                                isLightMode: isLightMode,
                              ),
                            );
                          },
                        ),
              ),
            ),
          ),
          // Top status & pop-out toolbar overlay
          Positioned(
            top: 6.0,
            left: 6.0,
            right: 6.0,
            child: LayoutBuilder(
              builder: (BuildContext context, BoxConstraints previewRowBox) {
                final isNarrowPreview = previewRowBox.maxWidth < 250.0;
                final isCompactExport = previewRowBox.maxWidth < 320.0;
                return Row(
                  mainAxisAlignment: MainAxisAlignment.spaceBetween,
                  children: <Widget>[
                    Flexible(
                      child: GestureDetector(
                        behavior: HitTestBehavior.opaque,
                        onDoubleTap: _resetAllVideoAndShaderParams,
                        child: Container(
                          key: const Key('video_stage_title_badge'),
                          height: 22.0,
                          padding: EdgeInsets.symmetric(
                            horizontal: isNarrowPreview ? 4.5 : 6.0,
                          ),
                          decoration: BoxDecoration(
                            color: Colors.transparent,
                            borderRadius: BorderRadius.circular(5.0),
                            border: Border.all(
                              color: Colors.transparent,
                              width: 0.8,
                            ),
                          ),
                          child: Center(
                            widthFactor: 1.0,
                            child: ValueListenableBuilder<
                              RuntimeTelemetryFrame
                            >(
                              valueListenable:
                                  widget.controller.telemetryNotifier,
                              builder: (
                                BuildContext _,
                                RuntimeTelemetryFrame notifierTele,
                                _,
                              ) {
                                final effectiveBeat = math.max(
                                  notifierTele.currentBeat,
                                  widget.controller.telemetry.currentBeat,
                                );
                                final activeEval =
                                    _cachedSchedule.hasEntries
                                        ? _cachedSchedule.evaluateAtBeat(
                                          effectiveBeat,
                                        )
                                        : null;
                                final displayLabel =
                                    (activeEval != null && hasVideoClips)
                                        ? (activeEval.previousScene != null
                                            ? '${activeEval.currentScene} (crossfading from ${activeEval.previousScene} · ${(activeEval.blendWeight * 100).toInt()}%)'
                                            : activeEval.currentScene)
                                        : (stage.colorTheme.label ==
                                                'Preset Default'
                                            ? stage.scene.label
                                            : '${stage.scene.label} · ${stage.colorTheme.label}');
                                final effectiveDisplayLabel =
                                    (previewRowBox.maxWidth < 480.0 &&
                                            activeEval != null &&
                                            hasVideoClips &&
                                            activeEval.previousScene != null)
                                        ? '${activeEval.currentScene} ← ${activeEval.previousScene} · ${(activeEval.blendWeight * 100).toInt()}%'
                                        : displayLabel;
                                return Text(
                                  effectiveDisplayLabel,
                                  maxLines: 1,
                                  overflow: TextOverflow.ellipsis,
                                  style: TextStyle(
                                    fontFamily: AppConstants.monoFontFamily,
                                    fontSize: 10.0,
                                    letterSpacing: isNarrowPreview ? -0.3 : 0.0,
                                    fontWeight: FontWeight.w600,
                                    fontFeatures: const <FontFeature>[
                                      FontFeature.tabularFigures(),
                                    ],
                                    color: activeCyan,
                                  ),
                                );
                              },
                            ),
                          ),
                        ),
                      ),
                    ),
                    SizedBox(width: isNarrowPreview ? 3.0 : 4.0),
                    Row(
                      mainAxisSize: MainAxisSize.min,
                      children: <Widget>[
                        if (!isNarrowPreview)
                          _buildGpuShaderBackendBadge(
                            studioTheme: studioTheme,
                            isLightMode: isLightMode,
                            pillSurface: pillSurface,
                            pillBorder: pillBorder,
                          ),
                        Tooltip(
                          message: 'Export offline MP4 video',
                          child: InkWell(
                            key: BottomDetailTrayKeys.videoStageExportBtn,
                            onTap: _isExporting ? null : _exportVideoFromStage,
                            borderRadius: BorderRadius.circular(5.0),
                            child: Container(
                              key: const Key('video_stage_export_mp4_badge'),
                              height: 24.0,
                              margin: EdgeInsets.only(
                                right: isNarrowPreview ? 3.0 : 4.0,
                              ),
                              padding: EdgeInsets.symmetric(
                                horizontal: isNarrowPreview ? 5.0 : 7.0,
                              ),
                              decoration: BoxDecoration(
                                color:
                                    _isExporting
                                        ? activeCyan.withValues(alpha: 0.16)
                                        : pillSurface,
                                borderRadius: BorderRadius.circular(5.0),
                              ),
                              child: Center(
                                widthFactor: 1.0,
                                child: Row(
                                  mainAxisSize: MainAxisSize.min,
                                  children: <Widget>[
                                    if (_isExporting)
                                      SizedBox(
                                        width: 10,
                                        height: 10,
                                        child: CircularProgressIndicator(
                                          strokeWidth: 1.5,
                                          color: activeCyan,
                                        ),
                                      )
                                    else if (!isCompactExport) ...<Widget>[
                                      TonaSvgIcon(
                                        TonaIcon.download,
                                        size: 10.5,
                                        color: studioTheme.secondaryText,
                                        excludeSemantics: true,
                                      ),
                                      const SizedBox(width: 4),
                                    ],
                                    Text(
                                      _isExporting ? 'Exporting...' : 'Export',
                                      style: TextStyle(
                                        fontFamily: AppConstants.monoFontFamily,
                                        fontSize: 10.0,
                                        fontWeight: FontWeight.w600,
                                        fontFeatures: const <FontFeature>[
                                          FontFeature.tabularFigures(),
                                        ],
                                        color:
                                            _isExporting
                                                ? activeCyan
                                                : studioTheme.secondaryText,
                                      ),
                                    ),
                                  ],
                                ),
                              ),
                            ),
                          ),
                        ),
                        // Fullscreen Stage Toggle
                        Tooltip(
                          message:
                              _isFullscreenStage
                                  ? 'Exit Fullscreen'
                                  : 'Fullscreen Stage',
                          child: TonaZeroLatencyTap.ink(
                            gestureKey:
                                BottomDetailTrayKeys.videoFullscreenToggle,
                            onTap:
                                () => setState(
                                  () =>
                                      _isFullscreenStage = !_isFullscreenStage,
                                ),
                            onDoubleTap:
                                () =>
                                    setState(() => _isFullscreenStage = false),
                            borderRadius: BorderRadius.circular(5.0),
                            child: Container(
                              width: 24.0,
                              height: 24.0,
                              alignment: Alignment.center,
                              decoration: BoxDecoration(
                                color:
                                    _isFullscreenStage
                                        ? activeCyan.withValues(alpha: 0.16)
                                        : pillSurface,
                                borderRadius: BorderRadius.circular(5.0),
                              ),
                              child: TonaSvgIcon(
                                _isFullscreenStage
                                    ? TonaIcon.fullscreenExit
                                    : TonaIcon.fullscreen,
                                size: 13.0,
                                excludeSemantics: true,
                                color:
                                    _isFullscreenStage
                                        ? activeCyan
                                        : studioTheme.secondaryText,
                              ),
                            ),
                          ),
                        ),
                      ],
                    ),
                  ],
                );
              },
            ),
          ),
          if (_shaderCompileStatus?.hasError ?? false)
            _buildShaderCompileErrorBanner(
              errorMessage: _shaderCompileStatus!.errorMessage!,
              studioTheme: studioTheme,
              isLightMode: isLightMode,
            ),
        ],
      ),
    );
  }
}
