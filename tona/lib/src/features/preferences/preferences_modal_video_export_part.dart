part of 'preferences_modal.dart';

/// Predefined export aspect ratios and dimensions for video & social deliverables (`Track R.4`).
enum TonaVideoExportAspectRatio {
  landscape16x9(
    '16:9 Landscape (1280x720)',
    1280,
    720,
    'pref_video_aspect_16_9',
  ),
  vertical9x16(
    '9:16 Vertical Reel (720x1280)',
    720,
    1280,
    'pref_video_aspect_9_16',
  ),
  square1x1('1:1 Square Post (720x720)', 720, 720, 'pref_video_aspect_1_1');

  const TonaVideoExportAspectRatio(
    this.label,
    this.width,
    this.height,
    this.keyName,
  );

  final String label;
  final int width;
  final int height;
  final String keyName;
}

class _WebGpuComputeStatusRow extends StatefulWidget {
  const _WebGpuComputeStatusRow({
    required this.webAudio,
    required this.studioTheme,
  });

  final WebAudioDriver webAudio;
  final StudioThemeData studioTheme;

  @override
  State<_WebGpuComputeStatusRow> createState() =>
      _WebGpuComputeStatusRowState();
}

class _WebGpuComputeStatusRowState extends State<_WebGpuComputeStatusRow> {
  late WebGpuComputeDiagnostics _diagnostics;

  @override
  void initState() {
    super.initState();
    _diagnostics = widget.webAudio.getWebGpuComputeDiagnostics();
    if (!_diagnostics.available) {
      unawaited(_probe());
    }
  }

  @override
  void didUpdateWidget(covariant _WebGpuComputeStatusRow oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (!identical(oldWidget.webAudio, widget.webAudio)) {
      _diagnostics = widget.webAudio.getWebGpuComputeDiagnostics();
      if (!_diagnostics.available) {
        unawaited(_probe());
      }
    }
  }

  Future<void> _probe() async {
    try {
      final probed = await widget.webAudio.probeWebGpuCompute();
      if (!mounted || probed == _diagnostics) return;
      setState(() => _diagnostics = probed);
    } on Object catch (err) {
      debugPrint('[PreferencesModal] WebGPU compute probe failed: $err');
      if (!mounted) return;
      setState(
        () =>
            _diagnostics = WebGpuComputeDiagnostics.unavailable(
              reason: 'WebGPU compute probe failed: $err',
            ),
      );
    }
  }

  @override
  Widget build(BuildContext context) {
    final studioTheme = widget.studioTheme;
    final detail = _diagnostics.detailSubtitle;
    return Padding(
      key: const Key('pref_video_webgpu_status_row'),
      padding: const EdgeInsets.symmetric(horizontal: 8.0, vertical: 2.0),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: <Widget>[
          Row(
            children: <Widget>[
              Text(
                'GPU Compute',
                maxLines: 1,
                overflow: TextOverflow.ellipsis,
                style: TextStyle(
                  fontSize: 11.0,
                  height: 1.2,
                  fontWeight: FontWeight.w500,
                  color: studioTheme.secondaryText,
                  fontFeatures: const <FontFeature>[
                    FontFeature.tabularFigures(),
                  ],
                ),
              ),
              const SizedBox(width: 8.0),
              Expanded(
                child: Text(
                  _diagnostics.statusSummary,
                  key: const Key('pref_video_webgpu_status_label'),
                  maxLines: 1,
                  overflow: TextOverflow.ellipsis,
                  textAlign: TextAlign.right,
                  style: TextStyle(
                    fontFamily: AppConstants.monoFontFamily,
                    fontSize: 11.0,
                    height: 1.2,
                    fontWeight: FontWeight.w600,
                    color:
                        _diagnostics.available
                            ? studioTheme.primaryText
                            : studioTheme.secondaryText,
                    fontFeatures: const <FontFeature>[
                      FontFeature.tabularFigures(),
                    ],
                  ),
                ),
              ),
            ],
          ),
          if (detail != null) ...<Widget>[
            const SizedBox(height: 2.0),
            Text(
              detail,
              key: const Key('pref_video_webgpu_status_detail'),
              maxLines: 2,
              overflow: TextOverflow.ellipsis,
              style: TextStyle(
                fontSize: 10.5,
                height: 1.25,
                color: studioTheme.secondaryText,
                fontFeatures: const <FontFeature>[FontFeature.tabularFigures()],
              ),
            ),
          ],
        ],
      ),
    );
  }
}

