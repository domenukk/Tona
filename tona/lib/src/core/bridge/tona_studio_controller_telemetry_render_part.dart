part of 'tona_studio_controller.dart';

const double _kMidiClockPpqn = 24.0;
const int _kMidiClockMaxBurstPulses = 24;
const List<int> _kMidiClockPulseBytes = <int>[0xF8];
const String _kMidiClockTargetDeviceId = 'MidiClock';

final Expando<int> _lastMidiClockPulseByController = Expando<int>(
  'TonaLastMidiClockPulse',
);

extension TonaStudioControllerTelemetryRenderExt on TonaStudioController {
  void _emitMidiClockPulsesIfEnabled(double currentBeat) {
    if (!isPlaying || !preferences.midi.sendMidiClock) {
      _lastMidiClockPulseByController[this] = null;
      return;
    }
    final pulseIdx = (currentBeat * _kMidiClockPpqn).floor();
    final prevIdx = _lastMidiClockPulseByController[this];
    _lastMidiClockPulseByController[this] = pulseIdx;
    if (prevIdx == null) {
      MidiHardwareService.instance.sendRawBytes(
        _kMidiClockPulseBytes,
        targetDeviceId: _kMidiClockTargetDeviceId,
      );
      return;
    }
    int delta = pulseIdx - prevIdx;
    if (delta < 0) {
      // Loop wrap boundary: compute wrapped pulse advance cleanly (`P1-5`).
      final loopBeats =
          transport.loopEnabled
              ? math.max(1.0, transport.loopEndBeat - transport.loopStartBeat)
              : math.max(1.0, _telemetry.loopLengthBeats);
      final loopPulses = (loopBeats * _kMidiClockPpqn).round();
      delta = (pulseIdx - prevIdx + loopPulses).clamp(
        0,
        _kMidiClockMaxBurstPulses,
      );
    }
    if (delta > 0 && delta <= _kMidiClockMaxBurstPulses) {
      for (int i = 0; i < delta; i++) {
        MidiHardwareService.instance.sendRawBytes(
          _kMidiClockPulseBytes,
          targetDeviceId: _kMidiClockTargetDeviceId,
        );
      }
    }
  }

  void _onPeriodicTelemetryTimerTick() {
    if (_isDisposed || _appBackgroundPaused) return;
    if (isPlaying) {
      _postStopSettleTicksRemaining = 2;
      stepAudioAndCaptureTelemetry();
      _emitMidiClockPulsesIfEnabled(_telemetry.currentBeat);
      return;
    }
    _lastMidiClockPulseByController[this] = null;
    if (_postStopSettleTicksRemaining > 0) {
      _postStopSettleTicksRemaining -= 1;
      stepAudioAndCaptureTelemetry();
      return;
    }
    // Check if an audition/preview note posted a new binary telemetry frame while stopped.
    final bin = _webAudio.binaryTelemetryProvider;
    if (bin != null) {
      final seq = bin.getTelemetrySequence();
      if (seq > 0 && seq != _lastWebTelemetrySeq) {
        stepAudioAndCaptureTelemetry();
      }
    }
  }

  void startSixtyFpsTelemetry() {
    _telemetryTimer?.cancel();
    _playbackStopwatch
      ..reset()
      ..start();
    _webAudio.setPlaying(isPlaying, _lens.bpm);
    final interval =
        kIsWeb && AppConstants.telemetryTickInterval.inMilliseconds < 32
            ? const Duration(milliseconds: 33)
            : AppConstants.telemetryTickInterval;
    _telemetryInterval = interval;
    _telemetryTimer = Timer.periodic(interval, (_) {
      _onPeriodicTelemetryTimerTick();
    });
  }

  void stopSixtyFpsTelemetry() {
    _telemetryTimer?.cancel();
    _telemetryTimer = null;
    _playbackStopwatch.stop();
  }

  String? _resolveActiveSectionAtBeat(double beat) {
    final sections = _lens.sections;
    if (sections.isEmpty) return null;
    double total = 0.0;
    for (int i = 0; i < sections.length; i++) {
      final end = sections[i].startBeat + sections[i].durationBeats;
      if (end > total) total = end;
    }
    final lookup = total > 0.0 ? ((beat % total) + total) % total : beat;
    for (int i = 0; i < sections.length; i++) {
      final sec = sections[i];
      if (lookup >= sec.startBeat &&
          lookup < sec.startBeat + sec.durationBeats) {
        return sec.name;
      }
    }
    return sections.first.name;
  }

