part of 'bottom_detail_tray.dart';

/// Sub-modes for the Bottom Detail Tray `Audio` tab.
enum AudioDetailSubMode {
  sampler('Sampler', Key('audio_submode_sampler')),
  clipAndTakes('Clip & Takes', Key('audio_submode_clip_takes'));

  const AudioDetailSubMode(this.label, this.buttonKey);

  final String label;
  final Key buttonKey;
}

extension _BottomDetailTrayAudioClipPart on BottomDetailTrayState {
  static const double _kBasePixelsPerBeat = 42.0;
  static const int _kFallbackPeakCount = 64;

  Widget _buildAudioSubModeSelector(StudioThemeData theme) => Row(
    mainAxisSize: MainAxisSize.min,
    children: <Widget>[
      for (final mode in AudioDetailSubMode.values)
        Padding(
          padding: const EdgeInsets.only(right: 4.0),
          child: TonaZeroLatencyTap.ink(
            gestureKey: mode.buttonKey,
            onTap: () => _updateTrayState(() => _audioSubMode = mode),
            borderRadius: BorderRadius.circular(5.0),
            child: Container(
              height: 20.0,
              padding: const EdgeInsets.symmetric(horizontal: 7.0),
              decoration: BoxDecoration(
                color:
                    _audioSubMode == mode
                        ? theme.accentCyan.withValues(alpha: 0.14)
                        : Colors.transparent,
                borderRadius: BorderRadius.circular(5.0),
              ),
              child: Center(
                widthFactor: 1.0,
                child: Text(
                  mode.label,
                  style: TextStyle(
                    fontFamily: AppConstants.monoFontFamily,
                    fontSize: 10.0,
                    height: 1.0,
                    fontWeight:
                        _audioSubMode == mode
                            ? FontWeight.w700
                            : FontWeight.w500,
                    fontFeatures: const <FontFeature>[
                      FontFeature.tabularFigures(),
                    ],
                    color:
                        _audioSubMode == mode
                            ? theme.accentCyan
                            : theme.secondaryText,
                  ),
                ),
              ),
            ),
          ),
        ),
    ],
  );

  ArrangementClipBlock? _resolveActiveAudioClip() {
    final selectedId = widget.controller.selectedArrangementClipId;
    final strips = widget.controller.arrangementTrackStrips;
    if (selectedId != null && selectedId.isNotEmpty) {
      for (final strip in strips) {
        for (final clip in widget.controller.clipsForTrack(strip.trackId)) {
          if (clip.clipId == selectedId &&
              ((clip.samplePath?.isNotEmpty ?? false) || clip.isAudioClip)) {
            return clip;
          }
        }
      }
    }
    final preferredTrack = widget.controller.selectedArrangementTrackId;
    if (preferredTrack != null && preferredTrack.isNotEmpty) {
      for (final clip in widget.controller.clipsForTrack(preferredTrack)) {
        if ((clip.samplePath?.isNotEmpty ?? false) || clip.isAudioClip) {
          return clip;
        }
      }
    }
    for (final strip in strips) {
      for (final clip in widget.controller.clipsForTrack(strip.trackId)) {
        if ((clip.samplePath?.isNotEmpty ?? false) || clip.isAudioClip) {
          return clip;
        }
      }
    }
    return null;
  }

