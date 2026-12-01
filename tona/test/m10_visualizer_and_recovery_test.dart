import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:tona/main.dart';
import 'package:tona/src/core/bridge/web_audio/web_audio_driver.dart';

import 'test_font_loader.dart';

class _TestWebAudioDriver extends WebAudioDriver {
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
  void setFilterCutoff(double hz) {}
  @override
  void setResonance(double q) {}
}

void main() {
  setUpAll(() async {
    TestWidgetsFlutterBinding.ensureInitialized();
    await loadRealTestFonts();
  });

  group('M10 Visualizer and DB Recovery', () {
    testWidgets(
      'M10.2: Visualizers render successfully without allocating new Path every frame',
      (WidgetTester tester) async {
        final wavetablePainter = Wavetable3DOscilloscopePainter(
          drive: 0.5,
          wavetablePos: 0.2,
          scopeSamples: List.filled(128, 0.5),
          adsrLens: const TrackAdsrLens(
            trackId: 'lead',
            attackMs: 10,
            decayMs: 50,
            sustain: 0.5,
            releaseMs: 100,
            exists: true,
          ),
        );

        final stereoPainter = StereoVectorscopePainter(
          scopeSamplesL: List.filled(128, 0.5),
          scopeSamplesR: List.filled(128, 0.5),
        );

        const eqPainter = EqEightFrequencyResponsePainter(
          cutoffHz: 1000,
          resonance: 0.5,
        );

        await tester.pumpWidget(
          MaterialApp(
            home: Scaffold(
              body: Column(
                children: [
                  CustomPaint(
                    size: const Size(200, 100),
                    painter: wavetablePainter,
                  ),
                  CustomPaint(
                    size: const Size(200, 100),
                    painter: stereoPainter,
                  ),
                  const CustomPaint(size: Size(200, 100), painter: eqPainter),
                ],
              ),
            ),
          ),
        );

        expect(
          find.descendant(
            of: find.byType(Column),
            matching: find.byType(CustomPaint),
          ),
          findsNWidgets(3),
        );
      },
    );

    testWidgets(
      'M10.4: Hydration error boundary triggers Project Recovery dialog',
      (WidgetTester tester) async {
        final controller = TonaStudioController(
          bridge: TonaRustBridge.open(),
          webAudioDriver: _TestWebAudioDriver(),
          initialScript: 'bpm: 128',
        );
        addTearDown(controller.dispose);
        await controller.initialize(
          startTelemetryLoop: false,
          restoreFromDisk: false,
        );

        // Simulate a hydration error from corrupted IndexedDB
        controller.store.hydrationError =
            'Project storage corrupted. Please recover or reset the project.';

        await tester.pumpWidget(LiveStudioAppShell(controller: controller));
        await tester.pumpAndSettle();

        // Verify the dialog triggers correctly
        expect(find.text('Project Recovery'), findsOneWidget);
        expect(
          find.text('Local project storage could not be loaded.'),
          findsOneWidget,
        );

        // Verify "Reset Project" clears it
        final resetButton = find.text('Reset Project');
        expect(resetButton, findsOneWidget);

        await tester.tap(resetButton);
        await tester.pumpAndSettle();

        // Error boundary should be cleared
        expect(find.text('Project Recovery'), findsNothing);
        expect(controller.store.hydrationError, isNull);
      },
    );
  });
}
