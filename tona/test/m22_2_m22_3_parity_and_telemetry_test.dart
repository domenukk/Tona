import 'package:flutter_test/flutter_test.dart';
import 'package:tona/src/core/bridge/studio_bridge_web.dart';
import 'package:tona/src/core/bridge/tona_rust_bridge.dart';
import 'package:tona/src/core/bridge/web_audio/web_audio_driver.dart';
import 'package:tona/src/core/models/studio_models.dart';
import 'package:tona/src/core/protocol/studio_protocol.g.dart';
import 'package:tona/src/core/view_models/device_chain_view_model.dart';
import 'package:tona/src/core/view_models/transport_view_model.dart';

import 'headless_message_pipe_transport.dart';

class _RecordingParityAudioDriver extends WebAudioDriver
    implements WebAudioDriverNodeParameterSink {
  final List<(bool enabled, double volumeDb)> metronomeCalls =
      <(bool, double)>[];
  final List<(String trackName, bool solo)> soloCalls = <(String, bool)>[];
  final List<(String nodeName, String paramName, double value)> paramCalls =
      <(String, String, double)>[];

  @override
  void init() {}

  @override
  void playSynthNote(
    String noteName, {
    double durationSec = 0.35,
    String waveform = 'sawtooth',
    double velocity = 0.85,
  }) {}

  @override
  void playDrum(String drumType, {double velocity = 0.85}) {}

  @override
  void setPlaying(bool playing, double bpm) {}

  @override
  void setBpm(double bpm) {}

  @override
  void setNodeParameter(String nodeName, String paramName, double value) {
    paramCalls.add((nodeName, paramName, value));
  }

  @override
  void setMetronome(bool enabled, {double volumeDb = -6.0}) {
    metronomeCalls.add((enabled, volumeDb));
  }

  @override
  void setTrackSolo(String trackName, {required bool solo}) {
    soloCalls.add((trackName, solo));
  }

  @override
  void setFilterCutoff(double hz) {}

  @override
  void setResonance(double q) {}
}

class _CapturingCollabController extends TonaStudioController {
  _CapturingCollabController({
    required super.bridge,
    super.webBridge,
    super.webAudioDriver,
    super.initialIsPlaying,
  });

  bool forceCollabConnected = false;
  final List<(String param, double value, String unit)> slidieCalls =
      <(String, double, String)>[];

  @override
  bool get isCollabConnected => forceCollabConnected || super.isCollabConnected;

  @override
  void sendSliderSlidie(String p, double v, [String u = '']) {
    slidieCalls.add((p, v, u));
    super.sendSliderSlidie(p, v, u);
  }
}

