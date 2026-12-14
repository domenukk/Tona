import 'dart:math' as math;

import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';

import 'package:tona/src/core/bridge/tona_rust_bridge.dart';
import 'package:tona/src/core/bridge/web_audio/web_audio_driver.dart';
import 'package:tona/src/core/models/sample_chop_models.dart';
import 'package:tona/src/core/models/studio_collab_models.dart';
import 'package:tona/src/core/protocol/studio_protocol.g.dart';
import 'package:tona/src/features/sequencer/sampler_chop_panel.dart';
import 'package:tona/src/features/sequencer/sampler_chop_widgets.dart';

class _RecordingWebAudioDriver extends WebAudioDriver {
  final List<String> loadedScripts = <String>[];
  final List<String> liveParamUpdates = <String>[];

  @override
  void init() {}

  @override
  void loadScript(String source) {
    loadedScripts.add(source);
  }

  @override
  void setNodeParameter(String nodeName, String paramName, double value) {
    liveParamUpdates.add('$nodeName.$paramName=$value');
    super.setNodeParameter(nodeName, paramName, value);
  }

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
  void setFilterCutoff(double hz) {}

  @override
  void setResonance(double q) {}
}

void main() {
  TestWidgetsFlutterBinding.ensureInitialized();

  group('M5.3: Sampler Waveform Editor & True Peaks', () {
    test('computes true multi-resolution min/max peaks from PCM', () {
      final pcm = List<double>.generate(2048, (int i) {
        return 0.8 * math.sin(i * 2.0 * math.pi / 128.0);
      });

      final multiRes = MultiResolutionPeaks.fromPcm(pcm);
      expect(multiRes.coarse.length, 64);
      expect(multiRes.medium.length, 256);
      expect(multiRes.fine.length, 1024);

      // Verify min is negative and max is positive
      expect(
        multiRes.coarse.any((WaveformMinMaxPeak p) => p.min < -0.5),
        isTrue,
      );
      expect(
        multiRes.coarse.any((WaveformMinMaxPeak p) => p.max > 0.5),
        isTrue,
      );
      expect(
        multiRes.coarse.any((WaveformMinMaxPeak p) => p.rms > 0.4),
        isTrue,
      );
    });

    testWidgets('renders true min/max waveform peaks with handles and markers', (
      WidgetTester tester,
    ) async {
      tester.view.physicalSize = const Size(1920, 1080);
      tester.view.devicePixelRatio = 1.0;
      addTearDown(() {
        tester.view.resetPhysicalSize();
        tester.view.resetDevicePixelRatio();
      });

      final controller = TonaStudioController(
        bridge: TonaRustBridge.open(),
        initialScript:
            'amen_chop = Sample("drum_break_120bpm.wav").slice(16)\namen_chop.play [0 1 2 3]\n',
      );
      addTearDown(controller.dispose);
      await controller.initialize(
        startTelemetryLoop: false,
        restoreFromDisk: false,
      );

      await tester.pumpWidget(
        MaterialApp(
          theme: ThemeData.dark(),
          home: Scaffold(
            body: SizedBox(
              width: 1920,
              height: 1080,
              child: SamplerChopStudioPanel(controller: controller),
            ),
          ),
        ),
      );
      await tester.pumpAndSettle();

      // 1. Verify transient threshold slider exists
      final thresholdFinder = find.byKey(
        const Key('sampler_transient_threshold_slider'),
      );
      expect(thresholdFinder, findsOneWidget);

      // 2. Verify Slice to Drum Pattern button exists
      final sliceToDrumBtn = find.byKey(
        const Key('sampler_slice_to_drum_pattern_btn'),
      );
      expect(sliceToDrumBtn, findsOneWidget);

      // 3. Tap Slice to Drum Pattern
      await tester.tap(sliceToDrumBtn, warnIfMissed: false);
      await tester.pumpAndSettle();

      // 4. Drag the transient threshold slider
      await tester.drag(
        thresholdFinder,
        const Offset(30, 0),
        warnIfMissed: false,
      );
      await tester.pumpAndSettle();

      // 5. Verify waveform canvas exists with custom painter
      final canvasFinder = find.byKey(const Key('sampler_waveform_canvas'));
      expect(canvasFinder, findsOneWidget);
    });

    testWidgets(
      'waveform painter draws handles for start, end, loop, and fade',
      (WidgetTester tester) async {
        const peaks = <WaveformMinMaxPeak>[
          WaveformMinMaxPeak(min: -0.8, max: 0.8, rms: 0.56),
          WaveformMinMaxPeak(min: -0.4, max: 0.6, rms: 0.35),
          WaveformMinMaxPeak(min: -0.9, max: 0.7, rms: 0.62),
          WaveformMinMaxPeak(min: -0.2, max: 0.3, rms: 0.18),
        ];

        const painter = SamplerWaveformSlicePainter(
          peaks: <double>[0.8, 0.6, 0.9, 0.3],
          minMaxPeaks: peaks,
          sliceCount: 4,
          startRatio: 0.1,
          endRatio: 0.9,
          loopStartRatio: 0.2,
          loopEndRatio: 0.8,
          fadeInRatio: 0.05,
          fadeOutRatio: 0.08,
          sliceMarkers: <double>[0.0, 0.25, 0.5, 0.75],
          selectedSlice: 1,
          playingSlice: 2,
        );

        expect(painter.minMaxPeaks, isNotEmpty);
        expect(painter.loopStartRatio, 0.2);
        expect(painter.fadeInRatio, 0.05);
        expect(painter.sliceMarkers.length, 4);

        // Verify shouldRepaint logic
        const painter2 = SamplerWaveformSlicePainter(
          peaks: <double>[0.8, 0.6, 0.9, 0.3],
          minMaxPeaks: peaks,
          sliceCount: 4,
          startRatio: 0.15, // Changed
          endRatio: 0.9,
          selectedSlice: 1,
          playingSlice: 2,
        );
        expect(painter.shouldRepaint(painter2), isTrue);

        const painterSame = SamplerWaveformSlicePainter(
          peaks: <double>[0.8, 0.6, 0.9, 0.3],
          minMaxPeaks: peaks,
          sliceCount: 4,
          startRatio: 0.1,
          endRatio: 0.9,
          loopStartRatio: 0.2,
          loopEndRatio: 0.8,
          fadeInRatio: 0.05,
          fadeOutRatio: 0.08,
          sliceMarkers: <double>[0.0, 0.25, 0.5, 0.75],
          selectedSlice: 1,
          playingSlice: 2,
        );
        expect(painter.shouldRepaint(painterSame), isFalse);
      },
    );

    testWidgets(
      'paints minMaxPeaks, handles, and empty fallback without error',
      (WidgetTester tester) async {
        await tester.pumpWidget(
          const MaterialApp(
            home: Scaffold(
              body: Center(
                child: SizedBox(
                  width: 600,
                  height: 120,
                  child: CustomPaint(
                    painter: SamplerWaveformSlicePainter(
                      peaks: <double>[],
                      minMaxPeaks: <WaveformMinMaxPeak>[
                        WaveformMinMaxPeak(min: -0.9, max: 0.9, rms: 0.65),
                        WaveformMinMaxPeak(min: -0.3, max: 0.4, rms: 0.25),
                      ],
                      sliceCount: 8,
                      startRatio: 0.05,
                      endRatio: 0.95,
                      loopStartRatio: 0.1,
                      loopEndRatio: 0.85,
                      fadeInRatio: 0.1,
                      fadeOutRatio: 0.15,
                      sliceMarkers: <double>[0.05, 0.3, 0.6, 0.95],
                      selectedSlice: 0,
                      playingSlice: 1,
                      playingSliceReversed: true,
                      playingSubSliceProgress: 0.5,
                    ),
                  ),
                ),
              ),
            ),
          ),
        );
        await tester.pump();
        expect(find.byType(CustomPaint), findsWidgets);

        // Also verify empty waveform graticule fallback (zero synthetic PRNG)
        await tester.pumpWidget(
          const MaterialApp(
            home: Scaffold(
              body: Center(
                child: SizedBox(
                  width: 600,
                  height: 120,
                  child: CustomPaint(
                    painter: SamplerWaveformSlicePainter(
                      peaks: <double>[],
                      minMaxPeaks: <WaveformMinMaxPeak>[],
                      sliceCount: 4,
                      startRatio: 0.0,
                      endRatio: 1.0,
                      selectedSlice: 0,
                      playingSlice: null,
                    ),
                  ),
                ),
              ),
            ),
          ),
        );
        await tester.pump();
        expect(find.byType(CustomPaint), findsWidgets);
      },
    );

    testWidgets(
      'waveform canvas handles drag gestures for trim and slice markers',
      (WidgetTester tester) async {
        tester.view.physicalSize = const Size(1920, 1080);
        tester.view.devicePixelRatio = 1.0;
        addTearDown(() {
          tester.view.resetPhysicalSize();
          tester.view.resetDevicePixelRatio();
        });

        final controller = TonaStudioController(
          bridge: TonaRustBridge.open(),
          initialScript:
              'amen_chop = Sample("drum_break_120bpm.wav").slice(16)\namen_chop.play [0 1 2 3]\n',
        );
        addTearDown(controller.dispose);
        await controller.initialize(
          startTelemetryLoop: false,
          restoreFromDisk: false,
        );

        await tester.pumpWidget(
          MaterialApp(
            theme: ThemeData.dark(),
            home: Scaffold(
              body: SizedBox(
                width: 1920,
                height: 1080,
                child: SamplerChopStudioPanel(controller: controller),
              ),
            ),
          ),
        );
        await tester.pumpAndSettle();

        final canvasFinder = find.byKey(const Key('sampler_waveform_canvas'));
        expect(canvasFinder, findsOneWidget);

        // Drag across canvas to test gesture handlers
        await tester.drag(
          canvasFinder,
          const Offset(50, 0),
          warnIfMissed: false,
        );
        await tester.pumpAndSettle();

        // Tap on canvas to select slice
        await tester.tap(canvasFinder, warnIfMissed: false);
        await tester.pumpAndSettle();
      },
    );

    test(
      'SampleChopLens syntax generation produces canonical Tona with zero legacy > pipes or .play [...]',
      () {
        final controller = TonaStudioController(
          bridge: TonaRustBridge.open(),
          initialScript: 'bpm = 120\n',
        );
        addTearDown(controller.dispose);
        controller.loadScript('bpm = 120\n', quantized: false);

        controller.spawnSampleChopInstrument(
          varName: 'amen',
          samplePath: 'breaks/amen.wav',
          sliceCount: 16,
          cutoffHz: 4200.0,
          resonance: 0.4,
        );

        final spawned = controller.sourceCode;
        // Verify no legacy > pipes
        expect(spawned, isNot(contains('>')));
        // Verify no legacy .play [...]
        expect(spawned, isNot(contains('.play')));
        // Verify canonical instrument declaration and pattern
        expect(spawned, contains('amen = Sample("breaks/amen.wav").slice(16)'));
        expect(spawned, contains('amen [0 1 2 3'));

        // Verify updateSampleChopStep updates pattern via Rust SSOT without emitting .play
        expect(controller.sampleChops, isNotEmpty);
        controller.updateSampleChopStep(
          chopIndex: 0,
          stepIndex: 0,
          newStep: const SampleChopStep(stepIndex: 0, sliceIndex: 4),
        );
        controller.updateSampleChopStep(
          chopIndex: 0,
          stepIndex: 1,
          newStep: const SampleChopStep(
            stepIndex: 1,
            sliceIndex: 5,
            repeatCount: 2,
          ),
        );
        controller.updateSampleChopStep(
          chopIndex: 0,
          stepIndex: 2,
          newStep: const SampleChopStep(
            stepIndex: 2,
            sliceIndex: 6,
            isReversed: true,
          ),
        );
        final updated = controller.sourceCode;
        expect(updated, isNot(contains('.play')));
        expect(updated, contains('amen [4 5*2 6.rev'));

        // Verify updateActiveSampleParameters produces canonical .lpf(...) without legacy > pipes
        controller.updateActiveSampleParameters(
          startRatio: 0.15,
          endRatio: 0.85,
          pitchSemitones: 3.0,
          filterCutoffHz: 2800.0,
          filterResonance: 0.70,
        );
        final paramsUpdated = controller.sourceCode;
        expect(paramsUpdated, isNot(contains('>')));
        expect(paramsUpdated, contains('start: 0.15'));
        expect(paramsUpdated, contains('end: 0.85'));
        expect(paramsUpdated, contains('pitch: 3'));
        expect(paramsUpdated, contains('.lpf(2.8khz, res: 0.7)'));

        // Verify applyCompletionItem updates sourceCode and cursorByteOffset cleanly
        controller.loadScript('bpm = 120\nlead = Poly', quantized: false);
        controller.updateCursorOffset(controller.sourceCode.length);
        controller.applyCompletionItem(
          const TouchCompletionItem(
            label: 'PolySynth',
            kind: 'module',
            detail: 'Polyphonic analog synthesizer',
          ),
        );
        expect(controller.sourceCode, contains('lead = PolySynth'));
        expect(
          controller.cursorByteOffset,
          equals('bpm = 120\nlead = PolySynth'.length),
        );
      },
    );

    test(
      'SampleChopLens routes sample chopping and parameters through structured StudioIntents',
      () {
        const chop = SampleChopLens(
          sampleIndex: 0,
          instrumentId: 'breakbeat',
          samplePath: 'breaks/think.wav',
          sliceCount: 16,
          startRatio: 0.1,
          endRatio: 0.9,
          pitchSemitones: 2.0,
          cutoffHz: 3500.0,
          resonanceQ: 0.5,
          sectionName: 'intro',
          steps: <SampleChopStep>[],
          waveformPeaks: <double>[],
        );

        // 1. Add track intent
        final addTrack = chop.toAddTrackIntent();
        expect(addTrack, isA<StudioIntentAddTrack>());
        expect((addTrack as StudioIntentAddTrack).name, equals('breakbeat'));
        expect(addTrack.trackType, equals('sampler'));

        // 2. Parameter intents for window, pitch, and filter
        final paramIntents = chop.toParameterIntents(
          trackId: const TrackId(1),
          samplerDeviceId: const DeviceId(10),
          filterDeviceId: const DeviceId(20),
          startRatio: 0.15,
          endRatio: 0.85,
          pitchSemitones: 3.0,
          cutoffHz: 2800.0,
          resonanceQ: 0.65,
        );
        expect(paramIntents.length, equals(5));
        expect(
          paramIntents.every(
            (StudioIntent i) => i is StudioIntentSetDeviceParam,
          ),
          isTrue,
        );

        final startIntent = paramIntents[0] as StudioIntentSetDeviceParam;
        expect(startIntent.paramId.value, equals(101));
        expect(startIntent.value, closeTo(0.15, 1e-4));

        final cutoffIntent = paramIntents[3] as StudioIntentSetDeviceParam;
        expect(cutoffIntent.paramId.value, equals(1));
        expect(cutoffIntent.value, closeTo(2800.0, 1e-4));

        // 3. Step intent
        final stepIntent = chop.toStepIntent(
          trackId: const TrackId(1),
          stepIndex: 2,
          step: const SampleChopStep(
            stepIndex: 2,
            sliceIndex: 7,
            velocity: 0.8,
          ),
        );
        expect(stepIntent, isA<StudioIntentSetDrumStepVelocity>());
        final drumStep = stepIntent as StudioIntentSetDrumStepVelocity;
        expect(drumStep.voice, equals(7));
        expect(drumStep.step, equals(2));
        expect(drumStep.velocity, equals((0.8 * 127).round()));
      },
    );

    test(
      'isLoopOnlyEdit skips webAudio.loadScript on pure loop updates while playing, but never skips subsequent scrubInCodeValue or loadScript edits',
      () async {
        final driver = _RecordingWebAudioDriver();
        final controller = TonaStudioController(
          bridge: TonaRustBridge.open(),
          webAudioDriver: driver,
          initialIsPlaying: true,
        );
        addTearDown(controller.dispose);
        await controller.initialize(
          startTelemetryLoop: false,
          restoreFromDisk: false,
        );

        controller.setLoopRegion(0.0, 16.0);
        driver.loadedScripts.clear();

        // 1. Pure loop region change while playing -> isLoopOnlyEdit == true -> skips loadScript
        controller.setLoopRegion(0.0, 8.0);
        expect(driver.loadedScripts, isEmpty);

        // 2. Subsequent scrubInCodeValue (live-patchable cutoff edit) while playing patches live audio
        //    without click-inducing full loadScript reloads, and commits `2.4khz` to canonical source.
        controller.selectInstrument('lead');
        final cutoffLens = controller.activeCutoffLens!;
        driver.liveParamUpdates.clear();
        controller.scrubInCodeValue(cutoffLens, 2400.0);
        expect(controller.sourceCode, contains('2.4khz'));
        expect(driver.liveParamUpdates, contains('lead.cutoff=2400.0'));
        expect(driver.loadedScripts, isEmpty);

        // 3. Combined loop + note/cutoff edit via loadScript while playing -> MUST NOT be skipped
        final modifiedCode = controller.sourceCode
            .replaceAll('2.4khz', '3.2khz')
            .replaceAll('loop 1..3', 'loop 1..4');
        controller.loadScript(modifiedCode, quantized: false);
        expect(driver.loadedScripts, isNotEmpty);
        expect(driver.loadedScripts.last, contains('3.2khz'));
      },
    );

    testWidgets(
      'M11.4: SamplerChopStudioPanel renders genuine visible labels, persists custom slice markers per track on TonaStudioController, and enforces >= 10.0px typography',
      (WidgetTester tester) async {
        tester.view.physicalSize = const Size(1920, 1080);
        tester.view.devicePixelRatio = 1.0;
        addTearDown(() {
          tester.view.resetPhysicalSize();
          tester.view.resetDevicePixelRatio();
        });

        final controller = TonaStudioController(
          bridge: TonaRustBridge.open(),
          initialScript:
              'amen_chop = Sample("drum_break_120bpm.wav").slice(16)\n'
              'vox_chop = Sample("vocal_chop_phrase.wav").slice(8)\n'
              'amen_chop [0 1 2 3]\n'
              'vox_chop [0 1 2 3]\n',
        );
        addTearDown(controller.dispose);
        await controller.initialize(
          startTelemetryLoop: false,
          restoreFromDisk: false,
        );

        await tester.pumpWidget(
          MaterialApp(
            theme: ThemeData.dark(),
            home: Scaffold(
              body: SizedBox(
                width: 1920,
                height: 1080,
                child: SamplerChopStudioPanel(controller: controller),
              ),
            ),
          ),
        );
        await tester.pumpAndSettle();

        // 1. All required labels are genuinely visible with non-zero width and height
        for (final String visibleLabel in <String>[
          'Reverse',
          'Normalize',
          'Auto-Transient',
          'Chop Mode:',
          'Warp:',
          'Transient',
          'Slice Pads (16)',
        ]) {
          final Finder finder = find.text(visibleLabel);
          expect(
            finder,
            findsWidgets,
            reason: 'Expected "$visibleLabel" to be rendered',
          );
          final Size size = tester.getSize(finder.first);
          expect(
            size.width,
            greaterThan(10.0),
            reason: '"$visibleLabel" must have non-zero width',
          );
          expect(
            size.height,
            greaterThan(8.0),
            reason: '"$visibleLabel" must have non-zero height',
          );
        }

        // 2. Interactive slice_marker_1 handle exists on the waveform and persists across track switches / rebuilds
        final Finder marker1 = find.byKey(const Key('slice_marker_1'));
        expect(marker1, findsOneWidget);
        await tester.drag(marker1, const Offset(45.0, 0.0));
        await tester.pumpAndSettle();

        final List<double>? savedMarkers = controller
            .customSliceMarkersForTrack('amen_chop');
        expect(savedMarkers, isNotNull);
        expect(savedMarkers!.length, greaterThan(1));
        final double draggedPos = savedMarkers[1];

        // Rebuild widget tree from scratch to verify persistence on controller
        await tester.pumpWidget(const SizedBox.shrink());
        await tester.pumpWidget(
          MaterialApp(
            theme: ThemeData.dark(),
            home: Scaffold(
              body: SizedBox(
                width: 1920,
                height: 1080,
                child: SamplerChopStudioPanel(controller: controller),
              ),
            ),
          ),
        );
        await tester.pumpAndSettle();

        expect(
          controller.customSliceMarkersForTrack('amen_chop')![1],
          closeTo(draggedPos, 1e-6),
        );

        // 3. All Text widgets in SamplerChopStudioPanel enforce >= 10.0px font size
        for (final Text textWidget in tester.widgetList<Text>(
          find.byType(Text),
        )) {
          final double? fontSize = textWidget.style?.fontSize;
          if (fontSize != null) {
            expect(
              fontSize,
              greaterThanOrEqualTo(10.0),
              reason:
                  'SamplerChopStudioPanel Text "${textWidget.data}" has fontSize $fontSize < 10.0',
            );
          }
        }

        // 4. M12.4: Wire Normalize button to peak-normalized gain & interactive WARP mode cycling
        controller.detailEditor.cacheSampleWaveformPeaks(
          'drum_break_120bpm.wav',
          const <double>[0.25, -0.50, 0.40, 0.35],
        );
        await tester.tap(find.byKey(const Key('sampler_normalize_btn')));
        await tester.pumpAndSettle();

        // Peak 0.50 -> +6.02 dB gain normalization applied to amen_chop track volume & peaks normalized to 1.0
        final normalizedPeaks = controller.getWaveformPeaksForSample(
          'drum_break_120bpm.wav',
        );
        expect(
          normalizedPeaks.map((double p) => p.abs()).reduce(math.max),
          closeTo(1.0, 1e-3),
        );
        final amenStrip =
            controller.arrangementTrackStrips
                .where((s) => s.trackId == 'amen_chop')
                .firstOrNull;
        expect(amenStrip, isNotNull);
        expect(amenStrip!.volumeDb, closeTo(6.02, 0.2));

        // Interactive WARP mode badge cycles Beats -> Tones -> Texture -> Re-Pitch -> Beats
        final warpBtn = find.byKey(const Key('sampler_warp_mode_btn'));
        expect(warpBtn, findsOneWidget);
        expect(controller.sampleWarpModeForTrack('amen_chop'), equals('Beats'));
        await tester.tap(warpBtn);
        await tester.pumpAndSettle();
        expect(controller.sampleWarpModeForTrack('amen_chop'), equals('Tones'));
        expect(find.text('Tones'), findsOneWidget);
        await tester.tap(warpBtn);
        await tester.pumpAndSettle();
        expect(
          controller.sampleWarpModeForTrack('amen_chop'),
          equals('Texture'),
        );
        await tester.tap(warpBtn);
        await tester.pumpAndSettle();
        expect(
          controller.sampleWarpModeForTrack('amen_chop'),
          equals('Re-Pitch'),
        );
        await tester.tap(warpBtn);
        await tester.pumpAndSettle();
        expect(controller.sampleWarpModeForTrack('amen_chop'), equals('Beats'));
      },
    );
  });
}
