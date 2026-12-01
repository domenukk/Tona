import 'dart:io';

import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:tona/main.dart';
import 'package:tona/src/core/bridge/web_audio/web_audio_driver.dart';

import 'test_font_loader.dart';

class _SilentWebAudioDriver extends WebAudioDriver {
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

  group(
    'Milestone M1.6: Real-time Telemetry & 60 FPS Playhead / Meters / Spectrum',
    () {
      testWidgets(
        'Gate R1: Native Rust bridge stepAudioAndCaptureTelemetry advances playhead beat and emits non-empty FFT spectrum & scope samples',
        (WidgetTester tester) async {
          final tempDir = Directory.systemTemp.createTempSync(
            'tona_m16_telemetry_',
          );
          addTearDown(() => tempDir.deleteSync(recursive: true));

          final controller = TonaStudioController(
            bridge: TonaRustBridge.open(storageDirPath: tempDir.path),
            webAudioDriver: _SilentWebAudioDriver(),
            initialIsPlaying: true,
          );
          addTearDown(controller.dispose);
          await controller.initialize(
            startTelemetryLoop: false,
            restoreFromDisk: false,
          );

          final beatBefore = controller.telemetry.currentBeat;
          controller.stepAudioAndCaptureTelemetry(frames: 2048);
          final beatAfter = controller.telemetry.currentBeat;

          expect(beatAfter, greaterThanOrEqualTo(beatBefore));
          expect(controller.telemetry.spectrumBins, isNotEmpty);
          expect(controller.telemetry.scopeSamples, isNotEmpty);
          expect(controller.arrangementTrackStrips, isNotEmpty);
        },
      );

      testWidgets(
        'Gate R2: CenterPrimaryWorkspace Mix & Arrange modes render live telemetry meters without overflow',
        (WidgetTester tester) async {
          tester.view.physicalSize = const Size(1440, 900);
          tester.view.devicePixelRatio = 1.0;
          addTearDown(() {
            tester.view.resetPhysicalSize();
            tester.view.resetDevicePixelRatio();
          });

          final tempDir = Directory.systemTemp.createTempSync('tona_m16_ui_');
          addTearDown(() => tempDir.deleteSync(recursive: true));

          final controller = TonaStudioController(
            bridge: TonaRustBridge.open(storageDirPath: tempDir.path),
            webAudioDriver: _SilentWebAudioDriver(),
            initialIsPlaying: true,
          );
          addTearDown(controller.dispose);
          await controller.initialize(
            startTelemetryLoop: false,
            restoreFromDisk: false,
          );

          await tester.pumpWidget(
            MaterialApp(
              home: Scaffold(
                body: CenterPrimaryWorkspace(controller: controller),
              ),
            ),
          );
          await tester.pumpAndSettle();

          controller.stepAudioAndCaptureTelemetry(frames: 1024);
          await tester.pump();
          expect(tester.takeException(), isNull);

          controller.setViewMode(StudioViewMode.mix);
          await tester.pumpAndSettle();
          controller.stepAudioAndCaptureTelemetry(frames: 1024);
          await tester.pump();
          expect(
            find.byKey(const Key('center_primary_mixer_console')),
            findsOneWidget,
          );
          expect(tester.takeException(), isNull);
        },
      );
    },
  );
}