  void stepAudioAndCaptureTelemetry({
    int frames = 256,
    int? simulatedElapsedMicros,
  }) {
    final effectiveFrames =
        simulatedElapsedMicros != null
            ? ((simulatedElapsedMicros / 1000000.0) *
                    AppConstants.defaultSampleRate)
                .round()
                .clamp(1, 44100)
            : frames;
    double? exactBeat;
    final rawLoop =
        _lens.sections.isNotEmpty
            ? _lens.sections.last.startBeat + _lens.sections.last.durationBeats
            : _telemetry.loopLengthBeats;
    final loopLen = rawLoop <= 0.0 ? 16.0 : rawLoop;
    final hwBeat = _webAudio.getAudioClockBeat();
    if (hwBeat != null && hwBeat >= 0.0) {
      exactBeat =
          transport.loopEnabled
              ? transport.wrapBeatIfLooping(hwBeat)
              : hwBeat % loopLen;
      _anchorBeat = exactBeat;
      _totalRealtimeMicros = 0;
    } else if (simulatedElapsedMicros != null) {
      if (isPlaying) _totalRealtimeMicros += simulatedElapsedMicros;
      final elapsedSec = _totalRealtimeMicros / 1000000.0;
      final rawBeat = _anchorBeat + elapsedSec * (_lens.bpm / 60.0);
      exactBeat =
          transport.loopEnabled
              ? transport.wrapBeatIfLooping(rawBeat)
              : rawBeat % loopLen;
    }
    bool telemetryPayloadChanged = true;
    final binProvider =
        bridge.isNativeFfiBound ? null : _webAudio.binaryTelemetryProvider;
    if (bridge.isNativeFfiBound) {
      final resp = bridge.executeNativeCommandSync(<String, dynamic>{
        'cmd': 'step_audio_and_capture_telemetry',
        'frames': effectiveFrames,
      });
      if (resp['telemetry'] is Map<String, dynamic>) {
        _telemetry = RuntimeTelemetryFrame.fromJson(
          resp['telemetry'] as Map<String, dynamic>,
        );
        if (!isPlaying) {
          _telemetry = _telemetry.copyWith(
            currentBeat: transport.playheadBeat,
            isRunning: false,
            clearActiveSection: true,
          );
        }
      }
    } else if (binProvider != null && binProvider.getTelemetrySequence() > 0) {
      final seq = binProvider.getTelemetrySequence();
      if (seq == _lastWebTelemetrySeq) {
        telemetryPayloadChanged = false;
        final resolvedBeat =
            exactBeat ??
            (isPlaying ? _telemetry.currentBeat : transport.playheadBeat);
        final nextSec =
            isPlaying ? _resolveActiveSectionAtBeat(resolvedBeat) : null;
        if (nextSec != _telemetry.activeSection ||
            _telemetry.isRunning != isPlaying) {
          telemetryPayloadChanged = true;
        }
        _telemetry = _telemetry.copyWith(
          currentBeat: resolvedBeat,
          isRunning: isPlaying,
          activeSection: nextSec,
          clearActiveSection: !isPlaying,
        );
      } else {
        final manifestSeq = binProvider.getTelemetryManifestSequence();
        if (manifestSeq != _lastWebTelemetryManifestSeq) {
          _lastWebTelemetryManifestSeq = manifestSeq;
          _cachedWebTelemetryManifest = BinaryTelemetryManifest.fromJsonString(
            binProvider.getTelemetryManifestJsonPayload(),
          );
        }
        final f32 = binProvider.getTelemetryFloat32Payload();
        if (f32 != null && f32.isNotEmpty) {
          _lastWebTelemetrySeq = seq;
          final resolvedBeat = exactBeat ?? transport.playheadBeat;
          _telemetry = RuntimeTelemetryFrame.fromBinaryF32(
            f32,
            isRunning: isPlaying,
            manifest: _cachedWebTelemetryManifest,
            cpuLoadPercent: binProvider.getLatestCpuLoadPercent(),
            activeSection:
                isPlaying ? _resolveActiveSectionAtBeat(resolvedBeat) : null,
            includeSpectral: hasActiveSpectralConsumer,
          );
          if (!isPlaying) {
            _telemetry = _telemetry.copyWith(
              currentBeat: transport.playheadBeat,
              isRunning: false,
              clearActiveSection: true,
            );
          }
        } else {
          final webTelemetryJson = _webAudio.getLatestTelemetryJson();
          final map = parseTelemetryFrameJson(webTelemetryJson);
          if (map != null) {
            _lastWebTelemetrySeq = seq;
            _lastWebTelemetryJson = webTelemetryJson;
            _telemetry = RuntimeTelemetryFrame.fromJson(map);
          }
        }
      }
    } else {
      final webTelemetryJson = _webAudio.getLatestTelemetryJson();
      if (webTelemetryJson != null &&
          webTelemetryJson.isNotEmpty &&
          webTelemetryJson == _lastWebTelemetryJson) {
        telemetryPayloadChanged = false;
        if (!isPlaying) {
          _telemetry = _telemetry.copyWith(
            currentBeat: transport.playheadBeat,
            isRunning: false,
          );
        }
      } else {
        final map = parseTelemetryFrameJson(webTelemetryJson);
        if (map != null) {
          _lastWebTelemetryJson = webTelemetryJson;
          _telemetry = RuntimeTelemetryFrame.fromJson(map);
          if (!isPlaying &&
              _telemetry.isRunning &&
              (exactBeat ?? _telemetry.currentBeat) > 0.01) {
            transport.syncPlayingStateFromTelemetry(true);
          } else if (!isPlaying) {
            _telemetry = _telemetry.copyWith(
              currentBeat: transport.playheadBeat,
              isRunning: false,
            );
          }
        } else {
          _telemetry = _telemetry.simulateNextTick(
            _lens,
            effectiveFrames,
            isPlaying,
            exactBeat: exactBeat,
          );
        }
      }
    }
    if (exactBeat != null) {
      _telemetry = _telemetry.copyWith(
        currentBeat: exactBeat,
        isRunning: isPlaying,
      );
    }
    if (transport.loopEnabled &&
        transport.loopEndBeat > transport.loopStartBeat) {
      _telemetry = _telemetry.copyWith(
        currentBeat: transport.wrapBeatIfLooping(_telemetry.currentBeat),
      );
    }
    if (telemetryPayloadChanged) {
      telemetryNotifier.value = _telemetry;
    }
    _sequencer.onTelemetryTick(
      _lens,
      _telemetry,
      _webAudio,
      isPlaying: isPlaying,
      sampleChops: detailEditor.sampleChops,
    );
    transport.updateTelemetryBeat(_telemetry.currentBeat);
  }

