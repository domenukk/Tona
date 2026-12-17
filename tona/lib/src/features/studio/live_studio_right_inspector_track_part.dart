part of 'live_studio_right_inspector.dart';

final Expando<Map<String, double>> _liveInspectorTrackPanExpando =
    Expando<Map<String, double>>('liveInspectorTrackPan');

extension _LiveStudioRightInspectorTrackPart on LiveStudioRightInspectorState {
  double? _liveTrackPanFor(String trackId) =>
      _liveInspectorTrackPanExpando[this]?[trackId];

  void _setLiveTrackPan(String trackId, double? pan) {
    if (pan == null) {
      _liveInspectorTrackPanExpando[this]?.remove(trackId);
      return;
    }
    final map = _liveInspectorTrackPanExpando[this] ??= <String, double>{};
    map[trackId] = pan;
  }

  Widget _buildTrackContextContent(StudioThemeData studioTheme) {
    final strips = widget.controller.arrangementTrackStrips;
    final activeClip = _getActiveClip();
    final selectedTrackId =
        widget.controller.selectedInstrumentId ??
        widget.controller.selectedArrangementTrackId ??
        activeClip?.trackId ??
        (strips.isNotEmpty ? strips.first.trackId : null);
    if (selectedTrackId == null) {
      return Center(
        child: Padding(
          padding: const EdgeInsets.symmetric(vertical: 24.0),
          child: Container(
            key: const Key('inspector_no_track_selected_badge'),
            height: 22.0,
            padding: const EdgeInsets.symmetric(horizontal: 8.0),
            decoration: BoxDecoration(
              color: Colors.transparent,
              borderRadius: BorderRadius.circular(5.0),
              border: Border.all(color: Colors.transparent, width: 0.8),
            ),
            child: Center(
              widthFactor: 1.0,
              child: Text(
                'No track selected',
                style: TextStyle(
                  fontFamily: AppConstants.monoFontFamily,
                  fontSize: 11.0,
                  height: 1.0,
                  fontFeatures: const <FontFeature>[
                    FontFeature.tabularFigures(),
                  ],
                  color: studioTheme.secondaryText,
                ),
              ),
            ),
          ),
        ),
      );
    }
    final trackStrip =
        strips.where((s) => s.trackId == selectedTrackId).firstOrNull;
    final volume = trackStrip?.volumeDb ?? 0.0,
        pan = _liveTrackPanFor(selectedTrackId) ?? trackStrip?.pan ?? 0.0;
    final sendA =
            (trackStrip != null && trackStrip.sendADb != _lastSyncedStripSendA)
                ? trackStrip.sendADb.clamp(-60.0, 0.0)
                : _trackSendA,
        sendB =
            (trackStrip != null && trackStrip.sendBDb != _lastSyncedStripSendB)
                ? trackStrip.sendBDb.clamp(-60.0, 0.0)
                : _trackSendB;
    final inst =
        widget.controller.lens.instruments
            .where((i) => i.instrumentId == selectedTrackId)
            .firstOrNull;
    final chain =
        widget.controller.lens.deviceChains
            .where((c) => c.trackName == selectedTrackId)
            .firstOrNull;
    final inCodeTrackParams =
        widget.controller.lens.inCodeValues
            .where((v) => v.ownerId == selectedTrackId)
            .toList();
    final nonMixInCodeCount =
        inCodeTrackParams
            .where(
              (v) =>
                  !(v.paramName.toLowerCase() == 'gain' &&
                      TonaUnit.parse(v.unit) == TonaUnit.db),
            )
            .length;
    final catalog = widget.controller.moduleCatalog;
    final trackNumId = widget.controller.resolveTrackIdForDevice(
      selectedTrackId,
    );
    final sliceDevices =
        widget.controller.store.devicesSlice?.trackDevices
            .where((t) => t.trackId == trackNumId)
            .firstOrNull
            ?.devices ??
        const <DeviceEntry>[];
    final catalogParamCount =
        sliceDevices.isNotEmpty
            ? sliceDevices.fold<int>(
              0,
              (int sum, DeviceEntry d) =>
                  sum +
                  math.max(
                    d.params.length,
                    lookupDeviceParamSpecs(d.deviceType, catalog).length,
                  ),
            )
            : ((chain != null && chain.baseConstructor.isNotEmpty)
                ? lookupDeviceParamSpecs(chain.baseConstructor, catalog).length
                : (inst != null
                    ? lookupDeviceParamSpecs(inst.moduleType, catalog).length
                    : 0));
    final paramCount =
        nonMixInCodeCount == 0 && catalogParamCount > 0
            ? catalogParamCount
            : inCodeTrackParams.length;
    final realDevices =
        (inst != null ? 1 : 0) +
        (chain != null && chain.devices.isNotEmpty
            ? chain.devices.length
            : (inst?.effects.length ?? 0));
    final deviceCount = math.max(1, realDevices);
    final currentBus = trackStrip?.outputBus ?? HardwareOutputBus.master1_2;
    final modLow = inst?.moduleType.toLowerCase() ?? '';
    final idMod = '${selectedTrackId.toLowerCase()} $modLow';
    final defaultType =
        (idMod.contains('drum') ||
                idMod.contains('kick') ||
                idMod.contains('snare') ||
                idMod.contains('hat') ||
                idMod.contains('clap'))
            ? 'Drum Machine'
            : ((idMod.contains('sample') ||
                    idMod.contains('granular') ||
                    idMod.contains('warp'))
                ? 'Audio / Sampler'
                : (modLow == 'fm' || modLow.contains('fmsynth')
                    ? 'FM Synth'
                    : (modLow.contains('wavetable')
                        ? 'Wavetable'
                        : 'Synth / MIDI')));
    final currentTrackType =
        _trackTypeOverrides[selectedTrackId] ?? defaultType;
    final audioPrefs = widget.controller.preferences.audio;
    final availableInputRoutes =
        audioPrefs.availableInputRoutes.isNotEmpty
            ? audioPrefs.availableInputRoutes
            : const <AudioInputRoute>[AudioInputRoute.defaultStereo];
    final activeInputRoute =
        audioPrefs.trackInputRoutes[selectedTrackId] ?? audioPrefs.inputRoute;
    final currentInputRouting = activeInputRoute.displayLabel;

    return Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: <Widget>[
        Row(
          children: <Widget>[
            InkWell(
              onTap: () {
                final nextHex = _nextPaletteHex(trackStrip?.color);
                if (widget.controller.multiSelectedTrackIds.length >= 2 &&
                    widget.controller.isTrackMultiSelected(selectedTrackId)) {
                  widget.controller.setSelectedTracksOrSingleColor(
                    selectedTrackId,
                    nextHex,
                  );
                } else {
                  widget.controller.postIntent(
                    StudioIntentSetTrackColor(
                      trackId: _resolveTid(selectedTrackId),
                      colorHex: nextHex,
                    ),
                  );
                  widget.controller.updateTrackColor(
                    selectedTrackId,
                    parseTrackColorHex(nextHex),
                  );
                }
                _refreshInspectorState(() {});
              },
              child: Container(
                key: const Key('inspector_track_color_swatch'),
                width: 14.0,
                height: 14.0,
                decoration: BoxDecoration(
                  color: trackStrip?.color ?? studioTheme.accentCyan,
                  borderRadius: BorderRadius.circular(5.0),
                  border: Border.all(
                    color:
                        (studioTheme.mode == StudioThemeMode.abletonLight ||
                                studioTheme.background.computeLuminance() >
                                    0.45)
                            ? studioTheme.divider
                            : Colors.white24,
                    width: 0.8,
                  ),
                ),
              ),
            ),
            const SizedBox(width: 8.0),
            Expanded(
              child: Align(
                alignment: Alignment.centerLeft,
                child: InkWell(
                  onTap:
                      () => _promptRename(
                        'Rename Track',
                        _trackNameController,
                        selectedTrackId,
                        (String newName) => widget.controller.postIntent(
                          StudioIntentRenameTrack(
                            trackId: _resolveTid(selectedTrackId),
                            name: newName,
                          ),
                        ),
                      ),
                  child: Container(
                    key: const Key('inspector_track_name_badge'),
                    height: 22.0,
                    padding: const EdgeInsets.symmetric(horizontal: 7.0),
                    decoration: BoxDecoration(
                      color: Colors.transparent,
                      borderRadius: BorderRadius.circular(5.0),
                      border: Border.all(color: Colors.transparent, width: 0.8),
                    ),
                    child: Center(
                      widthFactor: 1.0,
                      child: Text(
                        selectedTrackId,
                        key: const Key('inspector_track_name_field'),
                        maxLines: 1,
                        overflow: TextOverflow.ellipsis,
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
                    ),
                  ),
                ),
              ),
            ),
            GestureDetector(
              behavior: HitTestBehavior.opaque,
              onDoubleTap:
                  () => widget.controller.selectWorkbenchTab(
                    StudioWorkbenchTab.fxAndPunchIn,
                  ),
              child: Container(
                key: const Key('inspector_track_device_count'),
                height: 20.0,
                padding: const EdgeInsets.symmetric(horizontal: 6.0),
                decoration: BoxDecoration(
                  color: Colors.transparent,
                  borderRadius: BorderRadius.circular(5.0),
                  border: Border.all(color: Colors.transparent, width: 0.8),
                ),
                child: Center(
                  widthFactor: 1.0,
                  child: Text(
                    '$deviceCount ${deviceCount == 1 ? "Device" : "Devices"} · $paramCount Params',
                    style: TextStyle(
                      fontFamily: AppConstants.monoFontFamily,
                      fontSize: 10.0,
                      height: 1.0,
                      fontFeatures: const <FontFeature>[
                        FontFeature.tabularFigures(),
                      ],
                      color: studioTheme.secondaryText,
                    ),
                  ),
                ),
              ),
            ),
          ],
        ),
        const SizedBox(height: 8.0),
        Row(
          children: <Widget>[
            Expanded(
              child: TonaZeroLatencyTap.ink(
                onTap: () {
                  final nextType =
                      _kTrackTypes[(_kTrackTypes.indexOf(currentTrackType) +
                              1) %
                          _kTrackTypes.length];
                  final nextMod = switch (nextType) {
                    'Drum Machine' => 'Drum',
                    'Audio / Sampler' => 'Sample',
                    'FM Synth' => 'Fm',
                    'Wavetable' => 'Wavetable',
                    'Bus / Group' => 'Bus',
                    _ => 'PolySynth',
                  };
                  _refreshInspectorState(
                    () => _trackTypeOverrides[selectedTrackId] = nextType,
                  );
                  widget.controller.dispatchStudioEvent(<String, dynamic>{
                    'event_kind': 'set_track_type',
                    'track_id': selectedTrackId,
                    'track_type': nextType,
                  });
                  widget.controller.detailEditor
                      .dispatchCommand(<String, dynamic>{
                        'cmd': 'bake_punch_in_fx',
                        'target_id': selectedTrackId,
                        'fx_method': 'swap_track_generator',
                        'args_code': nextMod,
                      });
                },
                onDoubleTap:
                    () => _refreshInspectorState(
                      () => _trackTypeOverrides.remove(selectedTrackId),
                    ),
                child: _buildInfoCell(
                  key: const Key('inspector_track_type_selector'),
                  label: 'Type',
                  value: currentTrackType,
                  color: studioTheme.secondaryText,
                ),
              ),
            ),
            const SizedBox(width: 6.0),
            Expanded(
              child: TonaZeroLatencyTap.ink(
                onTap: () {
                  final curIdx = availableInputRoutes.indexWhere(
                    (AudioInputRoute r) =>
                        r.shortSpec == activeInputRoute.shortSpec,
                  );
                  final nextRoute =
                      availableInputRoutes[(curIdx + 1) %
                          availableInputRoutes.length];
                  final nextTrackRoutes = Map<String, AudioInputRoute>.from(
                    audioPrefs.trackInputRoutes,
                  )..[selectedTrackId] = nextRoute;
                  unawaited(
                    widget.controller.preferencesVm.configureAudioEngine(
                      trackInputRoutes: nextTrackRoutes,
                    ),
                  );
                  widget.controller.dispatchStudioEvent(<String, dynamic>{
                    'event_kind': 'set_track_input_routing',
                    'track_id': selectedTrackId,
                    'input_routing': nextRoute.shortSpec,
                  });
                },
                onDoubleTap: () {
                  final nextTrackRoutes = Map<String, AudioInputRoute>.from(
                    audioPrefs.trackInputRoutes,
                  )..remove(selectedTrackId);
                  unawaited(
                    widget.controller.preferencesVm.configureAudioEngine(
                      trackInputRoutes: nextTrackRoutes,
                    ),
                  );
                },
                child: _buildInfoCell(
                  key: const Key('inspector_track_input_routing'),
                  label: 'In Routing',
                  value: currentInputRouting,
                  color: studioTheme.secondaryText,
                ),
              ),
            ),
            const SizedBox(width: 6.0),
            Expanded(
              child: Row(
                children: <Widget>[
                  Expanded(
                    child: TonaZeroLatencyTap.ink(
                      onTap: () {
                        if (widget.controller.mixer.trackBusTarget(
                              selectedTrackId,
                            ) !=
                            null) {
                          widget.controller.mixer.routeTrackToBus(
                            selectedTrackId,
                            null,
                          );
                        }
                        widget.controller.updateTrackOutputBus(
                          selectedTrackId,
                          currentBus.nextBus,
                        );
                        _refreshInspectorState(() {});
                      },
                      onDoubleTap: () {
                        widget.controller.mixer.routeTrackToBus(
                          selectedTrackId,
                          null,
                        );
                        widget.controller.updateTrackOutputBus(
                          selectedTrackId,
                          HardwareOutputBus.master1_2,
                        );
                        _refreshInspectorState(() {});
                      },
                      child: _buildInfoCell(
                        key: const Key('inspector_track_output_routing'),
                        label: 'Out Routing',
                        value:
                            widget.controller.mixer.trackBusTarget(
                              selectedTrackId,
                            ) ??
                            currentBus.label,
                        color: studioTheme.secondaryText,
                      ),
                    ),
                  ),
                  const SizedBox(width: 2.0),
                  _buildInspectorBusMenu(selectedTrackId, studioTheme),
                ],
              ),
            ),
          ],
        ),
        const SizedBox(height: 10.0),
        _buildSliderField(
          key: const Key('inspector_track_volume_slider'),
          label: 'Volume',
          displayValue:
              volume <= -59.5 ? '-inf dB' : '${volume.toStringAsFixed(1)} dB',
          value: volume.clamp(-60.0, 6.0),
          min: -60.0,
          max: 6.0,
          defaultValue: 0.0,
          color:
              volume.abs() < 0.05
                  ? studioTheme.secondaryText
                  : studioTheme.accentCyan,
          onLiveChanged:
              (v) =>
                  widget.controller.updateTrackVolumeLive(selectedTrackId, v),
          onChanged: (v) {
            widget.controller.postIntent(
              StudioIntentSetTrackVolumeDb(
                trackId: _resolveTid(selectedTrackId),
                volume: Db(v),
              ),
            );
            _refreshInspectorState(() {});
          },
        ),
        _buildSliderField(
          key: const Key('inspector_track_pan_slider'),
          label: 'Pan',
          displayValue:
              pan == 0.0
                  ? 'C'
                  : (pan < 0
                      ? '${(pan.abs() * 100).round()}L'
                      : '${(pan * 100).round()}R'),
          value: pan.clamp(-1.0, 1.0),
          min: -1.0,
          max: 1.0,
          color: studioTheme.accentTeal,
          onChanged: (double v) {
            final clamped = v.clamp(-1.0, 1.0);
            widget.controller.setLiveNodeParameter(
              selectedTrackId,
              'pan',
              clamped,
            );
            _refreshInspectorState(
              () => _setLiveTrackPan(selectedTrackId, clamped),
            );
          },
          onChangeEnd: (double v) {
            final clamped = v.clamp(-1.0, 1.0);
            _setLiveTrackPan(selectedTrackId, null);
            widget.controller.postIntent(
              StudioIntentSetTrackPan(
                trackId: _resolveTid(selectedTrackId),
                pan: Pan(clamped),
              ),
            );
            _refreshInspectorState(() {});
          },
        ),
        _buildSliderField(
          key: const Key('inspector_track_send_a_slider'),
          label: 'Send A (Reverb)',
          displayValue:
              sendA <= -59.5 ? '-inf dB' : '${sendA.toStringAsFixed(1)} dB',
          value: sendA.clamp(-60.0, 0.0),
          min: -60.0,
          max: 0.0,
          defaultValue: -60.0,
          color: studioTheme.accentLavender,
          onChanged: (double v) {
            final clamped = v.clamp(-60.0, 0.0);
            widget.controller.setLiveNodeParameter(
              selectedTrackId,
              SendBusSlot.sendA.levelDbParam,
              clamped,
            );
            widget.controller.mixer.updateTrackSend(
              selectedTrackId,
              SendBusSlot.sendA.bitIndex,
              clamped,
            );
            _refreshInspectorState(() {
              _trackSendA = clamped;
              _lastSyncedStripSendA = clamped;
            });
          },
          onChangeEnd: (double v) {
            final clamped = v.clamp(-60.0, 0.0);
            widget.controller.postIntent(
              StudioIntentSetTrackSendLevel(
                trackId: _resolveTid(selectedTrackId),
                sendIndex: 0,
                levelDb: Db(clamped),
              ),
            );
            _refreshInspectorState(() {
              _trackSendA = clamped;
              _lastSyncedStripSendA =
                  widget.controller.arrangementTrackStrips
                      .where((s) => s.trackId == selectedTrackId)
                      .firstOrNull
                      ?.sendADb;
            });
          },
        ),
        _buildSliderField(
          key: const Key('inspector_track_send_b_slider'),
          label: 'Send B (Delay)',
          displayValue:
              sendB <= -59.5 ? '-inf dB' : '${sendB.toStringAsFixed(1)} dB',
          value: sendB.clamp(-60.0, 0.0),
          min: -60.0,
          max: 0.0,
          defaultValue: -60.0,
          color: studioTheme.accentAmber,
          onChanged: (double v) {
            final clamped = v.clamp(-60.0, 0.0);
            widget.controller.setLiveNodeParameter(
              selectedTrackId,
              SendBusSlot.sendB.levelDbParam,
              clamped,
            );
            widget.controller.mixer.updateTrackSend(
              selectedTrackId,
              SendBusSlot.sendB.bitIndex,
              clamped,
            );
            _refreshInspectorState(() {
              _trackSendB = clamped;
              _lastSyncedStripSendB = clamped;
            });
          },
          onChangeEnd: (double v) {
            final clamped = v.clamp(-60.0, 0.0);
            widget.controller.postIntent(
              StudioIntentSetTrackSendLevel(
                trackId: _resolveTid(selectedTrackId),
                sendIndex: 1,
                levelDb: Db(clamped),
              ),
            );
            _refreshInspectorState(() {
              _trackSendB = clamped;
              _lastSyncedStripSendB =
                  widget.controller.arrangementTrackStrips
                      .where((s) => s.trackId == selectedTrackId)
                      .firstOrNull
                      ?.sendBDb;
            });
          },
        ),
        _buildSliderField(
          key: const Key('inspector_track_stereo_width_slider'),
          label: 'Stereo Width',
          displayValue:
              '${(widget.controller.mixer.trackStereoWidth(selectedTrackId) * 100.0).round()}%',
          value: widget.controller.mixer
              .trackStereoWidth(selectedTrackId)
              .clamp(0.0, 2.0),
          min: 0.0,
          max: 2.0,
          defaultValue: 1.0,
          color: studioTheme.accentCyan,
          onChanged: (double v) {
            final c = v.clamp(
              StudioParamBounds.minUnit,
              StudioParamBounds.maxStereoWidth,
            );
            widget.controller.setLiveNodeParameter(
              selectedTrackId,
              StudioParamKeys.stereoWidth,
              c,
            );
            widget.controller.mixer.updateTrackStereoWidthLive(
              selectedTrackId,
              c,
            );
            _refreshInspectorState(() {});
          },
          onChangeEnd: (double v) {
            widget.controller.mixer.updateTrackStereoWidth(
              selectedTrackId,
              v.clamp(0.0, 2.0),
            );
            _refreshInspectorState(() {});
          },
        ),
        const SizedBox(height: 4.0),
        Row(
          children: <Widget>[
            _buildInspectorTogglePill(
              key: const Key('inspector_track_phase_invert'),
              label: 'Polarity',
              active: widget.controller.mixer.isTrackPhaseInverted(
                selectedTrackId,
              ),
              activeColor: studioTheme.accentAmber,
              studioTheme: studioTheme,
              onTap: () {
                final nextInv =
                    !widget.controller.mixer.isTrackPhaseInverted(
                      selectedTrackId,
                    );
                widget.controller.setLiveNodeParameter(
                  selectedTrackId,
                  StudioParamKeys.invertPhase,
                  nextInv
                      ? StudioParamBounds.maxUnit
                      : StudioParamBounds.minUnit,
                );
                widget.controller.mixer.toggleTrackPhaseInvert(selectedTrackId);
                _refreshInspectorState(() {});
              },
            ),
            const SizedBox(width: 4.0),
            _buildInspectorTogglePill(
              key: const Key('inspector_track_send_a_pre_fader'),
              label:
                  widget.controller.mixer.isSendPreFader(
                        selectedTrackId,
                        SendBusSlot.sendA.bitIndex,
                      )
                      ? 'Send A: Pre'
                      : 'Send A: Post',
              active: widget.controller.mixer.isSendPreFader(
                selectedTrackId,
                SendBusSlot.sendA.bitIndex,
              ),
              activeColor: studioTheme.accentLavender,
              studioTheme: studioTheme,
              onTap: () {
                final nextPre =
                    !widget.controller.mixer.isSendPreFader(
                      selectedTrackId,
                      SendBusSlot.sendA.bitIndex,
                    );
                widget.controller.setLiveNodeParameter(
                  selectedTrackId,
                  SendBusSlot.sendA.preFaderParam,
                  nextPre
                      ? StudioParamBounds.maxUnit
                      : StudioParamBounds.minUnit,
                );
                widget.controller.mixer.toggleSendPreFader(
                  selectedTrackId,
                  SendBusSlot.sendA.bitIndex,
                );
                _refreshInspectorState(() {});
              },
            ),
            const SizedBox(width: 4.0),
            _buildInspectorTogglePill(
              key: const Key('inspector_track_send_b_pre_fader'),
              label:
                  widget.controller.mixer.isSendPreFader(
                        selectedTrackId,
                        SendBusSlot.sendB.bitIndex,
                      )
                      ? 'Send B: Pre'
                      : 'Send B: Post',
              active: widget.controller.mixer.isSendPreFader(
                selectedTrackId,
                SendBusSlot.sendB.bitIndex,
              ),
              activeColor: studioTheme.accentCyan,
              studioTheme: studioTheme,
              onTap: () {
                final nextPre =
                    !widget.controller.mixer.isSendPreFader(
                      selectedTrackId,
                      SendBusSlot.sendB.bitIndex,
                    );
                widget.controller.setLiveNodeParameter(
                  selectedTrackId,
                  SendBusSlot.sendB.preFaderParam,
                  nextPre
                      ? StudioParamBounds.maxUnit
                      : StudioParamBounds.minUnit,
                );
                widget.controller.mixer.toggleSendPreFader(
                  selectedTrackId,
                  SendBusSlot.sendB.bitIndex,
                );
                _refreshInspectorState(() {});
              },
            ),
          ],
        ),
        const SizedBox(height: 6.0),
        Container(
          key: const Key('inspector_track_role_lock'),
          child: Wrap(
            spacing: 4.0,
            runSpacing: 4.0,
            crossAxisAlignment: WrapCrossAlignment.center,
            children: <Widget>[
              GestureDetector(
                behavior: HitTestBehavior.opaque,
                onDoubleTap:
                    () =>
                        _refreshInspectorState(() => _trackRoleLock = 'anyone'),
                child: Container(
                  key: const Key('inspector_track_role_lock_label_badge'),
                  height: 20.0,
                  padding: const EdgeInsets.symmetric(horizontal: 6.0),
                  decoration: BoxDecoration(
                    color: Colors.transparent,
                    borderRadius: BorderRadius.circular(5.0),
                    border: Border.all(color: Colors.transparent, width: 0.8),
                  ),
                  child: Center(
                    widthFactor: 1.0,
                    child: Text(
                      'Role Lock:',
                      style: TextStyle(
                        fontFamily: AppConstants.monoFontFamily,
                        fontSize: 10.0,
                        height: 1.0,
                        fontWeight: FontWeight.w600,
                        fontFeatures: const <FontFeature>[
                          FontFeature.tabularFigures(),
                        ],
                        color: studioTheme.secondaryText,
                      ),
                    ),
                  ),
                ),
              ),
              _buildRoleChip(
                const Key('inspector_track_role_anyone'),
                'anyone',
                'anyone',
                selectedTrackId,
                studioTheme,
              ),
              _buildRoleChip(
                const Key('inspector_track_role_user'),
                '@${widget.controller.localPeerId}',
                '@${widget.controller.localPeerId}',
                selectedTrackId,
                studioTheme,
              ),
              _buildRoleChip(
                const Key('inspector_track_role_locked'),
                'locked',
                'locked',
                selectedTrackId,
                studioTheme,
              ),
            ],
          ),
        ),
        const SizedBox(height: 8.0),
        _buildTrackButtonRow(selectedTrackId, trackStrip),
        const SizedBox(height: 8.0),
        Builder(
          builder: (BuildContext context) {
            final primaryCutLens =
                widget.controller.lens.inCodeValues
                    .where(
                      (v) =>
                          v.ownerId == selectedTrackId &&
                          v.paramName.toLowerCase() == 'cutoff',
                    )
                    .firstOrNull ??
                widget.controller.cutoffLensForTrack(selectedTrackId);
            final resolvedCutHz = (primaryCutLens?.frequencyHzValue ??
                    widget.controller.activeTrackFilterCutoffHz)
                .clamp(20.0, 20000.0);
            final primaryResLens =
                widget.controller.lens.inCodeValues
                    .where(
                      (v) =>
                          v.ownerId == selectedTrackId &&
                          (v.paramName.toLowerCase() == 'resonance' ||
                              v.paramName.toLowerCase() == 'res' ||
                              v.paramName.toLowerCase() == 'q'),
                    )
                    .firstOrNull;
            final resolvedRes = (primaryResLens?.numericValue ??
                    widget.controller.activeDeviceResonance)
                .clamp(0.0, 10.0);
            final inst =
                widget.controller.lens.instruments
                    .where((i) => i.instrumentId == selectedTrackId)
                    .firstOrNull;
            final extraLenses =
                widget.controller.lens.inCodeValues.where((v) {
                  if (v.numericValue == null) return false;
                  if (primaryCutLens != null &&
                      v.span.startByte == primaryCutLens.span.startByte) {
                    return false;
                  }
                  final p = v.paramName.toLowerCase();
                  if (p == 'resonance' ||
                      p == 'res' ||
                      p == 'db' ||
                      p == 'vol' ||
                      p == 'pan' ||
                      (p == 'gain' && TonaUnit.parse(v.unit) == TonaUnit.db)) {
                    return false;
                  }
                  if (v.ownerId == selectedTrackId) return true;
                  return inst != null &&
                      v.span.line == inst.declarationSpan.line;
                }).toList();
            return Column(
              children: <Widget>[
                _buildSliderField(
                  key: const Key('inspector_track_filter_cutoff'),
                  label: 'Cutoff',
                  displayValue: '${resolvedCutHz.round()} Hz',
                  value: (math.log(resolvedCutHz / 20.0) / math.log(1000.0))
                      .clamp(0.0, 1.0),
                  min: 0.0,
                  max: 1.0,
                  defaultValue: (math.log(1000.0 / 20.0) / math.log(1000.0))
                      .clamp(0.0, 1.0),
                  color: studioTheme.accentAmber,
                  onLiveChanged:
                      (double v) =>
                          widget.controller.updateActiveTrackFilterCutoffHzLive(
                            20.0 *
                                math.pow(1000.0, v.clamp(0.0, 1.0)).toDouble(),
                            trackId: selectedTrackId,
                          ),
                  onChanged:
                      (double v) =>
                          widget.controller.updateActiveTrackFilterCutoffHz(
                            20.0 *
                                math.pow(1000.0, v.clamp(0.0, 1.0)).toDouble(),
                            trackId: selectedTrackId,
                          ),
                ),
                Builder(
                  builder: (BuildContext context) {
                    if (resolvedRes > 1.0 ||
                        primaryResLens?.paramName.toLowerCase() == 'q') {
                      _qModeResonanceTracks.add(selectedTrackId);
                    }
                    final isQMode = _qModeResonanceTracks.contains(
                      selectedTrackId,
                    );
                    final resMin = isQMode ? 0.1 : 0.0;
                    final resMax = isQMode ? 10.0 : 1.0;
                    return _buildSliderField(
                      key: const Key('inspector_track_filter_resonance'),
                      label: 'Resonance',
                      displayValue:
                          isQMode
                              ? resolvedRes.toStringAsFixed(2)
                              : '${(resolvedRes.clamp(0.0, 1.0) * 100).round()}%',
                      value: resolvedRes.clamp(resMin, resMax),
                      min: resMin,
                      max: resMax,
                      defaultValue: isQMode ? 0.71 : 0.40,
                      color: studioTheme.accentAmber,
                      onLiveChanged:
                          (double v) =>
                              widget.controller.updateActiveDeviceResonanceLive(
                                v,
                                trackId: selectedTrackId,
                              ),
                      onChanged:
                          (double v) =>
                              widget.controller.updateActiveDeviceResonance(
                                v,
                                trackId: selectedTrackId,
                              ),
                    );
                  },
                ),
                for (int eIdx = 0; eIdx < extraLenses.length; eIdx++)
                  Builder(
                    builder: (BuildContext context) {
                      final lv = extraLenses[eIdx];
                      final val = lv.numericValue ?? lv.defaultVal;
                      final minV = math.min(lv.minVal, val);
                      final maxV = math.max(
                        lv.maxVal > minV ? lv.maxVal : minV + 1.0,
                        val,
                      );
                      final rawUnit = (lv.unit ?? '').trim();
                      final canonUnit = switch (rawUnit.toLowerCase()) {
                        'hz' => 'Hz',
                        'khz' => 'kHz',
                        'db' => 'dB',
                        _ => rawUnit,
                      };
                      final unitStr = canonUnit.isNotEmpty ? ' $canonUnit' : '';
                      final pLow = lv.paramName.toLowerCase();
                      String displayParamLabel = lv.paramName;
                      if (chain != null) {
                        for (final dev in chain.devices) {
                          if (lv.span.startByte >= dev.span.startByte &&
                              lv.span.endByte <= dev.span.endByte) {
                            displayParamLabel =
                                '${dev.methodName} ${lv.paramName}';
                            break;
                          }
                        }
                      }
                      final paramColor =
                          (pLow == 'attack' ||
                                  pLow == 'decay' ||
                                  pLow == 'sustain' ||
                                  pLow == 'release' ||
                                  pLow == 'detune')
                              ? studioTheme.accentAmber
                              : ((pLow == 'threshold' ||
                                      pLow == 'ratio' ||
                                      pLow == 'knee' ||
                                      pLow == 'gain')
                                  ? const Color(0xFFFFCA28)
                                  : ((pLow == 'room' ||
                                          pLow == 'mix' ||
                                          pLow == 'feedback' ||
                                          pLow == 'time' ||
                                          pLow == 'rate' ||
                                          pLow == 'depth')
                                      ? studioTheme.accentLavender
                                      : studioTheme.accentCyan));
                      return _buildSliderField(
                        key: Key(
                          'inspector_track_extra_param_${lv.paramName}_$eIdx',
                        ),
                        label: displayParamLabel,
                        displayValue:
                            '${val >= 10.0 ? val.toStringAsFixed(0) : val.toStringAsFixed(2)}$unitStr',
                        value: val.clamp(minV, maxV),
                        min: minV,
                        max: maxV,
                        defaultValue: lv.defaultVal.clamp(minV, maxV),
                        color: paramColor,
                        onLiveChanged:
                            (double v) =>
                                widget.controller.scrubInCodeValueLive(lv, v),
                        onChanged:
                            (double v) =>
                                widget.controller.scrubInCodeValue(lv, v),
                      );
                    },
                  ),
              ],
            );
          },
        ),
      ],
    );
  }

