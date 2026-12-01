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

void _configureViewport(WidgetTester tester, Size size) {
  tester.view.physicalSize = size;
  tester.view.devicePixelRatio = 1.0;
  addTearDown(() {
    tester.view.resetPhysicalSize();
    tester.view.resetDevicePixelRatio();
  });
}

void main() {
  setUpAll(() async {
    TestWidgetsFlutterBinding.ensureInitialized();
    await loadRealTestFonts();
  });

  group(
    'M18.5 Round-5 Studio Polish & Live Browser Video Findings (Selected-Track Automation Scope, 60 FPS VideoStagePanel Telemetry, & Clean Module Library)',
    () {
      testWidgets(
        '1. Selecting tonarack_vst3 and opening Automation tab displays tonarack_vst3.cutoff at 1.0 kHz instead of falling back to sub.cutoff at 140 Hz',
        (WidgetTester tester) async {
          _configureViewport(tester, const Size(1920, 1080));
          final tempDir = Directory.systemTemp.createTempSync(
            'tona_m18_5_automation_scope_',
          );
          addTearDown(() {
            if (tempDir.existsSync()) {
              tempDir.deleteSync(recursive: true);
            }
          });

          final bridge = TonaRustBridge.open(storageDirPath: tempDir.path);
          final controller = TonaStudioController(
            bridge: bridge,
            webAudioDriver: _SilentWebAudioDriver(),
            initialIsPlaying: false,
          );
          addTearDown(controller.dispose);
          await controller.initialize(
            startTelemetryLoop: false,
            restoreFromDisk: false,
          );

          await tester.pumpWidget(
            TonaLiveStudioApp(
              controller: controller,
              initialShowCodeEditor: false,
            ),
          );
          await tester.pumpAndSettle();

          controller.addTrack('tonarack_vst3', moduleType: 'Vst3');
          controller.selectInstrument('tonarack_vst3');
          await tester.pumpAndSettle();

          await tester.tap(find.byKey(const Key('bottom_detail_more_menu')));
          await tester.pumpAndSettle();
          await tester.tap(find.byKey(BottomDetailTrayKeys.tabAutomation));
          await tester.pumpAndSettle();

          expect(
            find.text('tonarack_vst3.cutoff'),
            findsOneWidget,
            reason:
                'Automation lane header must stay scoped to tonarack_vst3.cutoff when tonarack_vst3 is explicitly selected',
          );
          expect(find.text('sub.cutoff'), findsNothing);
          final valueBadge = find.byKey(
            const ValueKey<String>('automation_lane_value_0'),
          );
          expect(valueBadge, findsOneWidget);
          final valueText = tester.widget<Text>(
            find.descendant(of: valueBadge, matching: find.byType(Text)),
          );
          expect(valueText.data, equals('1000 Hz'));
        },
      );

      testWidgets(
        '2. VideoStagePanel responds to controller.telemetryNotifier.value updates and ModuleLibraryBrowserPanel filters out Arranger Clock & Audio Mod Matrix',
        (WidgetTester tester) async {
          _configureViewport(tester, const Size(1920, 1080));
          final tempDir = Directory.systemTemp.createTempSync(
            'tona_m18_5_video_and_library_',
          );
          addTearDown(() {
            if (tempDir.existsSync()) {
              tempDir.deleteSync(recursive: true);
            }
          });

          final bridge = TonaRustBridge.open(storageDirPath: tempDir.path);
          final controller = TonaStudioController(
            bridge: bridge,
            webAudioDriver: _SilentWebAudioDriver(),
            initialIsPlaying: false,
          );
          addTearDown(controller.dispose);
          await controller.initialize(
            startTelemetryLoop: false,
            restoreFromDisk: false,
          );

          await tester.pumpWidget(
            TonaLiveStudioApp(
              controller: controller,
              initialShowCodeEditor: false,
            ),
          );
          await tester.pumpAndSettle();

          // Open inline Video Stage tab via bottom detail More menu and push live telemetry via telemetryNotifier.value
          await tester.tap(find.byKey(const Key('bottom_detail_more_menu')));
          await tester.pumpAndSettle();
          await tester.tap(find.byKey(BottomDetailTrayKeys.tabVideo));
          await tester.pumpAndSettle();

          controller.telemetryNotifier.value = const RuntimeTelemetryFrame(
            currentBeat: 3.5,
            bpm: 128.0,
            isRunning: true,
            loopLengthBeats: 16.0,
            activeSection: 'intro',
            peakL: 0.72,
            peakR: 0.68,
            rmsL: 0.45,
            rmsR: 0.42,
            phaseCorrelation: 0.9,
            scopeSamples: <double>[],
            spectrumBins: <double>[0.55, 0.62, 0.48, 0.51],
          );
          await tester.pump();
          expect(
            find.byKey(BottomDetailTrayKeys.videoStagePreview),
            findsOneWidget,
          );
          expect(tester.takeException(), isNull);

          // Open Module Library tab in bottom detail tray via More menu and verify internal clock/matrix nodes are excluded
          await tester.tap(find.byKey(const Key('bottom_detail_more_menu')));
          await tester.pumpAndSettle();
          await tester.tap(
            find.byKey(const Key('workbench_tab_module_library')),
          );
          await tester.pumpAndSettle();

          final libraryPanel = find.byType(ModuleLibraryBrowserPanel);
          expect(libraryPanel, findsOneWidget);
          expect(
            find.descendant(of: libraryPanel, matching: find.text('Additive')),
            findsOneWidget,
          );
          expect(
            find.descendant(of: libraryPanel, matching: find.text('Amplifier')),
            findsOneWidget,
          );
          expect(
            find.descendant(
              of: libraryPanel,
              matching: find.text('Arranger Clock'),
            ),
            findsNothing,
            reason:
                'Internal Arranger Clock transport node must be filtered out of ModuleLibraryBrowserPanel',
          );
          expect(
            find.descendant(
              of: libraryPanel,
              matching: find.text('Audio Mod Matrix'),
            ),
            findsNothing,
            reason:
                'Internal Audio Mod Matrix routing node must be filtered out of ModuleLibraryBrowserPanel',
          );
        },
      );
    },
  );
}
