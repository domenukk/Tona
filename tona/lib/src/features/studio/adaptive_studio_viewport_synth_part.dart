part of 'adaptive_studio_viewport.dart';

({
  String paramId,
  double? peerGhostValue,
  Color? peerGhostColor,
  String? peerGhostName,
})
_resolveRotaryKnobTrackBinding(
  TonaStudioController controller, {
  required String? trackId,
  required String parameterId,
}) {
  final scopedParamId =
      (trackId != null && trackId.isNotEmpty)
          ? '$trackId.$parameterId'
          : 'master.$parameterId';
  final activeRemote = controller.activePeerKnobScrubFor(
    trackId: trackId,
    paramId: parameterId,
  );
  return (
    paramId: scopedParamId,
    peerGhostValue: activeRemote?.$2.normalizedValue,
    peerGhostColor:
        activeRemote != null
            ? parseTrackColorHex(activeRemote.$1.colorHex)
            : null,
    peerGhostName: activeRemote?.$1.displayName,
  );
}

extension _AdaptiveStudioViewportSynthPart on _AdaptiveStudioViewportState {
  bool _isSynthGeneratorDevice(String deviceType) {
    final norm = deviceType.toLowerCase();
    return norm.contains('saw') ||
        norm.contains('poly') ||
        norm.contains('synth') ||
        norm.contains('sub') ||
        norm.contains('wave') ||
        norm.contains('fm');
  }

  bool _isSpatialMixEffectDevice(String deviceType) {
    final norm = deviceType.toLowerCase();
    return norm.contains('reverb') ||
        norm.contains('space') ||
        norm.contains('room') ||
        norm.contains('shimmer') ||
        norm.contains('delay');
  }

  bool _devicesHaveSynthOrFilterParams(
    List<DeviceEntry> devices,
    String? selectedTrackStr,
  ) {
    for (final d in devices) {
      final norm = d.deviceType.toLowerCase();
      final isSynthOrFilter =
          _isSynthGeneratorDevice(d.deviceType) ||
          norm.contains('lpf') ||
          norm.contains('hpf') ||
          norm.contains('bpf') ||
          norm.contains('filter') ||
          norm.contains('ladder') ||
          norm.contains('eq');
      if (isSynthOrFilter && d.params.isNotEmpty) {
        return true;
      }
    }
    if (selectedTrackStr != null && selectedTrackStr.isNotEmpty) {
      return widget.controller.lens.inCodeValues.any((InCodeValueLens v) {
        if (v.ownerId != selectedTrackStr || v.numericValue == null) {
          return false;
        }
        final p = v.paramName.toLowerCase();
        return p == 'cutoff' || p == 'res' || p == 'resonance' || p == 'drive';
      });
    }
    return false;
  }

  double? _findTrackNumericParam(String? selectedTrackStr, String name) {
    if (selectedTrackStr == null || selectedTrackStr.isEmpty) return null;
    final inst =
        widget.controller.lens.instruments
            .where((i) => i.instrumentId == selectedTrackStr)
            .firstOrNull;
    final fxIds = <String>{
      if (inst != null) ...inst.effects.map((e) => e.effectId.toLowerCase()),
      if (inst != null) ...inst.effects.map((e) => e.moduleType.toLowerCase()),
    };
    final matches =
        widget.controller.lens.inCodeValues.where((v) {
          if (v.paramName.toLowerCase() != name || v.numericValue == null) {
            return false;
          }
          if (v.ownerId == selectedTrackStr) return true;
          if (inst != null && v.span.line == inst.declarationSpan.line) {
            return true;
          }
          return fxIds.contains(v.ownerId.toLowerCase());
        }).toList();
    final m =
        matches
            .where(
              (v) =>
                  v.ownerId.toLowerCase().contains('lpf') ||
                  v.ownerId.toLowerCase().contains('hpf') ||
                  v.ownerId.toLowerCase().contains('filter') ||
                  fxIds.contains(v.ownerId.toLowerCase()),
            )
            .lastOrNull ??
        matches.lastOrNull;
    if (m?.numericValue == null) return null;
    final raw = m!.numericValue!;
    return (name == 'cutoff' && (m.unit ?? '').toLowerCase().contains('khz'))
        ? raw * 1000.0
        : raw;
  }

