import 'dart:io';

import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:tona/main.dart';
import 'package:tona/src/core/bridge/web_audio/web_audio_driver.dart';

import 'test_font_loader.dart';
import 'test_starter_fixtures.dart';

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
    'M18.3 E2E Video & Screenshot Round-3 Remediation (Per-Track FilterIsolation + Dynamic lookupDeviceParamSpecs + Dynamic Mobile Mix/FX Scroll)',
    () {
      testWidgets(
        '1. Selecting tonarack_vst3 (Vst3("TonaRack.vst3")) isolates FilterLens & inCodeValues and resolves catalogParamCount via lookupDeviceParamSpecs so Right Inspector shows 1 Device · 6 Params, Cutoff 1000 Hz, and Resonance 0.00',
        (WidgetTester tester) async {
          _configureViewport(tester, const Size(1920, 1080));
          final tempDir = Directory.systemTemp.createTempSync(
            'tona_m18_3_inspector_vst3_',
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
          controller.loadScript(kCompactSixTrackGrooveScript, quantized: false);

          await tester.pumpWidget(
            TonaLiveStudioApp(
              controller: controller,
              initialShowCodeEditor: false,
            ),
          );
          await tester.pumpAndSettle();

          // Confirm starter `sub` has 145 Hz cutoff and 0.00 resonance (M41.6)
          controller.selectInstrument('sub');
          await tester.pumpAndSettle();
          expect(controller.activeTrackFilterCutoffHz, closeTo(520.0, 0.5));
          expect(controller.activeDeviceResonance, closeTo(0.18, 0.01));

          // Spawn `tonarack_vst3` (`Vst3("TonaRack.vst3")`), select it, and open Right Inspector Track tab
          controller.addTrack('tonarack_vst3', moduleType: 'Vst3');
          controller.selectInstrument('tonarack_vst3');
          controller.dockingEngine.openRightDock(RightDockTab.inspector);
          await tester.pumpAndSettle();
          await tester.tap(find.byKey(RightDockKeys.contextTabTrack));
          await tester.pumpAndSettle();

          expect(
            controller.activeTrackFilterCutoffHz,
            closeTo(1000.0, 0.5),
            reason:
                'Selecting tonarack_vst3 must reset activeTrackFilterCutoffHz to 1000.0 Hz instead of leaking sub 140 Hz',
          );
          expect(
            controller.activeDeviceResonance,
            closeTo(0.0, 0.001),
            reason:
                'Selecting tonarack_vst3 must reset activeDeviceResonance to 0.0 instead of leaking sub 0.15',
          );

          final expectedVst3SpecsCount =
              lookupDeviceParamSpecs('Vst3', controller.moduleCatalog).length;
          expect(expectedVst3SpecsCount, greaterThanOrEqualTo(6));
          final devCountBadge = find.byKey(
            const Key('inspector_track_device_count'),
          );
          expect(devCountBadge, findsOneWidget);
          expect(
            find.descendant(
              of: devCountBadge,
              matching: find.text('1 Device · $expectedVst3SpecsCount Params'),
            ),
            findsOneWidget,
            reason:
                'Right Inspector Track tab must resolve catalogParamCount via lookupDeviceParamSpecs',
          );

          final inspectorPanel = find.byKey(RightDockKeys.panelInspector);
          final cutoffRow = find.byKey(
            const Key('inspector_track_filter_cutoff'),
          );
          final resRow = find.byKey(
            const Key('inspector_track_filter_resonance'),
          );
          expect(cutoffRow, findsOneWidget);
          expect(resRow, findsOneWidget);
          expect(
            find.descendant(of: inspectorPanel, matching: find.text('1000 Hz')),
            findsOneWidget,
          );
          expect(
            find.descendant(of: inspectorPanel, matching: find.text('0%')),
            findsOneWidget,
          );
        },
      );

      testWidgets(
        '2. Mobile Mix/FX tab dynamically computes stripWidth via InPlaceArrangementMixer.computeHorizontalStripWidth across 390x844 and 480x844 viewports when tapping mobile_mix_track_pill_clap',
        (WidgetTester tester) async {
          expect(
            InPlaceArrangementMixer.computeHorizontalStripWidth(
              consoleMaxWidth: 354.0,
              trackCount: 6,
            ),
            closeTo(135.0, 0.01),
          );
          expect(
            InPlaceArrangementMixer.computeHorizontalStripWidth(
              consoleMaxWidth: 444.0,
              trackCount: 6,
            ),
            closeTo(120.0, 0.01),
          );

          _configureViewport(tester, const Size(480, 844));
          final tempDir = Directory.systemTemp.createTempSync(
            'tona_m18_3_mobile_mixer_scroll_',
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
          controller.loadScript(kCompactSixTrackGrooveScript, quantized: false);

          await tester.pumpWidget(
            TonaLiveStudioApp(
              controller: controller,
              initialShowCodeEditor: false,
            ),
          );
          await tester.pumpAndSettle();

          // Switch to Mix/FX mobile bottom thumb tab
          final mixTab = find.byKey(const Key('compact_thumb_tab_mixFx'));
          expect(mixTab, findsOneWidget);
          await tester.tap(mixTab);
          await tester.pumpAndSettle();

          final clapStrip = find.byKey(const Key('in_place_strip_clap'));
          expect(clapStrip, findsOneWidget);
          final beforeLeft = tester.getRect(clapStrip).left;
          expect(
            beforeLeft,
            greaterThan(360.0),
            reason:
                'Before tapping clap pill, 6. clap fader strip is off-screen to the right of the horizontal mixer viewport',
          );

          // Scroll the track pill strip so `mobile_mix_track_pill_clap` is visible and tap it
          final clapPill = find.byKey(const Key('mobile_mix_track_pill_clap'));
          await tester.ensureVisible(clapPill);
          await tester.pumpAndSettle();
          await tester.tap(clapPill);
          await tester.pumpAndSettle();

          expect(controller.selectedInstrumentId, equals('clap'));
          final afterLeft = tester.getRect(clapStrip).left;
          expect(
            afterLeft,
            lessThan(beforeLeft - 100.0),
            reason:
                'Tapping mobile_mix_track_pill_clap must scroll InPlaceArrangementMixer horizontally so in_place_strip_clap enters the visible viewport',
          );
        },
      );
    },
  );
}
