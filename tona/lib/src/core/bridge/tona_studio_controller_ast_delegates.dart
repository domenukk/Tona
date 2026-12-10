part of 'tona_studio_controller.dart';

bool _lensValueBelongsToTrack(
  TonaDocumentLens lens,
  InCodeValueLens v,
  String targetTrack,
) {
  if (v.ownerId == targetTrack) return true;
  final inst =
      lens.instruments.where((i) => i.instrumentId == targetTrack).firstOrNull;
  final chain =
      lens.deviceChains.where((c) => c.trackName == targetTrack).firstOrNull;
  if (inst != null) {
    if (inst.declarationSpan.line > 0 &&
        v.span.line == inst.declarationSpan.line) {
      return true;
    }
    if (inst.declarationSpan.endByte > inst.declarationSpan.startByte &&
        v.span.startByte >= inst.declarationSpan.startByte &&
        v.span.endByte <= inst.declarationSpan.endByte) {
      return true;
    }
    final pipe = inst.pipeSpan;
    if (pipe != null &&
        pipe.endByte > pipe.startByte &&
        v.span.startByte >= pipe.startByte &&
        v.span.endByte <= pipe.endByte) {
      return true;
    }
    if (inst.effects.any(
      (fx) =>
          (fx.hopSpan.endByte > fx.hopSpan.startByte && v.span.endByte > 0)
              ? (v.span.startByte >= fx.hopSpan.startByte &&
                  v.span.endByte <= fx.hopSpan.endByte)
              : ((fx.hopSpan.line > 0 && v.span.line > 0)
                  ? (v.span.line == fx.hopSpan.line)
                  : ((inst.declarationSpan.line > 0 && v.span.line > 0)
                      ? (v.span.line == inst.declarationSpan.line)
                      : (fx.effectId == v.ownerId ||
                          fx.moduleType.toLowerCase() ==
                              v.ownerId.toLowerCase()))),
    )) {
      return true;
    }
  }
  if (chain != null && v.span.endByte > 0) {
    if (v.span.startByte >= chain.baseSpan.startByte &&
        v.span.endByte <= chain.baseSpan.endByte) {
      return true;
    }
    if (chain.devices.any(
      (d) =>
          v.span.startByte >= d.span.startByte &&
          v.span.endByte <= d.span.endByte,
    )) {
      return true;
    }
  }
  return false;
}

const double _kMinCollabFreqHz = 20.0;
const double _kMaxCollabFreqHz = 20000.0;
const double _kCollabFreqDecadeSpan = 1000.0;
const String _kGeneratorSourceSuffix = '_src';

const Set<String> _kFxOnlyStagePrefixes = <String>{
  'reverb',
  'spacereverb',
  'delay',
  'chorus',
  'flanger',
  'phaser',
  'eq',
  'eqeight',
  'parametriceq',
  'compressor',
  'comp',
  'limiter',
  'gate',
};

const Set<String> _kGeneratorPreferredLeafParams = <String>{
  'cutoff',
  'freq',
  'frequency',
  'hpf',
  'lpf',
  'resonance',
  'res',
  'drive',
  'detune',
  'unison',
  'attack',
  'decay',
  'sustain',
  'release',
  'sub',
  'morph',
  'wavetable_pos',
  'index',
  'ratio',
  'waveform',
};

/// Maps a normalized `[0.0, 1.0]` collaborator frequency control logarithmically onto
/// `[20.0, 20000.0]` Hz (`20.0 * 1000^v`), preserving already-denormalized Hz inputs (`> 1.0`).
double mapNormalizedCollabFrequencyHz(double rawValue, {String rawUnit = ''}) {
  final parsedUnit = TonaUnit.parse(rawUnit);
  if (parsedUnit == TonaUnit.khz && rawValue > 0.0 && rawValue <= 20.0) {
    return (rawValue * TonaUnit.khzToHzScale).clamp(
      _kMinCollabFreqHz,
      _kMaxCollabFreqHz,
    );
  }
  if (rawValue <= 1.0 && parsedUnit != TonaUnit.hz) {
    final clampedNorm = rawValue.clamp(0.0, 1.0);
    return (_kMinCollabFreqHz * math.pow(_kCollabFreqDecadeSpan, clampedNorm))
        .toDouble()
        .clamp(_kMinCollabFreqHz, _kMaxCollabFreqHz);
  }
  return rawValue.clamp(_kMinCollabFreqHz, _kMaxCollabFreqHz);
}