  ({double cutoffHz, double resNorm, double driveNorm, double reverbNorm})
  _resolveDrawerTrackSynthValues(String? selectedTrackStr) {
    final cutoffHz = (_findTrackNumericParam(selectedTrackStr, 'cutoff') ??
            widget.controller.activeTrackFilterCutoffHz)
        .clamp(20.0, 20000.0);
    final resNorm = (_findTrackNumericParam(selectedTrackStr, 'resonance') ??
            _findTrackNumericParam(selectedTrackStr, 'res') ??
            widget.controller.activeDeviceResonance)
        .clamp(0.0, 1.0);
    final driveNorm = (_findTrackNumericParam(selectedTrackStr, 'drive') ??
            widget.controller.activeDeviceDrive)
        .clamp(0.0, 1.0);
    final reverbNorm = (_findTrackNumericParam(selectedTrackStr, 'mix') ??
            _findTrackNumericParam(selectedTrackStr, 'reverb_mix') ??
            widget.controller.activeDeviceReverbMix)
        .clamp(0.0, 1.0);
    return (
      cutoffHz: cutoffHz,
      resNorm: resNorm,
      driveNorm: driveNorm,
      reverbNorm: reverbNorm,
    );
  }

  Widget _buildDrawerWaveSelectorStrip({
    required String? selectedTrackStr,
    required StudioThemeData studioTheme,
    required bool isLightMode,
  }) {
    final activeAmber =
        isLightMode ? const Color(0xFFB45309) : AppConstants.accentAmber;
    final activeWave =
        widget.controller.lens.inCodeValues
            .where(
              (v) =>
                  v.ownerId == selectedTrackStr &&
                  (v.paramName == 'waveform' || v.paramName == 'wave'),
            )
            .firstOrNull
            ?.rawText ??
        widget.controller.activeSynthWaveform;
    return SingleChildScrollView(
      scrollDirection: Axis.horizontal,
      child: Row(
        mainAxisSize: MainAxisSize.min,
        children: <Widget>[
          for (final tag in const <String>[
            '#saw',
            '#sine',
            '#square',
            '#triangle',
          ])
            Padding(
              padding: const EdgeInsets.only(left: 3),
              child: KeyedSubtree(
                key: switch (tag) {
                  '#square' => const Key('mobile_drawer_wave_#sqr'),
                  '#triangle' => const Key('mobile_drawer_wave_#tri'),
                  '#sine' => const Key('mobile_drawer_wave_#sin'),
                  _ => null,
                },
                child: InkWell(
                  key: Key('mobile_drawer_wave_$tag'),
                  onTap: _bindTapWithDoubleTap(
                    'drawer_wave_$tag',
                    onTap: () {
                      final waveLens =
                          widget.controller.lens.inCodeValues
                              .where(
                                (v) =>
                                    (v.ownerId == selectedTrackStr ||
                                        selectedTrackStr == null) &&
                                    (v.paramName == 'waveform' ||
                                        v.paramName == 'wave'),
                              )
                              .firstOrNull;
                      _refreshViewportState(() {
                        if (waveLens != null) {
                          widget.controller.selectInCodeTag(waveLens, tag);
                        } else {
                          widget.controller.cycleActiveSynthWaveform();
                        }
                      });
                    },
                    onDoubleTap:
                        () => _refreshViewportState(() {
                          widget.controller.setSynthWaveform(
                            '#saw',
                            instrumentId: selectedTrackStr,
                          );
                        }),
                  ),
                  borderRadius: BorderRadius.circular(5.0),
                  child: Container(
                    key: Key('mobile_drawer_wave_badge_$tag'),
                    height: 20.0,
                    padding: const EdgeInsets.symmetric(horizontal: 4.0),
                    decoration: BoxDecoration(
                      color:
                          activeWave.toLowerCase().contains(tag.substring(1))
                              ? activeAmber.withValues(
                                alpha: isLightMode ? 0.16 : 0.22,
                              )
                              : studioTheme.interactiveSurface,
                      borderRadius: BorderRadius.circular(5.0),
                      border:
                          activeWave.toLowerCase().contains(tag.substring(1))
                              ? Border.all(color: activeAmber, width: 0.8)
                              : null,
                    ),
                    child: Center(
                      widthFactor: 1.0,
                      child: Row(
                        mainAxisSize: MainAxisSize.min,
                        children: <Widget>[
                          TonaSvgIcon(
                            switch (tag) {
                              '#saw' => TonaIcon.waveSaw,
                              '#sine' => TonaIcon.waveSine,
                              '#square' => TonaIcon.waveSquare,
                              _ => TonaIcon.waveTriangle,
                            },
                            size: 10.5,
                            color:
                                activeWave.toLowerCase().contains(
                                      tag.substring(1),
                                    )
                                    ? activeAmber
                                    : studioTheme.secondaryText,
                          ),
                          const SizedBox(width: 2),
                          Text(
                            tag,
                            style: TextStyle(
                              fontFamily: AppConstants.monoFontFamily,
                              fontSize: 10.0,
                              height: 1.0,
                              fontWeight: FontWeight.w700,
                              fontFeatures: const <FontFeature>[
                                FontFeature.tabularFigures(),
                              ],
                              color:
                                  activeWave.toLowerCase().contains(
                                        tag.substring(1),
                                      )
                                      ? activeAmber
                                      : studioTheme.secondaryText,
                            ),
                          ),
                        ],
                      ),
                    ),
                  ),
                ),
              ),
            ),
        ],
      ),
    );
  }