extension _PreferencesModalVideoExportExt on _PreferencesModalState {
  Widget _buildAudioExportMasteringSection() {
    return Container(
      key: const Key('pref_audio_export_mastering_card'),
      padding: const EdgeInsets.symmetric(horizontal: 10.0, vertical: 6.0),
      decoration: _kPrefTransparentBadgeDeco,
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: <Widget>[
          _buildExportGroupLabel(
            'pref_audio_export_header_badge',
            'Audio Mastering, FLAC & Stems Archive (.zip)',
            onDoubleTap:
                () => updateState(() {
                  _selectedAudioFormat = StudioAudioExportFormat.wav;
                  _selectedExportSampleRate = 44100;
                  _selectedBitDepth = 16;
                  _selectedExportDither = StudioAudioDitherMode.off;
                  _selectedExportNormalize = StudioAudioNormalizationMode.off;
                }),
          ),
          const SizedBox(height: 4),
          Wrap(
            spacing: 6,
            runSpacing: 4,
            crossAxisAlignment: WrapCrossAlignment.center,
            children: <Widget>[
              _buildExportGroupLabel('pref_export_fmt_lbl', 'Format:'),
              for (final fmt in StudioAudioExportFormat.values)
                _buildPrefChoiceChip(
                  key: Key('pref_export_format_${fmt.wireSlug}'),
                  label: fmt.label,
                  selected: _selectedAudioFormat == fmt,
                  onSelected:
                      (_) => updateState(() => _selectedAudioFormat = fmt),
                ),
              _buildExportGroupLabel('pref_export_sr_lbl', 'Sample Rate:'),
              for (final sr in kStudioExportSampleRatesHz)
                _buildPrefChoiceChip(
                  key: Key('pref_export_sr_$sr'),
                  label:
                      '${(sr / 1000.0).toStringAsFixed(sr == 44100 ? 1 : 0)} kHz',
                  selected: _selectedExportSampleRate == sr,
                  onSelected:
                      (_) => updateState(() => _selectedExportSampleRate = sr),
                ),
            ],
          ),
          const SizedBox(height: 4),
          Wrap(
            spacing: 6,
            runSpacing: 4,
            crossAxisAlignment: WrapCrossAlignment.center,
            children: <Widget>[
              _buildExportGroupLabel('pref_export_norm_lbl', 'Normalize:'),
              for (final mode in StudioAudioNormalizationMode.values)
                _buildPrefChoiceChip(
                  key: Key('pref_export_norm_${mode.wireSlug}'),
                  label: mode.label,
                  selected: _selectedExportNormalize == mode,
                  onSelected:
                      (_) => updateState(() => _selectedExportNormalize = mode),
                ),
              _buildPrefChoiceChip(
                key: const Key('pref_export_dither_tpdf'),
                label: 'TPDF Dither (16-bit)',
                selected:
                    _selectedExportDither == StudioAudioDitherMode.tpdf16Bit,
                onSelected:
                    (bool sel) => updateState(
                      () =>
                          _selectedExportDither =
                              sel
                                  ? StudioAudioDitherMode.tpdf16Bit
                                  : StudioAudioDitherMode.off,
                    ),
              ),
            ],
          ),
          const SizedBox(height: 6),
          Wrap(
            spacing: 6,
            runSpacing: 4,
            children: <Widget>[
              _buildExportElevatedBtn(
                key: const Key('pref_export_master_audio_btn'),
                icon: TonaIcon.musicLibrary,
                label:
                    _selectedAudioFormat == StudioAudioExportFormat.flac
                        ? 'Export Master (.flac)'
                        : 'Export Master (.wav)',
                onPressed: _isExporting ? null : _exportSelectedMasterAudio,
              ),
              _buildExportElevatedBtn(
                key: const Key('pref_export_flac_btn'),
                icon: TonaIcon.musicLibrary,
                label: 'Export FLAC (Lossless)',
                onPressed: _isExporting ? null : _exportFlacMaster,
              ),
              _buildExportElevatedBtn(
                key: const Key('pref_export_stems_zip_btn'),
                icon: TonaIcon.archive,
                label: 'Export Stems (.zip)',
                onPressed: _isExporting ? null : _exportStemsZip,
              ),
              _buildImportOutlinedBtn(
                key: const Key('pref_import_vs_btn'),
                icon: TonaIcon.code,
                label: 'Import .tona',
                onPressed: _isExporting ? null : _importTonaFile,
              ),
            ],
          ),
        ],
      ),
    );
  }

  Future<void> _runExportOperation(
    String failurePrefix,
    Future<void> Function(TonaStudioController ctrl) action,
  ) async {
    final ctrl = widget.controller;
    if (ctrl == null) return;
    updateState(() => _isExporting = true);
    try {
      await action(ctrl);
    } on Object catch (e) {
      updateState(() => _lastImportError = '$failurePrefix: $e');
    } finally {
      if (mounted) updateState(() => _isExporting = false);
    }
  }

  Future<void> _exportSelectedMasterAudio() =>
      _selectedAudioFormat == StudioAudioExportFormat.flac
          ? _exportFlacMaster()
          : _exportWavMaster();

  Future<void>
  _exportFlacMaster() => _runExportOperation('Failed to export FLAC', (
    TonaStudioController ctrl,
  ) async {
    final (startBeat, endBeat, sectionName) = _resolveExportRangeWindow();
    final trackId = _selectedExportTrack == 'all' ? null : _selectedExportTrack;
    final flacBytes = await ctrl.exportFlacMaster(
      bitDepth: _selectedBitDepth,
      sampleRate: _selectedExportSampleRate,
      startBeat: startBeat,
      endBeat: endBeat,
      sectionName: sectionName,
      trackId: trackId,
      dither: _selectedExportDither,
      normalize: _selectedExportNormalize,
    );
    final targetName = trackId != null ? 'stem_$trackId' : 'master';
    await _handleFileSave(
      '${_projectName}_$targetName.flac',
      flacBytes,
      'audio/flac',
    );
    updateState(() {
      _lastExportStatus =
          'Exported FLAC Lossless ($_selectedBitDepth-bit, ${(_selectedExportSampleRate / 1000.0).toStringAsFixed(1)} kHz)';
      _lastImportError = null;
    });
  });

  Future<void> _exportStemsZip() => _runExportOperation(
    'Failed to export Stems ZIP',
    (TonaStudioController ctrl) async {
      final (startBeat, endBeat, sectionName) = _resolveExportRangeWindow();
      final archive = await ctrl.exportStemsZipArchive(
        format: _selectedAudioFormat,
        bitDepth: _selectedBitDepth,
        sampleRate: _selectedExportSampleRate,
        startBeat: startBeat,
        endBeat: endBeat,
        sectionName: sectionName,
        dither: _selectedExportDither,
        normalize: _selectedExportNormalize,
      );
      await _handleFileSave(
        '${_projectName}_stems.zip',
        archive.zipBytes,
        'application/zip',
      );
      updateState(() {
        _lastExportStatus =
            'Exported Stems Archive (${archive.entryNames.length} files, .zip)';
        _lastImportError = null;
      });
    },
  );

  Future<void> _importTonaFile() => _runExportOperation(
    'Failed to import .tona script',
    (TonaStudioController ctrl) async {
      final imported = await ctrl.importTonaFile(openAsNewProject: true);
      updateState(() {
        if (imported != null) {
          _lastExportStatus = 'Imported .tona project "${imported.title}"';
        }
        _lastImportError = null;
      });
    },
  );

  Widget _buildVideoExportSettingsSection() {
    return Container(
      key: const Key('pref_video_export_card'),
      padding: const EdgeInsets.symmetric(horizontal: 10.0, vertical: 6.0),
      decoration: BoxDecoration(
        color: Colors.transparent,
        borderRadius: BorderRadius.circular(5.0),
        border: Border.all(color: Colors.transparent, width: 0.8),
      ),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: <Widget>[
          GestureDetector(
            behavior: HitTestBehavior.opaque,
            onDoubleTap:
                () => updateState(() {
                  _videoExportAspectRatio =
                      TonaVideoExportAspectRatio.landscape16x9;
                  _videoExportFps = 30;
                  _videoExportPreset = null;
                }),
            child: Container(
              key: const Key('pref_video_export_header_badge'),
              height: 22.0,
              padding: const EdgeInsets.symmetric(horizontal: 8.0),
              decoration: BoxDecoration(
                color: Colors.transparent,
                borderRadius: BorderRadius.circular(5.0),
                border: Border.all(color: Colors.transparent, width: 0.8),
              ),
              child: Center(
                widthFactor: 1.0,
                child: Row(
                  mainAxisSize: MainAxisSize.min,
                  children: <Widget>[
                    TonaSvgIcon(
                      TonaIcon.monitor,
                      size: 14,
                      color: _studioTheme.secondaryText,
                      excludeSemantics: true,
                    ),
                    const SizedBox(width: 6),
                    Text(
                      'Video & Social Export Settings',
                      style: TextStyle(
                        color: _studioTheme.primaryText,
                        fontSize: 12.0,
                        height: 1.0,
                        fontWeight: FontWeight.w700,
                        letterSpacing: 0.3,
                        fontFeatures: const <FontFeature>[
                          FontFeature.tabularFigures(),
                        ],
                      ),
                    ),
                  ],
                ),
              ),
            ),
          ),
          const SizedBox(height: 4),
          Wrap(
            spacing: 6,
            runSpacing: 4,
            crossAxisAlignment: WrapCrossAlignment.center,
            children: <Widget>[
              _buildExportGroupLabel(
                'pref_video_aspect_label_badge',
                'Aspect Ratio:',
                onDoubleTap:
                    () => updateState(
                      () =>
                          _videoExportAspectRatio =
                              TonaVideoExportAspectRatio.landscape16x9,
                    ),
              ),
              for (final ratio in TonaVideoExportAspectRatio.values)
                _buildPrefChoiceChip(
                  key: Key(ratio.keyName),
                  label: ratio.label,
                  selected: _videoExportAspectRatio == ratio,
                  onSelected:
                      (_) => updateState(() => _videoExportAspectRatio = ratio),
                  onDoubleTap:
                      () => updateState(
                        () =>
                            _videoExportAspectRatio =
                                TonaVideoExportAspectRatio.landscape16x9,
                      ),
                ),
            ],
          ),
          const SizedBox(height: 4),
          Wrap(
            spacing: 6,
            runSpacing: 4,
            crossAxisAlignment: WrapCrossAlignment.center,
            children: <Widget>[
              _buildExportGroupLabel(
                'pref_video_fps_label_badge',
                'Frame Rate:',
                onDoubleTap: () => updateState(() => _videoExportFps = 30),
              ),
              _buildPrefChoiceChip(
                key: const Key('pref_video_fps_30'),
                label: '30 FPS',
                selected: _videoExportFps == 30,
                onSelected: (_) => updateState(() => _videoExportFps = 30),
                onDoubleTap: () => updateState(() => _videoExportFps = 30),
              ),
              _buildPrefChoiceChip(
                key: const Key('pref_video_fps_60'),
                label: '60 FPS',
                selected: _videoExportFps == 60,
                onSelected: (_) => updateState(() => _videoExportFps = 60),
                onDoubleTap: () => updateState(() => _videoExportFps = 30),
              ),
            ],
          ),
          const SizedBox(height: 4),
          Wrap(
            spacing: 6,
            runSpacing: 4,
            crossAxisAlignment: WrapCrossAlignment.center,
            children: <Widget>[
              _buildExportGroupLabel(
                'pref_video_preset_label_badge',
                'Visual Preset:',
                onDoubleTap: () => updateState(() => _videoExportPreset = null),
              ),
              Container(
                key: const Key('pref_video_preset_dropdown'),
                height: 26.0,
                padding: const EdgeInsets.symmetric(horizontal: 8.0),
                decoration: BoxDecoration(
                  color: _studioTheme.card,
                  borderRadius: BorderRadius.circular(5.0),
                ),
                child: Center(
                  widthFactor: 1.0,
                  child: DropdownButtonHideUnderline(
                    child: DropdownButton<TonaVideoScenePreset?>(
                      value: _videoExportPreset,
                      isDense: true,
                      dropdownColor: _studioTheme.card,
                      icon: TonaSvgIcon(
                        TonaIcon.chevronDown,
                        size: 10,
                        color: _studioTheme.secondaryText,
                      ),
                      style: TextStyle(
                        color: _studioTheme.primaryText,
                        fontSize: 12.0,
                        fontWeight: FontWeight.w600,
                        fontFeatures: const <FontFeature>[
                          FontFeature.tabularFigures(),
                        ],
                      ),
                      items:
                          <TonaVideoScenePreset?>[
                            null,
                            ...TonaVideoScenePreset.values,
                          ].map((preset) {
                            final itemId = preset?.id ?? 'from_script';
                            final itemLabel = preset?.label ?? 'From Script';
                            return DropdownMenuItem<TonaVideoScenePreset?>(
                              value: preset,
                              child: Container(
                                key: Key(
                                  'pref_video_preset_item_badge_$itemId',
                                ),
                                height: 18.0,
                                padding: const EdgeInsets.symmetric(
                                  horizontal: 6.0,
                                ),
                                child: Center(
                                  widthFactor: 1.0,
                                  child: Text(
                                    itemLabel,
                                    style: TextStyle(
                                      fontFamily: AppConstants.monoFontFamily,
                                      fontSize: 10.5,
                                      height: 1.0,
                                      fontWeight: FontWeight.w600,
                                      color: _studioTheme.primaryText,
                                      fontFeatures: const <FontFeature>[
                                        FontFeature.tabularFigures(),
                                      ],
                                    ),
                                  ),
                                ),
                              ),
                            );
                          }).toList(),
                      onChanged:
                          (preset) =>
                              updateState(() => _videoExportPreset = preset),
                    ),
                  ),
                ),
              ),
              _buildExportElevatedBtn(
                key: const Key('pref_export_video_mp4_btn'),
                icon: TonaIcon.monitor,
                label: _isWeb ? 'Export Video (WebM)' : 'Export Video (.mp4)',
                onPressed:
                    _isExporting
                        ? null
                        : () => _exportVideo(format: _isWeb ? 'webm' : 'mp4'),
              ),
              _buildExportElevatedBtn(
                key: const Key('pref_export_video_gif_btn'),
                icon: TonaIcon.monitor,
                label: 'Export Video (.gif)',
                onPressed:
                    _isExporting ? null : () => _exportVideo(format: 'gif'),
              ),
            ],
          ),
          if (_isWeb && widget.controller != null) ...<Widget>[
            const SizedBox(height: 8),
            _WebGpuComputeStatusRow(
              webAudio: widget.controller!.webAudio,
              studioTheme: _studioTheme,
            ),
          ],
        ],
      ),
    );
  }

  Future<void> _exportVideo({required String format}) async {
    final ctrl = widget.controller;
    if (ctrl == null) return;
    updateState(() => _isExporting = true);
    try {
      final (startBeat, endBeat, sectionName) = _resolveExportRangeWindow();
      final fullDur =
          (_selectedExportRange == 'full' && ctrl.masterTempoMap.length <= 1)
              ? ctrl.computeFullSongDurationSeconds()
              : null;
      final useWebMuxer =
          format != 'gif' &&
          (_isWeb ||
              StudioExportFileSaver.muxedVideoOverrideForTesting != null);
      if (useWebMuxer) {
        final muxed = await renderStudioShaderVideoArtifact(
          controller: ctrl,
          preferredFormat: format,
          width: _videoExportAspectRatio.width,
          height: _videoExportAspectRatio.height,
          fps: _videoExportFps.toDouble(),
          sampleRate: _selectedExportSampleRate,
          preset: _videoExportPreset,
          isWebOverride: _isWeb,
          durationSeconds: fullDur,
          startBeat: startBeat,
          endBeat: endBeat,
          sectionName: sectionName,
        );
        await _handleFileSave(
          '$_projectName.${muxed.extension}',
          muxed.bytes,
          muxed.mimeType,
        );
        updateState(() {
          _lastExportStatus =
              'Exported Muxed ${muxed.extension.toUpperCase()} (${_videoExportAspectRatio.width}x${_videoExportAspectRatio.height} @ ${_videoExportFps}fps)';
          _lastImportError = null;
        });
        return;
      }
      final presetLabel = _videoExportPreset?.label ?? 'From Script';
      final isGif = format == 'gif';
      final gifDims =
          isGif
              ? resolveStudioGifExportDimensions(_videoExportAspectRatio)
              : null;
      final outWidth = gifDims?.width ?? _videoExportAspectRatio.width;
      final outHeight = gifDims?.height ?? _videoExportAspectRatio.height;
      final outFps = isGif ? kStudioGifExportFps : _videoExportFps.toDouble();
      final videoBytes = await ctrl.exportVideo(
        format: format,
        width: outWidth,
        height: outHeight,
        fps: outFps,
        sampleRate: _selectedExportSampleRate,
        preset: _videoExportPreset?.id,
        durationSeconds: fullDur,
        startBeat: startBeat,
        endBeat: endBeat,
        sectionName: sectionName,
      );
      await _handleFileSave(
        '$_projectName.$format',
        videoBytes,
        isGif ? 'image/gif' : 'video/mp4',
      );
      updateState(() {
        _lastExportStatus =
            'Exported ${format.toUpperCase()} (${outWidth}x$outHeight @ ${outFps.round()}fps, $presetLabel)';
        _lastImportError = null;
      });
    } on Object catch (e) {
      updateState(() => _lastImportError = 'Failed to export video: $e');
    } finally {
      if (mounted) updateState(() => _isExporting = false);
    }
  }

  String get _projectName =>
      (widget.controller?.sessionTitle ?? 'project')
          .trim()
          .split(' ')
          .where((s) => s.isNotEmpty)
          .join('_')
          .toLowerCase();

  double _resolveExportBeatsPerBar(TonaStudioController c) {
    final sigParts = c.transport.timeSignature.split('/');
    final numVal =
        sigParts.isNotEmpty ? (int.tryParse(sigParts[0].trim()) ?? 4) : 4;
    final denVal =
        sigParts.length > 1 ? (int.tryParse(sigParts[1].trim()) ?? 4) : 4;
    return (numVal > 0 && denVal > 0) ? numVal * (4.0 / denVal) : 4.0;
  }

  (double? startBeat, double? endBeat, String? sectionName)
  _resolveExportRangeWindow() {
    final c = widget.controller;
    if (c == null || _selectedExportRange == 'full') return (null, null, null);
    if (_selectedExportRange == 'loop') {
      final start = c.transport.loopStartBeat;
      final end =
          c.transport.loopEndBeat > start
              ? c.transport.loopEndBeat
              : start + 4.0 * _resolveExportBeatsPerBar(c);
      return (start, end, null);
    }
    if (_selectedExportRange.startsWith('section:')) {
      return (null, null, _selectedExportRange.substring('section:'.length));
    }
    return (null, null, null);
  }

  static String _stripTrackNumberPrefix(String stem) {
    var i = 0;
    while (i < stem.length &&
        stem.codeUnitAt(i) >= 0x30 &&
        stem.codeUnitAt(i) <= 0x39) {
      i++;
    }
    if (i > 0 && i < stem.length && stem.codeUnitAt(i) == 0x5F) {
      return stem.substring(i + 1);
    }
    return stem;
  }

  String _resolveSelectedTrackFile(TonaStudioController c) {
    if (_selectedExportTrack == 'all') return 'main.tona';
    final direct = 'tracks/$_selectedExportTrack.tona';
    final targetLower = _selectedExportTrack.toLowerCase();
    for (final f in c.workspaceTrackFiles) {
      if (f == 'main.tona' || f == direct) continue;
      final slashIdx = f.lastIndexOf('/');
      final base = slashIdx >= 0 ? f.substring(slashIdx + 1) : f;
      final stem =
          base.endsWith('.tona')
              ? base.substring(0, base.length - '.tona'.length)
              : (base.endsWith('.vs')
                  ? base.substring(0, base.length - '.vs'.length)
                  : base);
      if (_stripTrackNumberPrefix(stem).toLowerCase() == targetLower) {
        return f;
      }
    }
    if (c.workspaceTrackFiles.contains(direct)) return direct;
    return direct;
  }

  Future<void> _exportSelectedScriptVs() async {
    final c = widget.controller;
    if (c == null) return;
    try {
      final targetFile = _resolveSelectedTrackFile(c);
      final fileName =
          _selectedExportTrack == 'all'
              ? '${_projectName}_main.tona'
              : '${_projectName}_$_selectedExportTrack.tona';
      final bytes = c.exportTrackScriptVs(targetFile);
      await _handleFileSave(fileName, bytes, 'text/plain');
      updateState(() {
        _lastExportStatus = 'Exported $targetFile (${bytes.length} bytes)';
        _lastImportError = null;
      });
    } catch (e) {
      updateState(() => _lastImportError = 'Failed to export script: $e');
    }
  }

  Future<void>
  _exportWavMaster() => _runExportOperation('Failed to export WAV', (
    TonaStudioController ctrl,
  ) async {
    final (startBeat, endBeat, sectionName) = _resolveExportRangeWindow();
    final trackId = _selectedExportTrack == 'all' ? null : _selectedExportTrack;
    final wavBytes = await ctrl.exportWavMaster(
      bitDepth: _selectedBitDepth,
      sampleRate: _selectedExportSampleRate,
      startBeat: startBeat,
      endBeat: endBeat,
      sectionName: sectionName,
      trackId: trackId,
      dither: _selectedExportDither,
      normalize: _selectedExportNormalize,
    );
    final suffix =
        sectionName != null
            ? '_section_$sectionName'
            : (startBeat != null ? '_loop' : '');
    final targetName = trackId != null ? 'stem_$trackId' : 'master';
    await _handleFileSave(
      '${_projectName}_$targetName$suffix.wav',
      wavBytes,
      'audio/wav',
    );
    updateState(() {
      _lastExportStatus =
          'Exported ${trackId != null ? "Stem $trackId" : "WAV Master"} ($_selectedBitDepth-bit)';
      _lastImportError = null;
    });
  });

  Future<void>
  _exportWavStems() => _runExportOperation('Failed to export WAV stems', (
    TonaStudioController ctrl,
  ) async {
    final (startBeat, endBeat, sectionName) = _resolveExportRangeWindow();
    final suffix =
        sectionName != null
            ? '_section_$sectionName'
            : (startBeat != null ? '_loop' : '');
    if (kIsWeb) {
      final archive = await ctrl.exportStemsZipArchive(
        bitDepth: _selectedBitDepth,
        sampleRate: _selectedExportSampleRate,
        startBeat: startBeat,
        endBeat: endBeat,
        sectionName: sectionName,
      );
      await _handleFileSave(
        '${_projectName}_stems$suffix.zip',
        archive.zipBytes,
        'application/zip',
      );
      updateState(() {
        _lastExportStatus =
            'Exported WAV Stems ZIP (${archive.entryNames.length} files, $_selectedBitDepth-bit)';
        _lastImportError = null;
      });
      return;
    }
    final stems = await ctrl.exportWavStems(
      bitDepth: _selectedBitDepth,
      startBeat: startBeat,
      endBeat: endBeat,
      sectionName: sectionName,
    );
    for (final entry in stems.entries) {
      await _handleFileSave(
        '${_projectName}_stem_${entry.key}$suffix.wav',
        entry.value,
        'audio/wav',
      );
    }
    updateState(() {
      _lastExportStatus =
          'Exported WAV Stems (${stems.length} tracks, $_selectedBitDepth-bit)';
      _lastImportError = null;
    });
  });

  Future<void> _exportMidiSmf() => _runExportOperation(
    'Failed to export MIDI',
    (TonaStudioController ctrl) async {
      final midiBytes = await ctrl.exportMidiSmf();
      await _handleFileSave('$_projectName.mid', midiBytes, 'audio/midi');
      updateState(() {
        _lastExportStatus = 'Exported Standard MIDI File (.mid)';
        _lastImportError = null;
      });
    },
  );

  Future<void> _exportAbletonAls() => _runExportOperation(
    'Failed to export Live Set (.als)',
    (TonaStudioController ctrl) async {
      final alsBytes = await ctrl.exportAbletonAls();
      await _handleFileSave(
        '$_projectName.als',
        alsBytes,
        'application/x-gzip',
      );
      updateState(() {
        _lastExportStatus = 'Exported Live Set (.als)';
        _lastImportError = null;
      });
    },
  );

  Future<void> _exportTonaBundle() => _runExportOperation(
    'Failed to export .tona bundle',
    (TonaStudioController ctrl) async {
      final bundleBytes = await ctrl.exportTonaBundleV3();
      await _handleFileSave(
        '$_projectName.tona',
        bundleBytes,
        'application/octet-stream',
      );
      updateState(() {
        _lastExportStatus =
            'Exported .tona Bundle (${bundleBytes.length} bytes)';
        _lastImportError = null;
      });
    },
  );

  Future<List<int>?> _fetchImportBytes(String extension) async {
    final provider = widget.importFileProvider;
    if (provider != null) {
      return await provider(extension);
    }
    final candidates = <String>[];
    if (!kIsWeb) {
      final home = Platform.environment['HOME'];
      final storageDir = widget.controller?.bridge.storageDirPath;
      if (storageDir != null && storageDir.isNotEmpty) {
        candidates.add('$storageDir/import.$extension');
        candidates.add('$storageDir/$_projectName.$extension');
      }
      if (home != null) {
        candidates.add('$home/Downloads/import.$extension');
        candidates.add('$home/Downloads/$_projectName.$extension');
      }
    }
    return StudioExportFileSaver.pickFileBytes(
      accept: '.$extension',
      candidateDesktopPaths: candidates,
    );
  }

  Future<void> _importSampleWav() async {
    final ctrl = widget.controller;
    if (ctrl == null) return;
    updateState(() => _isExporting = true);
    try {
      final provider = widget.importFileProvider;
      if (provider != null) {
        final bytes = await provider('wav');
        if (bytes == null || bytes.isEmpty) {
          updateState(
            () => _lastImportError = 'No file provided for sample import',
          );
          return;
        }
        final imported = await ctrl.importSampleBytes(
          'imported_sample.wav',
          bytes,
        );
        updateState(() {
          _lastExportStatus =
              imported != null ? 'Imported Audio Sample ($imported)' : null;
          _lastImportError =
              imported == null ? 'Failed to import audio sample' : null;
        });
        return;
      }
      final imported = await ctrl.uploadAndLoadSampleFile();
      updateState(() {
        _lastExportStatus =
            imported != null ? 'Imported Audio Sample ($imported)' : null;
        _lastImportError = imported == null ? 'No audio sample selected' : null;
      });
    } finally {
      if (mounted) updateState(() => _isExporting = false);
    }
  }

  Future<void> _importBinaryWithCheck({
    required String ext,
    required String missingMsg,
    required String okStatus,
    required String failMsg,
    required Future<bool> Function(TonaStudioController ctrl, List<int> bytes)
    runner,
  }) async {
    final ctrl = widget.controller;
    if (ctrl == null) return;
    updateState(() => _isExporting = true);
    try {
      final bytes = await _fetchImportBytes(ext);
      if (bytes == null || bytes.isEmpty) {
        updateState(() => _lastImportError = missingMsg);
        return;
      }
      final ok = await runner(ctrl, bytes);
      updateState(() {
        if (ok) _lastExportStatus = okStatus;
        _lastImportError = ok ? null : failMsg;
      });
    } finally {
      if (mounted) updateState(() => _isExporting = false);
    }
  }

  Future<void> _importMidiSmf() => _importBinaryWithCheck(
    ext: 'mid',
    missingMsg: 'No file provided for MIDI import',
    okStatus:
        _appendMidiOnImport
            ? 'Appended MIDI Tracks (.mid)'
            : 'Imported Standard MIDI File (.mid)',
    failMsg: 'Failed to import Standard MIDI File (.mid)',
    runner:
        (TonaStudioController c, List<int> b) =>
            c.importMidiSmf(b, appendToProject: _appendMidiOnImport),
  );

  Future<void> _importAbletonAls() => _importBinaryWithCheck(
    ext: 'als',
    missingMsg: 'No file provided for ALS import',
    okStatus: 'Imported Live Set (.als)',
    failMsg: 'Failed to import Live Set (.als)',
    runner: (TonaStudioController c, List<int> b) => c.importAbletonAls(b),
  );

  Future<void> _importTonaBundle() => _importBinaryWithCheck(
    ext: 'tona',
    missingMsg: 'No file provided for .tona bundle import',
    okStatus: 'Imported .tona Bundle',
    failMsg: 'Failed to import .tona Bundle',
    runner: (TonaStudioController c, List<int> b) => c.importTonaBundleV3(b),
  );
}
