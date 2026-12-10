import 'dart:io' as io show Platform;

import 'package:flutter/foundation.dart' show kIsWeb;
import 'package:flutter/material.dart';
import 'package:flutter/services.dart' show LogicalKeyboardKey;

import '../../core/bridge/tona_studio_controller.dart';
import '../../core/constants/app_constants.dart';
import '../../core/icons/tona_icons.dart';
import '../../core/models/studio_models.dart' show SectionLens, TonaDiagnostic;
import '../../core/widgets/tona_zero_latency_tap.dart';
import '../preferences/preferences_modal.dart' show TonaVideoExportAspectRatio;
import '../preferences/studio_export_file_saver.dart';
import '../preferences/theme_manager.dart';
import '../studio/web_gpu_shader_canvas.dart'
    show
        VideoShaderBackend,
        compileAndValidateTonaShader,
        extractTonaShaderSource;
import '../visualizers_and_collab/visualizers_and_collab_panel.dart'
    show TonaVideoScenePreset, TonaVideoStageState;
import 'project_file_tree_dialog.dart';

part 'export_studio_modal_controls_part.dart';
part 'export_studio_modal_sections_part.dart';

/// Video container format choices exposed by [ExportStudioModal] (`M40.4`).
enum StudioVideoContainerFormat {
  webm('webm', 'WebM', 'video/webm'),
  mp4('mp4', 'MP4', 'video/mp4');

  const StudioVideoContainerFormat(this.wireSlug, this.label, this.mimeType);
  final String wireSlug;
  final String label;
  final String mimeType;
}

/// Timeline scope exported by [ExportStudioModal] (`M40.4`).
enum StudioExportScopeKind {
  fullSong('full', 'Full Song'),
  activeLoop('loop', 'Active Loop'),
  section('section', 'Section');

  const StudioExportScopeKind(this.wireSlug, this.label);
  final String wireSlug;
  final String label;
}

/// Builds the canonical 20-slot `VideoOut` shader parameter array from [TonaVideoStageState].
List<double> buildCanonicalVideoShaderParams(TonaVideoStageState stage) =>
    <double>[
      (stage.bloom * 1.6).clamp(0.0, 2.0), // [0] bloom
      (1.0 + stage.kaleidoscope * 7.0).clamp(1.0, 8.0), // [1] kaleidoscope
      (0.35 + stage.reactivity * 1.8).clamp(0.1, 3.0), // [2] reactivity
      0.08, // [3] camera_shake
      stage.zoom.clamp(0.25, 4.0), // [4] zoom
      0.0, // [5] rotation
      stage.spectrumMode.index.toDouble(), // [6] spectrum_mode
      stage.scopeMode.index.toDouble(), // [7] scope_mode
      stage.colorTheme.index.toDouble(), // [8] color_theme
      0.0, // [9] hue_shift
      stage.aberration.clamp(0.0, 1.0), // [10] aberration
      0.38, // [11] vignette
      stage.mirrorMode.index.toDouble(), // [12] mirror_mode
      1.0, // [13] speed
      1.08, // [14] contrast
      stage.strobe.clamp(0.0, 1.0), // [15] strobe
      0.25, // [16] morph
      -1.0, // [17] target_scene
      0.0, // [18] scene_mix
      0.0, // [19] transition_mode
    ];

/// Aspect-preserving CPU/WASM animated GIF export dimensions and frame rate (`M40.8g`).
const int kStudioGifLandscapeWidth = 384;
const int kStudioGifLandscapeHeight = 216;
const int kStudioGifSquareSize = 320;
const int kStudioGifVerticalWidth = 216;
const int kStudioGifVerticalHeight = 384;
const double kStudioGifExportFps = 12.0;

/// Returns aspect-preserving `(width, height)` for full-duration animated GIF export (`M40.8g`).
({int width, int height}) resolveStudioGifExportDimensions(
  TonaVideoExportAspectRatio aspectRatio,
) => switch (aspectRatio) {
  TonaVideoExportAspectRatio.landscape16x9 => (
    width: kStudioGifLandscapeWidth,
    height: kStudioGifLandscapeHeight,
  ),
  TonaVideoExportAspectRatio.square1x1 => (
    width: kStudioGifSquareSize,
    height: kStudioGifSquareSize,
  ),
  TonaVideoExportAspectRatio.vertical9x16 => (
    width: kStudioGifVerticalWidth,
    height: kStudioGifVerticalHeight,
  ),
};