  void _syncLaneFileAfterClipEdit({String? clipId, String? trackId}) {
    final resolvedTrack =
        trackId ??
        (clipId != null ? arranger.findClipBlock(clipId)?.trackId : null) ??
        _selectedInstrumentId;
    if (resolvedTrack == null || resolvedTrack.isEmpty) return;
    final lanePath = 'tracks/$resolvedTrack.tona';
    if (_workspaceTrackFiles.contains(lanePath) &&
        _workspaceFileSources.containsKey(lanePath)) {
      final currentText = _workspaceFileSources[lanePath]!;
      final cleanedLines = <String>[];
      bool strippedStaleComment = false;
      for (final rawLine in currentText.split('\n')) {
        final t = rawLine.trim();
        if (t.startsWith('// lane_edit:') ||
            (t.startsWith('// $resolvedTrack:') && t.contains('0bars..'))) {
          strippedStaleComment = true;
          continue;
        }
        cleanedLines.add(rawLine);
      }
      if (strippedStaleComment) {
        _workspaceFileSources[lanePath] = cleanedLines.join('\n');
      }
    }
    notifyStudioChanged();
  }

  void _applyParsedSongClipsToArranger(String code, {String? defaultTrackId}) {
    final directives = parseLegacySongClipDirectives(code);
    if (directives.isEmpty) return;
    final bpb = _activeMeterBeatsPerBar > 0.0 ? _activeMeterBeatsPerBar : 4.0;
    for (final d in directives) {
      final tid = d.trackId.isNotEmpty ? d.trackId : (defaultTrackId ?? '');
      if (tid.isEmpty) continue;
      _ensureTrackPresentInTimelineAndLens(tid, 'PolySynth');
      final startBeat = d.startBar * bpb;
      final durationBeats = math.max(1.0, (d.endBar - d.startBar) * bpb);
      final existing = arranger.clipsForTrack(tid);
      final directiveClipId =
          'clip_${tid}_${d.section}_${startBeat.round()}_${durationBeats.round()}';
      final alreadyExists = existing.any(
        (ArrangementClipBlock c) =>
            c.clipId == directiveClipId &&
            (c.startBeat - startBeat).abs() < 0.05 &&
            (c.durationBeats - durationBeats).abs() < 0.05,
      );
      if (!alreadyExists) {
        if (directives.where((x) => x.trackId == tid).length == 1 &&
            existing.length == 1 &&
            existing.first.clipId.endsWith('_0') &&
            existing.first.startBeat == 0.0 &&
            startBeat > 0.0) {
          arranger.insertClipBlock(
            existing.first.copyWith(
              clipId: directiveClipId,
              startBeat: startBeat,
              lengthBeats: durationBeats,
              loopLengthBeats: durationBeats,
              label: '$tid (${d.section})',
            ),
          );
        } else {
          arranger.insertClipBlock(
            ArrangementClipBlock(
              clipId: directiveClipId,
              trackId: tid,
              startBeat: startBeat,
              lengthBeats: durationBeats,
              loopLengthBeats: durationBeats,
              label: '$tid (${d.section})',
              audioPeaks: const <double>[],
              previewSteps: const <double>[],
            ),
          );
        }
      }
    }
  }
}