void main() {
  TestWidgetsFlutterBinding.ensureInitialized();

  group('M22.2 & M22.3: End-to-End Parity, Honest Telemetry, & Session Isolation', () {
    test(
      '1. RuntimeTelemetryFrame.simulateNextTick returns honest zeroed silence without fabricated waveforms or peaks',
      () async {
        final controller = TonaStudioController(
          bridge: TonaRustBridge.open(),
          webAudioDriver: _RecordingParityAudioDriver(),
          initialIsPlaying: false,
        );
        addTearDown(controller.dispose);
        await controller.initialize(
          startTelemetryLoop: false,
          restoreFromDisk: false,
        );
        expect(controller.lens.melodicSequences, isNotEmpty);
        expect(controller.lens.drumPatterns, isNotEmpty);

        final tick1 = RuntimeTelemetryFrame.idle.simulateNextTick(
          controller.lens,
          735,
          true,
        );
        expect(tick1.currentBeat, greaterThan(0.0));
        expect(tick1.peakL, equals(0.0));
        expect(tick1.peakR, equals(0.0));
        expect(tick1.rmsL, equals(0.0));
        expect(tick1.rmsR, equals(0.0));
        expect(tick1.cpuLoadPercent, equals(0.0));
        expect(tick1.integratedLufs, equals(-70.0));
        expect(tick1.trackPeaks, isEmpty);
        expect(tick1.activeModulations, isEmpty);
        expect(tick1.scopeSamples.every((double s) => s == 0.0), isTrue);
        expect(tick1.spectrumBins.every((double b) => b == 0.0), isTrue);

        final tick2 = tick1.simulateNextTick(controller.lens, 735, true);
        expect(identical(tick1.scopeSamples, tick2.scopeSamples), isTrue);
        expect(identical(tick1.spectrumBins, tick2.spectrumBins), isTrue);
      },
    );

    test(
      '2. lastServerSyncTimestamp tracks real sync events and compiler diagnostics are never censored',
      () async {
        final offlineBridge = TonaRustBridge.open(
          explicitLibraryPath: '/dev/null/libtonalang_absent.so',
          serverBaseUrl: 'http://127.0.0.1:9',
        );
        addTearDown(offlineBridge.dispose);
        final uninitializedCtrl = TonaStudioController(
          bridge: offlineBridge,
          webAudioDriver: _RecordingParityAudioDriver(),
          initialIsPlaying: false,
        );
        addTearDown(uninitializedCtrl.dispose);

        expect(uninitializedCtrl.lastServerSyncTimestamp, isNull);
        expect(uninitializedCtrl.lastServerSyncFormatted, equals('Never'));

        uninitializedCtrl.handleServerEnvelope(
          const ServerEnvelopeSaveStatusChanged(
            status: SaveStatusSynced(rev: Rev(3), peerCount: 1),
          ),
        );
        expect(uninitializedCtrl.lastServerSyncTimestamp, isNotNull);
        expect(uninitializedCtrl.lastServerSyncFormatted, equals('Just now'));

        // Verify diagnostics mentioning .bandpass() are never censored
        final nativeCtrl = TonaStudioController(
          bridge: TonaRustBridge.open(),
          webAudioDriver: _RecordingParityAudioDriver(),
          initialIsPlaying: false,
        );
        addTearDown(nativeCtrl.dispose);
        await nativeCtrl.initialize(
          startTelemetryLoop: false,
          restoreFromDisk: false,
        );
        nativeCtrl.loadScript(
          'bpm: 128\nlead = Saw().bandpass_invalid()\n',
          quantized: false,
        );
        expect(
          nativeCtrl.lens.diagnostics,
          isNotEmpty,
          reason: 'Unknown filter method diagnostic must never be censored',
        );
      },
    );

    test(
      '3. ServerEnvelopeRealtimeTelemetry converts peakDb/rmsDb from dBFS to linear [0, 1] and preserves activeSourceSpans',
      () {
        final offlineBridge = TonaRustBridge.open(
          explicitLibraryPath: '/dev/null/libtonalang_absent.so',
        );
        addTearDown(offlineBridge.dispose);
        final controller = TonaStudioController(
          bridge: offlineBridge,
          webAudioDriver: _RecordingParityAudioDriver(),
          initialIsPlaying: true,
        );
        addTearDown(controller.dispose);

        controller.handleServerEnvelope(
          const ServerEnvelopeRealtimeTelemetry(
            playheadBeat: Beat(2.5),
            bpm: 128.0,
            isPlaying: true,
            cpuLoad: 0.25,
            peakDb: Db(-6.0),
            rmsDb: Db(-12.0),
            activeSourceSpans: <ActiveSourceSpanDto>[
              ActiveSourceSpanDto(startByte: 14, endByte: 26, untilBeat: 3.0),
            ],
          ),
        );

        expect(controller.telemetry.peakL, closeTo(0.501187, 0.002));
        expect(controller.telemetry.peakR, closeTo(0.501187, 0.002));
        expect(controller.telemetry.rmsL, closeTo(0.251188, 0.002));
        expect(controller.telemetry.rmsR, closeTo(0.251188, 0.002));
        expect(controller.telemetry.cpuLoadPercent, closeTo(25.0, 0.01));
        expect(
          controller.telemetry.activeSourceSpans,
          equals(const <(int, int, double)>[(14, 26, 3.0)]),
        );

        // Silence (-120 dB) maps cleanly to 0.0 linear, and unexpired span stays active at beat 2.75
        controller.handleServerEnvelope(
          const ServerEnvelopeRealtimeTelemetry(
            playheadBeat: Beat(2.75),
            bpm: 128.0,
            isPlaying: true,
            cpuLoad: 0.05,
            peakDb: Db(-120.0),
            rmsDb: Db(-120.0),
          ),
        );
        expect(controller.telemetry.peakL, equals(0.0));
        expect(controller.telemetry.rmsL, equals(0.0));
        expect(
          controller.telemetry.activeSourceSpans,
          equals(const <(int, int, double)>[(14, 26, 3.0)]),
        );

        // Once playhead passes untilBeat (3.25 > 3.0), cached span expires cleanly
        controller.handleServerEnvelope(
          const ServerEnvelopeRealtimeTelemetry(
            playheadBeat: Beat(3.25),
            bpm: 128.0,
            isPlaying: true,
            cpuLoad: 0.05,
            peakDb: Db(-120.0),
            rmsDb: Db(-120.0),
          ),
        );
        expect(controller.telemetry.activeSourceSpans, isEmpty);
      },
    );

    test(
      '4. DeviceChainViewModel parses canonical dotless khz/hz/ms units and TransportViewModel.updateTelemetryBeat avoids 60 FPS TransportSlice allocations',
      () {
        final store = StudioStore();
        addTearDown(store.dispose);

        final deviceVm = DeviceChainViewModel(
          store: store,
          dispatchIntent: (_, {clientSeq}) => true,
          dispatchStudioEvent: (_) {},
          dispatchCommand: (_) {},
        );
        addTearDown(deviceVm.dispose);

        const source =
            'bpm: 128\nsyn = PolySynth(waveform: #saw, cutoff: 2.4khz, attack: 45ms, res: 0.35)\n';
        final lens = TonaDocumentLens.empty.copyWith(
          bpm: 128.0,
          root: 'C3',
          scale: 'minor',
          instruments: const <InstrumentRoutingLens>[
            InstrumentRoutingLens(
              instrumentId: 'syn',
              moduleType: 'PolySynth',
              declarationSpan: SourceByteSpan(
                startByte: 9,
                endByte: 82,
                line: 2,
                column: 1,
              ),
              pipeSpan: null,
              effects: <ChainedEffectLens>[],
            ),
          ],
        );
        deviceVm.syncFromLensAndSource(lens, source, selectedTrackId: 'syn');
        expect(deviceVm.activeTrackFilterCutoffHz, closeTo(2400.0, 0.5));
        expect(deviceVm.activeAdsrAttackMs, equals(45));

        final transportVm = TransportViewModel(
          store: store,
          dispatchIntent: (_, {clientSeq}) => true,
          dispatchStudioEvent: (_) {},
          dispatchCommand: (_) {},
          initialIsPlaying: true,
        );
        addTearDown(transportVm.dispose);
        transportVm.setPlaying(true);

        int sliceNotifyCount = 0;
        store.transportSliceNotifier.addListener(() {
          sliceNotifyCount++;
        });

        for (int i = 1; i <= 120; i++) {
          transportVm.updateTelemetryBeat(i * 0.05);
        }
        expect(
          sliceNotifyCount,
          equals(0),
          reason:
              '60 FPS beat ticks must update playheadBeatNotifier without allocating TransportSlice',
        );
        expect(transportVm.playheadBeat, closeTo(6.0, 1e-4));
        expect(transportVm.playheadBeatNotifier.value, closeTo(6.0, 1e-4));
      },
    );

    test(
      '5. AddTrack normalizes UI track types, scrubInCodeValueLive calls sendSliderSlidie, toggleMetronome & toggleTrackSolo forward to WebAudio + bridge, and #s=<hash> isolates web persistence',
      () async {
        browserStorageClear();
        final audioDriver = _RecordingParityAudioDriver();
        final dispatchedMessages = <Map<String, Object?>>[];
        final transport = HeadlessMessagePipeTransport(
          initialProjectId: '#s=room_alpha',
          onPostMessage: (Object msg) {
            if (msg is Map<String, Object?>) {
              dispatchedMessages.add(msg);
            }
          },
        );
        final webBridgeAlpha = StudioBridgeWeb(
          transport: transport,
          projectId: '#s=room_alpha',
        );
        addTearDown(webBridgeAlpha.dispose);
        expect(webBridgeAlpha.projectId, equals('room_alpha'));

        final controller = _CapturingCollabController(
          bridge: TonaRustBridge.open(),
          webBridge: webBridgeAlpha,
          webAudioDriver: audioDriver,
          initialIsPlaying: false,
        );
        addTearDown(controller.dispose);
        await controller.initialize(
          startTelemetryLoop: false,
          restoreFromDisk: false,
        );

        // A. + Add Track constructor normalization across all UI track types
        for (final (trackName, uiType) in const <(String, String)>[
          ('Warm Keys', 'Instrument'),
          ('808 Kit', 'Drum Kit'),
          ('Vocal Chop', 'Audio'),
          ('Drum Bus', 'Bus / Group'),
          ('Hall Send', 'Return'),
          ('Shader Out', 'Visual'),
        ]) {
          controller.applyStudioIntentLocally(
            StudioIntentAddTrack(name: trackName, trackType: uiType),
          );
        }
        expect(
          controller.lens.diagnostics.where((d) => d.isError),
          isEmpty,
          reason:
              'Normalized AddTrack constructors must compile with zero errors: ${controller.lens.diagnostics}',
        );
        expect(controller.sourceCode, contains('warm_keys ='));
        expect(controller.sourceCode, contains('inst_808_kit = Drum'));
        expect(controller.sourceCode, contains('vocal_chop = Sample'));
        expect(
          controller.sourceCode,
          anyOf(contains('drum_bus = Bus('), contains('drum_bus = TrackBus')),
        );
        expect(controller.sourceCode, contains('hall_send = Reverb'));
        expect(controller.sourceCode, contains('shader_out = VideoOut'));

        // B. scrubInCodeValueLive wires sendSliderSlidie when collab connected
        controller.forceCollabConnected = true;
        final cutoffLens = controller.lens.inCodeValues.firstWhere(
          (v) => v.paramName == 'cutoff',
        );
        controller.scrubInCodeValueLive(cutoffLens, 1950.0);
        expect(controller.slidieCalls, isNotEmpty);
        expect(
          controller.slidieCalls.last.$1,
          equals('${cutoffLens.ownerId}.cutoff'),
        );
        expect(controller.slidieCalls.last.$2, closeTo(1950.0, 0.01));

        // C. toggleMetronome & toggleTrackSolo forward to WebAudio + bridge
        audioDriver.metronomeCalls.clear();
        audioDriver.soloCalls.clear();
        controller.toggleMetronome(true);
        expect(controller.metronomeEnabled, isTrue);
        expect(audioDriver.metronomeCalls, contains((true, -6.0)));

        controller.toggleTrackSolo('lead');
        expect(audioDriver.soloCalls, contains(('lead', true)));

        // Also verify webBridge dispatches 'toggle_metronome' when operating in web worker mode
        final offlineBridge = TonaRustBridge.open(
          explicitLibraryPath: '/dev/null/libtonalang_absent.so',
        );
        addTearDown(offlineBridge.dispose);
        dispatchedMessages.clear();
        final webCtrl = TonaStudioController(
          bridge: offlineBridge,
          webBridge: webBridgeAlpha,
          webAudioDriver: audioDriver,
          initialIsPlaying: false,
        );
        addTearDown(webCtrl.dispose);
        webCtrl.toggleMetronome(true);
        final hasMetroBridgeEvent = dispatchedMessages.any((msg) {
          if (msg['type'] != 'bridge_command') return false;
          final req = msg['request'];
          if (req is! Map) return false;
          final ev = req['event'];
          return req['cmd'] == 'dispatch_studio_event' &&
              ev is Map &&
              ev['event_kind'] == 'toggle_metronome' &&
              ev['enabled'] == true;
        });
        expect(
          hasMetroBridgeEvent,
          isTrue,
          reason:
              'toggleMetronome must dispatch toggle_metronome to worker bridge without early return',
        );

        // D. Session-scoped #s=<hash> web persistence isolation
        await webBridgeAlpha.executeCommand(<String, dynamic>{
          'cmd': 'load_script',
          'code': 'bpm: 172\nalpha_only = Saw()\n',
          'revision': 9,
        });
        expect(
          browserStorageGetItem(studioStorageCodeKeyForProject('room_alpha')),
          contains('alpha_only'),
        );
        expect(browserStorageGetItem(kStudioStorageCodeKey), isNull);

        final webBridgeBeta = StudioBridgeWeb(
          transport: HeadlessMessagePipeTransport(
            initialProjectId: 'http://localhost:8089/#s=room_beta',
          ),
          projectId: 'http://localhost:8089/#s=room_beta',
        );
        addTearDown(webBridgeBeta.dispose);
        expect(webBridgeBeta.projectId, equals('room_beta'));
        expect(
          webBridgeBeta.persistedCode,
          isEmpty,
          reason:
              'Navigating to fresh #s=room_beta must never inherit #s=room_alpha draft',
        );
        final betaState = await webBridgeBeta.executeCommand(
          const <String, dynamic>{'cmd': 'get_studio_state'},
        );
        expect(betaState['code'], isEmpty);
      },
    );
  });
}