/// Inverse logarithmic mapping from `[20.0, 20000.0]` Hz onto normalized `[0.0, 1.0]`.
double normalizeCollabFrequencyToUnit(double hz) {
  final clamped = hz.clamp(_kMinCollabFreqHz, _kMaxCollabFreqHz);
  return (math.log(clamped / _kMinCollabFreqHz) /
          math.log(_kCollabFreqDecadeSpan))
      .clamp(0.0, 1.0);
}

/// Formats a collaborator knob/slidie value with human-readable units (`Hz`/`kHz`, `%`, `dB`, `ms`/`s`, `BPM`).
String formatCollabSlidieValue(
  String rawParamName,
  double rawValue, {
  String rawUnit = '',
}) {
  final lower = rawParamName.trim().toLowerCase();
  final leaf =
      lower.contains('.') ? lower.substring(lower.lastIndexOf('.') + 1) : lower;
  final parsedUnit = TonaUnit.parse(rawUnit);
  if (leaf == 'bpm' || leaf == 'tempo') {
    return '${rawValue.toStringAsFixed(1)} ${TonaUnit.bpm.symbol}';
  }
  if (leaf.contains('cutoff') ||
      leaf == 'freq' ||
      leaf == 'frequency' ||
      leaf == 'hpf' ||
      leaf == 'lpf' ||
      parsedUnit.isFrequency) {
    final hz = mapNormalizedCollabFrequencyHz(rawValue, rawUnit: rawUnit);
    return hz >= TonaUnit.hzToKhzThreshold
        ? '${(hz * TonaUnit.hzToKhzScale).toStringAsFixed(1)} ${TonaUnit.khz.symbol}'
        : '${hz.round()} ${TonaUnit.hz.symbol}';
  }
  if (parsedUnit == TonaUnit.db ||
      leaf.endsWith('_db') ||
      leaf == 'gain_db' ||
      leaf == 'volume_db') {
    final db =
        (rawValue >= 0.0 && rawValue <= 1.0 && parsedUnit != TonaUnit.db)
            ? (-60.0 + rawValue * 72.0)
            : rawValue;
    return '${db.toStringAsFixed(1)} ${TonaUnit.db.symbol}';
  }
  if (parsedUnit == TonaUnit.ms) {
    return rawValue >= TonaUnit.msToSecondsThreshold
        ? '${(rawValue * TonaUnit.msToSecondsScale).toStringAsFixed(2)} ${TonaUnit.seconds.symbol}'
        : '${rawValue.round()} ${TonaUnit.ms.symbol}';
  }
  if (parsedUnit == TonaUnit.seconds || leaf == 'attack' || leaf == 'release') {
    final sec = rawValue.clamp(0.0, TonaUnit.secondsMaxBoundForMsHeuristic);
    return sec >= 1.0
        ? '${sec.toStringAsFixed(2)} ${TonaUnit.seconds.symbol}'
        : '${(sec * TonaUnit.secondsToMsScale).round()} ${TonaUnit.ms.symbol}';
  }
  if (parsedUnit == TonaUnit.percent ||
      leaf.contains('resonance') ||
      leaf == 'res' ||
      leaf.contains('drive') ||
      leaf == 'mix' ||
      leaf == 'reverb_mix' ||
      leaf == 'sustain' ||
      leaf == 'depth' ||
      leaf == 'feedback') {
    final pct =
        (parsedUnit == TonaUnit.percent && rawValue > 1.0)
            ? rawValue.round()
            : (rawValue.clamp(0.0, 1.0) * 100.0).round();
    return '$pct${TonaUnit.percent.symbol}';
  }
  return parsedUnit != TonaUnit.normalized
      ? '${rawValue.toStringAsFixed(1)} $rawUnit'
      : rawValue.toStringAsFixed(2);
}