/// Converts a raw `offline_audio_rendered` bridge response into an [OfflineAudioRenderResult]
/// using zero-copy fast paths for typed [Uint8List] and [Float32List] buffers (`M40.1`).
OfflineAudioRenderResult parseOfflineAudioRenderResponse(
  Map<String, Object?> resp, {
  int fallbackSampleRate = 44100,
  int fallbackBitDepth = 16,
  double fallbackDurationSeconds = 2.0,
}) {
  final rawWav = resp['wav_bytes'];
  final wavBytes =
      rawWav is Uint8List
          ? rawWav
          : rawWav is ByteBuffer
          ? rawWav.asUint8List()
          : rawWav is List<int>
          ? Uint8List.fromList(rawWav)
          : rawWav is List<Object?>
          ? Uint8List.fromList(<int>[
            for (final b in rawWav)
              if (b is num) b.toInt(),
          ])
          : Uint8List(0);
  List<double> toDoubles(Object? raw) {
    if (raw is Float32List) return raw;
    if (raw is Float64List) return raw;
    if (raw is List<double>) return raw;
    if (raw is List<Object?>) {
      return raw.whereType<num>().map((num x) => x.toDouble()).toList();
    }
    return const <double>[];
  }

  return OfflineAudioRenderResult(
    wavBytes: wavBytes,
    left: toDoubles(resp['left']),
    right: toDoubles(resp['right']),
    sampleRate: (resp['sample_rate'] as num?)?.toInt() ?? fallbackSampleRate,
    bitDepth: (resp['bit_depth'] as num?)?.toInt() ?? fallbackBitDepth,
    durationSeconds:
        (resp['duration_seconds'] as num?)?.toDouble() ??
        fallbackDurationSeconds,
  );
}

extension TonaRustBridgeOfflineAudio on TonaRustBridge {
  Future<OfflineAudioRenderResult> renderAudioOffline({
    String? script,
    double? durationSeconds,
    int sampleRate = 44100,
    int bitDepth = 16,
    String? trackId,
    List<String>? trackNames,
    double? startBeat,
    double? endBeat,
    String? sectionName,
  }) async {
    final dur = durationSeconds ?? 2.0;
    final resp = await executeCommand(<String, dynamic>{
      'cmd': 'render_offline_audio',
      if (script != null && script.isNotEmpty) 'code': script,
      'duration_seconds': dur,
      if (trackId != null && trackId.isNotEmpty) 'track_id': trackId,
      if (startBeat != null) 'start_beat': startBeat,
      if (endBeat != null) 'end_beat': endBeat,
      if (sectionName != null && sectionName.isNotEmpty)
        'section_name': sectionName,
      'sample_rate': sampleRate,
      'bit_depth': bitDepth,
    });

    if (resp['status'] == 'offline_audio_rendered') {
      return parseOfflineAudioRenderResponse(
        resp,
        fallbackSampleRate: sampleRate,
        fallbackBitDepth: bitDepth,
        fallbackDurationSeconds: dur,
      );
    }

    throw StateError(
      'Offline audio render failed: ${resp['message'] ?? resp['status']}',
    );
  }

  Future<Map<String, OfflineAudioRenderResult>> renderStemsOffline({
    String? script,
    double? durationSeconds,
    int sampleRate = 44100,
    int bitDepth = 16,
    List<String>? trackNames,
    double? startBeat,
    double? endBeat,
    String? sectionName,
  }) async {
    final dur = durationSeconds ?? 2.0;
    final tracks = trackNames ?? const <String>[];
    final results = <String, OfflineAudioRenderResult>{};

    for (final t in tracks) {
      final res = await renderAudioOffline(
        script: script,
        durationSeconds: dur,
        sampleRate: sampleRate,
        bitDepth: bitDepth,
        trackId: t,
        startBeat: startBeat,
        endBeat: endBeat,
        sectionName: sectionName,
      );
      results[t] = res;
    }
    return results;
  }
}

extension TonaStudioControllerTakeAndPrefsExt on TonaStudioController {
  _TakeRecordingControlState get _takeRecState =>
      _takeRecControlExpando[this] ??= _TakeRecordingControlState();

  bool get isTakeRecordingActive => _takeRecState.isRecording;
  bool get inputMonitoringEnabled => _takeRecState.inputMonitoringEnabled;
  int get recordCountInBars => _takeRecState.countInBars;
  bool get recordAutoPunchEnabled => _takeRecState.autoPunchEnabled;
  double get recordLatencyCompOffsetMs => _takeRecState.latencyCompOffsetMs;
  String? get recordInputDeviceId =>
      _takeRecState.inputDeviceId ?? preferences.device.audioInputDeviceId;

