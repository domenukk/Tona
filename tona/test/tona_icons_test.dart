import 'dart:typed_data';

import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:tona/src/core/bridge/tona_rust_bridge.dart';
import 'package:tona/src/core/bridge/web_audio/web_audio_driver.dart';
import 'package:tona/src/core/models/studio_models.dart';
import 'package:tona/src/features/editor/tona_code_editor_panel.dart';
import 'package:tona/src/features/preferences/studio_export_file_saver.dart';
import 'package:tona/src/features/sequencer/sampler_chop_panel.dart';

class RecordingWebAudioDriver extends WebAudioDriver {
  bool initialized = false;
  bool isPlaying = false;
  double currentBpm = 128.0;
  double cutoffHz = 2200.0;
  double resonanceQ = 3.5;
  double simulatedHardwareBeat = -1.0;
  String? lastSyncedScheduleJson;
  String nextUploadedFileName = 'custom_user_break_140bpm.wav';

  final List<({String note, double duration, String waveform, double velocity})>
  synthEvents = [];
  final List<({String drum, double velocity})> drumEvents = [];
  final List<
    ({
      String sampleName,
      int sliceIndex,
      int sliceCount,
      double startRatio,
      double endRatio,
      double pitchSemitones,
      double cutoffHz,
      int repeatCount,
      bool isReversed,
      String filterType,
      double velocity,
    })
  >
  sampleSliceEvents = [];

  void clearEvents() {
    synthEvents.clear();
    drumEvents.clear();
    sampleSliceEvents.clear();
  }

  @override
  bool get usesLookaheadScheduler => false;

  @override
  void init() {
    initialized = true;
  }

  @override
  void playSynthNote(
    String noteName, {
    double durationSec = 0.35,
    String waveform = 'sawtooth',
    double velocity = 0.85,
  }) {
    synthEvents.add((
      note: noteName,
      duration: durationSec,
      waveform: waveform,
      velocity: velocity,
    ));
  }

