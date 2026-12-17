part of 'device_card_visualizers.dart';

extension _DeviceCardMiniVisualizerBuildersExt
    on _DeviceCardMiniVisualizerState {
  Widget _buildTapeReelVisualizer() {
    final driveP =
        _findParam(const <String>[
          'drive',
          'sat',
          'warmth',
          'speed',
          'mix',
          'feedback',
        ]) ??
        device.params.firstOrNull;
    final flutterP =
        _findParam(const <String>[
          'flutter',
          'wow',
          'depth',
          'age',
          'rate',
          'length',
        ]) ??
        device.params.elementAtOrNull(1);
    return _buildVizShell(
      kind: 'tape_reel',
      xParam: driveP,
      yParam: flutterP,
      builder:
          (BuildContext context) => CustomPaint(
            painter: TonaRackReelVisualizerPainter(
              phaseRadians: computeTonaReelPhaseRadians(
                beat: _effectiveBeat(),
                isPlaying: controller.isPlaying,
                isFrozen: isFrozen,
                speedMultiplier: (controller.bpm / 120.0).clamp(0.4, 2.5),
                wowDepth: _norm(flutterP, 0.25),
                flutterDepth: _norm(flutterP, 0.30),
              ),
              scrubPhaseOffset: _reelScrubPhaseRad,
              isScrubbing: _dragValues.isNotEmpty || _reelScrubPhaseRad != 0.0,
              driveNorm: _norm(driveP, 0.45),
              flutterNorm: _norm(flutterP, 0.35),
              accentColor: _readableAccent(context),
              isFrozen: isFrozen,
              isLightMode: _isLight(context),
            ),
            child: const SizedBox.expand(),
          ),
    );
  }

  Widget _buildCombSpringVisualizer() {
    final freqParam =
        _findParam(const <String>['freq', 'cutoff', 'vowel', 'rate']) ??
        device.params.firstOrNull;
    final fbParam =
        _findParam(const <String>['feedback', 'res', 'depth', 'mix']) ??
        device.params.elementAtOrNull(1);
    return _buildVizShell(
      kind: 'spring',
      xParam: freqParam,
      yParam: fbParam,
      builder:
          (BuildContext context) => CustomPaint(
            painter: CombSpringResonatorPainter(
              freqNorm: _norm(freqParam, 0.48),
              feedbackNorm: _norm(fbParam, 0.56),
              phaseRad: _phaseForBeat(_effectiveBeat()),
              accentColor: _readableAccent(context),
              isFrozen: isFrozen,
              isLightMode: _isLight(context),
            ),
            child: const SizedBox.expand(),
          ),
    );
  }

  Widget _buildChorusModulationVisualizer() {
    final rateParam =
        _findParam(const <String>['rate', 'speed', 'freq', 'div']) ??
        device.params.firstOrNull;
    final depthParam =
        _findParam(const <String>['depth', 'feedback', 'amount']) ??
        device.params.elementAtOrNull(1);
    final mixParam =
        _findParam(const <String>['mix', 'wet', 'width', 'spread']) ??
        device.params.elementAtOrNull(2);
    return _buildVizShell(
      kind: 'modulation',
      xParam: rateParam,
      yParam: depthParam ?? mixParam,
      builder:
          (BuildContext context) => CustomPaint(
            painter: StereoChorusModulationPainter(
              rateNorm: _norm(rateParam, 0.42),
              depthNorm: _norm(depthParam, 0.56),
              mixNorm: _norm(mixParam, 0.50),
              phaseRad: _phaseForBeat(_effectiveBeat()),
              accentColor: _readableAccent(context),
              isFrozen: isFrozen,
              isLightMode: _isLight(context),
            ),
            child: const SizedBox.expand(),
          ),
    );
  }

  Widget _buildGravityBounceVisualizer() {
    final pitchParam =
        _findParam(const <String>['pitch', 'freq', 'tone', 'tune']) ??
        device.params.firstOrNull;
    final decayParam =
        _findParam(const <String>['decay', 'punch', 'sustain', 'gain']) ??
        device.params.elementAtOrNull(1);
    return _buildVizShell(
      kind: 'bounce',
      xParam: pitchParam,
      yParam: decayParam,
      builder:
          (BuildContext context) => CustomPaint(
            painter: GravityBounceExciterPainter(
              pitchNorm: _norm(pitchParam, 0.42),
              decayNorm: _norm(decayParam, 0.58),
              phaseRad: _phaseForBeat(_effectiveBeat()),
              accentColor: _readableAccent(context),
              isFrozen: isFrozen,
              isLightMode: _isLight(context),
            ),
            child: const SizedBox.expand(),
          ),
    );
  }

  Widget _buildPolygonArpVisualizer() {
    final stepsParam =
        _findParam(const <String>['steps', 'pulses', 'rate', 'voices']) ??
        device.params.firstOrNull;
    final spreadParam =
        _findParam(const <String>['spread', 'octave', 'gate', 'mix']) ??
        device.params.elementAtOrNull(1);
    return _buildVizShell(
      kind: 'polygon_arp',
      xParam: stepsParam,
      yParam: spreadParam,
      builder:
          (BuildContext context) => CustomPaint(
            painter: PolygonKeyboardArpPainter(
              stepsNorm: _norm(stepsParam, 0.50),
              spreadNorm: _norm(spreadParam, 0.50),
              phaseRad: _phaseForBeat(_effectiveBeat()),
              accentColor: _readableAccent(context),
              isFrozen: isFrozen,
              isLightMode: _isLight(context),
            ),
            child: const SizedBox.expand(),
          ),
    );
  }

  Widget _buildVectorscopeVisualizer() {
    final widthParam =
        _findParam(const <String>['width', 'stereo', 'spread', 'rate']) ??
        device.params.firstOrNull;
    final panParam =
        _findParam(const <String>['pan', 'balance', 'depth']) ??
        device.params.elementAtOrNull(1);
    return _buildVizShell(
      kind: 'vectorscope',
      xParam: widthParam,
      yParam: panParam,
      builder: (BuildContext context) {
        final tele = controller.telemetryNotifier.value;
        final lSamples =
            tele.scopeSamplesL.isNotEmpty
                ? tele.scopeSamplesL
                : (tele.scopeSamples.isNotEmpty
                    ? tele.scopeSamples
                    : (controller.telemetry.scopeSamplesL.isNotEmpty
                        ? controller.telemetry.scopeSamplesL
                        : controller.telemetry.scopeSamples));
        final rSamples =
            tele.scopeSamplesR.isNotEmpty
                ? tele.scopeSamplesR
                : (tele.scopeSamples.isNotEmpty
                    ? tele.scopeSamples
                    : (controller.telemetry.scopeSamplesR.isNotEmpty
                        ? controller.telemetry.scopeSamplesR
                        : controller.telemetry.scopeSamples));
        return CustomPaint(
          painter: StereoVectorscopePainter(
            scopeSamplesL: lSamples,
            scopeSamplesR: rSamples,
            phaseCorrelation: tele.phaseCorrelation,
            primaryNorm: _norm(widthParam, 0.5),
            secondaryNorm: _norm(panParam, 0.5),
            accentColor: _readableAccent(context),
            isLightMode: _isLight(context),
          ),
          child: const SizedBox.expand(),
        );
      },
    );
  }

  Widget _buildSamplerVisualizer() {
    final chop =
        controller.sampleChops.firstWhereOrNull(
          (c) => c.instrumentId == trackName,
        ) ??
        controller.activeSampleChop ??
        controller.sampleChops.firstOrNull;
    final samplePath = chop?.samplePath ?? 'amen_break_168bpm.wav';
    final controllerPeaks = controller.getWaveformPeaksForSample(
      samplePath,
      bucketCount: 48,
    );
    final peaks =
        (controllerPeaks.isEmpty &&
                chop != null &&
                chop.waveformPeaks.isNotEmpty)
            ? chop.waveformPeaks
            : controllerPeaks;
    final startParam = _findParam(const <String>['start', 'offset']);
    final endParam = _findParam(const <String>['end', 'length']);
    final slicesParam = _findParam(const <String>[
      'slices',
      'slice_count',
      'chops',
    ]);
    return _buildVizShell(
      kind: 'sampler',
      xParam: startParam ?? device.params.firstOrNull,
      yParam: endParam ?? device.params.elementAtOrNull(1),
      onTap: () {
        if (chop != null) {
          controller.detailEditor.selectSampleChop(chop.sampleIndex);
          controller.auditionSampleChopSlice(chop, 0);
        }
      },
      builder: (BuildContext context) {
        final isLightMode = _isLight(context);
        final sliceBadgeColor =
            (isLightMode && accentColor.computeLuminance() > 0.22)
                ? Color.lerp(accentColor, const Color(0xFF0F172A), 0.58)!
                : accentColor;
        final startNorm =
            startParam != null
                ? resolveParamValue(startParam).clamp(0.0, 0.95)
                : (chop?.startRatio ?? 0.0);
        final endNorm =
            endParam != null
                ? resolveParamValue(endParam).clamp(startNorm + 0.05, 1.0)
                : (chop?.endRatio ?? 1.0);
        final sliceCount =
            slicesParam != null
                ? resolveParamValue(slicesParam).round().clamp(1, 64)
                : (chop?.sliceCount ?? 8);
        final beat = _effectiveBeat();
        final activeSlice =
            (controller.isPlaying || beat > 0.0)
                ? ((beat * 4.0).floor() % math.max(1, sliceCount)).toInt()
                : -1;
        return Stack(
          children: <Widget>[
            CustomPaint(
              painter: SamplerMiniWaveformPainter(
                peaks: peaks,
                startNorm: startNorm,
                endNorm: endNorm,
                sliceCount: sliceCount,
                activeSlice: activeSlice,
                accentColor: sliceBadgeColor,
                isLightMode: isLightMode,
              ),
              child: const SizedBox.expand(),
            ),
            Positioned(
              right: 2.0,
              top: 2.0,
              child: GestureDetector(
                behavior: HitTestBehavior.opaque,
                onDoubleTap: () {
                  if (slicesParam != null) _resetPair(slicesParam, null);
                  if (startParam != null || endParam != null) {
                    _resetPair(startParam, endParam);
                  }
                },
                child: Container(
                  key: Key(
                    'device_visualizer_sampler_slices_badge_${device.id.value}',
                  ),
                  height: 16.0,
                  padding: const EdgeInsets.symmetric(horizontal: 4.0),
                  decoration: BoxDecoration(
                    color: Colors.transparent,
                    borderRadius: BorderRadius.circular(5.0),
                    border: Border.all(color: Colors.transparent, width: 0.8),
                  ),
                  child: Center(
                    widthFactor: 1.0,
                    child: Text(
                      '${sliceCount}S',
                      style: TextStyle(
                        fontSize: 10.0,
                        height: 1.0,
                        fontWeight: FontWeight.w700,
                        fontFamily: AppConstants.monoFontFamily,
                        color: sliceBadgeColor,
                        fontFeatures: const <FontFeature>[
                          FontFeature.tabularFigures(),
                        ],
                      ),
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

  DeviceCardParam? _findExactEqParam(List<String> names) {
    for (final n in names) {
      final exact = device.params.firstWhereOrNull(
        (p) => p.name.toLowerCase() == n,
      );
      if (exact != null) return exact;
    }
    return _findParam(names);
  }

  List<
    ({
      String key,
      String qWire,
      String shapeWire,
      EqBandShape defaultShape,
      DeviceCardParam? freq,
      DeviceCardParam? gain,
      DeviceCardParam? q,
      DeviceCardParam? shapeP,
      double fHz,
      double gDb,
      double qVal,
      EqBandShape shape,
    })
  >
  _resolveEqBandSpecs() {
    final trackEq = controller.lens.eqLenses.firstWhereOrNull(
      (e) => e.trackId.toLowerCase() == trackName.toLowerCase(),
    );
    const defs = <
      ({
        String key,
        String qWire,
        String shapeWire,
        EqBandShape defShape,
        double defF,
        double defQ,
        List<String> fNames,
        List<String> gNames,
        List<String> qNames,
        List<String> sNames,
      })
    >[
      (
        key: 'low',
        qWire: 'low_q',
        shapeWire: 'low_shape',
        defShape: EqBandShape.lowShelf,
        defF: 100.0,
        defQ: 0.707,
        fNames: <String>['low_freq'],
        gNames: <String>['low_gain', 'low'],
        qNames: <String>['low_q'],
        sNames: <String>['low_shape'],
      ),
      (
        key: 'mid1',
        qWire: 'peak1_q',
        shapeWire: 'peak1_shape',
        defShape: EqBandShape.bell,
        defF: 500.0,
        defQ: 1.0,
        fNames: <String>['peak1_freq', 'mid1_freq', 'mid_freq'],
        gNames: <String>['peak1_gain', 'mid1_gain', 'mid_gain', 'mid'],
        qNames: <String>['peak1_q', 'mid1_q', 'mid_q'],
        sNames: <String>['peak1_shape'],
      ),
      (
        key: 'mid2',
        qWire: 'peak2_q',
        shapeWire: 'peak2_shape',
        defShape: EqBandShape.bell,
        defF: 2500.0,
        defQ: 1.0,
        fNames: <String>['peak2_freq', 'mid2_freq'],
        gNames: <String>['peak2_gain', 'mid2_gain'],
        qNames: <String>['peak2_q', 'mid2_q'],
        sNames: <String>['peak2_shape'],
      ),
      (
        key: 'high',
        qWire: 'high_q',
        shapeWire: 'high_shape',
        defShape: EqBandShape.highShelf,
        defF: 8000.0,
        defQ: 0.707,
        fNames: <String>['high_freq'],
        gNames: <String>['high_gain', 'high'],
        qNames: <String>['high_q'],
        sNames: <String>['high_shape'],
      ),
    ];
    return <
      ({
        String key,
        String qWire,
        String shapeWire,
        EqBandShape defaultShape,
        DeviceCardParam? freq,
        DeviceCardParam? gain,
        DeviceCardParam? q,
        DeviceCardParam? shapeP,
        double fHz,
        double gDb,
        double qVal,
        EqBandShape shape,
      })
    >[
      for (int i = 0; i < defs.length; i++)
        (() {
          final d = defs[i],
              lb =
                  (trackEq != null && i < trackEq.bands.length)
                      ? trackEq.bands[i]
                      : null;
          final fP = _findExactEqParam(d.fNames),
              gP = _findExactEqParam(d.gNames),
              qP = _findExactEqParam(d.qNames),
              sP = _findExactEqParam(d.sNames);
          final qDragKey = qP?.id.value ?? (-100 - i);
          final fHz =
              (fP != null && _dragValues.containsKey(fP.id.value))
                  ? _dragValues[fP.id.value]!
                  : ((lb != null && lb.freqSpan != null)
                      ? lb.freqHz
                      : (fP != null
                          ? resolveParamValue(fP)
                          : (lb?.freqHz ?? d.defF)));
          final gDb =
              (gP != null && _dragValues.containsKey(gP.id.value))
                  ? _dragValues[gP.id.value]!
                  : ((lb != null && lb.gainSpan != null)
                      ? lb.gainDb
                      : (gP != null
                          ? resolveParamValue(gP)
                          : (lb?.gainDb ?? 0.0)));
          final qVal =
              _dragValues[qDragKey] ??
              ((lb != null && lb.qSpan != null)
                  ? lb.q
                  : (qP != null ? resolveParamValue(qP) : (lb?.q ?? d.defQ)));
          final shape =
              (lb != null &&
                      (lb.shapeSpan != null || (trackEq?.exists ?? false)))
                  ? EqBandShape.fromWireTag(lb.shape, fallback: d.defShape)
                  : (sP != null
                      ? EqBandShape.values[resolveParamValue(
                        sP,
                      ).round().clamp(0, EqBandShape.values.length - 1)]
                      : d.defShape);
          return (
            key: d.key,
            qWire: d.qWire,
            shapeWire: d.shapeWire,
            defaultShape: d.defShape,
            freq: fP,
            gain: gP,
            q: qP,
            shapeP: sP,
            fHz: fHz,
            gDb: gDb,
            qVal: qVal,
            shape: shape,
          );
        })(),
    ];
  }

  void _adjustEqBandQ(
    int bandIdx,
    double delta,
    List<
      ({
        String key,
        String qWire,
        String shapeWire,
        EqBandShape defaultShape,
        DeviceCardParam? freq,
        DeviceCardParam? gain,
        DeviceCardParam? q,
        DeviceCardParam? shapeP,
        double fHz,
        double gDb,
        double qVal,
        EqBandShape shape,
      })
    >
    specs, {
    required bool commit,
  }) {
    if (specs.isEmpty) return;
    final i = bandIdx.clamp(0, specs.length - 1),
        b = specs[i],
        qParam = b.q,
        qDragKey = qParam?.id.value ?? (-100 - i);
    final nextQ = (b.qVal + delta).clamp(
      qParam?.min ?? 0.1,
      qParam?.max ?? 10.0,
    );
    _updateVizState(() => _dragValues[qDragKey] = nextQ);
    controller.setLiveNodeParameter(_liveTargetNode, b.qWire, nextQ);
    if (qParam != null) {
      controller.recordLiveAutomationSample(
        _canonicalTargetForParam(qParam),
        nextQ,
      );
    }
    if (commit) {
      _updateVizState(() => _dragValues.remove(qDragKey));
      if (qParam != null) {
        controller.releaseLiveAutomationTouch(
          _canonicalTargetForParam(qParam),
          fallbackBaselineValue: qParam.defaultValue,
        );
      }
      controller.updateTrackEqBand(
        trackId: _effectiveTrackIdent,
        band: b.key,
        q: nextQ,
      );
    }
  }

  void _cycleEqBandShape(
    int bandIdx,
    List<
      ({
        String key,
        String qWire,
        String shapeWire,
        EqBandShape defaultShape,
        DeviceCardParam? freq,
        DeviceCardParam? gain,
        DeviceCardParam? q,
        DeviceCardParam? shapeP,
        double fHz,
        double gDb,
        double qVal,
        EqBandShape shape,
      })
    >
    specs,
  ) {
    if (specs.isEmpty) return;
    final b = specs[bandIdx.clamp(0, specs.length - 1)], next = b.shape.next;
    controller.setLiveNodeParameter(
      _liveTargetNode,
      b.shapeWire,
      next.index.toDouble(),
    );
    controller.updateTrackEqBand(
      trackId: _effectiveTrackIdent,
      band: b.key,
      shape: next.wireSlug,
    );
  }

  Widget _buildEqVisualizer() {
    final w = _visualizerWidth;
    return Listener(
      onPointerDown:
          (PointerDownEvent e) => _eqPointerDownLocal = e.localPosition,
      onPointerSignal: (PointerSignalEvent event) {
        if (event is PointerScrollEvent) {
          if (event.scrollDelta.dy.abs() < 0.1 ||
              event.scrollDelta.dx.abs() >= event.scrollDelta.dy.abs()) {
            return;
          }
          final specs = _resolveEqBandSpecs();
          final focusIdx = (_activeEqBandIdx ?? 1).clamp(0, specs.length - 1);
          _adjustEqBandQ(
            focusIdx,
            -event.scrollDelta.dy * 0.015,
            specs,
            commit: true,
          );
        }
      },
      child: TonaZeroLatencyTap(
        gestureKey: Key('device_visualizer_eq_${device.id.value}'),
        behavior: HitTestBehavior.opaque,
        onDoubleTap: () {
          final specs = _resolveEqBandSpecs();
          _updateVizState(_dragValues.clear);
          for (final b in specs) {
            _resetPair(b.freq, b.gain);
            final defQ = (b.key == 'low' || b.key == 'high') ? 0.707 : 1.0;
            controller.setLiveNodeParameter(_liveTargetNode, b.qWire, defQ);
            controller.setLiveNodeParameter(
              _liveTargetNode,
              b.shapeWire,
              b.defaultShape.index.toDouble(),
            );
            controller.updateTrackEqBand(
              trackId: _effectiveTrackIdent,
              band: b.key,
              q: defQ,
              shape: b.defaultShape.wireSlug,
            );
          }
        },
        onSecondaryTap: () {
          final specs = _resolveEqBandSpecs();
          _cycleEqBandShape(
            (_activeEqBandIdx ?? 1).clamp(0, specs.length - 1),
            specs,
          );
        },
        onPanStart: (DragStartDetails d) {
          final specs = _resolveEqBandSpecs(),
              hitPos = _eqPointerDownLocal ?? d.localPosition;
          int bestIdx = math.min(1, specs.length - 1);
          double bestDist = double.infinity;
          for (int i = 0; i < specs.length; i++) {
            final b = specs[i];
            final nx = (math.log(b.fHz.clamp(20.0, 20000.0) / 20.0) /
                    math.log(1000.0))
                .clamp(0.0, 1.0);
            final ny = (0.5 - (b.gDb / 36.0)).clamp(0.05, 0.95);
            final dist = (Offset(nx * w, ny * 44.0) - hitPos).distance;
            if (dist < bestDist) {
              bestDist = dist;
              bestIdx = i;
            }
          }
          _updateVizState(() => _activeEqBandIdx = bestIdx);
        },
        onPanUpdate: (DragUpdateDetails d) {
          final specs = _resolveEqBandSpecs(),
              i = (_activeEqBandIdx ?? 1).clamp(0, specs.length - 1);
          if (HardwareKeyboard.instance.isShiftPressed) {
            _adjustEqBandQ(i, -d.delta.dy * 0.08, specs, commit: false);
            return;
          }
          _scrubPair(d, w, 44.0, specs[i].freq, specs[i].gain, logX: true);
        },
        onPanEnd: (_) {
          final specs = _resolveEqBandSpecs(),
              i = (_activeEqBandIdx ?? 1).clamp(0, specs.length - 1),
              b = specs[i];
          final qDragKey = b.q?.id.value ?? (-100 - i);
          if (_dragValues.containsKey(qDragKey)) {
            final committedQ = _dragValues.remove(qDragKey);
            if (committedQ != null) {
              if (b.q != null) {
                controller.releaseLiveAutomationTouch(
                  _canonicalTargetForParam(b.q!),
                  fallbackBaselineValue: b.q!.defaultValue,
                );
              }
              controller.updateTrackEqBand(
                trackId: _effectiveTrackIdent,
                band: b.key,
                q: committedQ,
              );
            }
          }
          _activeEqBandIdx = null;
          _commitScrubPair(b.freq, b.gain);
        },
        onPanCancel:
            () => _updateVizState(() {
              _activeEqBandIdx = null;
              _dragValues.clear();
            }),
        child: Builder(
          builder:
              (BuildContext outerCtx) => ListenableBuilder(
                listenable: _vizListenable(outerCtx),
                builder: (BuildContext context, _) {
                  final specs = _resolveEqBandSpecs();
                  final focusIdx = (_activeEqBandIdx ?? 1).clamp(
                    0,
                    specs.length - 1,
                  );
                  final selectedTrack =
                      controller.selectedInstrumentId ??
                      controller.selectedArrangementTrackId;
                  final spectrum64 = resolveScopedTrackEqSpectrumBins(
                    trackName: trackName,
                    selectedTrackId: selectedTrack,
                    live: controller.telemetryNotifier.value,
                    fallback: controller.telemetry,
                  );
                  final liveBands = <EqBandLens>[
                    for (final b in specs)
                      EqBandLens(
                        band: b.key,
                        freqHz: b.fHz,
                        gainDb: b.gDb,
                        q: b.qVal,
                        shape: b.shape.wireSlug,
                      ),
                  ];
                  final liveShapes = <EqBandShape>[
                    for (final b in specs) b.shape,
                  ];
                  final focusSpec = specs[focusIdx],
                      readable = _readableAccent(context);
                  return Container(
                    width: w,
                    margin: const EdgeInsets.symmetric(vertical: 2.0),
                    decoration: _buildVisualizerBoxDecoration(context),
                    child: Stack(
                      children: <Widget>[
                        CustomPaint(
                          painter: ParametricEqMiniPainter(
                            bands: liveBands,
                            bandShapes: liveShapes,
                            fallbackFreqHz:
                                specs[math.min(1, specs.length - 1)].fHz,
                            fallbackGainDb:
                                specs[math.min(1, specs.length - 1)].gDb,
                            activeBandIndex: _activeEqBandIdx,
                            spectrum64: spectrum64,
                            accentColor: readable,
                            isLightMode: _isLight(context),
                          ),
                          child: const SizedBox.expand(),
                        ),
                        Positioned(
                          left: 0.0,
                          top: 0.0,
                          child: GestureDetector(
                            key: Key('eq_band_shape_badge_${device.id.value}'),
                            behavior: HitTestBehavior.opaque,
                            onTap: () => _cycleEqBandShape(focusIdx, specs),
                            child: ConstrainedBox(
                              constraints: const BoxConstraints(
                                minWidth: 24.0,
                                minHeight: 24.0,
                              ),
                              child: Padding(
                                padding: const EdgeInsets.only(
                                  left: 2.0,
                                  top: 1.5,
                                ),
                                child: Text(
                                  '${focusSpec.shape.shortLabel} Q${focusSpec.qVal.toStringAsFixed(1)}',
                                  style: TextStyle(
                                    fontFamily: AppConstants.monoFontFamily,
                                    fontSize: 10.0,
                                    height: 1.0,
                                    fontWeight: FontWeight.w700,
                                    color: readable.withValues(alpha: 0.85),
                                    fontFeatures: const <FontFeature>[
                                      FontFeature.tabularFigures(),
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
                },
              ),
        ),
      ),
    );
  }

  Widget _buildFilterVisualizer() {
    final cutoffParam = _findParam(const <String>['cutoff', 'freq']),
        resParam = _findParam(const <String>['res', 'q']);
    return _buildVizShell(
      kind: 'filter',
      xParam: cutoffParam,
      yParam: resParam,
      logX: true,
      builder: (BuildContext context) {
        final trackFilter = controller.lens.filterLenses.firstWhereOrNull(
          (f) => f.trackId == trackName,
        );
        final cutoffHz =
            cutoffParam != null
                ? resolveParamValue(cutoffParam)
                : (trackFilter?.cutoffHz ?? 1200.0);
        final res =
            resParam != null
                ? resolveParamValue(resParam)
                : (trackFilter?.resonance ?? 0.40);
        final filterMode =
            trackFilter?.filterType ?? device.deviceType.toLowerCase();
        return CustomPaint(
          painter: EqEightFrequencyResponsePainter(
            cutoffHz: cutoffHz,
            resonance: res,
            filterMode: filterMode,
            isLightMode: _isLight(context),
          ),
          child: const SizedBox.expand(),
        );
      },
    );
  }

  Widget _buildSynthVisualizer() {
    final driveParam = _findParam(const <String>['drive', 'cutoff', 'gain']),
        detuneParam = _findParam(const <String>['detune', 'res', 'tune']);
    return _buildVizShell(
      kind: 'synth',
      xParam: driveParam,
      yParam: detuneParam,
      builder: (BuildContext context) {
        final tele = controller.telemetryNotifier.value;
        final scope =
            tele.scopeSamples.isNotEmpty
                ? tele.scopeSamples
                : controller.telemetry.scopeSamples;
        final adsrLens = controller.lens.adsrLenses.firstWhereOrNull(
          (a) => a.trackId == trackName,
        );
        return CustomPaint(
          painter: Wavetable3DOscilloscopePainter(
            drive: _norm(driveParam, 0.25),
            wavetablePos: _norm(detuneParam, 0.35),
            adsrLens: adsrLens,
            scopeSamples: scope,
            isLightMode: _isLight(context),
          ),
          child: const SizedBox.expand(),
        );
      },
    );
  }

  Widget _buildDynamicsVisualizer() {
    final threshParam = _findParam(const <String>[
      'thresh',
      'threshold',
      'ceiling',
    ]);
    final ratioParam = _findParam(const <String>['ratio', 'release', 'attack']);
    return _buildVizShell(
      kind: 'dynamics',
      xParam: threshParam,
      yParam: ratioParam,
      builder: (BuildContext context) {
        final tele = controller.telemetryNotifier.value;
        final peakLevel = math.max(
          math.max(tele.peakL, tele.peakR),
          math.max(controller.telemetry.peakL, controller.telemetry.peakR),
        );
        final liveGrDb =
            tele.compressorGrDb[_liveTargetNode] ??
            tele.compressorGrDb[device.name] ??
            controller.telemetry.compressorGrDb[_liveTargetNode] ??
            controller.telemetry.compressorGrDb[device.name];
        return CustomPaint(
          painter: DynamicsTransferPainter(
            thresholdDb:
                threshParam != null ? resolveParamValue(threshParam) : -18.0,
            ratio: ratioParam != null ? resolveParamValue(ratioParam) : 4.0,
            peakLevel: isFrozen ? 0.0 : peakLevel,
            gainReductionDb: isFrozen ? 0.0 : liveGrDb,
            accentColor: _readableAccent(context),
            isLightMode: _isLight(context),
          ),
          child: const SizedBox.expand(),
        );
      },
    );
  }

  Widget _buildReverbVisualizer() {
    final mixParam = _findParam(const <String>['mix', 'wet']);
    final roomParam = _findParam(const <String>['room', 'decay', 'size']);
    return _buildVizShell(
      kind: 'reverb',
      xParam: roomParam,
      yParam: mixParam,
      builder: (BuildContext context) {
        final mixVal = mixParam != null ? resolveParamValue(mixParam) : 0.30;
        final roomVal = roomParam != null ? resolveParamValue(roomParam) : 0.50;
        return CustomPaint(
          painter: ReverbDecaySpectrumPainter(
            mix: mixVal,
            decaySec: 0.5 + roomVal.clamp(0.0, 1.5) * 5.0,
            isFrozen: isFrozen,
            isLightMode: _isLight(context),
          ),
          child: const SizedBox.expand(),
        );
      },
    );
  }

  Widget _buildFxVisualizer() {
    final p0 = device.params.firstOrNull;
    final p1 = device.params.elementAtOrNull(1);
    return _buildVizShell(
      kind: 'fx',
      xParam: p0,
      yParam: p1,
      builder:
          (BuildContext context) => CustomPaint(
            painter: ModulationAndEchoPainter(
              deviceType: device.deviceType,
              primaryNorm: _norm(p0, 0.45),
              secondaryNorm: _norm(p1, 0.50),
              accentColor: _readableAccent(context),
              isLightMode: _isLight(context),
            ),
            child: const SizedBox.expand(),
          ),
    );
  }
}
