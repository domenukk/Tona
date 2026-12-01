import 'dart:io';

import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:tona/main.dart';
import 'package:tona/src/core/bridge/web_audio/web_audio_driver.dart';

import 'test_font_loader.dart';

class _SilentWebAudioDriver extends WebAudioDriver {
  int scheduleCallCount = 0;
  String lastScheduleJson = '';
  String lastLoadedScript = '';

  @override
  bool get usesLookaheadScheduler => true;

  @override
  void init() {}

  @override
  void loadScript(String source) {
    lastLoadedScript = source;
  }

  @override
  void syncSchedule(String scheduleJson) {
    scheduleCallCount++;
    lastScheduleJson = scheduleJson;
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

void _configureViewport(WidgetTester tester, Size size) {
  tester.view.physicalSize = size;
  tester.view.devicePixelRatio = 1.0;
  addTearDown(() {
    tester.view.resetPhysicalSize();
    tester.view.resetDevicePixelRatio();
  });
}

const String _kRealtimeSyncScript = '''
bpm: 120
root: C3
scale: #minor

kick_909  = Drum(#kick, punch: 0.88, decay: 210ms)
hat_909   = Drum(#hat_closed, decay: 65ms)
acid_bass = Saw(cutoff: 680hz, res: 0.45).lpf(1400hz, q: 0.40)

mix {
    kick_909  0db
    hat_909   -3db
    acid_bass -2db
    master    0db
}

#groove 4bars {
    kick_909  [X _ _ _  X _ _ _  X _ _ _  X _ _ _]
    hat_909   [x _ x _  x _ x _  x _ x _  x _ x _]
    acid_bass [C2 _ Eb2 F2  G2 _ F2 Eb2  C2 _ Eb2 F2  G2 _ Bb2 C3]
}

song {
    #groove
}
''';

void main() {
  setUpAll(() async {
    TestWidgetsFlutterBinding.ensureInitialized();
    await loadRealTestFonts();
  });

  group('Real-time Timeline, Drum Matrix, Piano Roll -> Tona & Next-Bar Audio Sync', () {
    testWidgets(
      'All timeline clip, drum matrix, and piano roll edits reflect in Tona in real time and sync live schedule',
      (WidgetTester tester) async {
        _configureViewport(tester, const Size(1440, 900));
        final tempDir = Directory.systemTemp.createTempSync(
          'tona_realtime_sync_',
        );
        addTearDown(() {
          if (tempDir.existsSync()) {
            tempDir.deleteSync(recursive: true);
          }
        });

        final webAudio = _SilentWebAudioDriver();
        final bridge = TonaRustBridge.open(storageDirPath: tempDir.path);
        expect(bridge.isNativeFfiBound, isTrue);

        final controller = TonaStudioController(
          bridge: bridge,
          webAudioDriver: webAudio,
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

        controller.loadScript(_kRealtimeSyncScript, quantized: false);
        await tester.pumpAndSettle();
        expect(controller.lens.diagnostics, isEmpty);

        // 1. Drum Matrix real-time Tona sync
        final beforeDrumSrc = controller.sourceCode;
        controller.setDrumStep(
          patternIndex: 0,
          stepIndex: 1,
          state: DrumStepState.accent,
        );
        await tester.pumpAndSettle();
        expect(controller.sourceCode, isNot(equals(beforeDrumSrc)));
        expect(controller.sourceCode, contains('X X _ _'));

        // Drum step modifiers (velocity, chance, ratchet)
        controller.setDrumStepModifiers(
          patternIndex: 0,
          stepIndex: 0,
          velocity: 0.92,
          chance: 0.75,
          ratchet: 3,
        );
        await tester.pumpAndSettle();
        expect(controller.sourceCode, contains('*3'));
        expect(controller.sourceCode, contains('@0.92'));
        expect(
          controller.sourceCode,
          anyOf(contains('?0.75'), contains('?75%')),
        );

        // Drum Euclidean rhythm + rotation
        controller.setDrumEuclidean(
          patternIndex: 1,
          hits: 5,
          steps: 8,
          rotate: 2,
        );
        await tester.pumpAndSettle();
        expect(
          controller.sourceCode,
          anyOf(contains('.euclid(5, 8, 2)'), contains('5, 8, 2')),
        );

        // Convert Euclidean back to steps
        controller.convertDrumEuclideanToSteps(patternIndex: 1);
        await tester.pumpAndSettle();
        expect(controller.sourceCode, isNot(contains('.euclid(5, 8, 2)')));

        // Add new drum voice
        controller.addDrumVoice(sectionIndex: 0, voiceName: 'clap_909');
        await tester.pumpAndSettle();
        expect(controller.sourceCode, contains('clap_909'));

        // 2. Piano Roll real-time Tona sync
        controller.updatePianoRollStep(
          seqIndex: 0,
          stepIndex: 1,
          noteNames: const <String>['D2'],
          velocity: 0.88,
          durationSteps: 1.0,
        );
        await tester.pumpAndSettle();
        expect(controller.sourceCode, contains('D2'));

        controller.stampChordAtStep(
          seqIndex: 0,
          stepIndex: 3,
          rootNote: 'G2',
          chordQuality: 'm7',
        );
        await tester.pumpAndSettle();
        expect(controller.sourceCode, contains('<G2'));

        controller.transposeSequence(seqIndex: 0, semitones: 2);
        await tester.pumpAndSettle();
        expect(controller.sourceCode, contains('D2'));
        expect(controller.sourceCode, contains('E2'));

        // 3. Arrangement Timeline real-time Tona sync
        final kickClips = controller.clipsForTrack('kick_909');
        expect(kickClips, isNotEmpty);
        final firstClipId = kickClips.first.clipId;

        // Move clip to beat 8.0 (bar 3)
        final beforeMoveScheduleCount = webAudio.scheduleCallCount;
        controller.moveArrangementClipToBeat(
          firstClipId,
          8.0,
          trackId: 'kick_909',
          commit: true,
        );
        await tester.pumpAndSettle();
        expect(
          controller.sourceCode,
          anyOf(
            contains('kick_909  3  #groove'),
            contains('@ 3bars'),
            contains('@ 3.bars'),
          ),
        );
        expect(
          webAudio.scheduleCallCount,
          greaterThan(beforeMoveScheduleCount),
        );

        // Trim clip end
        controller.trimArrangementClipEnd(firstClipId, 4.0, commit: true);
        await tester.pumpAndSettle();
        expect(
          controller.sourceCode,
          anyOf(
            contains('dur: 5bars'),
            contains('dur: 5.bars'),
            contains('* 5bars'),
            contains('* 5.bars'),
          ),
        );

        // Toggle clip mute
        controller.toggleArrangementClipMute(firstClipId);
        await tester.pumpAndSettle();
        expect(
          controller.sourceCode,
          anyOf(contains('  mute  '), contains('mute: true')),
        );
        controller.toggleArrangementClipMute(firstClipId);
        await tester.pumpAndSettle();

        // Update clip fade in/out
        controller.updateArrangementClipFadeIn(firstClipId, 1.0);
        controller.updateArrangementClipFadeOut(firstClipId, 1.5);
        await tester.pumpAndSettle();
        expect(controller.sourceCode, contains('fade_in:'));
        expect(controller.sourceCode, contains('fade_out:'));

        // Slip clip content
        controller.slipArrangementClipContent(firstClipId, 2.0, commit: true);
        await tester.pumpAndSettle();
        expect(
          controller.sourceCode,
          anyOf(
            contains('from: 2beats'),
            contains('from: 2.beats'),
            contains('slip:'),
          ),
        );

        // Loop handle commit
        controller.arranger.updateArrangementClipLoopLength(
          firstClipId,
          0.0,
          newLoopLength: 8.0,
          commit: true,
        );
        await tester.pumpAndSettle();
        expect(
          controller.sourceCode,
          anyOf(contains('  loop'), contains('loop: true')),
        );

        // Duplicate clip
        final beforeDupSrc = controller.sourceCode;
        controller.duplicateArrangementClip(firstClipId);
        await tester.pumpAndSettle();
        expect(controller.sourceCode, isNot(equals(beforeDupSrc)));
        expect(
          '#groove'.allMatches(controller.sourceCode).length,
          greaterThanOrEqualTo(3),
        );

        // Split clip at bar
        final currentKickClips = controller.clipsForTrack('kick_909');
        expect(currentKickClips, isNotEmpty);
        final splitTarget = currentKickClips.first;
        final splitMidBeat =
            splitTarget.startBeat + (splitTarget.durationBeats / 2.0);
        final beforeSplitCount =
            '#groove'.allMatches(controller.sourceCode).length;
        controller.splitArrangementClipAtBeat(splitTarget.clipId, splitMidBeat);
        await tester.pumpAndSettle();
        expect(
          '#groove'.allMatches(controller.sourceCode).length,
          greaterThanOrEqualTo(beforeSplitCount),
        );
        expect(controller.lens.diagnostics, isEmpty);
      },
    );

    testWidgets(
      'Live UI edits during playback update Tona immediately and take over at the next bar in the audio track',
      (WidgetTester tester) async {
        _configureViewport(tester, const Size(1440, 900));
        final tempDir = Directory.systemTemp.createTempSync(
          'tona_next_bar_audio_',
        );
        addTearDown(() {
          if (tempDir.existsSync()) {
            tempDir.deleteSync(recursive: true);
          }
        });

        final webAudio = _SilentWebAudioDriver();
        final bridge = TonaRustBridge.open(storageDirPath: tempDir.path);
        expect(bridge.isNativeFfiBound, isTrue);

        final controller = TonaStudioController(
          bridge: bridge,
          webAudioDriver: webAudio,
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

        const String initialBarScript = '''
bpm: 120
root: C3
scale: #minor

kick_909 = Drum(#kick, punch: 0.9, decay: 180ms)
lead_saw = Saw(cutoff: 1800hz, res: 0.3)

#loop_bar 1bar {
    kick_909 [X _ _ _]
    lead_saw [C3 _ _ _]
}

song {
    #loop_bar
}
''';
        controller.loadScript(initialBarScript, quantized: false);
        await tester.pumpAndSettle();

        // Start playback and advance into Bar 1 (mid-bar at beat ~0.21).
        controller.play();
        bridge.executeNativeCommandSync(const <String, dynamic>{
          'cmd': 'seek_to_beat',
          'target_beat': 0.0,
        });
        final stepBeat1 = bridge.executeNativeCommandSync(
          const <String, dynamic>{
            'cmd': 'step_audio_and_capture_telemetry',
            'frames': 4096,
          },
        );
        final beatAfterStep1 =
            ((stepBeat1['telemetry'] as Map<String, dynamic>?)?['current_beat']
                    as num?)
                ?.toDouble() ??
            0.0;
        expect(beatAfterStep1, greaterThan(0.15));
        expect(beatAfterStep1, lessThan(1.0));

        // Mid-bar 1, toggle drum step at beat 2 (stepIndex 2) and add a lead_saw C4 note at stepIndex 2.
        controller.setDrumStep(
          patternIndex: 0,
          stepIndex: 2,
          state: DrumStepState.accent,
        );
        controller.updatePianoRollStep(
          seqIndex: 0,
          stepIndex: 2,
          noteNames: const <String>['C4'],
          velocity: 0.95,
          durationSteps: 1.0,
        );
        await tester.pumpAndSettle();

        // Tona must already reflect the new drum & piano roll steps in real time.
        expect(controller.sourceCode, contains('C4'));
        expect(webAudio.lastLoadedScript, contains('C4'));

        // Step across the next bar boundary (35 blocks of 4096 frames = ~6.5 beats total,
        // crossing Bar 1 -> Bar 2 at beat 4.0 and playing through beat 2.0 of Bar 2).
        double maxPeakInBar2AfterSwap = 0.0;
        bool crossedBarBoundary = false;
        double prevBeat = beatAfterStep1;
        for (int i = 0; i < 35; i++) {
          final stepResp = bridge.executeNativeCommandSync(
            const <String, dynamic>{
              'cmd': 'step_audio_and_capture_telemetry',
              'frames': 4096,
            },
          );
          final tel = stepResp['telemetry'] as Map<String, dynamic>?;
          if (tel != null) {
            final b = (tel['current_beat'] as num?)?.toDouble() ?? 0.0;
            final pL = (tel['peak_l'] as num?)?.toDouble() ?? 0.0;
            if (b < prevBeat - 1.0 || b >= 4.0) {
              crossedBarBoundary = true;
            }
            if (crossedBarBoundary && b >= 1.8 && b <= 2.8) {
              if (pL > maxPeakInBar2AfterSwap) {
                maxPeakInBar2AfterSwap = pL;
              }
            }
            prevBeat = b;
          }
        }
        expect(
          crossedBarBoundary,
          isTrue,
          reason: 'AudioRuntime must cross the next-bar boundary',
        );
        expect(
          maxPeakInBar2AfterSwap,
          greaterThan(0.05),
          reason:
              'Updated drum & piano roll pattern must take over at the next bar boundary and sound on beat 2 of Bar 2',
        );
      },
    );
  });
}