  void setInputMonitoringEnabled(bool enabled) {
    _takeRecState.inputMonitoringEnabled = enabled;
    _webAudio.setNodeParameter(
      'master',
      'input_monitoring',
      enabled ? 1.0 : 0.0,
    );
    setHoverInfo(enabled ? 'Input Monitoring: On' : 'Input Monitoring: Off');
    notifyStudioChanged();
  }

  void toggleInputMonitoring() =>
      setInputMonitoringEnabled(!inputMonitoringEnabled);
  void setRecordCountInBars(int bars) {
    final normalized = bars >= 2 ? 2 : (bars >= 1 ? 1 : 0);
    _takeRecState.countInBars = normalized;
    _webAudio.setNodeParameter(
      'master',
      'count_in_bars',
      normalized.toDouble(),
    );
    setHoverInfo(
      normalized == 0
          ? 'Count-In: Off'
          : 'Count-In: $normalized ${normalized == 1 ? 'Bar' : 'Bars'}',
    );
    notifyStudioChanged();
  }

  void cycleRecordCountInBars() =>
      setRecordCountInBars(switch (_takeRecState.countInBars) {
        0 => 1,
        1 => 2,
        _ => 0,
      });
  void setRecordAutoPunchEnabled(bool enabled) {
    _takeRecState.autoPunchEnabled = enabled;
    _webAudio.setNodeParameter('master', 'auto_punch', enabled ? 1.0 : 0.0);
    setHoverInfo(enabled ? 'Loop-Brace Auto-Punch: On' : 'Auto-Punch: Off');
    notifyStudioChanged();
  }

  void toggleRecordAutoPunch() =>
      setRecordAutoPunchEnabled(!recordAutoPunchEnabled);
  void setRecordLatencyCompOffsetMs(double offsetMs) {
    final clamped = offsetMs.clamp(-250.0, 250.0).toDouble();
    _takeRecState.latencyCompOffsetMs = clamped;
    _webAudio.setNodeParameter('master', 'latency_comp_offset_ms', clamped);
    setHoverInfo(
      'Latency Comp Offset: ${clamped > 0 ? '+' : ''}${clamped.toStringAsFixed(0)}ms',
    );
    notifyStudioChanged();
  }

  void stepRecordLatencyCompOffsetMs() {
    const steps = <double>[0.0, 5.0, 10.0, -5.0];
    final idx = steps.indexWhere(
      (double v) => (v - _takeRecState.latencyCompOffsetMs).abs() < 0.5,
    );
    setRecordLatencyCompOffsetMs(steps[(idx + 1) % steps.length]);
  }

  void startTakeRecordingOnce({String? trackId, int? timestampMs}) {
    if (_takeRecState.isRecording) return;
    dispatchStudioEvent(<String, dynamic>{
      'event_kind': 'start_take_recording',
      if (trackId != null && trackId.trim().isNotEmpty)
        'track_id': trackId.trim(),
      'timestamp_ms': timestampMs ?? DateTime.now().millisecondsSinceEpoch,
    });
  }

  void stopTakeRecordingOnce({String? trackId, int? timestampMs}) {
    if (!_takeRecState.isRecording) return;
    dispatchStudioEvent(<String, dynamic>{
      'event_kind': 'stop_take_recording',
      if (trackId != null && trackId.trim().isNotEmpty)
        'track_id': trackId.trim(),
      'timestamp_ms': timestampMs ?? DateTime.now().millisecondsSinceEpoch,
    });
  }