  Widget _buildDrawerBodeCurve({
    required String? selectedTrackStr,
    required StudioThemeData studioTheme,
    required bool isLightMode,
  }) => LayoutBuilder(
    builder: (BuildContext context, BoxConstraints box) {
      return GestureDetector(
        key: const Key('mobile_device_rack_bode_curve'),
        behavior: HitTestBehavior.opaque,
        onDoubleTap: () {
          _bodeCurveLiveNotifier.value = (1000.0, 0.30);
          widget.controller.setFilterCutoff(1000.0, trackId: selectedTrackStr);
          widget.controller.setFilterResonance(0.30, trackId: selectedTrackStr);
        },
        onPanUpdate: (DragUpdateDetails d) {
          final (curHz, curRes) = _bodeCurveLiveNotifier.value;
          final nextNormX = (((math.log(curHz / 20.0) / math.log(1000.0)) +
                  d.delta.dx / math.max(1.0, box.maxWidth)))
              .clamp(0.0, 1.0);
          final nextHz = (20.0 * math.pow(1000.0, nextNormX)).clamp(
            20.0,
            20000.0,
          );
          final nextRes = (curRes - d.delta.dy / 76.0).clamp(0.0, 1.0);
          _bodeCurveLiveNotifier.value = (nextHz, nextRes);
          widget.controller.updateActiveTrackFilterCutoffHzLive(
            nextHz,
            trackId: selectedTrackStr,
          );
          widget.controller.updateActiveDeviceResonanceLive(
            nextRes,
            trackId: selectedTrackStr,
          );
        },
        onPanEnd: (_) {
          final (hz, res) = _bodeCurveLiveNotifier.value;
          widget.controller.updateActiveTrackFilterCutoffHz(
            hz,
            trackId: selectedTrackStr,
          );
          widget.controller.updateActiveDeviceResonance(
            res,
            trackId: selectedTrackStr,
          );
        },
        onPanCancel: () {
          final (hz, res) = _bodeCurveLiveNotifier.value;
          widget.controller.updateActiveTrackFilterCutoffHz(
            hz,
            trackId: selectedTrackStr,
          );
          widget.controller.updateActiveDeviceResonance(
            res,
            trackId: selectedTrackStr,
          );
        },
        child: RepaintBoundary(
          child: ValueListenableBuilder<(double, double)>(
            valueListenable: _bodeCurveLiveNotifier,
            builder:
                (BuildContext context, (double, double) pair, _) => Container(
                  key: const Key('mobile_device_rack_bode_card'),
                  height: 76.0,
                  clipBehavior: Clip.antiAlias,
                  decoration: BoxDecoration(
                    color:
                        isLightMode
                            ? studioTheme.card
                            : const Color(0xFF070A10),
                    borderRadius: BorderRadius.circular(5.0),
                    border: Border.all(
                      color:
                          isLightMode
                              ? studioTheme.divider
                              : const Color(0xFF263248),
                      width: 0.8,
                    ),
                  ),
                  child: CustomPaint(
                    painter: MobileFilterBodeCurvePainter(
                      cutoffHz: pair.$1,
                      resonance: pair.$2,
                      isLightMode: isLightMode,
                    ),
                    child: const SizedBox.expand(),
                  ),
                ),
          ),
        ),
      );
    },
  );