/// Formats a duration in seconds as fixed-width `M:SS.d` (`M40.4`).
String formatExportDurationReadout(double seconds) {
  final clamped = seconds.isFinite && seconds > 0.0 ? seconds : 0.0;
  final totalTenths = (clamped * 10.0).round();
  final mins = totalTenths ~/ 600;
  final remTenths = totalTenths % 600;
  final secs = remTenths ~/ 10;
  final tenths = remTenths % 10;
  final secPad = secs < 10 ? '0$secs' : '$secs';
  return '$mins:$secPad.$tenths';
}

/// Renders and returns a playable video artifact honoring the `.tona` shader and active scope (`M40.4`).
Future<MuxedWebVideoArtifact> renderStudioShaderVideoArtifact({
  required TonaStudioController controller,
  required String preferredFormat,
  required int width,
  required int height,
  required double fps,
  required int sampleRate,
  StudioAudioNormalizationMode normalize = StudioAudioNormalizationMode.off,
  TonaVideoScenePreset? preset,
  bool isWebOverride = false,
  double? durationSeconds,
  double? startBeat,
  double? endBeat,
  String? sectionName,
}) async {
  final stage = controller.videoStageState;
  final shaderParams = buildCanonicalVideoShaderParams(stage);
  double? resolvedStartBeat = startBeat;
  if (resolvedStartBeat == null &&
      sectionName != null &&
      sectionName.trim().isNotEmpty) {
    final q = sectionName.trim().replaceFirst('#', '').toLowerCase();
    for (final sec in controller.lens.sections) {
      if (sec.name.replaceFirst('#', '').toLowerCase() == q) {
        resolvedStartBeat = sec.startBeat;
        break;
      }
    }
  }
  final useWebMuxer =
      kIsWeb ||
      isWebOverride ||
      StudioExportFileSaver.muxedVideoOverrideForTesting != null;

  if (useWebMuxer) {
    final extracted = extractTonaShaderSource(controller.sourceCode);
    final compiled = compileAndValidateTonaShader(
      extracted,
      targetBackend: VideoShaderBackend.webGl2,
    );
    final pcm = await controller.renderStereoPcmForVideoMux(
      sampleRate: sampleRate,
      normalize: normalize,
      durationSeconds: durationSeconds,
      startBeat: startBeat,
      endBeat: endBeat,
      sectionName: sectionName,
    );
    return StudioExportFileSaver.exportMuxedWebVideo(
      width: width,
      height: height,
      fps: fps,
      durationSeconds: pcm.durationSeconds,
      audioLeft: pcm.left,
      audioRight: pcm.right,
      sampleRate: pcm.sampleRate,
      preset: preset?.id,
      preferredFormat: preferredFormat,
      startBeat: resolvedStartBeat,
      bpm: controller.lens.bpm,
      sourceCode: controller.sourceCode,
      shaderSource: extracted.isCustom ? extracted.rawSource : null,
      compiledGlslEs300:
          compiled.isCompiled && compiled.compiledGlslEs300.isNotEmpty
              ? compiled.compiledGlslEs300
              : null,
      shaderParams: shaderParams,
      bloom: stage.bloom,
      strobe: stage.strobe,
      sceneIndex: preset?.index,
    );
  }

  final normalizedFmt =
      preferredFormat.trim().toLowerCase() == 'webm' ? 'webm' : 'mp4';
  final resolvedMime = normalizedFmt == 'webm' ? 'video/webm' : 'video/mp4';
  final bytes = await controller.exportVideo(
    format: normalizedFmt,
    width: width,
    height: height,
    fps: fps,
    sampleRate: sampleRate,
    normalize: normalize,
    preset: preset?.id,
    durationSeconds: durationSeconds,
    startBeat: startBeat,
    endBeat: endBeat,
    sectionName: sectionName,
    shaderParams: shaderParams,
  );
  return MuxedWebVideoArtifact(
    bytes: bytes,
    extension: normalizedFmt,
    mimeType: resolvedMime,
  );
}