/// Extension on [TonaStudioController] for AST surgical rewriting, parameter setting,
/// multi-take comp promotion, and touch automation envelopes (`Track MC.6`).
extension TonaStudioControllerAstDelegates on TonaStudioController {
  /// Resolves `<track>_src` when `<track>` has chained FX (or an explicit `<track>_src` node)
  /// and the parameter targets the track's root generator rather than an explicit FX stage.
  String resolveGeneratorNodeTargetForTrack(
    String nodeName, {
    String rawParamName = '',
    bool preferSrcWhenFxChained = false,
  }) {
    final clean = nodeName.trim();
    if (clean.isEmpty ||
        clean == 'master' ||
        clean == 'global' ||
        clean == 'macro' ||
        clean == 'video' ||
        clean.contains('_fx_') ||
        clean.endsWith(_kGeneratorSourceSuffix)) {
      return clean;
    }
    final explicitSrc = '$clean$_kGeneratorSourceSuffix';
    if (_lens.instruments.any(
      (i) => i.instrumentId.toLowerCase() == explicitSrc.toLowerCase(),
    )) {
      return explicitSrc;
    }
    if (!preferSrcWhenFxChained) {
      return clean;
    }
    final parts = rawParamName.trim().toLowerCase().split('.');
    if (parts.length >= 3 && _kFxOnlyStagePrefixes.contains(parts[1])) {
      return clean;
    }
    final leaf = parts.isNotEmpty ? parts.last : '';
    if (!_kGeneratorPreferredLeafParams.contains(leaf)) {
      return clean;
    }
    final inst =
        _lens.instruments
            .where((i) => i.instrumentId.toLowerCase() == clean.toLowerCase())
            .firstOrNull;
    final chain =
        _lens.deviceChains
            .where((c) => c.trackName.toLowerCase() == clean.toLowerCase())
            .firstOrNull;
    final hasFxChain =
        (inst != null && inst.effects.isNotEmpty) ||
        (chain != null && chain.devices.isNotEmpty);
    return hasFxChain ? explicitSrc : clean;
  }

  /// Resolves the target track/node, leaf parameter, and active-rack sync flag for a remote slidie.
  ({String targetNode, String leafParam, bool shouldUpdateActiveDeviceChain})
  resolveRemoteSlidieTarget({
    required String peerId,
    required String rawParamName,
    String? presenceTrackHint,
  }) {
    const genericPrefixes = <String>{
      'lpf',
      'hpf',
      'bpf',
      'filter',
      'reverb',
      'delay',
      'distortion',
      'drive',
      'chorus',
      'flanger',
      'phaser',
      'eq',
      'compressor',
      'comp',
      'global',
      'master',
    };
    final trimmed = rawParamName.trim();
    String? explicitTrack;
    String leafParam = trimmed;
    final lastDot = trimmed.lastIndexOf('.');
    if (lastDot >= 0 && lastDot + 1 < trimmed.length) {
      leafParam = trimmed.substring(lastDot + 1).trim();
    }
    final dotIdx = trimmed.indexOf('.');
    if (dotIdx > 0) {
      final candidateTrack = trimmed.substring(0, dotIdx).trim();
      final lowerCandidate = candidateTrack.toLowerCase();
      final matchesKnownTrack =
          arrangementTrackStrips.any(
            (s) => s.trackId.toLowerCase() == lowerCandidate,
          ) ||
          lens.instruments.any(
            (i) => i.instrumentId.toLowerCase() == lowerCandidate,
          ) ||
          (store.tracksMixerSlice?.tracks.any(
                (t) => t.name.toLowerCase() == lowerCandidate,
              ) ??
              false);
      if (matchesKnownTrack ||
          StudioNodeKeys.isMasterNode(candidateTrack) ||
          !genericPrefixes.contains(lowerCandidate)) {
        explicitTrack = candidateTrack;
      }
    }
    if ((explicitTrack == null || explicitTrack.isEmpty) &&
        presenceTrackHint != null &&
        presenceTrackHint.isNotEmpty &&
        presenceTrackHint.toLowerCase() != 'global') {
      explicitTrack = presenceTrackHint;
    }
    if (explicitTrack == null || explicitTrack.isEmpty) {
      final peerEntry = peers.where((p) => p.peerId == peerId).firstOrNull;
      final peerInst = peerEntry?.activeInstrument?.trim();
      if (peerInst != null &&
          peerInst.isNotEmpty &&
          peerInst.toLowerCase() != 'global') {
        explicitTrack = peerInst;
      }
    }
    final targetNode =
        (explicitTrack != null && explicitTrack.isNotEmpty)
            ? explicitTrack
            : resolveActiveTargetNodeName();
    final activeLocalTrack = selectedInstrumentId?.trim();
    String baseTrackOf(String nodeId) {
      final low = nodeId.toLowerCase();
      final fxIdx = low.indexOf('_fx_');
      return fxIdx > 0 ? low.substring(0, fxIdx) : low;
    }

    final shouldUpdateActiveDeviceChain =
        explicitTrack == null ||
        explicitTrack.isEmpty ||
        activeLocalTrack == null ||
        activeLocalTrack.isEmpty ||
        baseTrackOf(explicitTrack) == activeLocalTrack.toLowerCase();
    return (
      targetNode: targetNode,
      leafParam: leafParam.isNotEmpty ? leafParam : trimmed,
      shouldUpdateActiveDeviceChain: shouldUpdateActiveDeviceChain,
    );
  }

