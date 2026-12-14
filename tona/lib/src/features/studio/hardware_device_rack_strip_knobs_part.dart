part of 'hardware_device_rack_strip.dart';

extension _HardwareDeviceRackStripKnobsPart on _HardwareDeviceRackStripState {
  Widget _buildInsertButton(
    BuildContext context,
    TrackId trackId,
    int slotIndex, {
    bool compact = false,
  }) {
    final btn = DeviceRackInsertButton(
      key: Key('device_rack_insert_btn_$slotIndex'),
      trackId: trackId,
      slotIndex: slotIndex,
      studioTheme: _effectiveStudioTheme,
      effectChoices: deriveInsertEffectChoices(
        widget.controller.moduleCatalog,
        isWebPlatform: widget.isWebPlatform,
      ),
      onInsert: _handleInsertDevice,
    );
    final compactW = widget.compactSplitPane ? 18.0 : 20.0;
    return compact ? SizedBox(width: compactW, child: btn) : btn;
  }

  Widget _buildCompactSplitTrackSelectorRow(
    List<ArrangementTrackStrip> strips,
    double cutoffHz,
    InCodeValueLens? cutoffLens,
  ) {
    final st = _effectiveStudioTheme;
    final effectiveSelectedId =
        _effectiveSelectedInstrumentId ??
        (strips.isNotEmpty ? strips.first.trackId : null);
    final showInlineCutoff =
        cutoffLens != null && widget.controller.codeDrawerVisible;
    return SizedBox(
      height: 24.0,
      child: LayoutBuilder(
        builder: (BuildContext context, BoxConstraints rowBox) {
          final double rowMaxW =
              rowBox.maxWidth.isFinite ? rowBox.maxWidth : 440.0;
          final bool compactActionControls =
              widget.compactSplitPane || rowMaxW < 580.0;
          final bool pinActionTools =
              rowMaxW >= (showInlineCutoff ? 280.0 : 190.0);
          final double pinnedToolsW =
              4.0 + 24.0 + (compactActionControls ? 92.0 : 136.0);
          final double availScrollW = math.max(
            48.0,
            rowMaxW -
                19.5 -
                (pinActionTools ? pinnedToolsW : 0.0) -
                (showInlineCutoff ? 104.0 : 0.0),
          );
          final bool dense = strips.length >= 5;
          final double estimatedTrackW = strips.fold<double>(
            0.0,
            (double acc, ArrangementTrackStrip s) =>
                acc +
                math.max(24.0, (dense ? 21.5 : 24.5) + s.name.length * 6.2) +
                (dense ? 2.5 : 4.0),
          );
          final bool overflowsTrackRow = estimatedTrackW > availScrollW + 2.0;
          final Widget addTrackBtn = InkWell(
            key: const Key('device_rack_add_track_btn'),
            onTap:
                () => _dispatch(
                  StudioIntentAddTrack(
                    name: 'synth_${strips.length + 1}',
                    trackType: 'Synth',
                  ),
                ),
            borderRadius: BorderRadius.circular(5.0),
            child: Container(
              width: 24.0,
              height: 24.0,
              alignment: Alignment.center,
              decoration: BoxDecoration(
                color: st.interactiveSurface.withValues(alpha: 0.35),
                borderRadius: BorderRadius.circular(5.0),
              ),
              child: TonaSvgIcon(
                TonaIcon.add,
                size: 10.0,
                color: st.secondaryText,
              ),
            ),
          );
          final Widget actionControls = _buildRackPinShuffleChordControls(
            st,
            strips,
            compact: compactActionControls,
          );
          Widget trackScrollView = ClipRect(
            child: SingleChildScrollView(
              key: const Key('device_rack_compact_track_selector_scroll'),
              scrollDirection: Axis.horizontal,
              clipBehavior: Clip.hardEdge,
              padding: EdgeInsets.only(right: overflowsTrackRow ? 10.0 : 2.0),
              child: Row(
                children: <Widget>[
                  for (int i = 0; i < strips.length; i++)
                    _buildCompactTrackSelectorPill(
                      i,
                      strips[i],
                      effectiveSelectedId,
                      st,
                      dense: dense,
                    ),
                  if (!pinActionTools) ...<Widget>[addTrackBtn, actionControls],
                ],
              ),
            ),
          );
          if (overflowsTrackRow) {
            trackScrollView = ShaderMask(
              blendMode: BlendMode.dstIn,
              shaderCallback:
                  (Rect bounds) => const LinearGradient(
                    colors: <Color>[
                      Colors.white,
                      Colors.white,
                      Colors.transparent,
                    ],
                    stops: <double>[0.0, 0.88, 1.0],
                  ).createShader(bounds),
              child: trackScrollView,
            );
          }
          return Row(
            children: <Widget>[
              Padding(
                padding: const EdgeInsets.only(right: 3.5),
                child: LiveTonaTinReelBadge(
                  key: const Key('device_rack_tona_reel_badge'),
                  controller: widget.controller,
                  size: 16.0,
                  perspective3d: false,
                  tooltip: 'Tonband Rack Reel',
                ),
              ),
              Expanded(
                child:
                    pinActionTools
                        ? Row(
                          children: <Widget>[
                            Flexible(child: trackScrollView),
                            const SizedBox(width: 4.0),
                            addTrackBtn,
                            actionControls,
                          ],
                        )
                        : trackScrollView,
              ),
              if (showInlineCutoff) ...<Widget>[
                const SizedBox(width: 4.0),
                InCodeScrubberWidget(
                  key: const Key('in_code_cutoff_scrubber'),
                  compact: true,
                  tokenSpan: InCodeTokenSpan(
                    lineIndex: cutoffLens.span.line,
                    startChar: cutoffLens.span.column,
                    endChar: cutoffLens.span.column + cutoffLens.rawText.length,
                    rawValue:
                        cutoffLens.frequencyHzValue ??
                        cutoffLens.numericValue ??
                        cutoffHz,
                    unit: TonaUnit.hz,
                    targetParamName: cutoffLens.paramName,
                  ),
                  isGuiHighlightActive: false,
                  onValueChanged: (double val) {
                    widget.controller.updateActiveTrackFilterCutoffHz(
                      val,
                      trackId: effectiveSelectedId,
                    );
                    widget.controller.updateActiveTrackFilterCutoffHzLive(
                      val,
                      trackId: effectiveSelectedId,
                    );
                    if (effectiveSelectedId != null &&
                        effectiveSelectedId.isNotEmpty) {
                      widget.controller.recordLiveAutomationSample(
                        '$effectiveSelectedId.cutoff',
                        val,
                      );
                    }
                  },
                  onLiveValueChanged: (double val) {
                    widget.controller.updateActiveTrackFilterCutoffHzLive(
                      val,
                      trackId: effectiveSelectedId,
                    );
                    if (effectiveSelectedId != null &&
                        effectiveSelectedId.isNotEmpty) {
                      widget.controller.recordLiveAutomationSample(
                        '$effectiveSelectedId.cutoff',
                        val,
                      );
                    }
                  },
                  onScrubEnd: () {
                    final activeCut =
                        widget.controller.activeTrackFilterCutoffHz;
                    widget.controller.updateActiveTrackFilterCutoffHz(
                      activeCut,
                      trackId: effectiveSelectedId,
                    );
                    if (widget.controller.automationRecordMode !=
                            StudioAutomationRecordMode.read &&
                        effectiveSelectedId != null &&
                        effectiveSelectedId.isNotEmpty) {
                      widget.controller.releaseLiveAutomationTouch(
                        '$effectiveSelectedId.cutoff',
                        fallbackBaselineValue: cutoffHz,
                      );
                    }
                  },
                ),
              ],
            ],
          );
        },
      ),
    );
  }

