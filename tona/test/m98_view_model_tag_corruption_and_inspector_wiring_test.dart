import 'dart:io';

import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:tona/main.dart';
import 'package:tona/src/core/bridge/web_audio/web_audio_driver.dart';
import 'package:tona/src/features/studio/track_header_column.dart';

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

  group(
    'M9.8 ViewModel Tag Corruption, Track Header Double-Spawn & Inspector Wiring',
    () {
      test(
        '1. toggleModuleBypass, setMacroRackMode, reverseActiveSampleSlice, setProjectRootNote & selectMusicalScale never dispatch byte-0 select_in_code_tag or corrupt sourceCode',
        () async {
          final controller = TonaStudioController(
            bridge: TonaRustBridge.open(),
            webAudioDriver: _TestWebAudioDriver(),
            initialScript: '''
bpm: 128
root: C4
scale: #minor

lead = PolySynth(waveform: #saw).lpf(1200hz, res: 0.40)
amen = Sample("amen.wav").slice(16)

#intro 4bars {
    amen [0 1 2 3]
}
''',
            initialIsPlaying: false,
          );
          addTearDown(controller.dispose);
          await controller.initialize(
            startTelemetryLoop: false,
            restoreFromDisk: false,
          );

          void expectNoErrorBannerOrHeaderCorruption() {
            final banner = controller.lastStatusBanner ?? '';
            expect(banner, isNot(startsWith('Error:')));
            expect(banner, isNot(contains('duplicate field')));
            expect(banner, isNot(contains('rejected')));
            expect(banner, isNot(contains('No #tag token')));
            final trimmed = controller.sourceCode.trimLeft();
            expect(trimmed.startsWith('bpm: 128'), isTrue);
            expect(trimmed.startsWith('#'), isFalse);
            expect(controller.sourceCode, isNot(contains('#LPF')));
            expect(controller.sourceCode, isNot(contains('scale: #mid_side')));
            expect(controller.sourceCode, isNot(contains('scale: #reverse')));
          }

          controller.deviceChain.setMacroRackMode(
            trackId: 'lead',
            mode: MacroRackRoutingMode.midSideSplit,
          );
          expectNoErrorBannerOrHeaderCorruption();

          controller.deviceChain.toggleModuleBypass('LPF');
          expect(controller.deviceChain.isModuleBypassed('LPF'), isTrue);
          expectNoErrorBannerOrHeaderCorruption();
          controller.deviceChain.toggleModuleBypass('LPF');
          expect(controller.deviceChain.isModuleBypassed('LPF'), isFalse);
          expectNoErrorBannerOrHeaderCorruption();

          controller.toggleModuleBypass('LPF');
          expect(controller.isModuleBypassed('LPF'), isTrue);
          expectNoErrorBannerOrHeaderCorruption();

          controller.toggleModuleBypass('LPF');
          expect(controller.isModuleBypassed('LPF'), isFalse);
          expectNoErrorBannerOrHeaderCorruption();

          controller.setMacroRackMode(
            trackId: 'lead',
            mode: MacroRackRoutingMode.midSideSplit,
          );
          expect(
            controller.activeMacroRackMode,
            equals(MacroRackRoutingMode.midSideSplit),
          );
          expectNoErrorBannerOrHeaderCorruption();

          controller.detailEditor.setSampleChops(<SampleChopLens>[
            const SampleChopLens(
              sampleIndex: 0,
              instrumentId: 'amen',
              samplePath: 'amen.wav',
              sliceCount: 16,
              startRatio: 0.0,
              endRatio: 1.0,
              pitchSemitones: 0.0,
              cutoffHz: 5200.0,
              resonanceQ: 0.35,
              sectionName: 'intro',
              steps: <SampleChopStep>[
                SampleChopStep(stepIndex: 0, sliceIndex: 0),
                SampleChopStep(stepIndex: 1, sliceIndex: 1),
              ],
              waveformPeaks: <double>[],
            ),
          ]);
          controller.selectInstrument('amen');
          controller.reverseActiveSampleSlice();
          expect(
            controller.detailEditor.activeSampleChop!.steps.first.isReversed,
            isTrue,
          );
          expectNoErrorBannerOrHeaderCorruption();

          controller.setProjectRootNote('F');
          expect(controller.preferencesViewModel.projectRootNote, equals('F'));
          expectNoErrorBannerOrHeaderCorruption();

          controller.selectMusicalScale('dorian');
          expect(
            controller.preferencesViewModel.projectScale,
            equals('#dorian'),
          );
          expectNoErrorBannerOrHeaderCorruption();
        },
      );

      testWidgets(
        '2. Tapping + Add Track in TrackHeaderColumn with both onDispatchIntent and controller wired spawns exactly 1 track',
        (WidgetTester tester) async {
          final controller = TonaStudioController(
            bridge: TonaRustBridge.open(),
            webAudioDriver: _TestWebAudioDriver(),
            initialScript: '''
bpm: 128
root: C
scale: minor

lead = Saw()
''',
            initialIsPlaying: false,
          );
          addTearDown(controller.dispose);
          await controller.initialize(
            startTelemetryLoop: false,
            restoreFromDisk: false,
          );

          final initialCount = controller.arrangementTrackStrips.length;
          expect(initialCount, equals(1));

          await tester.pumpWidget(
            MaterialApp(
              home: Scaffold(
                body: ListenableBuilder(
                  listenable: controller,
                  builder:
                      (BuildContext context, _) => TrackHeaderColumn(
                        tracks: controller.arrangementTrackStrips,
                        selectedIndex: 0,
                        expandedTrackId: null,
                        controller: controller,
                        onDispatchIntent: controller.postIntent,
                        onToggleMute: controller.toggleTrackMute,
                        onToggleSolo: controller.toggleTrackSolo,
                        onToggleAutomation:
                            controller.toggleTrackAutomationSubLane,
                      ),
                ),
              ),
            ),
          );
          await tester.pumpAndSettle();

          await tester.tap(find.byKey(const Key('btn_add_track')));
          await tester.pumpAndSettle();

          await tester.tap(find.text('Instrument'));
          await tester.pumpAndSettle();

          expect(
            controller.arrangementTrackStrips.length,
            equals(initialCount + 1),
          );
        },
      );

      testWidgets(
        '3. Tapping inspector_track_output_routing in LiveStudioRightInspector cycles HardwareOutputBus (Master 1/2 -> Cue 3/4)',
        (WidgetTester tester) async {
          tester.view.physicalSize = const Size(1440, 900);
          tester.view.devicePixelRatio = 1.0;
          addTearDown(() {
            tester.view.resetPhysicalSize();
            tester.view.resetDevicePixelRatio();
          });

          final controller = TonaStudioController(
            bridge: TonaRustBridge.open(),
            webAudioDriver: _TestWebAudioDriver(),
            initialScript: '''
bpm: 128
root: C
scale: minor

lead = Saw()
''',
            initialIsPlaying: false,
          );
          addTearDown(controller.dispose);
          await controller.initialize(
            startTelemetryLoop: false,
            restoreFromDisk: false,
          );
          controller.selectTrackByIndex(0);
          controller.dockingEngine.openRightDock(RightDockTab.inspector);

          await tester.pumpWidget(
            MaterialApp(
              home: Scaffold(
                body: LiveStudioRightInspector(
                  controller: controller,
                  initialTab: RightDockTab.inspector,
                  initialInspectorContext: 'track',
                ),
              ),
            ),
          );
          await tester.pumpAndSettle();

          expect(
            controller.arrangementTrackStrips.first.outputBus,
            equals(HardwareOutputBus.master1_2),
          );
          expect(find.text('Master 1/2'), findsOneWidget);

          await tester.tap(
            find.byKey(const Key('inspector_track_output_routing')),
          );
          await tester.pumpAndSettle();

          expect(
            controller.arrangementTrackStrips.first.outputBus,
            equals(HardwareOutputBus.cue3_4),
          );
          expect(find.text('Cue 3/4'), findsOneWidget);
        },
      );

      test(
        '4. Zero RegExp in live_studio_right_inspector.dart and tona_studio_controller_intent_lowering_part.dart, and zero byte-0 select_in_code_tag in lib/',
        () {
          final inspectorSrc =
              File(
                'lib/src/features/studio/live_studio_right_inspector.dart',
              ).readAsStringSync();
          final loweringSrc =
              File(
                'lib/src/core/bridge/tona_studio_controller_intent_lowering_part.dart',
              ).readAsStringSync();
          expect(inspectorSrc.contains('RegExp'), isFalse);
          expect(loweringSrc.contains('RegExp'), isFalse);

          for (final path in const <String>[
            'lib/src/core/view_models/device_chain_view_model.dart',
            'lib/src/core/view_models/detail_editor_view_model.dart',
            'lib/src/core/view_models/preferences_view_model_part.dart',
          ]) {
            final src = File(path).readAsStringSync();
            expect(src.contains('select_in_code_tag'), isFalse);
          }
        },
      );
    },
  );
}