  void promoteTakeSliceToComp({
    required String trackId,
    required double startBeat,
    required double durationBeats,
    int? takeIndex,
    String? takeId,
    double? offsetBeats,
    double? crossfadeMs,
  }) {
    final tid =
        takeId ?? (takeIndex != null ? 'take_${takeIndex + 1}' : 'take_1');
    arranger.splitArrangementClipAtBeat(tid, startBeat);
  }

  void commitTouchAutomationEnvelope({
    String? trackId,
    String? targetId,
    String? parameterName,
    String? paramName,
    List<Offset>? points,
    List<AutomationBreakpoint>? breakpoints,
  }) {
    final tid =
        trackId ??
        targetId ??
        selectedArrangementTrackId ??
        selectedInstrumentId;
    if (tid == null || tid.isEmpty) {
      debugPrint(
        '[TonaStudioController] commitTouchAutomationEnvelope: No target track selected; aborting envelope commit.',
      );
      return;
    }
    final pName = parameterName ?? paramName ?? 'cutoff';
    final pts =
        points ??
        breakpoints?.map((b) => Offset(b.beat, b.value)).toList() ??
        const <Offset>[];
    final bps =
        breakpoints ??
        pts.map((p) => AutomationBreakpoint(beat: p.dx, value: p.dy)).toList();
    dispatchStudioEvent(<String, dynamic>{
      'event_kind': 'commit_touch_automation_envelope',
      'track_id': tid,
      'param_name': pName,
      'points': <List<double>>[
        for (final bp in bps) <double>[bp.beat, bp.value],
      ],
    });
  }

  InCodeValueLens? _resolveScopedDriveLens(String? trackId) {
    final scopedTrack =
        (trackId != null && trackId.isNotEmpty)
            ? trackId
            : ((selectedInstrumentId != null &&
                    selectedInstrumentId!.isNotEmpty)
                ? selectedInstrumentId
                : null);
    if (scopedTrack == null) return _findTrackParamLens('drive');
    final direct =
        _lens.inCodeValues
            .where(
              (InCodeValueLens v) =>
                  _lensValueBelongsToTrack(_lens, v, scopedTrack) &&
                  v.paramName.toLowerCase() == 'drive',
            )
            .firstOrNull;
    final candidate =
        direct ?? _findTrackParamLens('drive', trackIdOverride: scopedTrack);
    return (candidate != null &&
            _lensValueBelongsToTrack(_lens, candidate, scopedTrack))
        ? candidate
        : null;
  }

  void updateActiveDeviceDriveLive(double val, {String? trackId}) {
    if (activeSessionRole == SessionRole.commentOnly ||
        activeSessionRole == SessionRole.readOnlyViewer) {
      return;
    }
    final clamped = val.clamp(0.0, 1.0);
    deviceChain.updateActiveDeviceDriveLive(clamped);
    final driveLens = _resolveScopedDriveLens(trackId);
    final rawNode =
        trackId ?? driveLens?.ownerId ?? resolveActiveTargetNodeName();
    final nodeName = resolveGeneratorNodeTargetForTrack(
      rawNode,
      rawParamName: 'drive',
    );
    setLiveNodeParameter(nodeName, 'drive', clamped);
    if (isWsSessionConnected && !isApplyingRemoteWsUpdate) {
      scrubTrackDeviceKnobLive(
        trackId: rawNode,
        deviceIdx: 0,
        paramId: 'drive',
        normalizedValue: clamped,
        formattedValue: formatCollabSlidieValue('drive', clamped),
      );
    }
  }