  Widget _buildDrawerReverbMixKnob({
    required String? selectedTrackStr,
    required double reverbNorm,
    required StudioThemeData studioTheme,
  }) {
    final reverbBinding = _resolveRotaryKnobTrackBinding(
      widget.controller,
      trackId: selectedTrackStr,
      parameterId: 'mix',
    );
    return TonaRotaryKnob(
      key: const Key('mobile_drawer_reverb_knob'),
      paramId: reverbBinding.paramId,
      peerGhostValue: reverbBinding.peerGhostValue,
      peerGhostColor: reverbBinding.peerGhostColor,
      peerGhostName: reverbBinding.peerGhostName,
      label: 'Mix',
      normalizedValue: reverbNorm,
      formattedValue: '${(reverbNorm * 100).round()}%',
      formatDragValue: (double v) => '${(v * 100).round()}%',
      accentColor:
          (reverbNorm * 100).round() == 0
              ? studioTheme.secondaryText
              : AppConstants.accentLavender,
      size: 38.0,
      onResetToDefault:
          () => widget.controller.setReverbMix(0.20, trackId: selectedTrackStr),
      onChanged:
          (double v) => widget.controller.updateActiveDeviceReverbMixLive(
            v,
            trackId: selectedTrackStr,
          ),
      onChangeEnd:
          (double v) => widget.controller.updateActiveDeviceReverbMix(
            v,
            trackId: selectedTrackStr,
          ),
    );
  }