/// Callback signature for overriding file saving in widget tests.
typedef ExportStudioFileSaver =
    void Function(String filename, List<int> bytes, String mimeType);

/// First-class borderless Export & Import Studio modal exposing WAV, FLAC, Stems ZIP,
/// MIDI (`.mid`), Live Set (`.als`), full-song shader Video (WebM/MP4), Animated GIF,
/// Project Bundle (`.tona`), and non-destructive MIDI track import (`M40.4`).
class ExportStudioModal extends StatefulWidget {
  const ExportStudioModal({
    super.key,
    required this.controller,
    this.isWebOverride,
    this.fileSaverOverride,
    this.initialMidiImportMode = StudioMidiImportMode.appendTracks,
  });

  final TonaStudioController controller;
  final bool? isWebOverride;
  final ExportStudioFileSaver? fileSaverOverride;
  final StudioMidiImportMode initialMidiImportMode;

  /// Presents the unified [ExportStudioModal] over the active studio navigator.
  static Future<void> show(
    BuildContext context,
    TonaStudioController controller, {
    StudioMidiImportMode initialMidiImportMode =
        StudioMidiImportMode.appendTracks,
  }) {
    final nav = Navigator.maybeOf(context);
    if (nav == null) return Future<void>.value();
    final scoped = StudioThemeScope.maybeOf(context);
    final studioTheme = scoped?.theme ?? controller.themeManager.theme;
    final themeManager = scoped?.themeManager ?? controller.themeManager;
    return showDialog<void>(
      context: context,
      barrierDismissible: true,
      builder:
          (BuildContext ctx) => StudioThemeScope(
            theme: studioTheme,
            themeManager: themeManager,
            child: ExportStudioModal(
              controller: controller,
              initialMidiImportMode: initialMidiImportMode,
            ),
          ),
    );
  }

  @override
  State<ExportStudioModal> createState() => _ExportStudioModalState();
}

class _ExportStudioModalState extends State<ExportStudioModal> {
  int _sampleRate = 48000;
  int _bitDepth = 24;
  StudioAudioDitherMode _dither = StudioAudioDitherMode.off;
  StudioAudioNormalizationMode _normalize = StudioAudioNormalizationMode.off;
  StudioAudioExportFormat _stemsFormat = StudioAudioExportFormat.wav;
  StudioExportScopeKind _scopeKind = StudioExportScopeKind.fullSong;
  String? _selectedSectionName;
  StudioVideoContainerFormat _videoFormat = StudioVideoContainerFormat.webm;
  TonaVideoExportAspectRatio _aspectRatio =
      TonaVideoExportAspectRatio.landscape16x9;
  int _videoFps = 30;
  TonaVideoScenePreset? _videoPreset;
  late StudioMidiImportMode _midiImportMode;
  bool _showImportTab = false;
  bool _showVideoOptions = false;
  bool _isBusy = false;
  String? _statusText;
  String? _errorText;

  @override
  void initState() {
    super.initState();
    _midiImportMode = widget.initialMidiImportMode;
  }

  bool get _isWeb => widget.isWebOverride ?? kIsWeb;

  String get _fileStem => StudioExportFileSaver.sanitizeExportFileStem(
    widget.controller.sessionTitle,
  );

  StudioThemeData _resolveTheme(BuildContext context) =>
      StudioThemeScope.resolveEffective(
        context,
        fallbackPreset: widget.controller.preferences.theme.themePreset,
        explicit: widget.controller.themeManager.theme,
      );

  double _resolveBeatsPerBar() {
    final parts = widget.controller.transport.timeSignature.split('/');
    final numVal = parts.isNotEmpty ? (int.tryParse(parts[0].trim()) ?? 4) : 4;
    final denVal = parts.length > 1 ? (int.tryParse(parts[1].trim()) ?? 4) : 4;
    return (numVal > 0 && denVal > 0) ? numVal * (4.0 / denVal) : 4.0;
  }

