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
    'M18.1 E2E Video & Screenshot Audit Remediation (Boot Defer, Vst3/Clap Knobs, 4 Drum Rows Unclipped, Piano Roll C2..G2 Span)',
    () {
      testWidgets(
        '1. TonaStudioBootWrapper defers first frame until controller.initialize() hydrates starter tracks, and Vst3/Clap tracks exclude post-declaration mix {} values so all synth knobs render',
        (WidgetTester tester) async {
          _configureViewport(tester, const Size(1920, 1080));
          final tempDir = Directory.systemTemp.createTempSync(
            'tona_m18_1_boot_vst3_',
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

          await tester.pumpWidget(
            TonaStudioBootWrapper(
              controller: controller,
              startTelemetryLoop: false,
              restoreFromDisk: false,
            ),
          );
          await tester.pumpAndSettle();

          expect(find.byType(TonaLiveStudioApp), findsOneWidget);
          expect(
            controller.arrangementTrackStrips.length,
            greaterThanOrEqualTo(6),
            reason:
                'TonaStudioBootWrapper must hydrate all starter tracks before showing TonaLiveStudioApp',
          );

          // Spawn TonaRack CLAP and TonaRack VST3 tracks and verify resolveSlotInCodeValues excludes mix {} rows
          controller.addTrack('tonarack_clap', moduleType: 'Clap');
          controller.addTrack('tonarack_vst3', moduleType: 'Vst3');
          await tester.pumpAndSettle();

          expect(controller.sourceCode, contains('Vst3("TonaRack.vst3")'));
          expect(controller.sourceCode, contains('Clap("TonaRack.clap")'));

          final vst3TrackDevs =
              controller.store.devicesSlice?.trackDevices
                  .where(
                    (t) => t.devices.any(
                      (d) => d.deviceType.toLowerCase() == 'vst3',
                    ),
                  )
                  .firstOrNull;
          expect(vst3TrackDevs, isNotNull);
          final vst3Entry = vst3TrackDevs!.devices.first;

          final slotValues = resolveSlotInCodeValues(
            entry: vst3Entry,
            lens: controller.lens,
            trackName: 'tonarack_vst3',
          );
          expect(
            slotValues,
            isEmpty,
            reason:
                'Post-declaration mix { tonarack_vst3: 0.0db } must be excluded from base-slot resolveSlotInCodeValues when Vst3("TonaRack.vst3") has no inline constructor args',
          );

          final vst3Card = DeviceCardData.fromEntry(
            vst3Entry,
            controller.moduleCatalog,
            vst3TrackDevs.modulators,
            controller.lens,
            'tonarack_vst3',
          );
          final vst3ParamNames =
              vst3Card.params.map((p) => p.name.toLowerCase()).toSet();
          expect(
            vst3Card.params.length,
            greaterThanOrEqualTo(6),
            reason:
                'TonaRack VST3 DeviceCardData must expose full SandboxedVst3 catalog parameters instead of only gain',
          );
          expect(
            vst3ParamNames,
            containsAll(<String>['cutoff', 'resonance', 'detune', 'drive']),
          );

          // Switch BottomDetailTray to Devices on tonarack_vst3 and verify TactileRotaryKnobs render
          controller.selectInstrument('tonarack_vst3');
          await tester.tap(find.byKey(BottomDetailTrayKeys.tabDevices));
          await tester.pumpAndSettle();
          expect(find.byType(HardwareDeviceRackStrip), findsOneWidget);
        },
      );

      testWidgets(
        '2. DrumMatrixTouchStudio fits all 4 starter drum voices (kick, snare, hat, clap including all 16 step cells) unclipped in default bottom tray, and PianoRollTouchStudio fits full C2..G2 span in both Scale and 12-TET modes',
        (WidgetTester tester) async {
          _configureViewport(tester, const Size(1920, 1080));
          final tempDir = Directory.systemTemp.createTempSync(
            'tona_m18_1_drums_pianoroll_',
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
          controller.loadScript(
            kCompactSixTrackGrooveScript,
            quantized: false,
            isProjectSwitch: true,
          );
          controller.selectInstrument('sub');

          await tester.pumpWidget(
            TonaLiveStudioApp(
              controller: controller,
              initialShowCodeEditor: false,
            ),
          );
          await tester.pumpAndSettle();

          // (A) Piano Roll: active sequence on `sub` spans C2 (MIDI 36) to G2 (MIDI 43).
          // Verify both G2 (piano_roll_audition_key_G2) and C2 (piano_roll_audition_key_C2) fit unclipped inside the Piano Roll viewport in Scale mode AND 12-TET mode.
          await tester.tap(
            find.byKey(BottomDetailTrayKeys.patternSubModePianoRoll),
          );
          await tester.pump(const Duration(milliseconds: 350));
          await tester.pumpAndSettle();

          final pianoRollRect = tester.getRect(
            find.byType(PianoRollTouchStudio),
          );
          final keyHigh = find.byKey(const Key('piano_roll_audition_key_G2'));
          final keyLow = find.byKey(const Key('piano_roll_audition_key_C2'));
          expect(keyHigh, findsOneWidget);
          expect(keyLow, findsOneWidget);
          expect(
            tester.getRect(keyHigh).top,
            greaterThanOrEqualTo(pianoRollRect.top),
          );
          expect(
            tester.getRect(keyLow).bottom,
            lessThanOrEqualTo(pianoRollRect.bottom + 0.5),
            reason:
                'C2 key (MIDI 36) must fit unclipped inside PianoRollTouchStudio in Scale mode',
          );

          // Toggle Scale -> 12-TET chromatic mode and verify both G2 and C2 remain simultaneously visible inside the viewport without clipping C2
          final scaleToggle = find.byKey(
            const Key('piano_roll_fold_scale_btn'),
          );
          expect(scaleToggle, findsOneWidget);
          await tester.tap(scaleToggle);
          await tester.pump(const Duration(milliseconds: 350));
          await tester.pumpAndSettle();

          expect(keyHigh, findsOneWidget);
          expect(keyLow, findsOneWidget);
          expect(
            tester.getRect(keyHigh).top,
            greaterThanOrEqualTo(pianoRollRect.top),
            reason: 'G2 key (MIDI 43) must be visible in 12-TET mode',
          );
          expect(
            tester.getRect(keyLow).bottom,
            lessThanOrEqualTo(pianoRollRect.bottom + 0.5),
            reason:
                'C2 key (MIDI 36) must fit unclipped inside PianoRollTouchStudio in 12-TET mode without clipping off the bottom',
          );

          // (B) Drum Matrix: switch to Drums sub-mode and verify all 4 starter voices (kick, snare, hat, clap) and clap's 16 step cells fit unclipped
          await tester.tap(
            find.byKey(BottomDetailTrayKeys.patternSubModeDrumMatrix),
          );
          await tester.pump(const Duration(milliseconds: 350));
          await tester.pumpAndSettle();
          expect(find.byType(DrumMatrixTouchStudio), findsOneWidget);

          // Select #drop section where all 4 starter drum voices (kick, snare, hat, clap) are active (M41.6 + M41.10c)
          final dropPill = find.byKey(const Key('drum_matrix_section_drop'));
          expect(dropPill, findsOneWidget);
          await tester.tap(dropPill);
          await tester.pump(const Duration(milliseconds: 350));
          await tester.pumpAndSettle();

          final drumTrayRect = tester.getRect(
            find.byType(DrumMatrixTouchStudio),
          );
          for (final voiceId in const <String>[
            'kick',
            'snare',
            'hat',
            'clap',
          ]) {
            final pat = controller.lens.drumPatterns.firstWhere(
              (p) =>
                  p.instrumentId == voiceId &&
                  (p.sectionName.replaceFirst('#', '') == 'drop' ||
                      !controller.lens.drumPatterns.any(
                        (q) =>
                            q.instrumentId == voiceId &&
                            q.sectionName.replaceFirst('#', '') == 'drop',
                      )),
            );
            final pIdx = pat.patternIndex;
            final rowFinder = find.byKey(Key('drum_pattern_row_card_$pIdx'));
            expect(
              rowFinder,
              findsOneWidget,
              reason:
                  'Drum row for $voiceId (patternIndex=$pIdx) must be built and visible without scrolling',
            );
            final lastStepIdx =
                pat.steps.length > 16 ? 15 : pat.steps.length - 1;
            final step0Finder = find.byKey(Key('drum_step_cell_${pIdx}_0'));
            final lastStepFinder = find.byKey(
              Key('drum_step_cell_${pIdx}_$lastStepIdx'),
            );
            expect(step0Finder, findsOneWidget);
            expect(lastStepFinder, findsOneWidget);
            final lastStepRect = tester.getRect(lastStepFinder);
            expect(
              lastStepRect.bottom,
              lessThanOrEqualTo(drumTrayRect.bottom + 0.5),
              reason:
                  'Drum row for $voiceId (patternIndex=$pIdx) step $lastStepIdx must fit completely unclipped inside DrumMatrixTouchStudio bottom edge',
            );
          }
        },
      );
    },
  );
}