  Widget _buildDrawerSynthKnobsRow({
    required String? selectedTrackStr,
    required double cutoffHz,
    required double resNorm,
    required double driveNorm,
    required double reverbNorm,
    required StudioThemeData studioTheme,
    required bool includeReverbMix,
  }) {
    final cutoffBinding = _resolveRotaryKnobTrackBinding(
      widget.controller,
      trackId: selectedTrackStr,
      parameterId: 'cutoff',
    );
    final resBinding = _resolveRotaryKnobTrackBinding(
      widget.controller,
      trackId: selectedTrackStr,
      parameterId: 'res',
    );
    final driveBinding = _resolveRotaryKnobTrackBinding(
      widget.controller,
      trackId: selectedTrackStr,
      parameterId: 'drive',
    );
    return Row(
      mainAxisAlignment: MainAxisAlignment.spaceEvenly,
      children: <Widget>[
        Flexible(
          child: TonaRotaryKnob(
            key: const Key('mobile_drawer_cutoff_knob'),
            paramId: cutoffBinding.paramId,
            peerGhostValue: cutoffBinding.peerGhostValue,
            peerGhostColor: cutoffBinding.peerGhostColor,
            peerGhostName: cutoffBinding.peerGhostName,
            label: 'Cutoff',
            normalizedValue: (math.log(cutoffHz.clamp(20.0, 20000.0) / 20.0) /
                    math.log(1000.0))
                .clamp(0.0, 1.0),
            formattedValue: MobilePadPerformanceView.formatCutoffReadout(
              cutoffHz,
            ),
            formatDragValue:
                (double v) => MobilePadPerformanceView.formatCutoffReadout(
                  (20.0 * math.pow(1000.0, v.clamp(0.0, 1.0))).toDouble(),
                ),
            accentColor: AppConstants.accentCyan,
            size: 38.0,
            onResetToDefault: () {
              _bodeCurveLiveNotifier.value = (
                1000.0,
                _bodeCurveLiveNotifier.value.$2,
              );
              widget.controller.setFilterCutoff(
                1000.0,
                trackId: selectedTrackStr,
              );
            },
            onChanged: (double v) {
              final nextHz =
                  (20.0 * math.pow(1000.0, v.clamp(0.0, 1.0))).toDouble();
              _bodeCurveLiveNotifier.value = (
                nextHz,
                _bodeCurveLiveNotifier.value.$2,
              );
              widget.controller.updateActiveTrackFilterCutoffHzLive(
                nextHz,
                trackId: selectedTrackStr,
              );
            },
            onChangeEnd:
                (double v) => widget.controller.updateActiveTrackFilterCutoffHz(
                  (20.0 * math.pow(1000.0, v.clamp(0.0, 1.0))).toDouble(),
                  trackId: selectedTrackStr,
                ),
          ),
        ),
        Flexible(
          child: TonaRotaryKnob(
            key: const Key('mobile_drawer_resonance_knob'),
            paramId: resBinding.paramId,
            peerGhostValue: resBinding.peerGhostValue,
            peerGhostColor: resBinding.peerGhostColor,
            peerGhostName: resBinding.peerGhostName,
            label: 'Res',
            normalizedValue: resNorm,
            formattedValue: resNorm.toStringAsFixed(2),
            formatDragValue: (double v) => v.toStringAsFixed(2),
            accentColor: AppConstants.accentAmber,
            size: 38.0,
            onResetToDefault: () {
              _bodeCurveLiveNotifier.value = (
                _bodeCurveLiveNotifier.value.$1,
                0.30,
              );
              widget.controller.setFilterResonance(
                0.30,
                trackId: selectedTrackStr,
              );
            },
            onChanged: (double v) {
              _bodeCurveLiveNotifier.value = (
                _bodeCurveLiveNotifier.value.$1,
                v,
              );
              widget.controller.updateActiveDeviceResonanceLive(
                v,
                trackId: selectedTrackStr,
              );
            },
            onChangeEnd:
                (double v) => widget.controller.updateActiveDeviceResonance(
                  v,
                  trackId: selectedTrackStr,
                ),
          ),
        ),
        Flexible(
          child: TonaRotaryKnob(
            key: const Key('mobile_drawer_drive_knob'),
            paramId: driveBinding.paramId,
            peerGhostValue: driveBinding.peerGhostValue,
            peerGhostColor: driveBinding.peerGhostColor,
            peerGhostName: driveBinding.peerGhostName,
            label: 'Drive',
            normalizedValue: driveNorm,
            formattedValue: '${(driveNorm * 100).round()}%',
            formatDragValue: (double v) => '${(v * 100).round()}%',
            accentColor:
                (driveNorm * 100).round() == 0
                    ? studioTheme.secondaryText
                    : AppConstants.accentRose,
            size: 38.0,
            onResetToDefault:
                () => widget.controller.setSynthDrive(
                  0.0,
                  trackId: selectedTrackStr,
                ),
            onChanged:
                (double v) => widget.controller.updateActiveDeviceDriveLive(
                  v,
                  trackId: selectedTrackStr,
                ),
            onChangeEnd:
                (double v) => widget.controller.updateActiveDeviceDrive(
                  v,
                  trackId: selectedTrackStr,
                ),
          ),
        ),
        if (includeReverbMix)
          Flexible(
            child: _buildDrawerReverbMixKnob(
              selectedTrackStr: selectedTrackStr,
              reverbNorm: reverbNorm,
              studioTheme: studioTheme,
            ),
          ),
      ],
    );
  }