  Map<String, dynamic> recordAndForwardStudioEvent(
    Map<String, dynamic> rawEventPayload,
  ) {
    final alreadyForwarded =
        rawEventPayload['_command_already_forwarded'] == true;
    final cleanPayload =
        rawEventPayload.containsKey('_command_already_forwarded')
            ? (Map<String, dynamic>.from(rawEventPayload)
              ..remove('_command_already_forwarded'))
            : rawEventPayload;
    final kind = (cleanPayload['event_kind'] as String?) ?? '';
    if (kind == 'start_take_recording') {
      if (_takeRecState.isRecording) return const <String, dynamic>{};
      _takeRecState.isRecording = true;
      final enriched = <String, dynamic>{
        ...cleanPayload,
        'input_monitoring': _takeRecState.inputMonitoringEnabled,
        'count_in_bars': _takeRecState.countInBars,
        'auto_punch': _takeRecState.autoPunchEnabled,
        'latency_comp_offset_ms': _takeRecState.latencyCompOffsetMs,
      };
      _recordStudioEvent(enriched);
      return enriched;
    }
    if (kind == 'stop_take_recording') {
      if (!_takeRecState.isRecording) return const <String, dynamic>{};
      _takeRecState.isRecording = false;
      _recordStudioEvent(cleanPayload);
      return cleanPayload;
    }
    _recordStudioEvent(cleanPayload);
    if (!alreadyForwarded) {
      if (kind == 'save_preferences') {
        forwardPreferencesUpdateCommand(
          preferencesJson: cleanPayload['preferences_json'] as String?,
        );
      } else if (kind == 'configure_audio_device') {
        final rawChannels = cleanPayload['enabled_output_channels'];
        final channels =
            rawChannels is List ? rawChannels.whereType<bool>().toList() : null;
        final inputDeviceId = cleanPayload['input_device_id'] as String?;
        if (inputDeviceId != null && inputDeviceId.trim().isNotEmpty) {
          _takeRecState.inputDeviceId = inputDeviceId.trim();
        }
        final rawInRoute = cleanPayload['input_route'] as String?;
        final parsedInRoute =
            rawInRoute != null ? AudioInputRoute.tryParse(rawInRoute) : null;
        final rawTrackMap = cleanPayload['track_input_routes'];
        Map<String, AudioInputRoute>? parsedTrackMap;
        if (rawTrackMap is Map) {
          final built = <String, AudioInputRoute>{};
          for (final entry in rawTrackMap.entries) {
            final k = entry.key;
            final v = entry.value;
            if (k is String && v is String) {
              final r = AudioInputRoute.tryParse(v);
              if (r != null) built[k] = r;
            }
          }
          parsedTrackMap = Map<String, AudioInputRoute>.unmodifiable(built);
        }
        final rawWasm = cleanPayload['loaded_wasm_plugins'];
        List<WasmDspPluginDescriptor>? parsedWasm;
        if (rawWasm is List) {
          parsedWasm = List<WasmDspPluginDescriptor>.unmodifiable(
            <WasmDspPluginDescriptor>[
              for (final item in rawWasm)
                if (item is Map<String, dynamic>)
                  WasmDspPluginDescriptor.fromJson(item),
            ],
          );
        }
        final nextDevice = preferences.device.copyWith(
          audioOutputDeviceId: cleanPayload['output_device_id'] as String?,
          audioInputDeviceId: inputDeviceId,
          sampleRate: (cleanPayload['sample_rate'] as num?)?.toInt(),
          bufferSize: (cleanPayload['buffer_size'] as num?)?.toInt(),
          masterMonitorTrimDb:
              (cleanPayload['monitor_trim_db'] as num?)?.toDouble(),
          enabledOutputChannels:
              (channels != null && channels.isNotEmpty) ? channels : null,
          inputChannelCount:
              (cleanPayload['input_channel_count'] as num?)?.toInt(),
          inputRoute: parsedInRoute,
          trackInputRoutes: parsedTrackMap,
          loadedWasmPlugins: parsedWasm,
        );
        final nextAudio = preferences.audio.copyWith(
          sampleRate: nextDevice.sampleRate,
          bufferSize: nextDevice.bufferSize,
          enabledOutputChannels: nextDevice.enabledOutputChannels,
          inputChannelCount: nextDevice.inputChannelCount,
          inputRoute: nextDevice.inputRoute,
          trackInputRoutes: nextDevice.trackInputRoutes,
          loadedWasmPlugins: nextDevice.loadedWasmPlugins,
        );
        final effectivePrefs = preferences.copyWith(
          device: nextDevice,
          audio: nextAudio,
        );
        final wireJson = <String, dynamic>{
          ...effectivePrefs.toJson(),
          'output_device_id': nextDevice.audioOutputDeviceId,
          'input_device_id': nextDevice.audioInputDeviceId,
          'sample_rate': nextDevice.sampleRate,
          'buffer_size': nextDevice.bufferSize,
          'input_channel_count': nextDevice.inputChannelCount,
          'input_route': nextDevice.inputRoute.shortSpec,
          'track_input_routes': <String, String>{
            for (final entry in nextDevice.trackInputRoutes.entries)
              entry.key: entry.value.shortSpec,
          },
          'loaded_wasm_plugins': <Map<String, dynamic>>[
            for (final plugin in nextDevice.loadedWasmPlugins) plugin.toJson(),
          ],
        };
        forwardPreferencesUpdateCommand(preferencesJson: jsonEncode(wireJson));
      }
    }
    return cleanPayload;
  }