  void updateActiveDeviceDrive(double val, {String? trackId}) {
    if (activeSessionRole == SessionRole.commentOnly ||
        activeSessionRole == SessionRole.readOnlyViewer) {
      return;
    }
    final clamped = val.clamp(0.0, 1.0);
    deviceChain.updateActiveDeviceDrive(clamped);
    final driveLens = _resolveScopedDriveLens(trackId);
    final nodeName =
        trackId ?? driveLens?.ownerId ?? resolveActiveTargetNodeName();
    setLiveNodeParameter(nodeName, 'drive', clamped);
    _webAudio.setSynthParams(
      attackMs: deviceChain.activeAdsrAttackMs.toDouble(),
      decayMs: deviceChain.activeAdsrDecayMs.toDouble(),
      sustain: deviceChain.activeAdsrSustainNorm,
      releaseMs: deviceChain.activeAdsrReleaseMs.toDouble(),
      drive: clamped,
      reverbMix: deviceChain.activeDeviceReverbMix,
    );
    if (driveLens != null) {
      scrubInCodeValue(driveLens, clamped);
      return;
    }
    final hasAnyTracks =
        lens.instruments.isNotEmpty ||
        (store.mixerSlice?.tracks.isNotEmpty ?? false) ||
        (store.devicesSlice?.trackDevices.isNotEmpty ?? false);
    final target =
        trackId ??
        (hasAnyTracks ? selectedInstrumentId : null) ??
        selectedArrangementTrackId ??
        '';
    if (!hasAnyTracks || target.isEmpty) {
      debugPrint(
        '[TonaStudioController] updateActiveDeviceDrive: No target track selected; aborting drive update.',
      );
      return;
    }

    final targetTrackId = resolveTrackIdForDevice(target);
    final slice = store.devicesSlice;
    final trackEntry =
        slice?.trackDevices
            .where((t) => t.trackId == targetTrackId)
            .firstOrNull;
    final driveDevice =
        trackEntry?.devices
            .where(
              (d) =>
                  d.deviceType.toUpperCase().contains('DRIVE') ||
                  d.deviceType.toUpperCase().contains('DISTORTION') ||
                  d.deviceType.toUpperCase().contains('OVERDRIVE') ||
                  d.deviceType.toUpperCase().contains('SATURAT'),
            )
            .firstOrNull;

    if (driveDevice != null) {
      final param =
          driveDevice.params
              .where((p) => p.id == const ParamId(3))
              .firstOrNull ??
          driveDevice.params.firstOrNull;
      final paramId = param?.id ?? const ParamId(3);
      postIntent(
        StudioIntentSetDeviceParam(
          trackId: targetTrackId,
          deviceId: driveDevice.id,
          paramId: paramId,
          value: clamped,
        ),
      );
    } else {
      // No drive value and no drive device on this track: lower to `<track>.drive(<value>)`
      // (a guessed device/param slot would scrub an unrelated value such as cutoff or room).
      dispatchStudioEvent(<String, dynamic>{
        'event_kind': 'set_track_drive',
        'track_id': target,
        'drive': clamped,
      });
    }
  }

  InCodeValueLens? _resolveScopedCutoffLens(String? trackId) {
    final scopedTrack =
        (trackId != null && trackId.isNotEmpty)
            ? trackId
            : ((selectedInstrumentId != null &&
                    selectedInstrumentId!.isNotEmpty)
                ? selectedInstrumentId
                : null);
    if (scopedTrack == null) return activeCutoffLens;
    final direct =
        _lens.inCodeValues
            .where(
              (InCodeValueLens v) =>
                  _lensValueBelongsToTrack(_lens, v, scopedTrack) &&
                  v.paramName.toLowerCase() == 'cutoff',
            )
            .firstOrNull;
    final candidate = direct ?? cutoffLensForTrack(scopedTrack);
    return (candidate != null &&
            _lensValueBelongsToTrack(_lens, candidate, scopedTrack))
        ? candidate
        : null;
  }

  void updateActiveTrackFilterCutoffHzLive(double hz, {String? trackId}) {
    if (activeSessionRole == SessionRole.commentOnly ||
        activeSessionRole == SessionRole.readOnlyViewer) {
      return;
    }
    final clamped = hz.clamp(_kMinCollabFreqHz, _kMaxCollabFreqHz);
    deviceChain.updateActiveTrackFilterCutoffHzLive(clamped);
    final lensItem = _resolveScopedCutoffLens(trackId);
    final rawNode =
        trackId ?? lensItem?.ownerId ?? resolveActiveTargetNodeName();
    final nodeName = resolveGeneratorNodeTargetForTrack(
      rawNode,
      rawParamName: 'cutoff',
    );
    setLiveNodeParameter(nodeName, 'cutoff', clamped);
    if (isWsSessionConnected && !isApplyingRemoteWsUpdate) {
      scrubTrackDeviceKnobLive(
        trackId: rawNode,
        deviceIdx: 0,
        paramId: 'lpf.cutoff',
        normalizedValue: normalizeCollabFrequencyToUnit(clamped),
        formattedValue: formatCollabSlidieValue(
          StudioParamKeys.cutoff,
          clamped,
          rawUnit: 'Hz',
        ),
      );
    }
  }