  (double? startBeat, double? endBeat, String? sectionName) _scopeWindow() {
    final c = widget.controller;
    return switch (_scopeKind) {
      StudioExportScopeKind.fullSong => (null, null, null),
      StudioExportScopeKind.activeLoop => () {
        final start = c.transport.loopStartBeat;
        final end =
            c.transport.loopEndBeat > start
                ? c.transport.loopEndBeat
                : start + 4.0 * _resolveBeatsPerBar();
        return (start, end, null);
      }(),
      StudioExportScopeKind.section => (null, null, _selectedSectionName),
    };
  }

  double _activeScopeDurationSeconds() {
    final c = widget.controller;
    final (startBeat, endBeat, secName) = _scopeWindow();
    if (startBeat != null && endBeat != null && endBeat > startBeat) {
      return c.computeBeatWindowDurationSeconds(startBeat, endBeat);
    }
    if (secName != null && secName.isNotEmpty) {
      for (final s in c.lens.sections) {
        if (s.name.replaceFirst('#', '').toLowerCase() ==
            secName.toLowerCase()) {
          return c.computeBeatWindowDurationSeconds(
            s.startBeat,
            s.startBeat + s.durationBeats,
          );
        }
      }
    }
    return c.computeFullSongDurationSeconds();
  }

  Future<void> _saveBytes(
    String filename,
    List<int> bytes,
    String mimeType,
  ) async {
    final override = widget.fileSaverOverride;
    if (override != null) {
      override(filename, bytes, mimeType);
      return;
    }
    await StudioExportFileSaver.saveOrDownload(
      filename: filename,
      bytes: bytes,
      mimeType: mimeType,
      desktopStorageDir: widget.controller.bridge.storageDirPath,
    );
  }

  List<TonaDiagnostic> get _blockingCompileErrors => widget
      .controller
      .lens
      .diagnostics
      .where((TonaDiagnostic d) => d.severity.toLowerCase() == 'error')
      .toList(growable: false);

  bool _isProgressionLoopDiagnostic(TonaDiagnostic d) =>
      d.code == 'ProgressionLoopsInSection' ||
      d.message.contains('ProgressionLoopsInSection');

  bool get _hasProgressionLoopError =>
      _blockingCompileErrors.any(_isProgressionLoopDiagnostic) ||
      (_errorText?.contains('Chord loop mismatch') ?? false);

  int? get _firstCompileErrorLine =>
      _blockingCompileErrors.isNotEmpty
          ? _blockingCompileErrors.first.line
          : null;

  static String _sanitizeDiagnosticText(String raw) {
    var clean = raw.replaceAll('`', '').trim();
    const redundantPrefixes = <String>[
      'Offline audio render failed:',
      'Script has compilation errors (',
    ];
    for (final prefix in redundantPrefixes) {
      if (clean.startsWith(prefix)) {
        clean = clean.substring(prefix.length).trim();
        if (prefix.endsWith('(') && clean.endsWith(')')) {
          clean = clean.substring(0, clean.length - 1).trim();
        }
      }
    }
    clean = clean.replaceAll(
      'ProgressionLoopsInSection:',
      'Chord loop mismatch —',
    );
    clean = clean.replaceAll(
      '; declare shared harmony via harmony [...] or add * N',
      ' — click Fix Loop to repeat it across the section, or expand the clip to 4B',
    );
    return clean;
  }

  String? get _activeExportBannerError {
    if (_errorText != null && _errorText!.trim().isNotEmpty) {
      return _errorText;
    }
    final errs = _blockingCompileErrors;
    if (errs.isEmpty) return null;
    final first = errs.first;
    final rawMsg = _sanitizeDiagnosticText(first.message);
    final msg =
        (_isProgressionLoopDiagnostic(first) &&
                !rawMsg.startsWith('Chord loop mismatch'))
            ? 'Chord loop mismatch — $rawMsg'
            : rawMsg;
    return "Can't export (line ${first.line}): $msg";
  }

