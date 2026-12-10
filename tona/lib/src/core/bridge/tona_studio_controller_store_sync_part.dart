part of 'tona_studio_controller.dart';

String _canonicalDeviceDisplayType(String effectId, String moduleType) {
  switch (effectId.trim().toLowerCase()) {
    case 'lpf' || 'lowpass':
      return 'LPF';
    case 'hpf' || 'highpass':
      return 'HPF';
    case 'bpf' || 'bandpass':
      return 'BPF';
    case 'eq':
      return 'EQ';
    case 'reverb':
      return 'Reverb';
    case 'delay':
      return 'Delay';
    case 'chorus':
      return 'Chorus';
    case 'flanger':
      return 'Flanger';
    case 'phaser':
      return 'Phaser';
    case 'drive' || 'distortion':
      return 'Drive';
    case 'compressor' || 'comp':
      return 'Compressor';
    default:
      return moduleType.isNotEmpty ? moduleType : effectId;
  }
}

extension TonaStudioControllerStoreSyncExt on TonaStudioController {
  String _resolveInstrumentDisplayType(InstrumentRoutingLens inst) {
    final snippet = TonaStudioControllerIntentLoweringExt.extractUtf8ByteSpan(
      _sourceCode,
      inst.declarationSpan.startByte,
      inst.declarationSpan.endByte,
    );
    if (snippet != null && snippet.isNotEmpty) {
      final eqIdx = snippet.indexOf('=');
      if (eqIdx >= 0) {
        final afterEq = snippet.substring(eqIdx + 1).trimLeft();
        final parenIdx = afterEq.indexOf('(');
        if (parenIdx > 0) {
          final ident = afterEq.substring(0, parenIdx).trim();
          if (ident.isNotEmpty && !ident.contains(' ')) return ident;
        }
      }
    }
    for (final rawLine in _sourceCode.split('\n')) {
      var line = rawLine.trimLeft();
      if (line.startsWith('let ')) line = line.substring(4).trimLeft();
      if (line.startsWith('synth ')) line = line.substring(6).trimLeft();
      if (!line.startsWith(inst.instrumentId)) continue;
      final rest = line.substring(inst.instrumentId.length).trimLeft();
      if (!rest.startsWith('=')) continue;
      final afterEq = rest.substring(1).trimLeft();
      final parenIdx = afterEq.indexOf('(');
      if (parenIdx > 0) {
        final ident = afterEq.substring(0, parenIdx).trim();
        if (ident.isNotEmpty && !ident.contains(' ')) return ident;
      }
    }
    return inst.moduleType;
  }