  Widget _buildRoleChip(
    Key key,
    String label,
    String role,
    String trackId,
    StudioThemeData studioTheme,
  ) {
    final isSelected = _trackRoleLock == role;
    final isLight =
        studioTheme.mode == StudioThemeMode.abletonLight ||
        studioTheme.background.computeLuminance() > 0.45;
    final activeCyan =
        isLight ? const Color(0xFF0369A1) : studioTheme.accentCyan;
    return TonaZeroLatencyTap.ink(
      gestureKey: key,
      borderRadius: BorderRadius.circular(5.0),
      onTap: () {
        widget.controller.dispatchStudioEvent(<String, dynamic>{
          'event_kind': 'set_track_role_lock',
          'track_id': trackId,
          'role': role,
        });
        widget.controller.setHoverInfo('Track role lock: $role');
        _refreshInspectorState(() => _trackRoleLock = role);
      },
      onDoubleTap: () {
        widget.controller.dispatchStudioEvent(<String, dynamic>{
          'event_kind': 'set_track_role_lock',
          'track_id': trackId,
          'role': 'anyone',
        });
        widget.controller.setHoverInfo('Track role lock: anyone');
        _refreshInspectorState(() => _trackRoleLock = 'anyone');
      },
      child: Container(
        height: 24.0,
        padding: const EdgeInsets.symmetric(horizontal: 8.0),
        decoration: BoxDecoration(
          color:
              isSelected
                  ? studioTheme.accentCyan.withValues(alpha: 0.2)
                  : studioTheme.card,
          borderRadius: BorderRadius.circular(5.0),
          border: Border.all(
            color: isSelected ? activeCyan : studioTheme.divider,
            width: 0.8,
          ),
        ),
        child: Center(
          widthFactor: 1.0,
          child: Text(
            label,
            style: TextStyle(
              fontFamily: AppConstants.monoFontFamily,
              fontSize: 10.0,
              height: 1.0,
              fontFeatures: const <FontFeature>[FontFeature.tabularFigures()],
              color: isSelected ? activeCyan : studioTheme.secondaryText,
            ),
          ),
        ),
      ),
    );
  }