  void updatePreferences(StudioPreferences u) {
    final resolvedMode = switch (u.theme.themePreset) {
      StudioThemePreset.arcadePop => StudioThemeMode.arcadePop,
      StudioThemePreset.abletonLight => StudioThemeMode.abletonLight,
      StudioThemePreset.abletonDark => StudioThemeMode.abletonDark,
      StudioThemePreset.cyberpunkSynthwave =>
        StudioThemeMode.cyberpunkSynthwave,
      StudioThemePreset.studioVintage => StudioThemeMode.studioVintage,
      StudioThemePreset.nordicObsidian => StudioThemeMode.nordicObsidian,
    };
    themeManager.setMode(resolvedMode);
    final currentPrefs = preferencesViewModel.preferencesStore.userPrefs;
    final nextAccent =
        u.user.accentColor != u.theme.themePreset.accentColor
            ? u.user.accentColor
            : (u.theme.themePreset == currentPrefs.themePreset
                ? currentPrefs.accentColor
                : u.theme.themePreset.accentColor);
    themeManager.setAccentColor(
      nextAccent == u.theme.themePreset.accentColor ? null : nextAccent,
    );
    forwardPreferencesUpdateCommand(preferencesJson: jsonEncode(u.toJson()));
    unawaited(
      preferencesViewModel.updatePreferences(u, skipCommandForward: true),
    );
    notifyStudioChanged();
  }

  bool get calibrationTestToneActive =>
      preferencesViewModel.calibrationTestToneActive;
  void playCalibrationTestTone({
    double frequencyHz = 440.0,
    double levelDb = -12.0,
    String driver = 'Default',
  }) => preferencesViewModel.playCalibrationTestTone(
    frequencyHz: frequencyHz,
    levelDb: levelDb,
    driver: driver,
  );
  void stopCalibrationTestTone() =>
      preferencesViewModel.stopCalibrationTestTone();

  void setProjectRootNote(String n) {
    final cleanRoot = n.trim();
    preferencesViewModel.setProjectRootNote(cleanRoot);
    final currentScale =
        _lens.scale.isNotEmpty
            ? _lens.scale
            : preferencesViewModel.projectScale;
    dispatchStudioEvent(<String, dynamic>{
      'event_kind': 'set_scale',
      'root': cleanRoot,
      'scale': _stripLeadingScaleHash(currentScale),
    });
  }

  void selectMusicalScale(String scale) {
    preferencesViewModel.selectMusicalScale(scale);
    final currentRoot =
        _lens.root.isNotEmpty
            ? _lens.root
            : preferencesViewModel.projectRootNote;
    dispatchStudioEvent(<String, dynamic>{
      'event_kind': 'set_scale',
      'root': currentRoot,
      'scale': _stripLeadingScaleHash(scale.trim()),
    });
  }

  void cycleProjectScale() {
    preferencesViewModel.cycleProjectScale();
    final currentRoot =
        _lens.root.isNotEmpty
            ? _lens.root
            : preferencesViewModel.projectRootNote;
    dispatchStudioEvent(<String, dynamic>{
      'event_kind': 'set_scale',
      'root': currentRoot,
      'scale': _stripLeadingScaleHash(preferencesViewModel.projectScale),
    });
  }

  Future<void> assignMidiCcMapping(String paramName, int cc) =>
      preferencesViewModel.assignMidiCcMapping(paramName, cc);
  Future<void> removeMidiCcMapping(String paramName) =>
      preferencesViewModel.removeMidiCcMapping(paramName);
  bool get tripletGridEnabled => preferencesViewModel.tripletGridEnabled;
  void toggleTripletGridMode() {
    preferencesViewModel.toggleTripletGridMode();
  }

  bool get magneticSnapEnabled => preferencesViewModel.magneticSnapEnabled;
  void toggleMagneticSnapMode() {
    preferencesViewModel.toggleMagneticSnapMode();
  }

  String get activeEditTool => preferencesViewModel.activeEditTool;
  void selectEditTool(String t) {
    preferencesViewModel.selectEditTool(t);
  }

  String get activeHoverInfo => preferencesViewModel.activeHoverInfo;
  void setHoverInfo(String i) => preferencesViewModel.setHoverInfo(i);
  StudioThemeMode get themeMode => preferencesViewModel.themeMode;
  void setTheme(StudioThemeMode m) {
    preferencesViewModel.setTheme(m);
  }

  TonaDeepLink buildCurrentDeepLink({
    TonaShareLinkMode mode = TonaShareLinkMode.view,
    Uri? webUriOverride,
  }) {
    final effectiveSessionHash =
        (_sessionHash.isNotEmpty && _sessionHash != 'local')
            ? _sessionHash
            : collab.sessionHash;
    final webOrigin = TonaWebOrNativeDeepLink.resolveHttpOriginBaseUrl(
      webUriOverride,
    );
    return TonaWebOrNativeDeepLink(
      sessionHash: effectiveSessionHash,
      trackId: _selectedInstrumentId,
      pinId: _activeOpenCommentPinId,
      beat: _telemetry.currentBeat,
      mode: _isEmbedMode ? TonaShareLinkMode.embed : mode,
      webOriginBaseUrl: webOrigin,
    );
  }

