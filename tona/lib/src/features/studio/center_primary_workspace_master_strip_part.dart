part of 'center_primary_workspace.dart';

extension _CenterPrimaryWorkspaceMasterStripExt
    on _CenterPrimaryWorkspaceState {
  Widget _buildConsoleMasterStrip(
    StudioThemeData studioTheme, {
    double width = 120.0,
  }) {
    final isCompactMaster = width < 116.0;
    final ceilingDb = widget.controller.masterLimiterCeilingDb;
    final activeCyan = _readableMixerColor(
      AppConstants.accentCyan,
      studioTheme,
    );
    return Container(
      key: const Key('mixer_master_strip'),
      width: width,
      decoration: BoxDecoration(
        color: Colors.transparent,
        borderRadius: BorderRadius.circular(5.0),
        border: Border.all(color: Colors.transparent, width: 0.8),
      ),
      padding: EdgeInsets.symmetric(
        horizontal: isCompactMaster ? 4.0 : 6.0,
        vertical: 6.0,
      ),
      child: Column(
        children: <Widget>[
          GestureDetector(
            behavior: HitTestBehavior.opaque,
            onDoubleTap: () {
              if (TactileLogFader.activeDefaultDoubleClickReset) {
                widget.controller.setMasterVolumeDb(0.0);
              }
            },
            child: Column(
              children: <Widget>[
                Container(
                  key: const Key('mixer_master_color_bar'),
                  width: double.infinity,
                  height: 3.5,
                  decoration: BoxDecoration(
                    color: activeCyan,
                    borderRadius: BorderRadius.circular(2.0),
                  ),
                ),
                const SizedBox(height: 3.0),
                _mixerClearBadge(
                  key: const Key('mixer_master_title_badge'),
                  height: 20.0,
                  child: Text(
                    'Master',
                    style: _mixerMonoStyle(
                      studioTheme.primaryText,
                      fontWeight: FontWeight.w800,
                    ),
                  ),
                ),
              ],
            ),
          ),
          const SizedBox(height: 4.0),
          ValueListenableBuilder<double?>(
            valueListenable: _masterLimiterDragDb,
            builder: (BuildContext context, double? dragCeilingDb, _) {
              final effCeiling = dragCeilingDb ?? ceilingDb;
              final effCustom = (effCeiling - (-1.0)).abs() >= 0.05;
              return TonaZeroLatencyTap(
                gestureKey: const Key('master_limiter_toggle_badge'),
                inkResponse: true,
                onTap: () {
                  final cur = widget.controller.masterLimiterCeilingDb;
                  final next = (cur - (-1.0)).abs() < 0.05 ? 0.0 : -1.0;
                  _masterLimiterDragDb.value = null;
                  widget.controller.setLiveNodeParameter(
                    'master',
                    'limiter_ceiling',
                    next,
                  );
                  widget.controller.setMasterLimiterCeiling(next);
                },
                onDoubleTap: () {
                  _masterLimiterDragDb.value = null;
                  widget.controller.setLiveNodeParameter(
                    'master',
                    'limiter_ceiling',
                    -1.0,
                  );
                  widget.controller.setMasterLimiterCeiling(-1.0);
                },
                onVerticalDragStart: (_) {
                  _masterLimiterDragDb.value =
                      widget.controller.masterLimiterCeilingDb;
                },
                onVerticalDragUpdate: (DragUpdateDetails d) {
                  final cur =
                      _masterLimiterDragDb.value ??
                      widget.controller.masterLimiterCeilingDb;
                  final next = (cur - (d.primaryDelta ?? 0.0) * 0.15).clamp(
                    -24.0,
                    0.0,
                  );
                  _masterLimiterDragDb.value = next;
                  widget.controller.setLiveNodeParameter(
                    'master',
                    'limiter_ceiling',
                    next,
                  );
                },
                onVerticalDragEnd: (_) {
                  final committed = _masterLimiterDragDb.value;
                  _masterLimiterDragDb.value = null;
                  if (committed != null) {
                    widget.controller.setMasterLimiterCeiling(committed);
                  }
                },
                onVerticalDragCancel: () => _masterLimiterDragDb.value = null,
                borderRadius: BorderRadius.circular(5.0),
                child: Container(
                  key: const Key('master_limiter_toggle_pill_box'),
                  height: 24.0,
                  width: double.infinity,
                  padding: EdgeInsets.symmetric(
                    horizontal: isCompactMaster ? 3.0 : 4.0,
                  ),
                  decoration: BoxDecoration(
                    color:
                        effCustom
                            ? activeCyan.withValues(alpha: 0.14)
                            : studioTheme.interactiveSurface,
                    borderRadius: BorderRadius.circular(5.0),
                    border: Border.all(
                      color:
                          effCustom
                              ? activeCyan.withValues(alpha: 0.55)
                              : studioTheme.divider,
                      width: 0.8,
                    ),
                  ),
                  alignment: Alignment.center,
                  child: Text(
                    'Limiter ${effCeiling.toStringAsFixed(1)} dB',
                    maxLines: 1,
                    softWrap: false,
                    overflow: TextOverflow.clip,
                    style: TextStyle(
                      fontFamily: AppConstants.monoFontFamily,
                      fontSize: 10.0,
                      letterSpacing: -0.2,
                      fontWeight: effCustom ? FontWeight.w700 : FontWeight.w600,
                      fontFeatures: const <FontFeature>[
                        FontFeature.tabularFigures(),
                      ],
                      color: effCustom ? activeCyan : studioTheme.secondaryText,
                    ),
                  ),
                ),
              );
            },
          ),
          const SizedBox(height: 4.0),
          ValueListenableBuilder<RuntimeTelemetryFrame>(
            valueListenable: widget.controller.telemetryNotifier,
            builder: (BuildContext context, RuntimeTelemetryFrame liveTele, _) {
              final isExplicitResetFrame = identical(
                liveTele,
                _mixerPeakHold.resetLufsFrame,
              );
              final tele =
                  (isExplicitResetFrame ||
                          liveTele.integratedLufs > -69.5 ||
                          liveTele.momentaryLufs > -69.5 ||
                          liveTele.shortTermLufs > -69.5 ||
                          liveTele.compressorGrDb.isNotEmpty)
                      ? liveTele
                      : widget.controller.telemetry;
              final peakLin = math.max(tele.peakL, tele.peakR);
              final momLufs =
                  isExplicitResetFrame
                      ? -70.0
                      : computeDecayingLufsStep(
                        rawLufs: tele.momentaryLufs,
                        previousLufs: _mixerPeakHold.lastMomentaryLufs,
                        isPlaying:
                            widget.controller.isPlaying || tele.isRunning,
                        peakLinear: peakLin,
                      );
              final stLufs =
                  isExplicitResetFrame
                      ? -70.0
                      : computeDecayingLufsStep(
                        rawLufs: tele.shortTermLufs,
                        previousLufs: _mixerPeakHold.lastShortTermLufs,
                        isPlaying:
                            widget.controller.isPlaying || tele.isRunning,
                        peakLinear: peakLin,
                        decayStepDb: 1.8,
                      );
              _mixerPeakHold.lastMomentaryLufs = momLufs;
              _mixerPeakHold.lastShortTermLufs = stLufs;
              final lufsLabel =
                  tele.integratedLufs > -69.5
                      ? 'I ${tele.integratedLufs.toStringAsFixed(1)} LUFS'
                      : (momLufs > -69.5
                          ? 'M ${momLufs.toStringAsFixed(1)} LUFS'
                          : 'LUFS --');
              final subLufsLabel =
                  momLufs <= -69.5 && stLufs <= -69.5
                      ? 'M -- · S --'
                      : 'M ${momLufs <= -69.5 ? '--' : momLufs.toStringAsFixed(0)} · S ${stLufs <= -69.5 ? '--' : stLufs.toStringAsFixed(0)}';
              final masterGr = resolveMixerCompressorGrDb(tele, 'master');
              _mixerPeakHold.recordLinearPeak('master', tele.peakL, tele.peakR);

              void resetMasterLoudness() {
                widget.controller.setLiveNodeParameter(
                  'master',
                  'reset_loudness_meter',
                  1.0,
                );
                final resetFrame = widget.controller.telemetryNotifier.value
                    .copyWith(
                      integratedLufs: -70.0,
                      momentaryLufs: -70.0,
                      shortTermLufs: -70.0,
                    );
                _mixerPeakHold.resetLufs(resetFrame);
                widget.controller.telemetryNotifier.value = resetFrame;
                widget.controller.setHoverInfo(
                  'Master Loudness Meter reset (LUFS --)',
                );
              }

              return Column(
                mainAxisSize: MainAxisSize.min,
                children: <Widget>[
                  Tooltip(
                    message: 'Integrated Loudness (tap to reset)',
                    child: TonaZeroLatencyTap(
                      behavior: HitTestBehavior.opaque,
                      onTap: resetMasterLoudness,
                      onDoubleTap: resetMasterLoudness,
                      child: MouseRegion(
                        cursor: SystemMouseCursors.click,
                        child: _mixerClearBadge(
                          key: const Key('mixer_master_lufs_badge'),
                          height: 15.0,
                          padding: const EdgeInsets.symmetric(horizontal: 2.0),
                          child: Text(
                            lufsLabel,
                            maxLines: 1,
                            softWrap: false,
                            style: _mixerMonoStyle(
                              tele.integratedLufs > -9.0
                                  ? AppConstants.accentCoral
                                  : studioTheme.secondaryText,
                              fontSize: 10.0,
                              fontWeight: FontWeight.w600,
                            ),
                          ),
                        ),
                      ),
                    ),
                  ),
                  Text(
                    subLufsLabel,
                    key: const Key('mixer_master_momentary_lufs_badge'),
                    maxLines: 1,
                    softWrap: false,
                    style: _mixerMonoStyle(
                      studioTheme.mutedText,
                      fontSize: 10.0,
                      fontWeight: FontWeight.w500,
                    ),
                  ),
                  const SizedBox(height: 2.0),
                  _buildMasterPhaseCorrelationBar(tele, studioTheme),
                  const SizedBox(height: 2.0),
                  ValueListenableBuilder<int>(
                    valueListenable: _mixerPeakHold.tick,
                    builder:
                        (_, _, _) => _buildPeakHoldAndGrRow(
                          stripKey: 'master',
                          peakHoldDb:
                              _mixerPeakHold.peakDbById['master'] ?? -60.0,
                          grDb: masterGr,
                          studioTheme: studioTheme,
                        ),
                  ),
                ],
              );
            },
          ),
          const SizedBox(height: 5.0),
          GestureDetector(
            behavior: HitTestBehavior.opaque,
            onDoubleTap: () {
              widget.controller.preferencesVm.configureAudioEngine(
                outputDeviceId: 'default',
              );
              widget.controller.notifyStudioChanged();
            },
            child: _mixerClearBadge(
              key: const Key('mixer_master_output_bus_pill'),
              height: 22.0,
              child: Text(
                widget.controller.preferencesVm.audioOutputDeviceId == 'default'
                    ? 'Main Out'
                    : widget.controller.preferencesVm.audioOutputDeviceId
                        .toUpperCase(),
                style: _mixerMonoStyle(
                  studioTheme.secondaryText,
                  fontWeight: FontWeight.w500,
                ),
              ),
            ),
          ),
          const SizedBox(height: 6.0),
          Expanded(
            child: KeyedSubtree(
              key: const Key('in_place_fader_master'),
              child: KeyedSubtree(
                key: const Key('master_volume_slider'),
                child: RepaintBoundary(
                  child: ValueListenableBuilder<double?>(
                    valueListenable: _masterFaderDragDb,
                    builder: (BuildContext context, double? dragDb, _) {
                      final effectiveMasterDb =
                          dragDb ?? widget.controller.masterVolumeDb;
                      return ValueListenableBuilder<RuntimeTelemetryFrame>(
                        valueListenable: widget.controller.telemetryNotifier,
                        child: _buildMixerDbScaleColumn(
                          studioTheme,
                          key: const Key('mixer_db_scale_master'),
                        ),
                        builder: (
                          BuildContext context,
                          RuntimeTelemetryFrame notifierTele,
                          Widget? cachedMasterDbScale,
                        ) {
                          final tele =
                              (notifierTele.peakL > 0.0001 ||
                                      notifierTele.peakR > 0.0001 ||
                                      notifierTele.rmsL > 0.0001 ||
                                      notifierTele.currentBeat > 0.0)
                                  ? notifierTele
                                  : widget.controller.telemetry;
                          final masterPeakL = tele.peakL.clamp(0.0, 4.0);
                          final masterPeakR = tele.peakR.clamp(0.0, 4.0);
                          _mixerPeakHold.recordLinearPeak(
                            'master',
                            masterPeakL,
                            masterPeakR,
                          );
                          final fallbackMasterRms = _mixerPeakHold
                              .recordBallisticRms(
                                'master',
                                masterPeakL,
                                masterPeakR,
                              );
                          final masterRmsL = (tele.rmsL > 1e-4
                                  ? tele.rmsL
                                  : fallbackMasterRms.$1)
                              .clamp(0.0, 4.0);
                          final masterRmsR = (tele.rmsR > 1e-4
                                  ? tele.rmsR
                                  : fallbackMasterRms.$2)
                              .clamp(0.0, 4.0);
                          final masterDbEntryCtrl = _mixerPeakHold
                              .dbEntryControllerFor('master');
                          return Row(
                            mainAxisAlignment: MainAxisAlignment.center,
                            crossAxisAlignment: CrossAxisAlignment.stretch,
                            children: <Widget>[
                              if (cachedMasterDbScale != null)
                                cachedMasterDbScale,
                              ValueListenableBuilder<int>(
                                valueListenable: _mixerPeakHold.tick,
                                builder:
                                    (_, _, _) => TactileLogFader(
                                      key: const Key(
                                        'mixer_tactile_log_fader_master',
                                      ),
                                      label: 'Master',
                                      volumeDb: effectiveMasterDb,
                                      peakLevelL: masterPeakL,
                                      peakLevelR: masterPeakR,
                                      rmsLevelL: masterRmsL,
                                      rmsLevelR: masterRmsR,
                                      clipLatched: _mixerPeakHold.isClipped(
                                        'master',
                                      ),
                                      onResetClipAndPeak: ({
                                        required bool altPressed,
                                      }) {
                                        if (altPressed) {
                                          _mixerPeakHold.resetAllPeaks();
                                        } else {
                                          _mixerPeakHold.resetPeak('master');
                                        }
                                      },
                                      onHoverInfoChanged:
                                          widget.controller.setHoverInfo,
                                      onRequestExternalDbEdit:
                                          masterDbEntryCtrl.startDirectEntry,
                                      height: 220.0,
                                      width: 48.0,
                                      accentColor: AppConstants.accentCyan,
                                      showDbReadout: false,
                                      onChanged: (double db) {
                                        final clamped = db.clamp(-60.0, 12.0);
                                        _mixerDragPreviews.faderBaselineByTrack
                                            .putIfAbsent(
                                              'master',
                                              () =>
                                                  widget
                                                      .controller
                                                      .masterVolumeDb,
                                            );
                                        _masterFaderDragDb.value = clamped;
                                        widget.controller.setLiveNodeParameter(
                                          'master',
                                          'gain_db',
                                          clamped,
                                        );
                                        widget.controller.webAudio
                                            .setMasterVolumeDb(clamped);
                                        widget.controller
                                            .recordLiveAutomationSample(
                                              'master.gain',
                                              clamped,
                                            );
                                      },
                                      onChangeEnd: (double db) {
                                        final clamped = db.clamp(-60.0, 12.0);
                                        final baseline =
                                            _mixerDragPreviews
                                                .faderBaselineByTrack
                                                .remove('master') ??
                                            widget.controller.masterVolumeDb;
                                        _masterFaderDragDb.value = null;
                                        final handledByAuto = widget.controller
                                            .commitLiveAutomationPass(
                                              targetPath: 'master.gain',
                                              fallbackBaselineValue: baseline,
                                            );
                                        if (!handledByAuto) {
                                          widget.controller.setMasterVolumeDb(
                                            clamped,
                                          );
                                        }
                                      },
                                    ),
                              ),
                            ],
                          );
                        },
                      );
                    },
                  ),
                ),
              ),
            ),
          ),
          const SizedBox(height: 3.0),
          ValueListenableBuilder<double?>(
            valueListenable: _masterFaderDragDb,
            builder:
                (BuildContext context, double? dragDb, _) =>
                    _buildCleanDbReadoutBadge(
                      key: const Key('mixer_fader_db_badge_master'),
                      db: dragDb ?? widget.controller.masterVolumeDb,
                      studioTheme: studioTheme,
                      maxDb: 12.0,
                      entryController: _mixerPeakHold.dbEntryControllerFor(
                        'master',
                      ),
                      onSubmittedDb: (double nextDb) {
                        final clamped = nextDb.clamp(-60.0, 12.0);
                        _masterFaderDragDb.value = null;
                        widget.controller.setLiveNodeParameter(
                          'master',
                          'gain_db',
                          clamped,
                        );
                        widget.controller.webAudio.setMasterVolumeDb(clamped);
                        widget.controller.setMasterVolumeDb(clamped);
                      },
                      onDoubleTap: () {
                        _masterFaderDragDb.value = null;
                        widget.controller.setMasterVolumeDb(0.0);
                      },
                    ),
          ),
        ],
      ),
    );
  }

  Widget _buildChannelPhaseAndWidthRow(
    ArrangementTrackStrip strip,
    StudioThemeData studioTheme,
  ) {
    final previews = _mixerDragPreviews;
    final inverted = widget.controller.mixer.isTrackPhaseInverted(
      strip.trackId,
    );
    final phaseColor = _readableMixerColor(
      AppConstants.accentAmber,
      studioTheme,
    );
    final widthColor = _readableMixerColor(
      AppConstants.accentCyan,
      studioTheme,
    );
    return ValueListenableBuilder<int>(
      valueListenable: previews.tick,
      builder: (BuildContext context, _, _) {
        final widthVal = (previews.widthByTrack[strip.trackId] ??
                widget.controller.mixer.trackStereoWidth(strip.trackId))
            .clamp(0.0, 2.0);
        final widthPct = (widthVal * 100.0).round();
        final isCustomWidth = (widthVal - 1.0).abs() >= 0.02;
        return Row(
          mainAxisAlignment: MainAxisAlignment.center,
          children: <Widget>[
            Tooltip(
              message: 'Invert Polarity',
              child: InkWell(
                key: Key('mixer_phase_invert_${strip.trackId}'),
                borderRadius: BorderRadius.circular(5.0),
                onTap: () {
                  widget.controller.setLiveNodeParameter(
                    strip.trackId,
                    StudioParamKeys.invertPhase,
                    !inverted
                        ? StudioParamBounds.maxUnit
                        : StudioParamBounds.minUnit,
                  );
                  widget.controller.mixer.toggleTrackPhaseInvert(strip.trackId);
                },
                child: Container(
                  width: 24.0,
                  height: 24.0,
                  alignment: Alignment.center,
                  decoration: BoxDecoration(
                    color:
                        inverted
                            ? phaseColor.withValues(alpha: 0.22)
                            : studioTheme.interactiveSurface,
                    borderRadius: BorderRadius.circular(5.0),
                  ),
                  child: TonaSvgIcon(
                    TonaIcon.phaseInvert,
                    size: 12.5,
                    color: inverted ? phaseColor : studioTheme.secondaryText,
                  ),
                ),
              ),
            ),
            const SizedBox(width: 3.0),
            Tooltip(
              message:
                  'Drag to adjust Stereo Width (0-200%) · Double-tap to reset',
              child: GestureDetector(
                key: Key('mixer_stereo_width_${strip.trackId}'),
                behavior: HitTestBehavior.opaque,
                onDoubleTap: () {
                  previews.widthByTrack.remove(strip.trackId);
                  previews.bump();
                  widget.controller.setLiveNodeParameter(
                    strip.trackId,
                    StudioParamKeys.stereoWidth,
                    StudioParamBounds.maxUnit,
                  );
                  widget.controller.mixer.updateTrackStereoWidth(
                    strip.trackId,
                    StudioParamBounds.maxUnit,
                  );
                },
                onHorizontalDragStart:
                    (_) => previews.widthByTrack[strip.trackId] = widthVal,
                onHorizontalDragUpdate: (DragUpdateDetails d) {
                  final div =
                      HardwareKeyboard.instance.isShiftPressed ? 240.0 : 40.0;
                  final next = ((previews.widthByTrack[strip.trackId] ??
                              widthVal) +
                          (d.primaryDelta ?? 0.0) / div)
                      .clamp(0.0, 2.0);
                  previews.widthByTrack[strip.trackId] = next;
                  previews.bump();
                  widget.controller.setLiveNodeParameter(
                    strip.trackId,
                    StudioParamKeys.stereoWidth,
                    next,
                  );
                  widget.controller.mixer.updateTrackStereoWidthLive(
                    strip.trackId,
                    next,
                  );
                },
                onHorizontalDragEnd: (_) {
                  final committed = previews.widthByTrack.remove(strip.trackId);
                  previews.bump();
                  if (committed != null) {
                    widget.controller.mixer.updateTrackStereoWidth(
                      strip.trackId,
                      committed,
                    );
                  }
                },
                onHorizontalDragCancel: () {
                  previews.widthByTrack.remove(strip.trackId);
                  previews.bump();
                  widget.controller.setLiveNodeParameter(
                    strip.trackId,
                    'stereo_width',
                    widthVal,
                  );
                },
                child: Container(
                  width: 42.0,
                  height: 24.0,
                  alignment: Alignment.center,
                  decoration: BoxDecoration(
                    color:
                        isCustomWidth
                            ? widthColor.withValues(alpha: 0.14)
                            : studioTheme.interactiveSurface,
                    borderRadius: BorderRadius.circular(5.0),
                  ),
                  child: Text(
                    'W$widthPct%',
                    maxLines: 1,
                    softWrap: false,
                    style: _mixerMonoStyle(
                      isCustomWidth ? widthColor : studioTheme.secondaryText,
                      fontWeight: FontWeight.w600,
                    ),
                  ),
                ),
              ),
            ),
          ],
        );
      },
    );
  }

  Widget _buildChannelPanPill(
    ArrangementTrackStrip strip,
    StudioThemeData studioTheme,
  ) {
    final previews = _mixerDragPreviews;
    return ValueListenableBuilder<int>(
      valueListenable: previews.tick,
      builder: (BuildContext context, _, _) {
        final currentPan = (previews.panByTrack[strip.trackId] ??
                _liveStrip(strip).pan)
            .clamp(-1.0, 1.0);
        final panPct = (currentPan * 100.0).round();
        final panText =
            panPct == 0
                ? 'Center'
                : (panPct < 0 ? '${panPct.abs()}L' : '${panPct}R');
        final panAccent = _readableMixerColor(
          AppConstants.accentTeal,
          studioTheme,
        );
        return Tooltip(
          message: 'Drag horizontally to pan · Double-tap to center',
          waitDuration: const Duration(milliseconds: 350),
          child: MouseRegion(
            cursor: SystemMouseCursors.resizeLeftRight,
            child: GestureDetector(
              key: Key('pan_rotary_${strip.trackId}'),
              behavior: HitTestBehavior.opaque,
              onSecondaryTapUp:
                  (TapUpDetails d) => _showAutomationContextMenu(
                    context,
                    d.globalPosition,
                    '${strip.trackId}.pan',
                    '${strip.name} Pan',
                  ),
              onDoubleTap: () {
                previews.panByTrack.remove(strip.trackId);
                previews.bump();
                widget.controller.updateTrackPan(strip.trackId, 0.0);
              },
              onHorizontalDragStart: (_) {
                previews.panBaselineByTrack[strip.trackId] =
                    _liveStrip(strip).pan;
                previews.panByTrack[strip.trackId] = currentPan;
              },
              onHorizontalDragUpdate:
                  (DragUpdateDetails d) =>
                      _nudgeStripPanLive(strip, d.primaryDelta ?? 0.0),
              onHorizontalDragEnd: (_) => _commitStripPanDrag(strip),
              onHorizontalDragCancel: () {
                previews.panByTrack.remove(strip.trackId);
                previews.panBaselineByTrack.remove(strip.trackId);
                previews.bump();
              },
              onVerticalDragStart: (_) {
                previews.panBaselineByTrack[strip.trackId] =
                    _liveStrip(strip).pan;
                previews.panByTrack[strip.trackId] = currentPan;
              },
              onVerticalDragUpdate:
                  (DragUpdateDetails d) =>
                      _nudgeStripPanLive(strip, -(d.primaryDelta ?? 0.0)),
              onVerticalDragEnd: (_) => _commitStripPanDrag(strip),
              onVerticalDragCancel: () {
                previews.panByTrack.remove(strip.trackId);
                previews.panBaselineByTrack.remove(strip.trackId);
                previews.bump();
              },
              child: Container(
                width: 60.0,
                height: 24.0,
                padding: const EdgeInsets.symmetric(
                  horizontal: 5.0,
                  vertical: 2.0,
                ),
                decoration: BoxDecoration(
                  color:
                      panPct != 0
                          ? panAccent.withValues(alpha: 0.14)
                          : studioTheme.interactiveSurface,
                  borderRadius: BorderRadius.circular(5.0),
                ),
                child: Column(
                  mainAxisAlignment: MainAxisAlignment.spaceBetween,
                  children: <Widget>[
                    _mixerClearBadge(
                      key: Key('pan_readout_badge_${strip.trackId}'),
                      height: 13.0,
                      padding: EdgeInsets.zero,
                      child: Text(
                        panText,
                        maxLines: 1,
                        softWrap: false,
                        style: _mixerMonoStyle(
                          panPct != 0 ? panAccent : studioTheme.secondaryText,
                        ),
                      ),
                    ),
                    SizedBox(
                      key: Key('mixer_pan_bipolar_bar_${strip.trackId}'),
                      height: 3.0,
                      width: double.infinity,
                      child: LayoutBuilder(
                        builder: (BuildContext context, BoxConstraints barBox) {
                          final totalW =
                              barBox.maxWidth.isFinite ? barBox.maxWidth : 48.0;
                          final midX = totalW * 0.5;
                          final fillW = (currentPan.abs() * midX).clamp(
                            0.0,
                            midX,
                          );
                          final fillLeft =
                              currentPan < 0.0 ? (midX - fillW) : midX;
                          final grooveBg = studioTheme.divider.withValues(
                            alpha: 0.55,
                          );
                          return Stack(
                            children: <Widget>[
                              Positioned.fill(
                                child: DecoratedBox(
                                  decoration: BoxDecoration(
                                    color: grooveBg,
                                    borderRadius: BorderRadius.circular(5.0),
                                  ),
                                ),
                              ),
                              if (panPct != 0)
                                Positioned(
                                  left: fillLeft,
                                  top: 0.0,
                                  bottom: 0.0,
                                  width: fillW,
                                  child: DecoratedBox(
                                    decoration: BoxDecoration(
                                      color: panAccent,
                                      borderRadius: BorderRadius.circular(5.0),
                                    ),
                                  ),
                                ),
                              Positioned(
                                left: (midX - 0.5).clamp(0.0, totalW),
                                top: 0.0,
                                bottom: 0.0,
                                width: 1.0,
                                child: ColoredBox(
                                  color:
                                      panPct != 0
                                          ? panAccent
                                          : studioTheme.secondaryText,
                                ),
                              ),
                            ],
                          );
                        },
                      ),
                    ),
                  ],
                ),
              ),
            ),
          ),
        );
      },
    );
  }
}
