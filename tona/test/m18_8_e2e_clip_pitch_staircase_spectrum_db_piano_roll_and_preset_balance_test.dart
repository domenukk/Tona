import 'dart:io';

import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:tona/main.dart';
import 'package:tona/src/core/bridge/web_audio/web_audio_driver.dart';
import 'package:tona/src/features/studio/arrangement_clip_painters.dart';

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
    'M18.8 Clip Pitch Staircases, Chord/Drum Step Parsing, Piano Roll Tab Lock, & Multi-Octave Scroll Centering',
    () {
      test(
        '1. ArrangementClipWaveformAndCurvePainter.resolvedStepBlocks prioritizes pitched note staircases, chord roots, and drum tokens from clip.label over flat velocity-only clip.previewSteps',
        () {
          // 1a. Melodic staircase `[C4 Eb4 G4 Bb4]` with flat velocity `previewSteps: [0.82, 0.82, 0.82, 0.82]`
          const leadClip = ArrangementClipBlock(
            clipId: 'lead_intro',
            trackId: 'lead',
            label: '#intro · lead [C4 Eb4 G4 Bb4]',
            startBeat: 0.0,
            lengthBeats: 16.0,
            loopLengthBeats: 4.0,
            previewSteps: <double>[0.82, 0.82, 0.82, 0.82],
          );
          const leadPainter = ArrangementClipWaveformAndCurvePainter(
            color: AppConstants.accentAmber,
            clip: leadClip,
            showAutomationOverlay: false,
          );
          final leadSteps = leadPainter.resolvedStepBlocks;
          expect(leadSteps.length, equals(4));
          expect(leadSteps[0], lessThan(leadSteps[1]));
          expect(leadSteps[1], lessThan(leadSteps[2]));
          expect(leadSteps[2], lessThan(leadSteps[3]));

          // 1b. Chord progression `[Ebm9 Bbm9 Cbmaj7 Db9]` resolves 4 distinct chord root heights
          const chordClip = ArrangementClipBlock(
            clipId: 'dub_chord_intro',
            trackId: 'dub_chord',
            label: '#intro_basement · dub_chord [Ebm9 Bbm9 Cbmaj7 Db9]',
            startBeat: 0.0,
            lengthBeats: 32.0,
            loopLengthBeats: 32.0,
            previewSteps: <double>[0.82, 0.82, 0.82, 0.82],
          );
          const chordPainter = ArrangementClipWaveformAndCurvePainter(
            color: AppConstants.accentCyan,
            clip: chordClip,
            showAutomationOverlay: false,
          );
          final chordSteps = chordPainter.resolvedStepBlocks;
          expect(chordSteps.length, equals(4));
          // Cbmaj7 (59) < Db9 (61) < Ebm9 (63) < Bbm9 (70)
          expect(chordSteps[2], lessThan(chordSteps[3]));
          expect(chordSteps[3], lessThan(chordSteps[0]));
          expect(chordSteps[0], lessThan(chordSteps[1]));

          // 1c. Single-pitch bass with rests `[C2 _ C2 _]` preserves rest gaps (0.0) and bass register (0.22)
          const subClip = ArrangementClipBlock(
            clipId: 'sub_intro',
            trackId: 'sub',
            label: '#intro · sub [C2 _ C2 _]',
            startBeat: 0.0,
            lengthBeats: 16.0,
            loopLengthBeats: 4.0,
            previewSteps: <double>[0.85, 0.85, 0.85, 0.85],
          );
          final subSteps =
              const ArrangementClipWaveformAndCurvePainter(
                color: AppConstants.accentCyan,
                clip: subClip,
                showAutomationOverlay: false,
              ).resolvedStepBlocks;
          expect(subSteps, equals(<double>[0.22, 0.0, 0.22, 0.0]));

          // 1d. Drum step tokens `[X _ x o]` resolve to accent, rest, normal, and ghost velocities
          const drumClip = ArrangementClipBlock(
            clipId: 'hat_drop',
            trackId: 'hat',
            label: '#drop · hat [X _ x o]',
            startBeat: 16.0,
            lengthBeats: 16.0,
            loopLengthBeats: 4.0,
            previewSteps: <double>[0.85, 0.85, 0.85, 0.85],
          );
          final drumSteps =
              const ArrangementClipWaveformAndCurvePainter(
                color: AppConstants.statusGreen,
                clip: drumClip,
                showAutomationOverlay: false,
              ).resolvedStepBlocks;
          expect(drumSteps, equals(<double>[0.90, 0.0, 0.76, 0.42]));
        },
      );

      testWidgets(
        '2. PianoRollTouchStudio stays on Piano Roll grid when activeTab == StudioWorkbenchTab.pianoRoll even if a drum track is selected, computePianoRollInitialScrollOffset centers multi-octave chords, and loadPreset selects first melodic instrument',
        (WidgetTester tester) async {
          _configureViewport(tester, const Size(1920, 1080));
          final tempDir = Directory.systemTemp.createTempSync(
            'tona_m18_8_piano_roll_',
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

          // Select drum track `kick` and then switch to Piano Roll tab (`Notes`)
          controller.selectInstrument('kick');
          controller.selectWorkbenchTab(StudioWorkbenchTab.pianoRoll);
          await tester.pumpAndSettle();

          // Piano Roll canvas MUST remain visible (must not hijack into DrumMatrix)
          expect(find.byKey(AppConstants.pianoRollCanvasKey), findsOneWidget);

          // Loading a preset selects its first melodic sequence instrument (`dub_chord`)
          final presets = controller.presets;
          expect(presets, isNotEmpty);
          controller.loadPreset(presets.first);
          await tester.pumpAndSettle();
          expect(controller.selectedInstrumentId, isNotNull);
          expect(
            controller.lens.melodicSequences.any(
              (s) => s.instrumentId == controller.selectedInstrumentId,
            ),
            isTrue,
          );

          // Verify multi-octave chord sequence scroll offset centers the register
          const wideChordScript = '''
bpm: 135
dub_chord = PolySynth()
#intro 8bars {
    dub_chord.chords([<Eb2 Bb2 Gb3 Db4 F5>], step: 2bars, dur: 8bars)
}
song {
    #intro
}
''';
          controller.loadScript(wideChordScript);
          await tester.pumpAndSettle();
          final seq = controller.lens.melodicSequences.first;
          final pitches = generateC0ToC8PitchRange();
          const rowHeight = 20.0;
          const viewportHeight = 200.0;
          final scroll = computePianoRollInitialScrollOffset(
            seq: seq,
            rowPitches: pitches,
            rowHeight: rowHeight,
            viewportHeight: viewportHeight,
          );
          final minIdx = pitches.indexWhere((p) => p.midi == 77);
          final maxIdx = pitches.indexWhere((p) => p.midi == 39);
          final expectedCenterY = ((minIdx + maxIdx) * 0.5 + 0.5) * rowHeight;
          final expectedRaw = expectedCenterY - viewportHeight * 0.5;
          expect(scroll, closeTo(expectedRaw, 0.01));
          expect(scroll, greaterThan(minIdx * rowHeight + 100.0));
        },
      );
    },
  );
}