  @override
  void playDrum(String drumType, {double velocity = 0.85}) {
    drumEvents.add((drum: drumType, velocity: velocity));
  }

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
  }) {
    sampleSliceEvents.add((
      sampleName: sampleName,
      sliceIndex: sliceIndex,
      sliceCount: sliceCount,
      startRatio: startRatio,
      endRatio: endRatio,
      pitchSemitones: pitchSemitones,
      cutoffHz: cutoffHz,
      repeatCount: repeatCount,
      isReversed: isReversed,
      filterType: filterType,
      velocity: velocity,
    ));
  }

  @override
  void syncSchedule(String scheduleJson) {
    lastSyncedScheduleJson = scheduleJson;
  }

  @override
  void seekToBeat(double beat) {
    if (simulatedHardwareBeat >= 0.0) {
      simulatedHardwareBeat = beat;
    }
  }

  @override
  double? getAudioClockBeat() =>
      simulatedHardwareBeat >= 0.0 ? simulatedHardwareBeat : null;

  @override
  List<double> getSamplePeaks(String sampleName) {
    return List<double>.filled(96, 0.75);
  }

  @override
  void pickAndUploadAudioFile(
    void Function(String fileName, double durationSec, List<double> peaks)
    onLoaded,
  ) {
    onLoaded(nextUploadedFileName, 3.75, List<double>.filled(96, 0.8));
  }

  @override
  void setPlaying(bool playing, double bpm) {
    isPlaying = playing;
    currentBpm = bpm;
  }

  @override
  void setBpm(double bpm) {
    currentBpm = bpm;
  }

  @override
  void setFilterCutoff(double hz) {
    cutoffHz = hz;
  }

  @override
  void setResonance(double q) {
    resonanceQ = q;
  }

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
  group('TonaIcon Vector Icon Tests', () {
    test('All 26 bespoke TonaIcon paths parse to valid non-empty paths', () {
      for (final icon in TonaIcon.values) {
        final path = icon.basePath;
        expect(path, isNotNull);
        final bounds = path.getBounds();
        expect(
          bounds.width > 0 && bounds.height > 0,
          isTrue,
          reason: 'Icon ${icon.nameId} must have non-zero bounds, got $bounds',
        );
      }
    });

    testWidgets('TonaSvgIcon widget renders without throwing', (
      WidgetTester tester,
    ) async {
      for (final icon in TonaIcon.values) {
        await tester.pumpWidget(TonaSvgIcon(icon, size: 20.0));
        expect(find.byType(TonaSvgIcon), findsOneWidget);
      }
    });
  });

  group('Composition-Driven WebAudioStepSequencer & Controller Tests', () {
    test(
      'Playback dispatches actual lens drumPatterns and melodicSequences and reflects live edits',
      () async {
        final driver = RecordingWebAudioDriver();
        final bridge = TonaRustBridge.open();
        final controller = TonaStudioController(
          bridge: bridge,
          webAudioDriver: driver,
        );
        addTearDown(controller.dispose);

        await controller.initialize(startTelemetryLoop: false);
        expect(driver.initialized, isTrue);
        expect(controller.lens.drumPatterns, isNotEmpty);
        expect(controller.lens.melodicSequences, isNotEmpty);

        final sequencer = WebAudioStepSequencer();
        driver.clearEvents();
        sequencer.onTelemetryTick(
          controller.lens,
          controller.telemetry,
          driver,
          isPlaying: true,
        );
        expect(driver.drumEvents, isNotEmpty);
        expect(driver.synthEvents, isNotEmpty);
        expect(driver.drumEvents.any((e) => e.drum == 'kick'), isTrue);

        // Edit step 0 of melodic sequence 0 to 'F#3' and verify live audition + updated step playback
        driver.clearEvents();
        controller.updatePianoRollStep(
          seqIndex: 0,
          stepIndex: 0,
          noteNames: const ['F#3'],
          velocity: 0.91,
          durationSteps: 1.0,
          probability: 1.0,
        );
        expect(
          driver.synthEvents.any((e) => e.note == 'F#3' && e.velocity == 0.91),
          isTrue,
        );

        driver.clearEvents();
        sequencer.reset();
        sequencer.onTelemetryTick(
          controller.lens,
          controller.telemetry,
          driver,
          isPlaying: true,
        );
        expect(driver.synthEvents.any((e) => e.note == 'F#3'), isTrue);

        // Toggle drum step and verify immediate audition with resolved voice
        driver.clearEvents();
        controller.setDrumStep(
          patternIndex: 0,
          stepIndex: 1,
          state: DrumStepState.accent,
          velocity: 0.95,
        );
        expect(
          driver.drumEvents.any((e) => e.drum == 'kick' && e.velocity == 0.95),
          isTrue,
        );
      },
    );

    test(
      'Zero Clock Drift & Zero Slowdown Benchmark: Window-resize frame stalls (45ms-115ms) produce 0.000ms drift and zero missed drum/synth steps',
      () async {
        // Run A: Ideal 60 FPS (240 ticks x 16,667 us = 4,000,080 us)
        final driverIdeal = RecordingWebAudioDriver();
        final controllerIdeal = TonaStudioController(
          bridge: TonaRustBridge.open(),
          webAudioDriver: driverIdeal,
        );
        addTearDown(controllerIdeal.dispose);
        await controllerIdeal.initialize(startTelemetryLoop: false);
        driverIdeal.clearEvents();

        const int totalDurationUs =
            4000080; // ~4.0 seconds (8.5335 beats at 128 BPM)
        for (int i = 0; i < 240; i++) {
          controllerIdeal.stepAudioAndCaptureTelemetry(
            simulatedElapsedMicros: 16667,
          );
        }

        // Run B: Heavy Window-Resize Frame Stalls (irregular 45ms..115ms callbacks totaling exact same 4,000,080 us)
        final driverStalled = RecordingWebAudioDriver();
        final controllerStalled = TonaStudioController(
          bridge: TonaRustBridge.open(),
          webAudioDriver: driverStalled,
        );
        addTearDown(controllerStalled.dispose);
        await controllerStalled.initialize(startTelemetryLoop: false);
        driverStalled.clearEvents();

        const stallPatternUs = <int>[65000, 95000, 115000, 45000, 80000];
        int accumulatedUs = 0;
        int idx = 0;
        while (accumulatedUs < totalDurationUs) {
          final chunk = stallPatternUs[idx % stallPatternUs.length];
          final delta =
              (accumulatedUs + chunk <= totalDurationUs)
                  ? chunk
                  : (totalDurationUs - accumulatedUs);
          controllerStalled.stepAudioAndCaptureTelemetry(
            simulatedElapsedMicros: delta,
          );
          accumulatedUs += delta;
          idx++;
        }

        // 1. Verify exact 0.000 ms clock drift between 60 FPS and stalled window-resize playback
        final beatDrift =
            (controllerIdeal.telemetry.currentBeat -
                    controllerStalled.telemetry.currentBeat)
                .abs();
        expect(
          beatDrift,
          lessThan(1e-9),
          reason: 'Clock drift during window resize must be 0.000 ms',
        );

        // 2. Verify zero missed drum or synth events despite 115ms window-resize stalls
        expect(
          driverStalled.drumEvents.length,
          equals(driverIdeal.drumEvents.length),
          reason:
              'Stalled window resize must fire the exact same drum hits as 60 FPS',
        );
        expect(
          driverStalled.synthEvents.length,
          equals(driverIdeal.synthEvents.length),
          reason:
              'Stalled window resize must fire the exact same synth notes as 60 FPS',
        );
      },
    );

    test(
      'Zero Hot-Path Allocations: simulateNextTick reuses pre-allocated Float64List buffers and TonaSyntaxTextController caches TextSpan',
      () {
        const lens = TonaDocumentLens.empty;
        final frame1 = RuntimeTelemetryFrame.idle.simulateNextTick(
          lens,
          735,
          true,
          exactBeat: 0.25,
        );
        final scopeRef1 = frame1.scopeSamples;
        final specRef1 = frame1.spectrumBins;

        RuntimeTelemetryFrame current = frame1;
        for (int i = 0; i < 600; i++) {
          current = current.simulateNextTick(
            lens,
            735,
            true,
            exactBeat: (i + 2) * 0.035,
          );
        }

        // Identical backing Float64List instances across 600 ticks (0 list allocations)
        expect(identical(scopeRef1, current.scopeSamples), isTrue);
        expect(identical(specRef1, current.spectrumBins), isTrue);

        // TonaSyntaxTextController caches TextSpan and sorted tokens across repeated calls
        final syntaxCtrl = TonaSyntaxTextController(text: 'bpm = 128\n');
        syntaxCtrl.updateSyntaxMetadata(
          tokens: const <SemanticToken>[
            SemanticToken(
              line: 1,
              column: 1,
              length: 3,
              kind: SemanticTokenKind.keyword,
            ),
          ],
          diagnostics: const <TonaDiagnostic>[],
        );
        const dummyStyle = TextStyle(fontSize: 13.5);
        final Element fakeContext = _NullBuildContext();
        final span1 = syntaxCtrl.buildTextSpan(
          context: fakeContext,
          style: dummyStyle,
          withComposing: false,
        );
        for (int i = 0; i < 100; i++) {
          final spanNext = syntaxCtrl.buildTextSpan(
            context: fakeContext,
            style: dummyStyle,
            withComposing: false,
          );
          expect(identical(span1, spanNext), isTrue);
        }
        expect(syntaxCtrl.spanComputationCount, equals(1));
      },
    );

    test(
      'SampleChopLens & Controller: spawn sampler, slice trim, repeat (*2/*4), reverse (.rev), filter, and file upload',
      () async {
        final driver = RecordingWebAudioDriver();
        final controller = TonaStudioController(
          bridge: TonaRustBridge.open(),
          webAudioDriver: driver,
        );
        addTearDown(controller.dispose);
        await controller.initialize(startTelemetryLoop: false);

        // 1. Spawn a new sample slicer instrument into Tona
        controller.spawnSampleChopInstrument(
          varName: 'amen_chop',
          samplePath: 'amen_brother_136bpm.wav',
          sliceCount: 16,
          cutoffHz: 3200.0,
          resonance: 0.35,
        );
        expect(controller.sampleChops, hasLength(1));
        expect(
          controller.sourceCode,
          contains('amen_chop = Sample("amen_brother_136bpm.wav").slice(16'),
        );

        // 2. Edit step 0 to slice 7 repeated 4x (7*4) and step 1 to slice 2 reversed (2.rev)
        driver.clearEvents();
        controller.updateSampleChopStep(
          chopIndex: 0,
          stepIndex: 0,
          newStep: const SampleChopStep(
            stepIndex: 0,
            sliceIndex: 7,
            repeatCount: 4,
          ),
        );
        expect(controller.sourceCode, contains('7*4'));
        expect(
          driver.sampleSliceEvents.any(
            (e) => e.sliceIndex == 7 && e.repeatCount == 4,
          ),
          isTrue,
        );

        driver.clearEvents();
        controller.updateSampleChopStep(
          chopIndex: 0,
          stepIndex: 1,
          newStep: const SampleChopStep(
            stepIndex: 1,
            sliceIndex: 2,
            isReversed: true,
          ),
        );
        expect(controller.sourceCode, contains('2.rev'));
        // Reversed slice passes explicit isReversed: true while preserving valid startRatio < endRatio
        expect(
          driver.sampleSliceEvents.any(
            (e) =>
                e.sliceIndex == 2 && e.isReversed && e.startRatio < e.endRatio,
          ),
          isTrue,
        );

        // Verify lookahead schedule JSON serializes isReversed, filterType, and pitchSemitones for Web Audio engine
        final scheduleJson = WebAudioStepSequencer().buildLookaheadScheduleJson(
          controller.lens,
          sampleChops: controller.sampleChops,
        );
        expect(
          scheduleJson,
          contains(
            '"sliceIndex":7,"repeat":4,"isReversed":false,"pitchSemitones":0.0',
          ),
        );
        expect(
          scheduleJson,
          contains(
            '"sliceIndex":2,"repeat":1,"isReversed":true,"pitchSemitones":0.0',
          ),
        );

        // 3. Update start/end trim, pitch shift, and HighPass filter mode
        controller.updateActiveSampleParameters(
          startRatio: 0.12,
          endRatio: 0.88,
          pitchSemitones: 2.5,
          filterCutoffHz: 1850.0,
          filterResonance: 0.62,
          filterMode: SampleFilterMode.highPass,
        );
        expect(controller.activeSampleChop!.startRatio, closeTo(0.12, 0.01));
        expect(controller.activeSampleChop!.endRatio, closeTo(0.88, 0.01));
        expect(controller.activeSampleChop!.pitchSemitones, closeTo(2.5, 0.05));
        expect(controller.activeSampleChop!.cutoffHz, closeTo(1850.0, 1.0));
        expect(
          controller.activeSampleChop!.filterMode,
          SampleFilterMode.highPass,
        );
        expect(
          controller.sourceCode,
          contains(
            '.slice(\n'
            '        16,\n'
            '        start: 0.12,\n'
            '        end: 0.88,\n'
            '        pitch: 2.5,\n'
            '    )',
          ),
        );
        expect(controller.sourceCode, contains('.hpf(1.85khz, res: 0.62)'));
        expect(driver.cutoffHz, closeTo(1850.0, 1.0));

        // 4. Test combined per-step pitch + reverse + repeat token (2^+3.rev*2)
        driver.clearEvents();
        controller.updateSampleChopStep(
          chopIndex: 0,
          stepIndex: 2,
          newStep: const SampleChopStep(
            stepIndex: 2,
            sliceIndex: 2,
            pitchSemitones: 3.0,
            isReversed: true,
            repeatCount: 2,
          ),
        );
        expect(controller.sourceCode, contains('2^+3.rev*2'));
        expect(
          driver.sampleSliceEvents.any(
            (e) =>
                e.sliceIndex == 2 &&
                e.isReversed &&
                e.repeatCount == 2 &&
                (e.pitchSemitones - 5.5).abs() < 0.05 &&
                e.filterType == 'highpass',
          ),
          isTrue,
        );

        // 5. Upload custom audio file and verify it registers and binds to active sampler
        final wavBd = ByteData(44 + 1024);
        const riff = <int>[0x52, 0x49, 0x46, 0x46];
        const wave = <int>[0x57, 0x41, 0x56, 0x45];
        const fmt = <int>[0x66, 0x6D, 0x74, 0x20];
        const dataTag = <int>[0x64, 0x61, 0x74, 0x61];
        for (int i = 0; i < 4; i++) {
          wavBd.setUint8(i, riff[i]);
          wavBd.setUint8(8 + i, wave[i]);
          wavBd.setUint8(12 + i, fmt[i]);
          wavBd.setUint8(36 + i, dataTag[i]);
        }
        wavBd
          ..setUint32(4, 36 + 1024, Endian.little)
          ..setUint32(16, 16, Endian.little)
          ..setUint16(20, 1, Endian.little)
          ..setUint16(22, 1, Endian.little)
          ..setUint32(24, 44100, Endian.little)
          ..setUint32(28, 88200, Endian.little)
          ..setUint16(32, 2, Endian.little)
          ..setUint16(34, 16, Endian.little)
          ..setUint32(40, 1024, Endian.little);
        for (int i = 0; i < 512; i++) {
          wavBd.setInt16(44 + i * 2, (i.isEven ? 6000 : -6000), Endian.little);
        }
        StudioExportFileSaver.filePickerOverrideForTesting =
            (String accept) async => PickedStudioFile(
              name: 'custom_user_break_140bpm.wav',
              bytes: wavBd.buffer.asUint8List(),
            );
        addTearDown(() {
          StudioExportFileSaver.filePickerOverrideForTesting = null;
        });
        final uploaded = await controller.uploadAndLoadSampleFile();
        expect(uploaded, equals('custom_user_break_140bpm.wav'));
        expect(
          controller.uploadedSamples.any(
            (s) => s.fileName == 'custom_user_break_140bpm.wav',
          ),
          isTrue,
        );
        expect(
          controller.activeSampleChop!.samplePath,
          equals('custom_user_break_140bpm.wav'),
        );
      },
    );

    testWidgets(
      'SamplerChopStudioPanel UI: disk sample browser, slice pads, REV audition, filter modes, chop presets, and 16-step chopper bi-directionally update Tona',
      (WidgetTester tester) async {
        await tester.binding.setSurfaceSize(const Size(1280, 900));
        addTearDown(() => tester.binding.setSurfaceSize(null));

        final driver = RecordingWebAudioDriver();
        final controller = TonaStudioController(
          bridge: TonaRustBridge.open(),
          webAudioDriver: driver,
        );
        addTearDown(controller.dispose);
        await controller.initialize(startTelemetryLoop: false);

        await tester.pumpWidget(
          MaterialApp(
            home: Scaffold(
              body: ListenableBuilder(
                listenable: controller,
                builder:
                    (context, _) =>
                        SamplerChopStudioPanel(controller: controller),
              ),
            ),
          ),
        );

        // Initially no sampler in script -> shows disk catalog card
        expect(
          find.byKey(const Key('sampler_disk_catalog_card')),
          findsOneWidget,
        );

        // Tap 'NEW SAMPLER' button to spawn amen_chop = Sample("drum_break_120bpm.wav").slice(16)
        await tester.tap(find.byKey(const Key('sampler_spawn_default_btn')));
        await tester.pumpAndSettle();

        expect(controller.sampleChops, hasLength(1));
        expect(
          find.byKey(const Key('sampler_waveform_canvas')),
          findsOneWidget,
        );
        expect(find.byKey(const Key('sampler_slice_pad_5')), findsOneWidget);

        // Tap slice pad 5 to audition & select brush slice #5, then assign to step 0
        driver.clearEvents();
        await tester.tap(find.byKey(const Key('sampler_slice_pad_5')));
        await tester.pump();
        expect(
          driver.sampleSliceEvents.any(
            (e) => e.sliceIndex == 5 && !e.isReversed,
          ),
          isTrue,
        );

        await tester.tap(find.byKey(const Key('sampler_step_assign_0')));
        await tester.pumpAndSettle();
        expect(controller.activeSampleChop!.steps[0].sliceIndex, equals(5));

        // Tap step 0 modifier button to cycle repeat/rev (1x -> x2 -> x4 -> REV -> REVx2)
        await tester.tap(find.byKey(const Key('sampler_step_mod_0')));
        await tester.pumpAndSettle();
        expect(controller.activeSampleChop!.steps[0].repeatCount, equals(2));
        expect(controller.sourceCode, contains('5*2'));

        await tester.tap(find.byKey(const Key('sampler_step_mod_0')));
        await tester.pumpAndSettle();
        expect(controller.activeSampleChop!.steps[0].repeatCount, equals(4));

        await tester.tap(find.byKey(const Key('sampler_step_mod_0')));
        await tester.pumpAndSettle();
        expect(controller.activeSampleChop!.steps[0].isReversed, isTrue);
        expect(controller.activeSampleChop!.steps[0].repeatCount, equals(1));
        expect(controller.sourceCode, contains('5.rev'));

        await tester.tap(find.byKey(const Key('sampler_step_mod_0')));
        await tester.pumpAndSettle();
        expect(controller.activeSampleChop!.steps[0].isReversed, isTrue);
        expect(controller.activeSampleChop!.steps[0].repeatCount, equals(2));
        expect(controller.sourceCode, contains('5.rev*2'));

        // Tap step 0 pitch button to nudge per-step pitch (0st -> +3st)
        await tester.tap(find.byKey(const Key('sampler_step_pitch_0')));
        await tester.pumpAndSettle();
        expect(
          controller.activeSampleChop!.steps[0].pitchSemitones,
          closeTo(3.0, 0.05),
        );
        expect(controller.sourceCode, contains('5^+3.rev*2'));

        // Toggle REV AUDITION mode and tap slice pad 3 -> auditions with isReversed: true
        driver.clearEvents();
        await tester.tap(find.byKey(const Key('sampler_rev_audition_toggle')));
        await tester.pump();
        await tester.tap(find.byKey(const Key('sampler_slice_pad_3')));
        await tester.pump();
        expect(
          driver.sampleSliceEvents.any(
            (e) => e.sliceIndex == 3 && e.isReversed,
          ),
          isTrue,
        );

        // Switch Filter Mode to BandPass (BPF) and apply French Electro chop preset
        await tester.tap(find.byKey(const Key('sampler_filter_mode_bandPass')));
        await tester.pumpAndSettle();
        expect(
          controller.activeSampleChop!.filterMode,
          SampleFilterMode.bandPass,
        );
        expect(controller.sourceCode, contains('.bpf('));

        await tester.tap(
          find.byKey(const Key('sampler_preset_french_electro')),
        );
        await tester.pumpAndSettle();
        expect(controller.sourceCode, contains('3^+3'));
      },
    );
  });
}

class _NullBuildContext extends Element {
  _NullBuildContext() : super(const SizedBox.shrink());

  @override
  bool get debugDoingBuild => false;
}
