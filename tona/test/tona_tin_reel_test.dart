import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:tona/src/core/bridge/tona_rust_bridge.dart';
import 'package:tona/src/core/bridge/web_audio/web_audio_driver.dart';
import 'package:tona/src/core/protocol/studio_protocol.g.dart';
import 'package:tona/src/core/widgets/tona_loading_animation.dart';
import 'package:tona/src/features/studio/hardware_device_rack_strip.dart';

class _StubWebAudioDriver extends WebAudioDriver {
  @override
  bool get usesLookaheadScheduler => false;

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
  void playSampleSlice(
    String sampleName, {
    required int sliceIndex,
    int sliceCount = 16,
    double startRatio = 0.0,
    double endRatio = 1.0,
    double durationSec = 0.25,
    double pitchSemitones = 0.0,
    double cutoffHz = 6500.0,
    double resonanceQ = 1.5,
    double velocity = 0.90,
    int repeatCount = 1,
    bool isReversed = false,
    String filterType = 'lowpass',
  }) {}

  @override
  void syncSchedule(String scheduleJson) {}

  @override
  void seekToBeat(double beat) {}

  @override
  double? getAudioClockBeat() => null;

  @override
  List<double> getSamplePeaks(String sampleName) =>
      List<double>.filled(48, 0.65);

  @override
  void pickAndUploadAudioFile(
    void Function(String fileName, double durationSec, List<double> peaks)
    onLoaded,
  ) {}

  @override
  void setPlaying(bool playing, double bpm) {}

  @override
  void setBpm(double bpm) {}

  @override
  void setFilterCutoff(double hz) {}

  @override
  void setResonance(double q) {}

  @override
  void setMasterVolumeDb(double db) {}

  @override
  void setSynthParams({
    required double attackMs,
    required double decayMs,
    required double sustain,
    required double releaseMs,
    required double drive,
    required double reverbMix,
  }) {}

  @override
  void setPunchInFx(
    String fxId, {
    required bool active,
    double intensity = 0.75,
  }) {}
}

