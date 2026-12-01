part of 'sampler_chop_panel.dart';

extension _SamplerChopStudioPanelSequencerExt on _SamplerChopStudioPanelState {
  Widget _buildStepChopperSequencer(
    SampleChopLens chop, {
    bool compact = false,
  }) {
    final StudioThemeScope? scope = StudioThemeScope.maybeOf(context);
    if (scope?.themeManager != null) {
      return ListenableBuilder(
        listenable: Listenable.merge(<Listenable?>[
          widget.controller,
          widget.controller.themeManager,
          scope!.themeManager,
        ]),
        builder:
            (BuildContext ctx, Widget? _) =>
                _buildStepChopperBody(ctx, chop, compact: compact),
      );
    }
    return _buildStepChopperBody(context, chop, compact: compact);
  }

  Widget _buildStepChopperBody(
    BuildContext context,
    SampleChopLens chop, {
    bool compact = false,
  }) {
    final chopIdx =
        widget.controller.sampleChops.isEmpty
            ? 0
            : widget.controller.selectedSampleChopIndex.clamp(
              0,
              widget.controller.sampleChops.length - 1,
            );
    final studioTheme = _resolvePadsTheme(context);

    return Container(
      key: const Key('sampler_step_chopper_card'),
      padding: EdgeInsets.symmetric(
        horizontal: compact ? 8.0 : 10.0,
        vertical: compact ? 4.0 : 10.0,
      ),
      decoration: BoxDecoration(
        color: Colors.transparent,
        borderRadius: BorderRadius.circular(5.0),
      ),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: <Widget>[
          GestureDetector(
            behavior: HitTestBehavior.opaque,
            onDoubleTap:
                () => widget.controller.applySampleChopPresetPattern(
                  SampleChopPresetPattern.straight16,
                ),
            child: Container(
              key: const Key('sampler_step_chopper_title_badge'),
              height: 18.0,
              padding: const EdgeInsets.symmetric(horizontal: 6.0),
              decoration: BoxDecoration(
                color: Colors.transparent,
                borderRadius: BorderRadius.circular(5.0),
              ),
              child: Center(
                widthFactor: 1.0,
                child: Text(
                  'Step Chopper',
                  maxLines: 1,
                  style: TextStyle(
                    fontSize: 10.0,
                    height: 1.0,
                    fontWeight: FontWeight.w700,
                    color: studioTheme.secondaryText,
                    fontFeatures: const <FontFeature>[
                      FontFeature.tabularFigures(),
                    ],
                  ),
                ),
              ),
            ),
          ),
          SizedBox(height: compact ? 2.5 : 6.0),
          SingleChildScrollView(
            scrollDirection: Axis.horizontal,
            child: Row(
              children: <Widget>[
                GestureDetector(
                  behavior: HitTestBehavior.opaque,
                  onDoubleTap:
                      () => widget.controller.applySampleChopPresetPattern(
                        SampleChopPresetPattern.straight16,
                      ),
                  child: Container(
                    key: const Key('sampler_presets_label_badge'),
                    height: 18.0,
                    padding: const EdgeInsets.symmetric(horizontal: 5.0),
                    decoration: BoxDecoration(
                      color: Colors.transparent,
                      borderRadius: BorderRadius.circular(5.0),
                    ),
                    child: Center(
                      widthFactor: 1.0,
                      child: Text(
                        'Presets',
                        style: TextStyle(
                          fontSize: 10.0,
                          height: 1.0,
                          fontWeight: FontWeight.w700,
                          color: studioTheme.secondaryText,
                          fontFeatures: const <FontFeature>[
                            FontFeature.tabularFigures(),
                          ],
                        ),
                      ),
                    ),
                  ),
                ),
                const SizedBox(width: 6.0),
                for (final preset
                    in (MediaQuery.sizeOf(context).width < 480.0
                        ? SampleChopPresetPattern.values.take(2)
                        : SampleChopPresetPattern.values))
                  Padding(
                    padding: const EdgeInsets.only(right: 6.0),
                    child: InkWell(
                      key: Key('sampler_preset_${preset.id}'),
                      onTap:
                          () => widget.controller.applySampleChopPresetPattern(
                            preset,
                          ),
                      borderRadius: BorderRadius.circular(5.0),
                      child: Container(
                        key: Key(
                          'sampler_preset_${preset.id == "straight_16" ? "straight" : preset.name}',
                        ),
                        height: 24.0,
                        padding: const EdgeInsets.symmetric(horizontal: 8.0),
                        decoration: BoxDecoration(
                          color: studioTheme.interactiveSurface,
                          borderRadius: BorderRadius.circular(5.0),
                        ),
                        child: Center(
                          widthFactor: 1.0,
                          child: Text(
                            preset.label,
                            style: TextStyle(
                              fontFamily: AppConstants.monoFontFamily,
                              fontSize: 10.0,
                              height: 1.0,
                              fontWeight: FontWeight.w600,
                              color: studioTheme.secondaryText,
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
          ),
          SizedBox(height: compact ? 3.5 : 8.0),
          RepaintBoundary(
            child: ValueListenableBuilder<RuntimeTelemetryFrame>(
              valueListenable: widget.controller.telemetryNotifier,
              builder: (BuildContext context, RuntimeTelemetryFrame tele, _) {
                final liveBeat = math.max(
                  tele.currentBeat,
                  widget.controller.telemetry.currentBeat,
                );
                final advancing = widget.controller.isPlaying || liveBeat > 0.0;
                final playStep =
                    (liveBeat * 4.0).floor() %
                    (chop.steps.isEmpty ? 16 : chop.steps.length);
                if (compact) {
                  return SingleChildScrollView(
                    key: const Key('sampler_step_chopper_row'),
                    scrollDirection: Axis.horizontal,
                    child: Row(
                      children: <Widget>[
                        for (
                          int stepIdx = 0;
                          stepIdx < chop.steps.length;
                          stepIdx++
                        )
                          Padding(
                            padding: EdgeInsets.only(
                              right:
                                  stepIdx + 1 < chop.steps.length ? 6.5 : 0.0,
                            ),
                            child: _buildStepCell(
                              studioTheme: studioTheme,
                              chop: chop,
                              chopIdx: chopIdx,
                              stepIdx: stepIdx,
                              step: chop.steps[stepIdx],
                              isPlayhead: advancing && stepIdx == playStep,
                              compact: true,
                            ),
                          ),
                      ],
                    ),
                  );
                }
                return Wrap(
                  key: const Key('sampler_step_chopper_row'),
                  spacing: 6.0,
                  runSpacing: 6.0,
                  children: <Widget>[
                    for (
                      int stepIdx = 0;
                      stepIdx < chop.steps.length;
                      stepIdx++
                    )
                      _buildStepCell(
                        studioTheme: studioTheme,
                        chop: chop,
                        chopIdx: chopIdx,
                        stepIdx: stepIdx,
                        step: chop.steps[stepIdx],
                        isPlayhead: advancing && stepIdx == playStep,
                      ),
                  ],
                );
              },
            ),
          ),
        ],
      ),
    );
  }

  Widget _buildStepCell({
    required StudioThemeData studioTheme,
    required SampleChopLens chop,
    required int chopIdx,
    required int stepIdx,
    required SampleChopStep step,
    required bool isPlayhead,
    bool compact = false,
  }) {
    final isLightMode =
        studioTheme.mode == StudioThemeMode.abletonLight ||
        studioTheme.background.computeLuminance() > 0.45;
    final activeCyan =
        isLightMode ? const Color(0xFF0369A1) : AppConstants.accentCyan;
    final activeTeal =
        isLightMode ? const Color(0xFF0F766E) : AppConstants.accentTeal;
    final activeAmber =
        isLightMode ? const Color(0xFFB45309) : AppConstants.accentAmber;
    final activeLavender =
        isLightMode ? const Color(0xFF6D28D9) : AppConstants.accentLavender;
    final hasSlice = !step.isRest;
    final modLabel =
        step.isRest
            ? 'Rest'
            : step.isReversed && step.repeatCount > 1
            ? 'Rev x${step.repeatCount}'
            : step.isReversed
            ? 'Rev'
            : step.repeatCount > 1
            ? 'x${step.repeatCount}'
            : '1x';
    final pitchRounded = step.pitchSemitones.round();
    final pitchLabel =
        step.isRest || pitchRounded == 0
            ? '0st'
            : '${pitchRounded > 0 ? "+" : ""}${pitchRounded}st';

    return Container(
      key: Key('sampler_chop_step_$stepIdx'),
      width: compact ? 66.0 : 64.0,
      decoration: BoxDecoration(
        color: hasSlice ? studioTheme.surface : studioTheme.interactiveSurface,
        borderRadius: BorderRadius.circular(5.0),
        border:
            isPlayhead
                ? Border.all(
                  color:
                      isLightMode
                          ? const Color(0xFF15803D)
                          : AppConstants.statusGreen,
                  width: 0.8,
                )
                : null,
      ),
      child: Column(
        mainAxisSize: MainAxisSize.min,
        children: <Widget>[
          Listener(
            behavior: HitTestBehavior.translucent,
            onPointerDown:
                (PointerDownEvent e) =>
                    _slicePadLastPointerDownByState[this] = e.timeStamp,
            child: InkWell(
              key: Key('sampler_step_assign_$stepIdx'),
              onTap: () {
                final activeChop = widget.controller.activeSampleChop ?? chop;
                if (_consumeSlicePadDoubleTap(1000 + stepIdx)) {
                  final int defaultSlice =
                      stepIdx % activeChop.sliceCount.clamp(1, 64);
                  widget.controller.updateSampleChopStep(
                    chopIndex: chopIdx,
                    stepIndex: stepIdx,
                    newStep: SampleChopStep(
                      stepIndex: stepIdx,
                      sliceIndex: defaultSlice,
                    ),
                  );
                  _updatePanelState(() => _selectedBrushSlice = defaultSlice);
                  return;
                }
                final nextStep =
                    (hasSlice &&
                            step.sliceIndex == _selectedBrushSlice &&
                            step.isReversed == _reverseAuditionMode)
                        ? SampleChopStep(stepIndex: stepIdx, sliceIndex: -1)
                        : SampleChopStep(
                          stepIndex: stepIdx,
                          sliceIndex: _selectedBrushSlice.clamp(
                            0,
                            activeChop.sliceCount - 1,
                          ),
                          repeatCount: step.repeatCount,
                          isReversed:
                              _reverseAuditionMode ? true : step.isReversed,
                          pitchSemitones: step.pitchSemitones,
                          velocity: step.velocity,
                        );
                widget.controller.updateSampleChopStep(
                  chopIndex: chopIdx,
                  stepIndex: stepIdx,
                  newStep: nextStep,
                );
              },
              child: Padding(
                padding: EdgeInsets.symmetric(vertical: compact ? 2.0 : 4.5),
                child: Container(
                  key: Key('sampler_step_token_badge_$stepIdx'),
                  height: 16.0,
                  padding: const EdgeInsets.symmetric(horizontal: 4.5),
                  decoration: BoxDecoration(
                    color: Colors.transparent,
                    borderRadius: BorderRadius.circular(5.0),
                  ),
                  child: Center(
                    widthFactor: 1.0,
                    child: Text(
                      step.toTokenString(),
                      maxLines: 1,
                      overflow: TextOverflow.ellipsis,
                      style: TextStyle(
                        fontFamily: AppConstants.monoFontFamily,
                        fontSize: 10.0,
                        height: 1.0,
                        fontWeight: FontWeight.w700,
                        color:
                            hasSlice ? activeCyan : studioTheme.secondaryText,
                        fontFeatures: const <FontFeature>[
                          FontFeature.tabularFigures(),
                        ],
                      ),
                    ),
                  ),
                ),
              ),
            ),
          ),
          Divider(height: 0.8, thickness: 0.8, color: studioTheme.divider),
          TonaZeroLatencyTap.ink(
            gestureKey: Key('sampler_step_mod_$stepIdx'),
            onTap: () {
              final sliceIdx =
                  step.isRest ? _selectedBrushSlice : step.sliceIndex;
              final SampleChopStep updated;
              if (step.isRest) {
                updated = SampleChopStep(
                  stepIndex: stepIdx,
                  sliceIndex: sliceIdx,
                  repeatCount: 2,
                );
              } else if (step.repeatCount == 1 && !step.isReversed) {
                updated = step.copyWith(repeatCount: 2, isReversed: false);
              } else if (step.repeatCount == 2 && !step.isReversed) {
                updated = step.copyWith(repeatCount: 4, isReversed: false);
              } else if (step.repeatCount == 4 && !step.isReversed) {
                updated = step.copyWith(repeatCount: 1, isReversed: true);
              } else if (step.repeatCount == 1 && step.isReversed) {
                updated = step.copyWith(repeatCount: 2, isReversed: true);
              } else {
                updated = step.copyWith(repeatCount: 1, isReversed: false);
              }
              widget.controller.updateSampleChopStep(
                chopIndex: chopIdx,
                stepIndex: stepIdx,
                newStep: updated,
              );
            },
            onDoubleTap: () {
              if (!step.isRest) {
                widget.controller.updateSampleChopStep(
                  chopIndex: chopIdx,
                  stepIndex: stepIdx,
                  newStep: step.copyWith(repeatCount: 1, isReversed: false),
                );
              }
            },
            child: Padding(
              padding: EdgeInsets.symmetric(vertical: compact ? 1.5 : 2.5),
              child: Container(
                key: Key('sampler_step_mod_badge_$stepIdx'),
                height: 15.0,
                padding: const EdgeInsets.symmetric(horizontal: 4.0),
                decoration: BoxDecoration(
                  color: Colors.transparent,
                  borderRadius: BorderRadius.circular(5.0),
                ),
                child: Center(
                  widthFactor: 1.0,
                  child: Text(
                    modLabel,
                    style: TextStyle(
                      fontFamily: AppConstants.monoFontFamily,
                      fontSize: 10.0,
                      height: 1.0,
                      fontWeight: FontWeight.w700,
                      color:
                          step.isReversed
                              ? activeLavender
                              : step.repeatCount > 1
                              ? activeAmber
                              : studioTheme.secondaryText,
                      fontFeatures: const <FontFeature>[
                        FontFeature.tabularFigures(),
                      ],
                    ),
                  ),
                ),
              ),
            ),
          ),
          Divider(height: 0.8, thickness: 0.8, color: studioTheme.divider),
          InkWell(
            key: Key('sampler_step_pitch_$stepIdx'),
            onTap: () {
              final sliceIdx =
                  step.isRest ? _selectedBrushSlice : step.sliceIndex;
              final curIdx = _SamplerChopStudioPanelState._stepPitchCycle
                  .indexWhere(
                    (double p) => (p - step.pitchSemitones).abs() < 0.2,
                  );
              final nextPitch =
                  _SamplerChopStudioPanelState._stepPitchCycle[(curIdx + 1) %
                      _SamplerChopStudioPanelState._stepPitchCycle.length];
              final updated = (step.isRest
                      ? SampleChopStep(stepIndex: stepIdx, sliceIndex: sliceIdx)
                      : step)
                  .copyWith(pitchSemitones: nextPitch);
              widget.controller.updateSampleChopStep(
                chopIndex: chopIdx,
                stepIndex: stepIdx,
                newStep: updated,
              );
            },
            child: Padding(
              padding: EdgeInsets.symmetric(vertical: compact ? 1.5 : 2.5),
              child: Container(
                key: Key('sampler_step_pitch_badge_$stepIdx'),
                height: 15.0,
                padding: const EdgeInsets.symmetric(horizontal: 4.0),
                decoration: BoxDecoration(
                  color: Colors.transparent,
                  borderRadius: BorderRadius.circular(5.0),
                ),
                child: Center(
                  widthFactor: 1.0,
                  child: Text(
                    pitchLabel,
                    style: TextStyle(
                      fontFamily: AppConstants.monoFontFamily,
                      fontSize: 10.0,
                      height: 1.0,
                      fontWeight: FontWeight.w600,
                      color:
                          pitchRounded != 0
                              ? activeTeal
                              : studioTheme.secondaryText,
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
  }
}