  Future<void> _autoFixProgressionLoops() =>
      _runTask('Auto-fix failed', () async {
        final ok = await widget.controller.fixProgressionLoopsInScript();
        if (!ok) {
          throw StateError('Could not automatically insert repeat multiplier');
        }
        return 'Added section repeat multiplier (* N) — ready to export';
      });

  void _openCodeAtErrorLine() {
    final targetLine = _firstCompileErrorLine ?? 1;
    Navigator.of(context).maybePop();
    widget.controller.setCodeDrawerVisible(true);
    widget.controller.focusScriptAtLineAndBroadcast(targetLine);
  }

  Future<void> _runTask(
    String errorLabel,
    Future<String?> Function() work,
  ) async {
    if (_isBusy) return;
    setState(() {
      _isBusy = true;
      _errorText = null;
    });
    try {
      final message = await work();
      if (mounted && message != null) {
        setState(() {
          _statusText = message;
          _errorText = null;
        });
      }
    } on Object catch (err) {
      if (mounted) {
        final raw = err is StateError ? err.message : '$err';
        final detail = _sanitizeDiagnosticText(raw);
        setState(() => _errorText = '$errorLabel — $detail');
      }
    } finally {
      if (mounted) {
        setState(() => _isBusy = false);
      }
    }
  }

  List<String> _candidatePaths(String ext) {
    if (kIsWeb) return const <String>[];
    final paths = <String>[];
    final storage = widget.controller.bridge.storageDirPath;
    if (storage.isNotEmpty) {
      paths.add('$storage/import.$ext');
      paths.add('$storage/$_fileStem.$ext');
    }
    final home = io.Platform.environment['HOME'];
    if (home != null && home.isNotEmpty) {
      paths.add('$home/Downloads/import.$ext');
      paths.add('$home/Downloads/$_fileStem.$ext');
    }
    return paths;
  }

  void _updateExportState(VoidCallback fn) => setState(fn);

  Future<void> _exportWav() => _runTask('WAV export failed', () async {
    final (startBeat, endBeat, secName) = _scopeWindow();
    final dur =
        (_scopeKind == StudioExportScopeKind.fullSong &&
                widget.controller.masterTempoMap.length <= 1)
            ? widget.controller.computeFullSongDurationSeconds()
            : null;
    final bytes = await widget.controller.exportWavMaster(
      bitDepth: _bitDepth,
      sampleRate: _sampleRate,
      durationSeconds: dur,
      startBeat: startBeat,
      endBeat: endBeat,
      sectionName: secName,
      dither: _dither,
      normalize: _normalize,
    );
    final filename = '${_fileStem}_master.wav';
    await _saveBytes(filename, bytes, 'audio/wav');
    return 'Saved $filename ($_bitDepth-bit, ${_formatExportSampleRate(_sampleRate)})';
  });

  Future<void> _exportFlac() => _runTask('FLAC export failed', () async {
    final (startBeat, endBeat, secName) = _scopeWindow();
    final dur =
        (_scopeKind == StudioExportScopeKind.fullSong &&
                widget.controller.masterTempoMap.length <= 1)
            ? widget.controller.computeFullSongDurationSeconds()
            : null;
    final effectiveFlacBits = _bitDepth == 32 ? 24 : _bitDepth;
    final bytes = await widget.controller.exportFlacMaster(
      bitDepth: effectiveFlacBits,
      sampleRate: _sampleRate,
      durationSeconds: dur,
      startBeat: startBeat,
      endBeat: endBeat,
      sectionName: secName,
      dither: _dither,
      normalize: _normalize,
    );
    final filename = '${_fileStem}_master.flac';
    await _saveBytes(filename, bytes, 'audio/flac');
    return 'Saved $filename ($effectiveFlacBits-bit lossless, ${_formatExportSampleRate(_sampleRate)})';
  });