  Widget _buildAudioClipAndTakesEditor(StudioThemeData theme) {
    final activeClip = _resolveActiveAudioClip();
    if (activeClip == null) {
      return Center(
        key: const Key('audio_clip_takes_empty_state'),
        child: Padding(
          padding: const EdgeInsets.symmetric(horizontal: 20.0, vertical: 12.0),
          child: Column(
            mainAxisSize: MainAxisSize.min,
            children: <Widget>[
              Text(
                'Select or drop an audio clip on the timeline to warp and comp takes.',
                textAlign: TextAlign.center,
                style: TextStyle(
                  fontFamily: AppConstants.monoFontFamily,
                  fontSize: 11.0,
                  fontFeatures: const <FontFeature>[
                    FontFeature.tabularFigures(),
                  ],
                  color: theme.secondaryText,
                ),
              ),
              const SizedBox(height: 10.0),
              TonaZeroLatencyTap.ink(
                gestureKey: const Key('audio_clip_takes_open_sampler_cta'),
                onTap:
                    () => _updateTrayState(
                      () => _audioSubMode = AudioDetailSubMode.sampler,
                    ),
                borderRadius: BorderRadius.circular(5.0),
                child: Container(
                  padding: const EdgeInsets.symmetric(
                    horizontal: 12.0,
                    vertical: 6.0,
                  ),
                  decoration: BoxDecoration(
                    color: theme.accentCyan.withValues(alpha: 0.14),
                    borderRadius: BorderRadius.circular(5.0),
                  ),
                  child: Text(
                    'Browse Samples in Sampler',
                    style: TextStyle(
                      fontFamily: AppConstants.monoFontFamily,
                      fontSize: 11.0,
                      fontWeight: FontWeight.w700,
                      fontFeatures: const <FontFeature>[
                        FontFeature.tabularFigures(),
                      ],
                      color: theme.accentCyan,
                    ),
                  ),
                ),
              ),
            ],
          ),
        ),
      );
    }

    final beatsPerBar = math.max(
      0.25,
      TimelineSubdivision.parseBeatsPerBar(
        widget.controller.transport.timeSignature,
      ),
    );
    final startBeat = math.max(0.0, activeClip.startBeat);
    final lengthBeats = math.max(0.25, activeClip.lengthBeats);
    final startBarOneBased = 1 + (startBeat / beatsPerBar).floor();
    final beatInBarOneBased =
        1 + ((startBeat % beatsPerBar).round()).clamp(0, 31);
    final ppb = _kBasePixelsPerBeat * _audioZoomFactor;
    final clipCanvasWidth = math.max(240.0, lengthBeats * ppb);
    final isLightMode = _isTrayLightTheme(theme);

    final controllerPeaks =
        (activeClip.samplePath != null && activeClip.samplePath!.isNotEmpty)
            ? widget.controller.getWaveformPeaksForSample(
              activeClip.samplePath!,
            )
            : const <double>[];
    final clipPeaks = activeClip.audioPeaks ?? const <double>[];
    final peaks =
        controllerPeaks.isNotEmpty
            ? controllerPeaks
            : (clipPeaks.isNotEmpty
                ? clipPeaks
                : List<double>.filled(_kFallbackPeakCount, 0.0));
    final buckets = <WaveformSpectralBucket>[
      for (final amp in peaks)
        WaveformSpectralBucket(
          minPeak: -amp.abs(),
          maxPeak: amp.abs(),
          rms: amp.abs() * 0.707,
          lowEnergy: 0.5,
          midEnergy: 0.35,
          highEnergy: 0.2,
        ),
    ];
    final liveWarpMarkers = widget.controller.warpMarkersForClip(
      activeClip.clipId,
      clip: activeClip,
    );
    final liveTakeLanes = widget.controller.takeLanesForTrack(
      activeClip.trackId,
    );
    final liveCompSegs = widget.controller.activeCompSegmentsForTrack(
      activeClip.trackId,
    );

    return Container(
      key: Key('bottom_tray_sample_clip_view_${activeClip.clipId}'),
      padding: const EdgeInsets.symmetric(horizontal: 8.0, vertical: 4.0),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: <Widget>[
          SizedBox(
            height: 24.0,
            child: SingleChildScrollView(
              scrollDirection: Axis.horizontal,
              child: Row(
                children: <Widget>[
                  Text(
                    '${activeClip.sampleDisplayName ?? activeClip.label} · Bar $startBarOneBased.$beatInBarOneBased · ${lengthBeats.toStringAsFixed(1)}b',
                    style: _trayMonoStyle(
                      theme.primaryText,
                      fontWeight: FontWeight.w700,
                    ),
                  ),
                  const SizedBox(width: 8.0),
                  for (final mode in ArrangementClipWarpMode.values)
                    Padding(
                      padding: const EdgeInsets.only(right: 4.0),
                      child: InkWell(
                        key: Key('tray_audio_warp_mode_${mode.name}'),
                        borderRadius: BorderRadius.circular(5.0),
                        onTap:
                            () =>
                                widget.controller.updateAudioClipSongProperties(
                                  clip: activeClip,
                                  warpMode: mode,
                                ),
                        child: Container(
                          height: 20.0,
                          padding: const EdgeInsets.symmetric(horizontal: 6.0),
                          alignment: Alignment.center,
                          decoration: BoxDecoration(
                            color:
                                activeClip.warpMode == mode
                                    ? theme.accentCyan.withValues(alpha: 0.16)
                                    : theme.interactiveSurface,
                            borderRadius: BorderRadius.circular(5.0),
                          ),
                          child: Text(
                            mode.label,
                            style: _trayMonoStyle(
                              activeClip.warpMode == mode
                                  ? theme.accentCyan
                                  : theme.secondaryText,
                              fontWeight:
                                  activeClip.warpMode == mode
                                      ? FontWeight.w700
                                      : FontWeight.w500,
                            ),
                          ),
                        ),
                      ),
                    ),
                  const SizedBox(width: 4.0),
                  InkWell(
                    key: const Key('tray_audio_add_warp_marker_btn'),
                    borderRadius: BorderRadius.circular(5.0),
                    onTap: () {
                      final relBeat =
                          (widget.controller.transport.playheadBeat - startBeat)
                              .clamp(0.25, math.max(0.25, lengthBeats - 0.25))
                              .toDouble();
                      widget.controller.addClipWarpMarker(
                        clip: activeClip,
                        beatOffset: relBeat,
                      );
                    },
                    child: Container(
                      height: 20.0,
                      padding: const EdgeInsets.symmetric(horizontal: 6.0),
                      alignment: Alignment.center,
                      decoration: BoxDecoration(
                        color: theme.interactiveSurface,
                        borderRadius: BorderRadius.circular(5.0),
                      ),
                      child: Text(
                        '+ Marker (${liveWarpMarkers.length})',
                        style: _trayMonoStyle(theme.primaryText),
                      ),
                    ),
                  ),
                  if (liveWarpMarkers.length > 2) ...<Widget>[
                    const SizedBox(width: 4.0),
                    InkWell(
                      key: const Key('tray_audio_remove_warp_marker_btn'),
                      borderRadius: BorderRadius.circular(5.0),
                      onTap: () {
                        final interior = liveWarpMarkers[1];
                        widget.controller.removeClipWarpMarker(
                          clip: activeClip,
                          markerId: interior.id,
                        );
                      },
                      child: Container(
                        height: 20.0,
                        padding: const EdgeInsets.symmetric(horizontal: 6.0),
                        alignment: Alignment.center,
                        decoration: BoxDecoration(
                          color: theme.interactiveSurface,
                          borderRadius: BorderRadius.circular(5.0),
                        ),
                        child: Text(
                          '- Marker',
                          style: _trayMonoStyle(theme.secondaryText),
                        ),
                      ),
                    ),
                  ],
                  if (liveTakeLanes.isNotEmpty) ...<Widget>[
                    const SizedBox(width: 8.0),
                    for (final take in liveTakeLanes)
                      Padding(
                        padding: const EdgeInsets.only(right: 4.0),
                        child: InkWell(
                          key: Key('tray_audio_select_take_${take.takeId}'),
                          borderRadius: BorderRadius.circular(5.0),
                          onTap:
                              () => widget.controller.selectTakeCompSegment(
                                trackId: activeClip.trackId,
                                segment: ActiveCompSegment(
                                  takeId: take.takeId,
                                  startBeat: take.startBeat,
                                  endBeat: take.startBeat + take.lengthBeats,
                                  sampleOffsetBeats: take.sampleOffsetBeats,
                                  crossfadeMs: 4.0,
                                ),
                              ),
                          child: Container(
                            height: 20.0,
                            padding: const EdgeInsets.symmetric(
                              horizontal: 6.0,
                            ),
                            alignment: Alignment.center,
                            decoration: BoxDecoration(
                              color: theme.interactiveSurface,
                              borderRadius: BorderRadius.circular(5.0),
                            ),
                            child: Text(
                              take.label,
                              style: _trayMonoStyle(theme.secondaryText),
                            ),
                          ),
                        ),
                      ),
                    if (liveCompSegs.isNotEmpty)
                      InkWell(
                        key: const Key('tray_audio_commit_comp_btn'),
                        borderRadius: BorderRadius.circular(5.0),
                        onTap:
                            () => widget.controller.commitMultiTakeComp(
                              trackId: activeClip.trackId,
                            ),
                        child: Container(
                          height: 20.0,
                          padding: const EdgeInsets.symmetric(horizontal: 7.0),
                          alignment: Alignment.center,
                          decoration: BoxDecoration(
                            color: theme.accentCyan.withValues(alpha: 0.16),
                            borderRadius: BorderRadius.circular(5.0),
                          ),
                          child: Text(
                            'Commit Comp (${liveCompSegs.length})',
                            style: _trayMonoStyle(
                              theme.accentCyan,
                              fontWeight: FontWeight.w700,
                            ),
                          ),
                        ),
                      ),
                  ],
                ],
              ),
            ),
          ),
          const SizedBox(height: 4.0),
          Expanded(
            child: LayoutBuilder(
              builder: (BuildContext context, BoxConstraints waveBox) {
                final viewportW = math.max(1.0, waveBox.maxWidth);
                return EditorZoomSurface(
                  key: const Key('audio_clip_waveform_zoom_surface'),
                  onHorizontalZoom: (double cursorX, double scaleFactor) {
                    final oldZoom = _audioZoomFactor;
                    final newZoom = (oldZoom * scaleFactor).clamp(
                      kSamplerMinWaveformZoom,
                      kSamplerMaxWaveformZoom,
                    );
                    if ((newZoom - oldZoom).abs() < 1e-4) return;
                    final oldW = math.max(
                      240.0,
                      lengthBeats * _kBasePixelsPerBeat * oldZoom,
                    );
                    final newW = math.max(
                      240.0,
                      lengthBeats * _kBasePixelsPerBeat * newZoom,
                    );
                    final curOff =
                        _audioClipScrollController.hasClients
                            ? _audioClipScrollController.offset
                            : 0.0;
                    final nextOff = computeAnchoredScrollOffset(
                      currentOffset: curOff,
                      cursorPixel: cursorX,
                      oldZoom: oldZoom,
                      newZoom: newZoom,
                      viewportExtent: viewportW,
                      oldContentExtent: oldW,
                      newContentExtent: newW,
                    );
                    _setAudioZoom(newZoom);
                    jumpScrollAfterLayout(
                      _audioClipScrollController,
                      nextOff,
                      isMounted: () => mounted,
                    );
                  },
                  onHorizontalPan:
                      (double deltaPx) => panScrollControllerBy(
                        _audioClipScrollController,
                        deltaPx,
                      ),
                  child: SingleChildScrollView(
                    key: const Key('audio_clip_waveform_horizontal_scroll'),
                    controller: _audioClipScrollController,
                    scrollDirection: Axis.horizontal,
                    child: SizedBox(
                      width: clipCanvasWidth,
                      child: Container(
                        decoration: BoxDecoration(
                          color: theme.surface,
                          borderRadius: BorderRadius.circular(5.0),
                        ),
                        child: Stack(
                          children: <Widget>[
                            Positioned.fill(
                              child: CustomPaint(
                                painter: RgbSpectralWaveformPainter(
                                  leftBuckets: buckets,
                                  rightBuckets: buckets,
                                  isStereo: true,
                                  isMuted: activeClip.isMuted,
                                  gainDb: activeClip.gainDb,
                                  fadeInRatio: (activeClip.fadeInBeats /
                                          lengthBeats)
                                      .clamp(0.0, 0.45),
                                  fadeOutRatio: (activeClip.fadeOutBeats /
                                          lengthBeats)
                                      .clamp(0.0, 0.45),
                                  gridPixelSpacing: ppb,
                                  showMagneticSnapGuide: false,
                                  isReversed: activeClip.isReversed,
                                  snapGuideX: 0.0,
                                  gridColor: theme.divider,
                                  dividerColor: theme.divider,
                                  accentCyan: theme.accentCyan,
                                  mutedColor: theme.mutedText,
                                  isLightMode: isLightMode,
                                ),
                              ),
                            ),
                            for (final marker in liveWarpMarkers)
                              Positioned(
                                left: (marker.timelineBeat * ppb - 6.0).clamp(
                                  0.0,
                                  clipCanvasWidth - 12.0,
                                ),
                                top: 0.0,
                                bottom: 0.0,
                                width: 12.0,
                                child: GestureDetector(
                                  key: Key(
                                    'tray_clip_warp_marker_${activeClip.clipId}_${marker.id}',
                                  ),
                                  behavior: HitTestBehavior.opaque,
                                  onHorizontalDragUpdate: (
                                    DragUpdateDetails d,
                                  ) {
                                    final nextBeat =
                                        marker.timelineBeat +
                                        ((d.primaryDelta ?? 0.0) / ppb);
                                    widget.controller.moveClipWarpMarker(
                                      clip: activeClip,
                                      markerId: marker.id,
                                      beatOffset: nextBeat,
                                      commit: false,
                                    );
                                  },
                                  onHorizontalDragEnd: (_) {
                                    final latest =
                                        widget.controller
                                            .warpMarkersForClip(
                                              activeClip.clipId,
                                              clip: activeClip,
                                            )
                                            .where(
                                              (TimelineWarpMarker m) =>
                                                  m.id == marker.id,
                                            )
                                            .firstOrNull;
                                    if (latest != null) {
                                      widget.controller.moveClipWarpMarker(
                                        clip: activeClip,
                                        markerId: latest.id,
                                        beatOffset: latest.timelineBeat,
                                        commit: true,
                                      );
                                    }
                                  },
                                  child: Align(
                                    alignment: Alignment.topCenter,
                                    child: Container(
                                      width: 2.0,
                                      color: theme.accentAmber,
                                    ),
                                  ),
                                ),
                              ),
                          ],
                        ),
                      ),
                    ),
                  ),
                );
              },
            ),
          ),
        ],
      ),
    );
  }
}