  Widget _buildCompactTrackSelectorPill(
    int i,
    ArrangementTrackStrip strip,
    String? effectiveSelectedId,
    StudioThemeData st, {
    bool dense = false,
  }) {
    final isSel = effectiveSelectedId == strip.trackId;
    final dotColor =
        (_isRackLightTheme(st) && strip.color.computeLuminance() > 0.35)
            ? Color.lerp(strip.color, const Color(0xFF0F172A), 0.42)!
            : strip.color;
    return Padding(
      padding: EdgeInsets.only(right: dense ? 2.5 : 4.0),
      child: Tooltip(
        message: '${i + 1} · ${strip.name}',
        child: TonaZeroLatencyTap.ink(
          gestureKey: Key('live_studio_track_select_$i'),
          onTap: () {
            widget.controller.setStatusBanner(null);
            widget.controller.selectTrackByIndex(i);
          },
          onDoubleTap: () {
            widget.controller.setStatusBanner(null);
            widget.controller.selectTrackByIndex(0);
          },
          borderRadius: BorderRadius.circular(5.0),
          child: Container(
            key: Key('device_rack_track_select_badge_$i'),
            height: 24.0,
            constraints: const BoxConstraints(minWidth: 24.0),
            padding: EdgeInsets.symmetric(horizontal: dense ? 4.5 : 6.0),
            decoration: BoxDecoration(
              color:
                  isSel
                      ? strip.color.withValues(alpha: 0.18)
                      : Colors.transparent,
              borderRadius: BorderRadius.circular(5.0),
              border: Border.all(
                color: isSel ? dotColor : Colors.transparent,
                width: 0.8,
              ),
            ),
            child: Center(
              widthFactor: 1.0,
              child: Row(
                mainAxisSize: MainAxisSize.min,
                children: <Widget>[
                  Container(
                    key: Key('device_rack_track_dot_$i'),
                    width: 6.5,
                    height: 6.5,
                    decoration: BoxDecoration(
                      color: dotColor,
                      shape: BoxShape.circle,
                    ),
                  ),
                  const SizedBox(width: 4.0),
                  Text(
                    strip.name,
                    style: TextStyle(
                      fontFamily: AppConstants.monoFontFamily,
                      fontSize: 10.0,
                      height: 1.0,
                      fontWeight: isSel ? FontWeight.w700 : FontWeight.w600,
                      color: isSel ? st.primaryText : st.secondaryText,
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
      ),
    );
  }

  Widget _buildKnobForParam(
    TrackId trackId,
    DeviceCardData device,
    DeviceCardParam param,
    Color accent, {
    bool compactKnob = false,
  }) {
    final paramKey = _paramKey(trackId, device.id, param.id);
    final isPrimaryCutoff = paramKey == _primaryCutoffParamKey;
    final currentVal = _resolveClampedParam(trackId, device.id, param);
    final formatted = formatDeviceParamValue(
      currentVal,
      param.unit,
      param.min,
      param.max,
      paramName: param.name,
    );
    final targetMod =
        param.kind.supportsModulation
            ? device.modulators.firstWhereOrNull(
              (m) =>
                  m.targetDeviceId == device.id && m.targetParamId == param.id,
            )
            : null;
    final targetKeySuffix = '::${device.id.value}::${param.id.value}';
    if (targetMod == null) {
      _localModulatorDepths.removeWhere(
        (String k, _) => k.endsWith(targetKeySuffix),
      );
    }
    final localModKey =
        targetMod != null
            ? _modDepthKey(targetMod.id, device.id, param.id)
            : null;
    if (targetMod != null &&
        localModKey != null &&
        _localModulatorDepths.containsKey(localModKey) &&
        (_localModulatorDepths[localModKey]! - targetMod.depth).abs() <= 1e-4) {
      _localModulatorDepths.remove(localModKey);
    }
    final modDepth =
        (targetMod != null && localModKey != null)
            ? (_localModulatorDepths[localModKey] ?? targetMod.depth)
            : 0.0;
    final strips = widget.controller.arrangementTrackStrips;
    final stripIdx = trackId.value - 1;
    final cardTrackName =
        (stripIdx >= 0 && stripIdx < strips.length)
            ? strips[stripIdx].trackId
            : _findActiveInstrument(trackId)?.instrumentId;
    final selInst = widget.controller.selectedInstrumentId;
    final selInstValid =
        selInst != null &&
        selInst.isNotEmpty &&
        widget.controller.lens.instruments.any(
          (InstrumentRoutingLens i) => i.instrumentId == selInst,
        );
    final resolvedTrackName =
        (cardTrackName != null && cardTrackName.isNotEmpty)
            ? cardTrackName
            : (selInstValid ? selInst : (strips.firstOrNull?.trackId ?? ''));

    final displayParamLabel = formatDeviceParamLabel(param.name);
    final automationTargetPath = resolveDeviceRackAutomationTarget(
      trackName: resolvedTrackName,
      slotIndex: device.slotIndex,
      deviceType: device.deviceType,
      paramName: param.name,
    );
    double toAutoDomain(double rawVal) =>
        TonaUnit.parse(param.unit) == TonaUnit.khz
            ? rawVal * TonaUnit.khzToHzScale
            : rawVal;

    switch (param.kind) {
      case DeviceParamControlKind.booleanToggle:
        return DeviceCardBoolToggle(
          paramName: param.name,
          displayLabel: displayParamLabel,
          value: currentVal,
          accentColor: accent,
          onChanged: (double newVal) {
            _handleParamLive(
              trackId,
              device.id,
              param.id,
              param.name,
              newVal,
              nodeName: resolvedTrackName,
              slotIndex: device.slotIndex,
            );
            if (automationTargetPath.isNotEmpty) {
              widget.controller.recordLiveAutomationSample(
                automationTargetPath,
                toAutoDomain(newVal),
              );
              widget.controller.releaseLiveAutomationTouch(
                automationTargetPath,
                fallbackBaselineValue: toAutoDomain(param.defaultValue),
              );
            }
            _handleParamChanged(trackId, device.id, param.id, newVal);
          },
        );
      case DeviceParamControlKind.assetPath:
        final isNamModelParam = NeuralAmpConstants.isNamModelParam(
          deviceType: device.deviceType,
          paramName: param.name,
        );
        return DeviceCardPathPickerPill(
          paramName: param.name,
          displayLabel: displayParamLabel,
          pathLabel:
              param.formattedValue.isEmpty
                  ? (isNamModelParam
                      ? NeuralAmpConstants.loadNamPillLabel
                      : 'asset')
                  : param.formattedValue,
          accentColor: accent,
          onTap: () {
            if (resolvedTrackName.isNotEmpty) {
              widget.controller.selectInstrument(resolvedTrackName);
            }
            if (isNamModelParam) {
              unawaited(
                widget.controller.pickAndAttachNeuralAmpModel(
                  resolvedTrackName,
                ),
              );
              return;
            }
            widget.controller.selectWorkbenchTab(
              StudioWorkbenchTab.samplerChops,
            );
          },
        );
      case DeviceParamControlKind.enumPills:
        return DeviceCardEnumTagPills(
          paramName: param.name,
          displayLabel: displayParamLabel,
          enumTags: param.enumTags,
          value: currentVal,
          accentColor: accent,
          onChanged: (double newVal) {
            _handleParamLive(
              trackId,
              device.id,
              param.id,
              param.name,
              newVal,
              nodeName: resolvedTrackName,
              slotIndex: device.slotIndex,
            );
            if (automationTargetPath.isNotEmpty) {
              widget.controller.recordLiveAutomationSample(
                automationTargetPath,
                toAutoDomain(newVal),
              );
              widget.controller.releaseLiveAutomationTouch(
                automationTargetPath,
                fallbackBaselineValue: toAutoDomain(param.defaultValue),
              );
            }
            _handleParamChanged(trackId, device.id, param.id, newVal);
          },
        );
      case DeviceParamControlKind.continuousKnob:
        break;
    }

    final knob = DeviceRackPeerKnobControl(
      knobKey: Key('knob_${param.name}'),
      tactileKnobKey:
          isPrimaryCutoff ? const Key('device_rack_cutoff_knob') : null,
      trackId: resolvedTrackName,
      deviceIdx: device.slotIndex,
      paramId: param.name,
      label: displayParamLabel,
      value: currentVal,
      min: param.min,
      max: param.max,
      defaultValue: param.defaultValue,
      unit: param.unit,
      bpm: widget.controller.transport.bpm,
      formattedValue: formatted,
      size: compactKnob ? 26.0 : 32.0,
      accentColor: accent,
      modDepth: modDepth,
      onModDepthChanged:
          (targetMod != null && localModKey != null)
              ? (double nextDepth) {
                _refreshDeviceRackState(
                  () => _localModulatorDepths[localModKey] = nextDepth,
                );
              }
              : null,
      onModDepthChangeEnd:
          (targetMod != null && localModKey != null)
              ? (double committedDepth) {
                _refreshDeviceRackState(
                  () => _localModulatorDepths[localModKey] = committedDepth,
                );
                _dispatch(
                  StudioIntentSetModulationDepth(
                    trackId: trackId,
                    modulatorId: targetMod.id,
                    depth: committedDepth,
                  ),
                );
              }
              : null,
      onHoverInfoChanged: widget.controller.setHoverInfo,
      controller: widget.controller,
      onChanged: (double newVal) {
        final dspVal = toAutoDomain(newVal);
        if (isPrimaryCutoff &&
            (widget.controller.cutoffLensForTrack(resolvedTrackName) ??
                    widget.controller.activeCutoffLens) !=
                null) {
          _lastControllerCutoffHz = dspVal;
          widget.controller.updateActiveTrackFilterCutoffHzLive(
            dspVal,
            trackId: resolvedTrackName,
          );
        }
        if (automationTargetPath.isNotEmpty) {
          widget.controller.recordLiveAutomationSample(
            automationTargetPath,
            dspVal,
          );
        }
        _handleParamLive(
          trackId,
          device.id,
          param.id,
          param.name,
          newVal,
          nodeName: resolvedTrackName,
          slotIndex: device.slotIndex,
          dspValue: dspVal,
        );
      },
      onChangeEnd: (double endVal) {
        if (isPrimaryCutoff &&
            (widget.controller.cutoffLensForTrack(resolvedTrackName) ??
                    widget.controller.activeCutoffLens) !=
                null) {
          final hzVal = toAutoDomain(endVal);
          _lastControllerCutoffHz = hzVal;
          widget.controller.updateActiveTrackFilterCutoffHz(
            hzVal,
            trackId: resolvedTrackName,
          );
        }
        if (automationTargetPath.isNotEmpty) {
          widget.controller.releaseLiveAutomationTouch(
            automationTargetPath,
            fallbackBaselineValue: toAutoDomain(param.defaultValue),
          );
        }
        _handleParamChanged(trackId, device.id, param.id, endVal);
      },
    );
    final isLight = _isRackLightTheme(_effectiveStudioTheme);
    final lowerTrack = resolvedTrackName.toLowerCase();
    final trackPrefix = '$lowerTrack.';
    final deviceNodePrefix =
        device.slotIndex > 0 ? '${lowerTrack}_fx_${device.slotIndex}.' : '';
    final leafKey = param.name.toLowerCase();
    final fullKey = '$trackPrefix$leafKey';
    final deviceFullKey =
        deviceNodePrefix.isNotEmpty ? '$deviceNodePrefix$leafKey' : '';

    ModArcTelemetry? matchLiveArc(List<ModArcTelemetry> arcs) {
      if (arcs.isEmpty) return null;
      return arcs.firstWhereOrNull((ModArcTelemetry a) {
        final lower = a.paramId.toLowerCase();
        if (lower == fullKey) return true;
        if (deviceFullKey.isNotEmpty && lower == deviceFullKey) return true;
        if (lower.startsWith(trackPrefix) && lower.endsWith('.$leafKey')) {
          return true;
        }
        return !lower.contains('.') && lower == leafKey;
      });
    }

    final macroArc = _resolveMacroKnobArc(
      lowerTrack: lowerTrack,
      device: device,
      param: param,
    );
    final resetModCallback =
        targetMod != null
            ? () => _dispatch(
              StudioIntentSetModulationDepth(
                trackId: trackId,
                modulatorId: targetMod.id,
                depth: ModulatorSlotBarConstants.defaultDepth,
              ),
            )
            : null;

    Widget buildModulatedRing(ModArcTelemetry? liveArc) {
      final liveModDepth =
          liveArc != null
              ? math.max(
                modDepth,
                (liveArc.currentExcursion.abs() > 1e-4
                        ? liveArc.currentExcursion.abs()
                        : liveArc.depth.abs())
                    .clamp(0.0, 1.0),
              )
              : modDepth;
      final effectiveModDepth =
          macroArc != null
              ? math.max(liveModDepth, macroArc.depth)
              : liveModDepth;
      final activeSourceLabel =
          targetMod != null
              ? (targetMod.modulatorType == 'EnvFollow'
                  ? 'EnvFollow'
                  : targetMod.modulatorType)
              : (macroArc != null
                  ? 'Macro: ${macroArc.macroName} (${macroArc.rangeLabel})'
                  : liveArc?.modulatorName);
      final tooltipText =
          activeSourceLabel != null && activeSourceLabel.isNotEmpty
              ? (macroArc != null && targetMod == null
                  ? activeSourceLabel
                  : '$activeSourceLabel → $displayParamLabel')
              : null;
      final ringAccent =
          targetMod?.modulatorType == 'EnvFollow'
              ? (isLight ? const Color(0xFFB45309) : const Color(0xFFFFB300))
              : (macroArc != null && targetMod == null
                  ? (isLight
                      ? const Color(0xFF0F766E)
                      : AppConstants.accentTeal)
                  : (isLight
                      ? const Color(0xFF0369A1)
                      : const Color(0xFF00E5FF)));
      return ModulatedKnobRing(
        paramName: param.name,
        modDepth: effectiveModDepth,
        modulatorType:
            targetMod?.modulatorType ??
            (macroArc != null ? 'Macro' : liveArc?.modulatorName),
        tooltipMessage: tooltipText,
        accentColor: ringAccent,
        onResetModulation: resetModCallback,
        child: knob,
      );
    }

    final liveArcs =
        widget.controller.telemetryNotifier.value.activeModulations;
    final fallbackArcs =
        liveArcs.isNotEmpty
            ? liveArcs
            : widget.controller.telemetry.activeModulations;
    final initialLiveArc = matchLiveArc(fallbackArcs);
    final bool needsLiveTelemetry = targetMod != null || initialLiveArc != null;
    final Widget wrappedKnob =
        needsLiveTelemetry
            ? RepaintBoundary(
              child: ValueListenableBuilder<RuntimeTelemetryFrame>(
                valueListenable: widget.controller.telemetryNotifier,
                builder:
                    (BuildContext context, RuntimeTelemetryFrame liveTele, _) =>
                        buildModulatedRing(
                          matchLiveArc(
                            liveTele.activeModulations.isNotEmpty
                                ? liveTele.activeModulations
                                : fallbackArcs,
                          ),
                        ),
              ),
            )
            : buildModulatedRing(null);
    return DragTarget<ModulatorEntry>(
      onWillAcceptWithDetails: (_) => true,
      onAcceptWithDetails:
          (d) => _dispatch(
            StudioIntentAddModulator(
              trackId: trackId,
              modulatorType: d.data.modulatorType,
              targetDeviceId: device.id,
              targetParamId: param.id,
            ),
          ),
      builder: (_, _, _) => wrappedKnob,
    );
  }

  ({String macroName, String rangeLabel, double depth})? _resolveMacroKnobArc({
    required String lowerTrack,
    required DeviceCardData device,
    required DeviceCardParam param,
  }) {
    if (lowerTrack.isEmpty) return null;
    final leaf = param.name.toLowerCase();
    final devType = device.deviceType.toLowerCase();
    final directKey = '$lowerTrack.$leaf';
    final devKey = '$lowerTrack.$devType.$leaf';
    final fxSlotKey =
        device.slotIndex > 0
            ? '${lowerTrack}_fx_${device.slotIndex}.$leaf'
            : '';
    for (final macro in _resolveEffectiveUserMacros()) {
      for (final mapping in macro.mappings) {
        final target = mapping.target.trim().toLowerCase();
        final matches =
            (device.slotIndex <= 0 && target == directKey) ||
            target == devKey ||
            (fxSlotKey.isNotEmpty && target == fxSlotKey);
        if (!matches) continue;
        final lo = _parseMacroBoundForParam(mapping.minExpr, param.unit);
        final hi = _parseMacroBoundForParam(mapping.maxExpr, param.unit);
        double depth = 0.45;
        if (lo != null && hi != null && param.max > param.min) {
          final isFreq = TonaUnit.parse(param.unit).isFrequency;
          if (isFreq && param.min > 0.0 && lo > 0.0 && hi > 0.0) {
            final minClamped = lo.clamp(param.min, param.max);
            final maxClamped = hi.clamp(param.min, param.max);
            final logSpan = math.log(param.max / param.min);
            if (logSpan > 1e-6) {
              depth = ((math.log(maxClamped) - math.log(minClamped)).abs() /
                      logSpan)
                  .clamp(0.14, 1.0);
            }
          } else {
            depth = ((hi - lo).abs() / (param.max - param.min)).clamp(
              0.14,
              1.0,
            );
          }
        }
        return (
          macroName: macro.name,
          rangeLabel: '${mapping.minExpr}..${mapping.maxExpr}',
          depth: depth,
        );
      }
    }
    return null;
  }

  static double? _parseMacroBoundForParam(String rawExpr, String paramUnit) {
    final s = rawExpr.trim().toLowerCase();
    if (s.isEmpty) return null;
    var end = 0;
    if (s.startsWith('-') || s.startsWith('+')) end = 1;
    var seenDot = false;
    while (end < s.length) {
      final c = s.codeUnitAt(end);
      if (c >= 0x30 && c <= 0x39) {
        end++;
      } else if (c == 0x2E && !seenDot) {
        seenDot = true;
        end++;
      } else {
        break;
      }
    }
    final val = double.tryParse(s.substring(0, end));
    if (val == null) return null;
    final exprUnit = TonaUnit.parse(s.substring(end));
    final knobUnit = TonaUnit.parse(paramUnit);
    if (exprUnit == TonaUnit.khz) {
      return knobUnit == TonaUnit.khz ? val : val * TonaUnit.khzToHzScale;
    }
    if (exprUnit == TonaUnit.hz) {
      return knobUnit == TonaUnit.khz ? val * TonaUnit.hzToKhzScale : val;
    }
    if (exprUnit == TonaUnit.seconds && knobUnit == TonaUnit.ms) {
      return val * TonaUnit.secondsToMsScale;
    }
    if (exprUnit == TonaUnit.ms && knobUnit == TonaUnit.seconds) {
      return val * TonaUnit.msToSecondsScale;
    }
    if (exprUnit == TonaUnit.percent && knobUnit != TonaUnit.percent) {
      return val * TonaUnit.percentToUnitScale;
    }
    return val;
  }

  String _extractCurrentDeviceArgs(TrackId trackId, DeviceCardData device) {
    final inst = _findActiveInstrument(trackId);
    return extractTrackDeviceArgsFromLens(
      controller: widget.controller,
      trackId: trackId,
      device: device,
      instrumentOverride: inst,
    );
  }

  Future<void> _handleOpenDevicePresets(
    BuildContext context,
    TrackId trackId,
    DeviceCardData device,
  ) async {
    final customHandler = widget.onOpenDevicePresets;
    if (customHandler != null) {
      await customHandler(context, trackId, device);
      if (mounted) {
        _refreshDeviceRackState(() {
          _purgeDeviceOverridesForId(trackId, device.id.value);
        });
      }
      return;
    }
    await _openDevicePresetDialog(context, trackId, device);
  }

  Future<void> _openDevicePresetDialog(
    BuildContext context,
    TrackId trackId,
    DeviceCardData device,
  ) => HardwareDeviceRackStrip.openDevicePresetBrowser(
    context: context,
    controller: widget.controller,
    trackId: trackId,
    device: device,
    currentDeviceArgs: _extractCurrentDeviceArgs(trackId, device),
    onAfterSavePreset: () {
      if (mounted) _refreshDeviceRackState(() {});
    },
    onBeforeApplyPreset: () {
      if (mounted) {
        _refreshDeviceRackState(() {
          _purgeDeviceOverridesForId(trackId, device.id.value);
        });
      }
    },
  );
}

/// Extracts the Tonalang constructor/method argument text for [device] on [trackId].
String extractTrackDeviceArgsFromLens({
  required TonaStudioController controller,
  required TrackId trackId,
  required DeviceCardData device,
  InstrumentRoutingLens? instrumentOverride,
}) {
  InstrumentRoutingLens? inst = instrumentOverride;
  if (inst == null) {
    final sel = controller.selectedInstrumentId;
    final instruments = controller.lens.instruments;
    if (sel != null && sel.isNotEmpty) {
      inst = instruments.firstWhereOrNull((i) => i.instrumentId == sel);
    }
    inst ??=
        (trackId.value >= 1 && trackId.value <= instruments.length)
            ? instruments[trackId.value - 1]
            : instruments.firstOrNull;
  }
  if (inst == null) return '';
  final chain = controller.lens.deviceChains.firstWhereOrNull(
    (c) => c.trackName == inst!.instrumentId,
  );
  if (chain == null) return '';
  if (device.slotIndex <= 0) {
    final base = chain.baseConstructor.trim();
    final openIdx = base.indexOf('(');
    final closeIdx = base.lastIndexOf(')');
    if (openIdx >= 0 && closeIdx > openIdx) {
      return base.substring(openIdx + 1, closeIdx).trim();
    }
    return '';
  }
  final effectDevs =
      chain.devices
          .where(
            (d) =>
                d.methodName.toLowerCase() != 'slice' &&
                d.methodName.toLowerCase() != 'chop',
          )
          .toList();
  if (device.slotIndex - 1 < effectDevs.length) {
    return effectDevs[device.slotIndex - 1].argsText.trim();
  }
  return '';
}

String _formatDeviceHeaderDisplayName(String raw) {
  final trimmed = raw.trim();
  if (trimmed.isEmpty) return raw;
  final lower = trimmed.toLowerCase();
  if (const <String>{'lpf', 'hpf', 'bpf', 'eq', 'fm'}.contains(lower)) {
    return lower.toUpperCase();
  }
  return trimmed.contains('_')
      ? trimmed
          .split('_')
          .where((s) => s.isNotEmpty)
          .map((s) => '${s[0].toUpperCase()}${s.substring(1)}')
          .join()
      : trimmed;
}

/// Resolves the canonical Tona automation target path for a Device Rack parameter (`M40.3`).
String resolveDeviceRackAutomationTarget({
  required String trackName,
  required int slotIndex,
  required String deviceType,
  required String paramName,
}) {
  final cleanTrack = trackName.trim();
  final cleanParam = paramName.trim().toLowerCase();
  if (cleanTrack.isEmpty || cleanParam.isEmpty) return '';
  if (slotIndex <= 0) {
    return '$cleanTrack.$cleanParam';
  }
  final devKey = deviceType.trim().toLowerCase().replaceAll(' ', '_');
  final canonicalFx = switch (devKey) {
    'lowpass' || 'filter' || 'ladderfilter' || 'zdffilter' => 'lpf',
    'highpass' => 'hpf',
    'bandpass' => 'bpf',
    'notchfilter' => 'notch',
    'compressor' => 'compress',
    'saturation' || 'saturator' => 'saturate',
    'pingpongdelay' => 'ping_pong',
    'bitcrusher' => 'bitcrush',
    'neuralamp' || 'neural_amp' => 'nam',
    _ => devKey,
  };
  return canonicalFx.isEmpty
      ? '$cleanTrack.$cleanParam'
      : '$cleanTrack.$canonicalFx.$cleanParam';
}

Color _accentForDevice(String deviceType) => accentForDeviceType(deviceType);
bool _isSynthType(String t) => isSynthDeviceType(t);
bool _isFilterType(String t) => isFilterDeviceType(t);
bool _isFxType(String t) => isFxDeviceType(t);
bool _isKeyedDynamicsType(String t) => isKeyedDynamicsDeviceType(t);

/// Ensures path/asset parameters (such as `custom_table` or `file`) stay present
/// on device cards even when numeric lens values already populated [params].
void _appendMissingPathDeviceParams(
  List<DeviceCardParam> params,
  List<DeviceParamSpec> specs,
) {
  for (final spec in specs) {
    if (!spec.isPath) continue;
    final lowerName = spec.name.toLowerCase();
    if (params.any((e) => e.name.toLowerCase() == lowerName)) continue;
    params.add(
      DeviceCardParam(
        id: ParamId(spec.id),
        name: spec.name,
        value: spec.defaultValue,
        min: spec.min,
        max: spec.max,
        defaultValue: spec.defaultValue,
        unit: spec.unit,
        formattedValue: '',
        enumTags: spec.enumTags,
        isBool: spec.isBool,
        isPath: true,
      ),
    );
  }
}