  Future<void> applyDeepLink(TonaDeepLink link) async {
    final rawRole = link.role?.trim().toLowerCase();
    if (rawRole != null && rawRole.isNotEmpty) {
      if (rawRole == 'viewer' ||
          rawRole == 'read_only_viewer' ||
          rawRole == 'readonly' ||
          rawRole == 'view') {
        collab.setIsProjectOwner(false);
        collab.setActiveSessionRole(SessionRole.readOnlyViewer);
      } else if (rawRole == 'commenter' || rawRole == 'comment_only') {
        collab.setIsProjectOwner(false);
        collab.setActiveSessionRole(SessionRole.commentOnly);
      } else if (rawRole == 'producer' || rawRole == 'jammer') {
        collab.setIsProjectOwner(false);
        collab.setActiveSessionRole(SessionRole.producer);
      }
    }
    if (link.sessionHash.isNotEmpty && link.sessionHash != 'local') {
      _sessionHash = link.sessionHash;
      collab.setSessionHash(link.sessionHash);
      bridge.activeSessionHash = collab.sessionHash;
      connectSessionWebSocket(link.sessionHash);
    } else if (_sessionHash.isEmpty || _sessionHash == 'local') {
      _sessionHash = collab.sessionHash;
    }
    if (link.trackId != null) _selectedInstrumentId = link.trackId;
    if (link.pinId != null) _activeOpenCommentPinId = link.pinId;
    if (link.mode == TonaShareLinkMode.embed) _isEmbedMode = true;
    final target = link.resolveTargetBeat(_lens.bpm) ?? link.beat;
    if (target != null) seekToBeat(target);
    notifyStudioChanged();
  }

  List<({int bar, int numerator, int denominator})>
  _parseSongMeterChangesLocal() {
    final songIdx = _sourceCode.indexOf('song {');
    if (songIdx < 0) {
      return const <({int bar, int numerator, int denominator})>[];
    }
    final closeIdx = _sourceCode.indexOf('}', songIdx);
    if (closeIdx <= songIdx) {
      return const <({int bar, int numerator, int denominator})>[];
    }
    final out = <({int bar, int numerator, int denominator})>[];
    for (final line in _sourceCode.substring(songIdx, closeIdx).split('\n')) {
      final trimmed = line.trim();
      if (trimmed.startsWith('meter ')) {
        final tokens =
            trimmed
                .substring(6)
                .split(' ')
                .where((String s) => s.isNotEmpty)
                .toList();
        for (int i = 0; i + 1 < tokens.length; i += 2) {
          final bar = int.tryParse(tokens[i].replaceAll(':', '').trim());
          final parts = tokens[i + 1].trim().split('/');
          if (bar != null && bar >= 1 && parts.length == 2) {
            final n = int.tryParse(parts[0]);
            final d = int.tryParse(parts[1]);
            if (n != null && d != null && n > 0 && d > 0) {
              out.removeWhere((e) => e.bar == bar);
              out.add((bar: bar, numerator: n, denominator: d));
            }
          }
        }
        continue;
      }
      final rowTokens =
          trimmed.split(' ').where((String s) => s.isNotEmpty).toList();
      if (rowTokens.length >= 3 && rowTokens[1] == 'meter') {
        final bar = int.tryParse(rowTokens[0].replaceAll(':', '').trim());
        final parts = rowTokens[2].trim().split('/');
        if (bar != null && bar >= 1 && parts.length == 2) {
          final n = int.tryParse(parts[0]);
          final d = int.tryParse(parts[1]);
          if (n != null && d != null && n > 0 && d > 0) {
            out.removeWhere((e) => e.bar == bar);
            out.add((bar: bar, numerator: n, denominator: d));
          }
        }
      }
    }
    out.sort((a, b) => a.bar.compareTo(b.bar));
    return out;
  }

  void upsertSongMeterChange({
    required int bar,
    required int numerator,
    required int denominator,
  }) {
    final safeBar = math.max(1, bar);
    final safeNum = numerator.clamp(1, 32);
    final safeDen = denominator.clamp(1, 32);
    dispatchStudioEvent(<String, dynamic>{
      'event_kind': 'upsert_meter_change',
      'bar': safeBar,
      'numerator': safeNum,
      'denominator': safeDen,
      'time_signature': '$safeNum/$safeDen',
    });
    notifyStudioChanged();
  }

  void deleteSongMeterChange(int bar) {
    final safeBar = math.max(1, bar);
    dispatchStudioEvent(<String, dynamic>{
      'event_kind': 'delete_meter_change',
      'bar': safeBar,
    });
    notifyStudioChanged();
  }
}

String _stripLeadingScaleHash(String s) =>
    s.startsWith('#') ? s.substring(1) : s;