  Widget _buildHardwareSynthRackCard(
    TrackId trackId,
    String? selectedTrackStr,
  ) {
    final strips = widget.controller.arrangementTrackStrips;
    final activeStrip =
        strips.where((s) => s.trackId == selectedTrackStr).firstOrNull ??
        strips.firstOrNull;
    final trackColor = activeStrip?.color ?? AppConstants.accentCyan;
    final vals = _resolveDrawerTrackSynthValues(selectedTrackStr);
    _bodeCurveLiveNotifier.value = (vals.cutoffHz, vals.resNorm);

    final studioTheme = _resolveMobileViewportTheme(context, widget.controller);
    final isLightMode =
        studioTheme.mode == StudioThemeMode.abletonLight ||
        studioTheme.background.computeLuminance() > 0.45;
    final effectiveTrackColor =
        (isLightMode && trackColor.computeLuminance() > 0.22)
            ? Color.lerp(trackColor, const Color(0xFF0F172A), 0.58)!
            : trackColor;
    final activeInst =
        widget.controller.lens.instruments
            .where((i) => i.instrumentId == selectedTrackStr)
            .firstOrNull ??
        widget.controller.lens.instruments.firstOrNull;
    final firstChainDeviceType =
        widget.controller.store.devicesSlice?.trackDevices
            .where((t) => t.trackId == trackId)
            .firstOrNull
            ?.devices
            .firstOrNull
            ?.deviceType;
    final synthCardTitle =
        (firstChainDeviceType != null && firstChainDeviceType.isNotEmpty)
            ? firstChainDeviceType
            : (activeInst?.moduleType.isNotEmpty == true
                ? activeInst!.moduleType
                : 'PolySynth');
    return Container(
      key: const Key('mobile_hardware_synth_rack_card'),
      padding: const EdgeInsets.all(10),
      decoration: _transparentBadgeDecoration(),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: <Widget>[
          Row(
            children: <Widget>[
              GestureDetector(
                behavior: HitTestBehavior.opaque,
                onDoubleTap: () {
                  _bodeCurveLiveNotifier.value = (1000.0, 0.30);
                  widget.controller.resetMobileSynthParameters(
                    trackId: selectedTrackStr,
                  );
                },
                child: Container(
                  key: const Key('mobile_hardware_synth_title_badge'),
                  height: 22.0,
                  padding: const EdgeInsets.symmetric(horizontal: 6.0),
                  decoration: _transparentBadgeDecoration(),
                  child: Center(
                    widthFactor: 1.0,
                    child: Row(
                      mainAxisSize: MainAxisSize.min,
                      children: <Widget>[
                        Container(
                          key: const Key('mobile_hardware_synth_accent_bar'),
                          width: 6.0,
                          height: 12.0,
                          decoration: BoxDecoration(
                            color: effectiveTrackColor.withValues(alpha: 0.65),
                            borderRadius: BorderRadius.circular(2.0),
                          ),
                        ),
                        const SizedBox(width: 5),
                        Text(
                          synthCardTitle,
                          style: TextStyle(
                            fontFamily: AppConstants.monoFontFamily,
                            fontSize: 10.5,
                            height: 1.0,
                            fontWeight: FontWeight.w700,
                            fontFeatures: const <FontFeature>[
                              FontFeature.tabularFigures(),
                            ],
                            color: studioTheme.primaryText,
                          ),
                        ),
                      ],
                    ),
                  ),
                ),
              ),
              const SizedBox(width: 4),
              Expanded(
                child: Align(
                  alignment: Alignment.centerRight,
                  child: _buildDrawerWaveSelectorStrip(
                    selectedTrackStr: selectedTrackStr,
                    studioTheme: studioTheme,
                    isLightMode: isLightMode,
                  ),
                ),
              ),
            ],
          ),
          const SizedBox(height: 8),
          _buildDrawerBodeCurve(
            selectedTrackStr: selectedTrackStr,
            studioTheme: studioTheme,
            isLightMode: isLightMode,
          ),
          const SizedBox(height: 8),
          _buildDrawerSynthKnobsRow(
            selectedTrackStr: selectedTrackStr,
            cutoffHz: vals.cutoffHz,
            resNorm: vals.resNorm,
            driveNorm: vals.driveNorm,
            reverbNorm: vals.reverbNorm,
            studioTheme: studioTheme,
            includeReverbMix: true,
          ),
        ],
      ),
    );
  }
}