  /// Synchronizes `StudioStore` slices (`workspace`, `transport`, `tracksMixer`, `arrangement`, `devices`)
  /// from the current AST `_lens`, `_sourceCode`, `arrangementTrackStrips`, and `transport` (`MC.3`, `MC.6`, `M4.4`).
  void syncStoreSlicesFromCurrentState() {
    final changedSlices = <StudioSlice>[];

    final prevWs = store.workspaceSlice;
    WorkspaceSlice buildWs(SliceVersion v) => WorkspaceSlice(
      sliceVersion: v,
      codeText: _sourceCode,
      activeFile: _activeTrackFile,
      saveState: prevWs?.saveState,
    );
    if (prevWs == null || prevWs != buildWs(prevWs.sliceVersion)) {
      changedSlices.add(
        buildWs(SliceVersion((prevWs?.sliceVersion.value ?? 0) + 1)),
      );
    }

    final prevTr = store.transportSlice;
    final sigParts = transport.timeSignature.split('/');
    final tsNum = sigParts.length == 2 ? (int.tryParse(sigParts[0]) ?? 4) : 4;
    final tsDen = sigParts.length == 2 ? (int.tryParse(sigParts[1]) ?? 4) : 4;
    TransportSlice buildTr(SliceVersion v) => TransportSlice(
      sliceVersion: v,
      bpm: _lens.bpm > 0 ? _lens.bpm : transport.bpm,
      timeSignatureNumerator: tsNum,
      timeSignatureDenominator: tsDen,
      loopStart: Beat(transport.loopStartBeat),
      loopEnd: Beat(transport.loopEndBeat),
      loopEnabled: transport.loopEnabled,
      playhead: Beat(transport.playheadBeat),
      isPlaying: transport.isPlaying,
    );
    if (prevTr == null || prevTr != buildTr(prevTr.sliceVersion)) {
      changedSlices.add(
        buildTr(SliceVersion((prevTr?.sliceVersion.value ?? 0) + 1)),
      );
    }

    final strips = arrangementTrackStrips;
    final currentStripIds = <String>{for (final s in strips) s.trackId};
    if (_ergonomics.trackOrderOverride.isNotEmpty &&
        (_ergonomics.trackOrderOverride.length != currentStripIds.length ||
            !_ergonomics.trackOrderOverride.every(currentStripIds.contains))) {
      _ergonomics.trackOrderOverride.clear();
    }
    final mixerEntries = <TrackMixerEntry>[
      for (int i = 0; i < strips.length; i++)
        TrackMixerEntry(
          id: TrackId(i + 1),
          name: strips[i].trackId,
          trackType: 'synth',
          volume: Db(strips[i].volumeDb),
          pan: Pan(strips[i].pan),
          muted: strips[i].isMuted,
          soloed: strips[i].isSoloed,
          armed: strips[i].isArmed,
          sends: <Db>[Db(strips[i].sendADb), Db(strips[i].sendBDb)],
          colorHex:
              '#${(strips[i].color.toARGB32() & 0xFFFFFF).toRadixString(16).padLeft(6, '0').toUpperCase()}',
        ),
    ];
    final prevMix = store.tracksMixerSlice;
    TracksMixerSlice buildMix(SliceVersion v) =>
        TracksMixerSlice(sliceVersion: v, tracks: mixerEntries);
    if (prevMix == null || prevMix != buildMix(prevMix.sliceVersion)) {
      changedSlices.add(
        buildMix(SliceVersion((prevMix?.sliceVersion.value ?? 0) + 1)),
      );
    }

    final seqMixStates = <String, SequencerTrackMixState>{
      for (final s in strips)
        s.trackId: SequencerTrackMixState(
          volumeDb: s.volumeDb,
          pan: s.pan,
          isMuted: s.isMuted,
          isSoloed: s.isSoloed,
          clipWindows: <SequencerClipWindow>[
            for (final c in clipsForTrack(s.trackId))
              SequencerClipWindow(
                startBeat: c.startBeat,
                endBeat: c.startBeat + c.lengthBeats,
                gainDb: c.gainDb,
                isMuted: c.isMuted,
              ),
          ],
        ),
    };
    _sequencer.updateTrackMixStates(
      seqMixStates,
      masterVolumeDb: masterVolumeDb,
    );

    final activeBpb =
        _activeMeterBeatsPerBar > 0.0 ? _activeMeterBeatsPerBar : 4.0;
    final sectionSummaries = <SectionSummary>[
      for (int i = 0; i < _lens.sections.length; i++)
        SectionSummary(
          id: SectionId(i + 1),
          name: _lens.sections[i].name,
          lengthBars: (_lens.sections[i].durationBeats / activeBpb).clamp(
            0.25,
            512.0,
          ),
        ),
    ];
    final clipSummaries = <ClipSummary>[];
    for (int tIdx = 0; tIdx < strips.length; tIdx++) {
      final trackId = TrackId(tIdx + 1);
      final instName = strips[tIdx].trackId;
      final trackColorHex =
          '#${(strips[tIdx].color.toARGB32() & 0xFFFFFF).toRadixString(16).padLeft(6, '0').toUpperCase()}';
      if (arranger.hasTrackClipsFor(instName)) {
        for (final c in arranger.clipsForTrack(instName)) {
          final clipColor =
              (c.colorHex != null && c.colorHex!.trim().isNotEmpty)
                  ? c.colorHex!.trim()
                  : trackColorHex;
          clipSummaries.add(
            ClipSummary(
              id: ClipId(deterministicStudioClipId(instName, c.clipId)),
              trackId: trackId,
              name: c.label,
              start: Beat(c.startBeat),
              duration: Beat(c.durationBeats),
              slipOffset: Beat(c.slipOffsetBeats),
              gain: Db(c.gainDb),
              fadeIn: Beat(c.fadeInBeats),
              fadeOut: Beat(c.fadeOutBeats),
              muted: c.isMuted,
              colorHex: clipColor,
            ),
          );
        }
        continue;
      }
      bool addedSectionClips = false;
      for (final sec in _lens.sections) {
        if (sec.activeInstruments.contains(instName)) {
          final secClipName = '${instName}_${sec.name.replaceAll('#', '')}';
          clipSummaries.add(
            ClipSummary(
              id: ClipId(deterministicStudioClipId(instName, secClipName)),
              trackId: trackId,
              name: secClipName,
              start: Beat(sec.startBeat),
              duration: Beat(sec.durationBeats),
              slipOffset: const Beat(0.0),
              gain: const Db(0.0),
              fadeIn: const Beat(0.0),
              fadeOut: const Beat(0.0),
              muted: false,
              colorHex: trackColorHex,
            ),
          );
          addedSectionClips = true;
        }
      }
      if (!addedSectionClips) {
        final hasPattern =
            _lens.drumPatterns.any((d) => d.instrumentId == instName) ||
            _lens.melodicSequences.any((m) => m.instrumentId == instName);
        if (hasPattern) {
          final patClipName = '${instName}_clip';
          clipSummaries.add(
            ClipSummary(
              id: ClipId(deterministicStudioClipId(instName, patClipName)),
              trackId: trackId,
              name: patClipName,
              start: const Beat(0.0),
              duration: Beat(4.0 * activeBpb),
              slipOffset: const Beat(0.0),
              gain: const Db(0.0),
              fadeIn: const Beat(0.0),
              fadeOut: const Beat(0.0),
              muted: false,
              colorHex: trackColorHex,
            ),
          );
        }
      }
    }
    final prevArr = store.arrangementSlice;
    final rawMarkers = _lens.markers;
    final markerSummaries =
        rawMarkers.isNotEmpty
            ? <MarkerSummary>[
              for (final (int i, (double beat, String label))
                  in rawMarkers.indexed)
                MarkerSummary(
                  id: MarkerId(i + 1),
                  position: Beat(beat),
                  label: label,
                  colorHex: '#00E5FF',
                ),
            ]
            : ((_lens.sections.isNotEmpty || _sourceCode.contains('song {'))
                ? const <MarkerSummary>[]
                : (prevArr?.markers ?? const <MarkerSummary>[]));
    ArrangementSlice buildArr(SliceVersion v) => ArrangementSlice(
      sliceVersion: v,
      clips: clipSummaries,
      markers: markerSummaries,
      sections: sectionSummaries,
    );
    if (prevArr == null || prevArr != buildArr(prevArr.sliceVersion)) {
      changedSlices.add(
        buildArr(SliceVersion((prevArr?.sliceVersion.value ?? 0) + 1)),
      );
    }

    final trackDevicesList = <TrackDevicesEntry>[];
    for (int tIdx = 0; tIdx < _lens.instruments.length; tIdx++) {
      final inst = _lens.instruments[tIdx];
      final stripIdx = strips.indexWhere((s) => s.trackId == inst.instrumentId);
      final trackId = TrackId(stripIdx >= 0 ? stripIdx + 1 : tIdx + 1);
      final instDisplayType = _resolveInstrumentDisplayType(inst);
      final chain =
          _lens.deviceChains
              .where((c) => c.trackName == inst.instrumentId)
              .firstOrNull;
      final chainDevs =
          chain?.devices
              .where(
                (d) =>
                    d.methodName.toLowerCase() != 'slice' &&
                    d.methodName.toLowerCase() != 'chop',
              )
              .toList() ??
          const <ChainedDeviceLens>[];
      final effectiveFx = <ChainedEffectLens>[
        for (final d in chainDevs)
          ChainedEffectLens(
            effectId: d.methodName,
            moduleType:
                inst.effects
                    .where(
                      (fx) =>
                          fx.hopSpan.startByte == d.span.startByte ||
                          fx.effectId.toLowerCase() ==
                              d.methodName.toLowerCase(),
                    )
                    .firstOrNull
                    ?.moduleType ??
                d.methodName,
            hopSpan: d.span,
          ),
        for (final fx in inst.effects)
          if (!chainDevs.any((d) => d.span.startByte == fx.hopSpan.startByte) &&
              (chain == null ||
                  fx.hopSpan.startByte >= chain.declarationSpan.endByte ||
                  chainDevs.isEmpty))
            fx,
      ];

      final baseSpan =
          (chain != null && chain.baseSpan.endByte > chain.baseSpan.startByte)
              ? chain.baseSpan
              : inst.declarationSpan;
      final instValues =
          _lens.inCodeValues.where((v) {
            if (v.ownerId != inst.instrumentId || v.numericValue == null) {
              return false;
            }
            if (baseSpan.endByte > baseSpan.startByte &&
                (v.span.startByte < baseSpan.startByte ||
                    v.span.endByte > baseSpan.endByte)) {
              return false;
            }
            for (final fx in effectiveFx) {
              if (v.span.startByte >= fx.hopSpan.startByte &&
                  v.span.endByte <= fx.hopSpan.endByte) {
                return false;
              }
            }
            return true;
          }).toList();

      final instParams = <ParamEntry>[
        if (instValues.isEmpty &&
            effectiveFx.isNotEmpty &&
            instDisplayType.toLowerCase() != 'drum')
          const ParamEntry(id: ParamId(1), value: 0.35)
        else
          for (int pIdx = 0; pIdx < instValues.length; pIdx++)
            ParamEntry(
              id: ParamId(pIdx + 1),
              value: instValues[pIdx].numericValue!,
            ),
      ];

      final instDevId = DeviceId(tIdx * 100 + 101);
      final devices = <DeviceEntry>[
        DeviceEntry(
          id: instDevId,
          deviceType: instDisplayType,
          slotIndex: 0,
          bypassed:
              isModuleBypassed(inst.instrumentId) ||
              isModuleBypassed(instDisplayType) ||
              isModuleBypassed('${instDevId.value}'),
          params: instParams,
        ),
      ];

      for (int fIdx = 0; fIdx < effectiveFx.length; fIdx++) {
        final fx = effectiveFx[fIdx];
        final slotIdx = fIdx + 1;
        final devId = DeviceId(tIdx * 100 + 101 + slotIdx);
        final fxType = _canonicalDeviceDisplayType(fx.effectId, fx.moduleType);
        final fxValues =
            _lens.inCodeValues.where((v) {
              if (v.numericValue == null) return false;
              if (v.span.startByte >= fx.hopSpan.startByte &&
                  v.span.endByte <= fx.hopSpan.endByte) {
                return true;
              }
              return v.ownerId == fx.effectId;
            }).toList();
        final fxParams = <ParamEntry>[
          for (int pIdx = 0; pIdx < fxValues.length; pIdx++)
            ParamEntry(
              id: ParamId(pIdx + 1),
              value: fxValues[pIdx].numericValue!,
            ),
        ];
        devices.add(
          DeviceEntry(
            id: devId,
            deviceType: fxType,
            slotIndex: slotIdx,
            bypassed:
                chainDevs.any(
                  (d) =>
                      d.span.startByte == fx.hopSpan.startByte && d.isBypassed,
                ) ||
                isModuleBypassed(fx.effectId) ||
                isModuleBypassed(fxType) ||
                isModuleBypassed('${devId.value}'),
            params: fxParams,
          ),
        );
      }

      final prevTrackDev =
          store.devicesSlice?.trackDevices
              .where((t) => t.trackId == trackId)
              .firstOrNull;
      final prevMods = prevTrackDev?.modulators ?? const <ModulatorEntry>[];
      final parsedMods = <ModulatorEntry>[];
      int mId = 1;
      final prefix = '${inst.instrumentId}.';
      for (final tm in _lens.trackModulators) {
        final lowerKind = tm.kind.trim().toLowerCase();
        if (lowerKind == 'macro') continue;
        final targetParam = tm.targetParam;
        if (targetParam != null && targetParam.startsWith(prefix)) {
          final path = targetParam.substring(prefix.length).trim();
          final segments = path.split('.');
          final paramName = segments.last;
          DeviceId targetDevId = instDevId;
          DeviceEntry targetDev = devices.first;
          if (segments.length > 1) {
            final dName = segments.first.toLowerCase();
            final match =
                devices
                    .where(
                      (d) =>
                          d.deviceType.toLowerCase() == dName ||
                          sanitizeAlnum(d.deviceType) == sanitizeAlnum(dName),
                    )
                    .firstOrNull;
            if (match != null) {
              targetDevId = match.id;
              targetDev = match;
            }
          }
          final slotValues = resolveSlotInCodeValues(
            entry: targetDev,
            lens: _lens,
            trackName: inst.instrumentId,
          );
          final slotIdx = slotValues.indexWhere(
            (v) => v.paramName.toLowerCase() == paramName.toLowerCase(),
          );
          final specs = lookupDeviceParamSpecs(
            targetDev.deviceType,
            moduleCatalog,
          );
          final spec = findDeviceParamSpecByNameOrAlias(specs, paramName);
          final paramId =
              slotIdx >= 0
                  ? ParamId(slotIdx + 1)
                  : (spec != null
                      ? ParamId(spec.id)
                      : (paramName.toLowerCase() == 'resonance'
                          ? const ParamId(2)
                          : const ParamId(1)));
          final mType = lowerKind.contains('env') ? 'EnvFollow' : 'LFO';
          final rawDepthText = (tm.depthText ?? '').trim().toLowerCase();
          final parsedNum =
              rawDepthText.isNotEmpty
                  ? double.tryParse(_readLeadingNumToken(rawDepthText))
                  : null;
          final double dVal;
          if (parsedNum == null) {
            dVal = 0.5;
          } else if (rawDepthText.endsWith('khz')) {
            dVal = ((parsedNum * 1000.0) / 2400.0).clamp(-1.0, 1.0);
          } else if (rawDepthText.endsWith('hz')) {
            dVal = (parsedNum / 2400.0).clamp(-1.0, 1.0);
          } else if (rawDepthText.endsWith('%')) {
            dVal = (parsedNum / 100.0).clamp(-1.0, 1.0);
          } else {
            dVal = parsedNum.clamp(-1.0, 1.0);
          }
          parsedMods.add(
            ModulatorEntry(
              id: mId++,
              modulatorType: mType,
              targetDeviceId: targetDevId,
              targetParamId: paramId,
              depth: dVal,
            ),
          );
        }
      }
      List<ModulatorEntry> trackMods;
      if (parsedMods.isNotEmpty) {
        final matchedParsedIndices = <int>{};
        final merged = <ModulatorEntry>[];
        for (final existing in prevMods) {
          int? matchIdx;
          for (int i = 0; i < parsedMods.length; i++) {
            if (matchedParsedIndices.contains(i)) continue;
            final pm = parsedMods[i];
            final sameType =
                existing.modulatorType.toLowerCase() ==
                pm.modulatorType.toLowerCase();
            final sameParam = existing.targetParamId == pm.targetParamId;
            final sameDev =
                existing.targetDeviceId == pm.targetDeviceId ||
                (pm.targetDeviceId == instDevId &&
                    existing.targetDeviceId.value <= 1);
            if (sameType && sameParam && sameDev) {
              matchIdx = i;
              break;
            }
          }
          if (matchIdx != null) {
            matchedParsedIndices.add(matchIdx);
            final pm = parsedMods[matchIdx];
            merged.add(
              ModulatorEntry(
                id: existing.id,
                modulatorType: existing.modulatorType,
                targetDeviceId: existing.targetDeviceId,
                targetParamId: existing.targetParamId,
                depth: pm.depth,
              ),
            );
          } else {
            merged.add(existing);
          }
        }
        for (int i = 0; i < parsedMods.length; i++) {
          if (matchedParsedIndices.contains(i)) continue;
          final pm = parsedMods[i];
          final nextId =
              merged.isEmpty
                  ? 1
                  : (merged.map((ModulatorEntry m) => m.id).reduce(math.max) +
                      1);
          merged.add(
            ModulatorEntry(
              id: nextId,
              modulatorType: pm.modulatorType,
              targetDeviceId: pm.targetDeviceId,
              targetParamId: pm.targetParamId,
              depth: pm.depth,
            ),
          );
        }
        trackMods = merged;
      } else {
        trackMods = prevMods;
      }
      trackDevicesList.add(
        TrackDevicesEntry(
          trackId: trackId,
          devices: devices,
          modulators: trackMods,
          automationLanes:
              prevTrackDev?.automationLanes ?? const <AutomationLaneEntry>[],
        ),
      );
    }

    final prevDev = store.devicesSlice;
    DevicesSlice buildDev(SliceVersion v) =>
        DevicesSlice(sliceVersion: v, trackDevices: trackDevicesList);
    if (prevDev == null || prevDev != buildDev(prevDev.sliceVersion)) {
      changedSlices.add(
        buildDev(SliceVersion((prevDev?.sliceVersion.value ?? 0) + 1)),
      );
    }

    if (changedSlices.isNotEmpty) {
      store.applyDelta(
        StateDelta(rev: Rev(_revision), changedSlices: changedSlices),
      );
    }
  }