  Future<void>
  _exportStemsZip() => _runTask('Stems ZIP export failed', () async {
    final (startBeat, endBeat, secName) = _scopeWindow();
    final dur =
        (_scopeKind == StudioExportScopeKind.fullSong &&
                widget.controller.masterTempoMap.length <= 1)
            ? widget.controller.computeFullSongDurationSeconds()
            : null;
    final bits =
        (_stemsFormat == StudioAudioExportFormat.flac && _bitDepth == 32)
            ? 24
            : _bitDepth;
    final res = await widget.controller.exportStemsZipArchive(
      format: _stemsFormat,
      bitDepth: bits,
      sampleRate: _sampleRate,
      durationSeconds: dur,
      startBeat: startBeat,
      endBeat: endBeat,
      sectionName: secName,
      dither: _dither,
      normalize: _normalize,
    );
    final filename = '${_fileStem}_stems.zip';
    await _saveBytes(filename, res.zipBytes, 'application/zip');
    return 'Saved $filename (${res.entryNames.length} stems, ${_stemsFormat.wireSlug.toUpperCase()})';
  });

  Future<void> _exportMidi() => _runTask('MIDI export failed', () async {
    final bytes = await widget.controller.exportMidiSmf();
    final filename = '$_fileStem.mid';
    await _saveBytes(filename, bytes, 'audio/midi');
    return 'Saved $filename (${bytes.length} bytes)';
  });

  Future<void> _exportAls() =>
      _runTask('Live Set (.als) export failed', () async {
        final bytes = await widget.controller.exportAbletonAls();
        final filename = '$_fileStem.als';
        await _saveBytes(filename, bytes, 'application/x-gzip');
        return 'Saved Live Set $filename';
      });

  Future<void> _exportTonaBundle() =>
      _runTask('Project bundle export failed', () async {
        final bytes = await widget.controller.exportTonaBundleV3();
        final filename = '$_fileStem.tona';
        await _saveBytes(filename, bytes, 'application/octet-stream');
        return 'Saved Project Bundle $filename · tona-render $filename';
      });

  Future<void> _exportProjectTreeZip() => _runTask(
    'Project tree ZIP export failed',
    () async {
      final res = await widget.controller.exportProjectTreeZip(
        title: _fileStem,
      );
      final filename = '${res.rootDirName}.zip';
      await _saveBytes(filename, res.zipBytes, 'application/zip');
      return 'Saved $filename (${res.entryNames.length} files · tona-render $filename)';
    },
  );

  Future<void> _inspectProjectTree() =>
      showProjectFileTreeDialog(context, controller: widget.controller);

  Future<void> _exportVideo() => _runTask('Video export failed', () async {
    final (startBeat, endBeat, secName) = _scopeWindow();
    final dur = _activeScopeDurationSeconds();
    final wireDur = widget.controller.masterTempoMap.length > 1 ? null : dur;
    final artifact = await renderStudioShaderVideoArtifact(
      controller: widget.controller,
      preferredFormat: _videoFormat.wireSlug,
      width: _aspectRatio.width,
      height: _aspectRatio.height,
      fps: _videoFps.toDouble(),
      sampleRate: _sampleRate,
      normalize: _normalize,
      preset: _videoPreset,
      isWebOverride: _isWeb,
      durationSeconds: wireDur,
      startBeat: startBeat,
      endBeat: endBeat,
      sectionName: secName,
    );
    final filename = '$_fileStem.${artifact.extension}';
    await _saveBytes(filename, artifact.bytes, artifact.mimeType);
    return 'Saved $filename (${_aspectRatio.width}x${_aspectRatio.height} @ ${_videoFps}fps, ${formatExportDurationReadout(dur)})';
  });

  Future<void> _exportGif() => _runTask('Animated GIF export failed', () async {
    final (startBeat, endBeat, secName) = _scopeWindow();
    final dur = _activeScopeDurationSeconds();
    final wireDur = widget.controller.masterTempoMap.length > 1 ? null : dur;
    final gifDims = resolveStudioGifExportDimensions(_aspectRatio);
    final shaderParams = buildCanonicalVideoShaderParams(
      widget.controller.videoStageState,
    );
    final bytes = await widget.controller.exportVideo(
      format: 'gif',
      width: gifDims.width,
      height: gifDims.height,
      fps: kStudioGifExportFps,
      sampleRate: _sampleRate,
      normalize: _normalize,
      preset: _videoPreset?.id,
      durationSeconds: wireDur,
      startBeat: startBeat,
      endBeat: endBeat,
      sectionName: secName,
      shaderParams: shaderParams,
    );
    final filename = '$_fileStem.gif';
    await _saveBytes(filename, bytes, 'image/gif');
    return 'Saved $filename (${gifDims.width}x${gifDims.height} @ ${kStudioGifExportFps.round()}fps, ${formatExportDurationReadout(dur)})';
  });