  Widget _buildTrackBtn(
    Key key,
    String label,
    TonaIcon icon,
    bool active,
    Color activeColor,
    VoidCallback onTap,
  ) {
    final studioTheme = _effectiveInspectorTheme(context);
    final isLight =
        studioTheme.mode == StudioThemeMode.abletonLight ||
        studioTheme.background.computeLuminance() > 0.45;
    final readableColor =
        (isLight && activeColor.computeLuminance() > 0.25)
            ? (Color.lerp(activeColor, const Color(0xFF0F172A), 0.42) ??
                activeColor)
            : activeColor;
    final activeFill = isLight ? readableColor : activeColor;
    final activeFg =
        activeFill.computeLuminance() < 0.38 ? Colors.white : Colors.black;
    return Expanded(
      child: ElevatedButton(
        key: key,
        onPressed: onTap,
        style: ElevatedButton.styleFrom(
          backgroundColor: active ? activeFill : studioTheme.card,
          foregroundColor: active ? activeFg : studioTheme.primaryText,
          minimumSize: const Size(0, 26.0),
          fixedSize: const Size.fromHeight(26.0),
          tapTargetSize: MaterialTapTargetSize.shrinkWrap,
          visualDensity: VisualDensity.compact,
          padding: const EdgeInsets.symmetric(horizontal: 4.0),
          shape: RoundedRectangleBorder(
            borderRadius: BorderRadius.circular(5.0),
            side: BorderSide(
              color: active ? activeFill : studioTheme.divider,
              width: 0.8,
            ),
          ),
        ),
        child: Row(
          mainAxisSize: MainAxisSize.min,
          children: <Widget>[
            TonaSvgIcon(
              icon,
              size: 10.5,
              color: active ? activeFg : studioTheme.secondaryText,
            ),
            const SizedBox(width: 2.5),
            Flexible(
              child: Text(
                label,
                maxLines: 1,
                softWrap: false,
                style: TextStyle(
                  fontFamily: AppConstants.monoFontFamily,
                  fontSize: 10.0,
                  height: 1.0,
                  fontFeatures: const <FontFeature>[
                    FontFeature.tabularFigures(),
                  ],
                  fontWeight: active ? FontWeight.w700 : FontWeight.w500,
                  color: active ? activeFg : studioTheme.primaryText,
                ),
              ),
            ),
          ],
        ),
      ),
    );
  }
}