  void handleServerEnvelope(ServerEnvelope envelope) {
    final useWebClock = _telemetryTimer != null && !bridge.isNativeFfiBound;
    if (envelope is ServerEnvelopeRealtimeTelemetry && useWebClock) {
      return;
    }
    if (envelope is ServerEnvelopeStateDelta &&
        envelope.delta.lastAppliedClientSeq != null &&
        envelope.delta.lastAppliedClientSeq!.value <=
            _lastLoadScriptClientSeq) {
      return;
    }
    store.handleServerEnvelope(envelope);
    switch (envelope) {
      case ServerEnvelopeRealtimeTelemetry(
        :final playheadBeat,
        :final bpm,
        :final isPlaying,
        :final cpuLoad,
        :final peakDb,
        :final rmsDb,
        :final peakL,
        :final peakR,
        :final lufs,
        :final trackPeaks,
        :final activeSourceSpans,
      ):
        double dbToLinear(double db) =>
            !db.isFinite || db <= -99.0
                ? 0.0
                : math.pow(10.0, db / 20.0).toDouble().clamp(0.0, 1.0);
        final linearPeak = dbToLinear(peakDb.value);
        final linearRms = dbToLinear(rmsDb.value);
        final resolvedPeakL =
            (peakL != null && peakL.isFinite)
                ? peakL.clamp(0.0, 1.0).toDouble()
                : linearPeak;
        final resolvedPeakR =
            (peakR != null && peakR.isFinite)
                ? peakR.clamp(0.0, 1.0).toDouble()
                : linearPeak;
        final resolvedLufs =
            (lufs != null && lufs.isFinite) ? lufs : _telemetry.integratedLufs;
        final resolvedTrackPeaks =
            trackPeaks.isNotEmpty ? trackPeaks : _telemetry.trackPeaks;
        final preserveBeat = !isPlaying || !transport.isPlaying;
        final effectiveBeat =
            preserveBeat ? transport.playheadBeat : playheadBeat.value;
        final List<(int, int, double)> mappedSpans =
            activeSourceSpans.isNotEmpty
                ? activeSourceSpans
                    .where((s) => s.endByte > s.startByte)
                    .map((s) => (s.startByte, s.endByte, s.untilBeat))
                    .toList(growable: false)
                : (!preserveBeat && _telemetry.activeSourceSpans.isNotEmpty
                    ? _telemetry.activeSourceSpans
                        .where((sp) => sp.$3 > effectiveBeat)
                        .toList(growable: false)
                    : const <(int, int, double)>[]);
        final cpuPct =
            cpuLoad.isFinite
                ? (cpuLoad <= 1.0 ? cpuLoad * 100.0 : cpuLoad).clamp(0.0, 100.0)
                : 0.0;
        _telemetry = RuntimeTelemetryFrame(
          currentBeat: effectiveBeat,
          bpm: bpm,
          isRunning: transport.isPlaying,
          loopLengthBeats: _telemetry.loopLengthBeats,
          activeSection: _telemetry.activeSection,
          peakL: resolvedPeakL,
          peakR: resolvedPeakR,
          rmsL: linearRms,
          rmsR: linearRms,
          phaseCorrelation: _telemetry.phaseCorrelation,
          scopeSamples: _telemetry.scopeSamples,
          scopeSamplesL: _telemetry.scopeSamplesL,
          scopeSamplesR: _telemetry.scopeSamplesR,
          spectrumBins: _telemetry.spectrumBins,
          activeModulations: _telemetry.activeModulations,
          trackPeaks: resolvedTrackPeaks,
          activeSourceSpans: mappedSpans,
          cpuLoadPercent: cpuPct,
          shortTermLufs: resolvedLufs,
          integratedLufs: resolvedLufs,
        );
        telemetryNotifier.value = _telemetry;
        if (!preserveBeat) {
          transport.updateTelemetryBeat(playheadBeat.value);
        }
      case ServerEnvelopeSnapshot(:final rev, :final epochMs):
        _revision = math.max(_revision, rev.value);
        recordServerSync(
          epochMs > 0
              ? DateTime.fromMillisecondsSinceEpoch(epochMs)
              : DateTime.now(),
        );
      case ServerEnvelopeStateDelta(:final delta):
        recordServerSync();
        final prevRev = _revision;
        _revision = math.max(_revision, delta.rev.value);
        var hasWorkspaceSlice = false;
        for (final slice in delta.changedSlices) {
          if (slice is WorkspaceSlice) {
            hasWorkspaceSlice = true;
            if (slice.codeText.isNotEmpty && slice.codeText != _sourceCode) {
              _sourceCode = slice.codeText;
              _workspaceFileSources['main.tona'] = _sourceCode;
              detailEditor.setSampleChops(
                SampleChopLens.extractFromScript(_sourceCode),
              );
              _webAudio.loadScript(_sourceCode);
              if (bridge.isNativeFfiBound) {
                final isUndoOrRedoDelta =
                    delta.description == 'Undo' || delta.description == 'Redo';
                final curNative = bridge.executeNativeCommandSync(
                  const <String, dynamic>{'cmd': 'get_studio_state'},
                );
                final curNativeCode =
                    (curNative['code'] as String?) ??
                    (curNative['source'] as String?) ??
                    '';
                final resp =
                    curNativeCode == _sourceCode
                        ? curNative
                        : (isUndoOrRedoDelta
                            ? bridge.executeNativeCommandSync(<String, dynamic>{
                              'cmd': 'dispatch_studio_event',
                              'event': <String, dynamic>{
                                'event_kind':
                                    delta.description == 'Redo'
                                        ? 'redo'
                                        : 'jj_undo',
                              },
                            })
                            : bridge.executeNativeCommandSync(<String, dynamic>{
                              'cmd': 'load_script',
                              'code': _sourceCode,
                              'quantized': true,
                              'revision': _revision,
                            }));
                final rawClips = switch (resp['studio_state']) {
                  {'metadata': {'arrangement_clips': final Object? clips}} =>
                    clips,
                  _ => null,
                };
                if (rawClips is Map && rawClips.isNotEmpty) {
                  arranger.onScriptLoaded(_sourceCode);
                }
                _applyLoadScriptBridgeResponse(resp);
              } else if (webBridge != null) {
                unawaited(
                  webBridge!
                      .executeCommand(<String, dynamic>{
                        'cmd': 'load_script',
                        'code': _sourceCode,
                        'quantized': true,
                        'revision': _revision,
                      })
                      .then((Map<String, dynamic> resp) {
                        final rawClips = switch (resp['studio_state']) {
                          {
                            'metadata': {
                              'arrangement_clips': final Object? clips,
                            },
                          } =>
                            clips,
                          _ => null,
                        };
                        if (rawClips is Map && rawClips.isNotEmpty) {
                          arranger.onScriptLoaded(_sourceCode);
                        }
                        _applyLoadScriptBridgeResponse(resp);
                        syncStoreSlicesFromCurrentState();
                        notifyStudioChanged();
                      })
                      .catchError(
                        (Object err) => debugPrint(
                          '[TonaStudioStoreSync] Failed to refresh script on webBridge: $err',
                        ),
                      ),
                );
              }
              _syncAllViewModelsFromLensAndSource();
              _syncWorkspaceTrackFilesFromImports();
              if (isApplyingRemoteWsUpdate || isPendingRemoteWebBridgeSync) {
                syncLastSentMainSource(_sourceCode);
              } else {
                broadcastLocalSourceEditOverWsIfNeeded(
                  _sourceCode,
                  baseRevision: prevRev,
                );
              }
              if (webBridge != null) {
                browserStorageSetItem(
                  kStudioStorageActiveProjectKey,
                  webBridge!.projectId,
                );
                browserStorageSetItem(
                  studioStorageCodeKeyForProject(webBridge!.projectId),
                  _sourceCode,
                );
                browserStorageSetItem(
                  studioStorageRevKeyForProject(webBridge!.projectId),
                  '$_revision',
                );
              }
            }
            if (slice.saveState != null) _applySaveStatus(slice.saveState!);
          } else if (slice is TransportSlice) {
            final formattedBpm =
                (slice.bpm - slice.bpm.roundToDouble()).abs() < 0.05
                    ? '${slice.bpm.round()}'
                    : slice.bpm.toStringAsFixed(1);
            final updatedValues = <InCodeValueLens>[
              for (final v in _lens.inCodeValues)
                if (v.ownerId == 'global' &&
                    (v.paramName.toLowerCase() == 'bpm' ||
                        v.paramName.toLowerCase() == 'tempo'))
                  InCodeValueLens(
                    span: v.span,
                    kind: v.kind,
                    rawText: formattedBpm,
                    numericValue: slice.bpm,
                    unit: v.unit,
                    ownerId: v.ownerId,
                    paramName: v.paramName,
                    minVal: v.minVal,
                    maxVal: v.maxVal,
                    stepVal: v.stepVal,
                    defaultVal: v.defaultVal,
                    allowedTags: v.allowedTags,
                  )
                else
                  v,
            ];
            _lens = _lens.copyWith(bpm: slice.bpm, inCodeValues: updatedValues);
            arranger.syncBpm(slice.bpm);
            _webAudio.setBpm(slice.bpm);
          }
        }
        syncStoreSlicesFromCurrentState();
        if (hasWorkspaceSlice || delta.changedSlices.isEmpty) {
          notifyStudioChanged();
        }
      case ServerEnvelopeSaveStatusChanged(:final status):
        if (status is SaveStatusSynced || status is SaveStatusSavedLocal) {
          recordServerSync();
        }
        _applySaveStatus(status);
      default:
        break;
    }
  }

  void applySidechainRouting({
    required String targetTrack,
    required String sourceTrack,
    String? targetDevice,
  }) {
    if (targetTrack.isEmpty || sourceTrack.isEmpty) return;
    dispatchStudioEvent(<String, dynamic>{
      'event_kind': 'set_sidechain_source',
      'target_track': targetTrack,
      'source_track': sourceTrack,
      if (targetDevice != null && targetDevice.isNotEmpty)
        'target_device': targetDevice,
    });
    final isCleared = sourceTrack.trim().toLowerCase() == 'none';
    setHoverInfo(
      isCleared
          ? 'Sidechain: $targetTrack cleared (Off)'
          : 'Sidechain: $targetTrack <- $sourceTrack',
    );
  }
}