  void updateActiveTrackFilterCutoffHz(double hz, {String? trackId}) {
    if (activeSessionRole == SessionRole.commentOnly ||
        activeSessionRole == SessionRole.readOnlyViewer) {
      return;
    }
    final clamped = hz.clamp(20.0, 20000.0);
    deviceChain.updateActiveTrackFilterCutoffHz(clamped);
    final lensItem = _resolveScopedCutoffLens(trackId);
    final nodeName =
        trackId ?? lensItem?.ownerId ?? resolveActiveTargetNodeName();
    setLiveNodeParameter(nodeName, 'cutoff', clamped);
    _webAudio.setFilterCutoff(clamped);
    if (lensItem != null) {
      scrubInCodeValue(lensItem, clamped);
      return;
    }
    final hasAnyTracks =
        lens.instruments.isNotEmpty ||
        (store.mixerSlice?.tracks.isNotEmpty ?? false) ||
        (store.devicesSlice?.trackDevices.isNotEmpty ?? false);
    final target =
        trackId ??
        (hasAnyTracks ? selectedInstrumentId : null) ??
        selectedArrangementTrackId ??
        '';
    if (!hasAnyTracks || target.isEmpty) {
      debugPrint(
        '[TonaStudioController] updateActiveTrackFilterCutoffHz: No target track selected; aborting cutoff update.',
      );
      return;
    }

    final targetTrackId = resolveTrackIdForDevice(target);
    final slice = store.devicesSlice;
    final trackEntry =
        slice?.trackDevices
            .where((t) => t.trackId == targetTrackId)
            .firstOrNull;
    final filterDevice =
        trackEntry?.devices
            .where(
              (d) =>
                  d.deviceType.toUpperCase().contains('LPF') ||
                  d.deviceType.toUpperCase().contains('FILTER'),
            )
            .firstOrNull;

    if (filterDevice != null) {
      final paramId = filterDevice.params.firstOrNull?.id ?? const ParamId(1);
      postIntent(
        StudioIntentSetDeviceParam(
          trackId: targetTrackId,
          deviceId: filterDevice.id,
          paramId: paramId,
          value: hz,
        ),
      );
    } else {
      final hasMatchingDeviceType =
          trackEntry?.devices.any(
            (d) => d.deviceType.toLowerCase() == target.toLowerCase(),
          ) ??
          false;
      postIntent(
        StudioIntentSetDeviceParam(
          trackId: targetTrackId,
          deviceId: resolveDeviceIdForModule(
            target,
            targetTrackId,
            deviceIndex:
                (!hasMatchingDeviceType &&
                        (trackEntry?.devices.isNotEmpty ?? false))
                    ? 0
                    : null,
          ),
          paramId: const ParamId(1),
          value: hz,
        ),
      );
    }
  }

  void updateActiveDeviceCutoff(double hz, {String? trackId}) =>
      updateActiveTrackFilterCutoffHz(hz, trackId: trackId);

  void setMacroRackMode({
    required String trackId,
    required MacroRackRoutingMode mode,
  }) {
    deviceChain.setMacroRackMode(trackId: trackId, mode: mode);
    dispatchStudioEvent(<String, dynamic>{
      'event_kind': 'set_track_macro_rack_mode',
      'track_id': trackId,
      'mode': mode.wireValue,
    });
    notifyStudioChanged();
  }

  void insertFxIntoTrack({
    required String trackName,
    required String effectType,
    int? slotIndex,
  }) => insertEffect(
    instrumentId: trackName,
    effectModule: effectType,
    slotIndex: slotIndex,
  );

  String _resolveTrackNameForIntent(TrackId trackId) {
    final idx = trackId.value - 1;
    final strips = arrangementTrackStrips;
    if (idx >= 0 && idx < strips.length && strips[idx].trackId.isNotEmpty) {
      return strips[idx].trackId;
    }
    if (idx >= 0 &&
        idx < _lens.instruments.length &&
        _lens.instruments[idx].instrumentId.isNotEmpty) {
      return _lens.instruments[idx].instrumentId;
    }
    final mixerTracks = store.tracksMixerSlice?.tracks;
    if (mixerTracks != null) {
      final match = mixerTracks.where((t) => t.id == trackId).firstOrNull;
      if (match != null && match.name.isNotEmpty) {
        return match.name;
      }
      if (idx >= 0 &&
          idx < mixerTracks.length &&
          mixerTracks[idx].name.isNotEmpty) {
        return mixerTracks[idx].name;
      }
    }
    return 'track_${trackId.value}';
  }
}