void main() {
  group('Tona Tin-Reel Brand & Hardware Rack Tests', () {
    test(
      'isTapeReelDeviceType classifies tape/reel/looper/vinyl/lo-fi/cassette modules accurately',
      () {
        expect(isTapeReelDeviceType('TapeEffect'), isTrue);
        expect(isTapeReelDeviceType('TapeLoop'), isTrue);
        expect(isTapeReelDeviceType('LiveLooper'), isTrue);
        expect(isTapeReelDeviceType('VinylSim'), isTrue);
        expect(isTapeReelDeviceType('LofiDeck'), isTrue);
        expect(isTapeReelDeviceType('Cassette'), isTrue);
        expect(isTapeReelDeviceType('tonband_reel'), isTrue);

        expect(isTapeReelDeviceType('PolySynth'), isFalse);
        expect(isTapeReelDeviceType('LadderFilter'), isFalse);
        expect(isTapeReelDeviceType('Sampler'), isFalse);
        expect(isTapeReelDeviceType('ParametricEq'), isFalse);
      },
    );

    test(
      'computeTonaReelPhaseRadians advances with beat and freezes when bypassed',
      () {
        final double a0 = computeTonaReelPhaseRadians(
          beat: 0.0,
          isPlaying: true,
          wowDepth: 0.4,
          flutterDepth: 0.3,
        );
        final double a1 = computeTonaReelPhaseRadians(
          beat: 0.65,
          isPlaying: true,
          wowDepth: 0.4,
          flutterDepth: 0.3,
        );
        expect(a0, equals(0.0));
        expect(a1, greaterThan(0.25));

        final double frozen = computeTonaReelPhaseRadians(
          beat: 2.5,
          isPlaying: true,
          isFrozen: true,
          wowDepth: 0.8,
          flutterDepth: 0.8,
        );
        expect(frozen, equals(0.0));
      },
    );

    testWidgets(
      'LiveTonaTinReelBadge spins with transport telemetry and preserves clean semantics',
      (WidgetTester tester) async {
        final SemanticsHandle semantics = tester.ensureSemantics();
        try {
          final controller = TonaStudioController(
            bridge: TonaRustBridge.open(),
            webAudioDriver: _StubWebAudioDriver(),
          );
          addTearDown(controller.dispose);
          await controller.initialize(startTelemetryLoop: false);

          await tester.pumpWidget(
            MaterialApp(
              home: Scaffold(
                body: Center(
                  child: LiveTonaTinReelBadge(
                    key: const Key('test_live_tona_reel'),
                    controller: controller,
                    size: 28.0,
                  ),
                ),
              ),
            ),
          );
          await tester.pumpAndSettle();

          expect(find.bySemanticsLabel('Tona'), findsOneWidget);
          expect(
            tester
                .getSemantics(
                  find.byKey(const Key('tona_tin_reel_badge_paint')),
                )
                .label,
            equals('Tona'),
          );

          CustomPaint paintAtCurrentTick() => tester.widget<CustomPaint>(
            find.byKey(const Key('tona_tin_reel_badge_paint')),
          );

          if (controller.isPlaying) {
            controller.togglePlayPause();
          }
          controller.seekToBeat(0.0);
          await tester.pump();

          final initialPainter =
              paintAtCurrentTick().painter! as TonaTinReelMarkPainter;
          expect(initialPainter.phaseRadians, equals(0.0));

          controller.togglePlayPause();
          expect(controller.isPlaying, isTrue);
          for (int i = 0; i < 18; i++) {
            controller.stepAudioAndCaptureTelemetry(
              simulatedElapsedMicros: 16667,
            );
          }
          await tester.pump();

          final spinningPainter =
              paintAtCurrentTick().painter! as TonaTinReelMarkPainter;
          expect(spinningPainter.phaseRadians, greaterThan(0.1));
          expect(spinningPainter.isRecording, isFalse);

          controller.setSessionRecordArmed(true);
          await tester.pump();
          final recordingPainter =
              paintAtCurrentTick().painter! as TonaTinReelMarkPainter;
          expect(recordingPainter.isRecording, isTrue);
          controller.setSessionRecordArmed(false);
          await tester.pump();
        } finally {
          semantics.dispose();
        }
      },
    );

    test(
      'TonaRackReelVisualizerPainter couples flange scrubPhaseOffset and freezes cleanly',
      () {
        const scrubbing = TonaRackReelVisualizerPainter(
          phaseRadians: 0.4,
          scrubPhaseOffset: 0.75,
          isScrubbing: true,
          driveNorm: 0.5,
          flutterNorm: 0.3,
        );
        expect(scrubbing.effectivePhaseRadians, closeTo(1.15, 1e-6));

        const frozen = TonaRackReelVisualizerPainter(
          phaseRadians: 0.4,
          scrubPhaseOffset: 0.75,
          isScrubbing: true,
          isFrozen: true,
          driveNorm: 0.5,
          flutterNorm: 0.3,
        );
        expect(frozen.effectivePhaseRadians, equals(0.0));
      },
    );

    testWidgets(
      'DeviceCardMiniVisualizer renders TonaRackReelVisualizerPainter for TapeEffect and scrubs X/Y',
      (WidgetTester tester) async {
        final controller = TonaStudioController(
          bridge: TonaRustBridge.open(),
          webAudioDriver: _StubWebAudioDriver(),
        );
        addTearDown(controller.dispose);
        await controller.initialize(startTelemetryLoop: false);

        final Map<int, double> currentValues = <int, double>{1: 0.35, 2: 0.25};
        const tapeDevice = DeviceCardData(
          id: DeviceId(77),
          deviceType: 'TapeEffect',
          name: 'Tonband Tape Deck',
          slotIndex: 1,
          bypassed: false,
          params: <DeviceCardParam>[
            DeviceCardParam(
              id: ParamId(1),
              name: 'drive',
              value: 0.35,
              min: 0.0,
              max: 1.0,
              defaultValue: 0.35,
              unit: '',
              formattedValue: '0.35',
            ),
            DeviceCardParam(
              id: ParamId(2),
              name: 'flutter',
              value: 0.25,
              min: 0.0,
              max: 1.0,
              defaultValue: 0.25,
              unit: '',
              formattedValue: '0.25',
            ),
          ],
        );

        await tester.pumpWidget(
          MaterialApp(
            home: Scaffold(
              body: Center(
                child: SizedBox(
                  height: 52.0,
                  child: DeviceCardMiniVisualizer(
                    trackId: const TrackId(1),
                    trackName: 'lead',
                    device: tapeDevice,
                    accentColor: TonaReelPalette.yellowfinGold,
                    controller: controller,
                    resolveParamValue:
                        (DeviceCardParam p) =>
                            currentValues[p.id.value] ?? p.value,
                    onParamChanged: (ParamId id, double val) {
                      currentValues[id.value] = val;
                    },
                  ),
                ),
              ),
            ),
          ),
        );
        await tester.pumpAndSettle();

        final vizFinder = find.byKey(
          const Key('device_visualizer_tape_reel_77'),
        );
        expect(vizFinder, findsOneWidget);

        final customPaintFinder = find.descendant(
          of: vizFinder,
          matching: find.byWidgetPredicate(
            (Widget w) =>
                w is CustomPaint && w.painter is TonaRackReelVisualizerPainter,
          ),
        );
        expect(customPaintFinder, findsOneWidget);

        await tester.drag(vizFinder, const Offset(28.0, -14.0));
        await tester.pumpAndSettle();

        expect(currentValues[1]!, greaterThan(0.35));
        expect(currentValues[2]!, greaterThan(0.25));
      },
    );

    testWidgets(
      'TonaLoadingAnimation renders TonaTinReelMarkPainter and settles cleanly',
      (WidgetTester tester) async {
        await tester.pumpWidget(
          const MaterialApp(
            home: Scaffold(
              body: TonaLoadingAnimation(label: 'Loading Tona...', size: 56.0),
            ),
          ),
        );
        await tester.pumpAndSettle();

        expect(
          find.byWidgetPredicate(
            (Widget w) =>
                w is CustomPaint && w.painter is TonaTinReelMarkPainter,
          ),
          findsOneWidget,
        );
      },
    );
  });
}