  Future<void> _importMidi() => _runTask('MIDI import failed', () async {
    final picked = await StudioExportFileSaver.pickFileWithMetadata(
      accept: '.mid,.midi,audio/midi',
      candidateDesktopPaths: _candidatePaths('mid'),
    );
    if (picked == null) return null;
    if (picked.bytes.isEmpty) {
      throw StateError('Selected MIDI file is empty');
    }
    final ok = await widget.controller.importMidiSmf(
      picked.bytes,
      appendToProject: _midiImportMode == StudioMidiImportMode.appendTracks,
      openAsNewProject: _midiImportMode == StudioMidiImportMode.newProject,
      fileName: picked.name,
    );
    if (!ok) {
      throw StateError('Invalid or corrupted MIDI (.mid) file');
    }
    return _midiImportMode == StudioMidiImportMode.appendTracks
        ? 'Appended MIDI tracks into active project'
        : 'Imported MIDI file as new project';
  });

  Future<void> _importAls() =>
      _runTask('Live Set (.als) import failed', () async {
        final bytes = await StudioExportFileSaver.pickFileBytes(
          accept: '.als',
          candidateDesktopPaths: _candidatePaths('als'),
        );
        if (bytes == null) return null;
        if (bytes.isEmpty) {
          throw StateError('Selected Live Set (.als) file is empty');
        }
        final ok = await widget.controller.importAbletonAls(bytes);
        if (!ok) {
          throw StateError('Invalid or corrupted Live Set (.als) file');
        }
        return 'Imported Live Set (.als)';
      });

  Future<void> _importTonaBundle() => _runTask(
    'Project bundle import failed',
    () async {
      final picked = await StudioExportFileSaver.pickFileWithMetadata(
        accept: '.tona,.vibe',
        candidateDesktopPaths: _candidatePaths('tona'),
      );
      if (picked == null) return null;
      if (picked.bytes.isEmpty) {
        throw StateError('Selected .tona file is empty');
      }
      if (isBinaryTonaBundleBytes(picked.bytes)) {
        final ok = await widget.controller.importTonaBundleV3(picked.bytes);
        if (!ok) {
          throw StateError('Invalid or corrupted .tona project bundle');
        }
        return 'Imported Project Bundle (.tona)';
      }
      final scriptText = tryDecodePlainTonaScript(picked.bytes);
      if (scriptText != null) {
        final imported = await widget.controller.importTonaFile(
          sourceCode: scriptText,
          fileName: picked.name,
          openAsNewProject: _midiImportMode == StudioMidiImportMode.newProject,
        );
        if (imported != null) {
          return 'Imported Script "${imported.title}"';
        }
      }
      throw StateError('Invalid or corrupted .tona project bundle');
    },
  );

  Future<void> _importProjectTreeZip() =>
      _runTask('Project tree ZIP import failed', () async {
        final bytes = await StudioExportFileSaver.pickFileBytes(
          accept: '.zip',
          candidateDesktopPaths: _candidatePaths('zip'),
        );
        if (bytes == null) return null;
        if (bytes.isEmpty) {
          throw StateError('Selected .zip archive is empty');
        }
        final ok = await widget.controller.importProjectTreeZip(bytes);
        if (!ok) {
          throw StateError('Invalid or corrupted project tree .zip archive');
        }
        return 'Imported Project Tree (.zip)';
      });

  Future<void> _importVsScript() => _runTask('Script import failed', () async {
    final imported = await widget.controller.importTonaFile(
      openAsNewProject: _midiImportMode == StudioMidiImportMode.newProject,
    );
    return imported != null ? 'Imported "${imported.title}"' : null;
  });

  @override
  Widget build(BuildContext context) => _buildExportStudioDialog(context);
}
