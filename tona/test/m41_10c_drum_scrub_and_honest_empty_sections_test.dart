import 'dart:convert';
import 'dart:io';

import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:tona/src/core/bridge/tona_rust_bridge.dart';
import 'package:tona/src/core/bridge/web_audio/web_audio_driver.dart';
import 'package:tona/src/core/models/studio_models.dart';
import 'package:tona/src/features/arranger/session_clip_matrix_view.dart';
import 'package:tona/src/features/live_arranger/live_scene_clip_launcher_grid.dart';
import 'package:tona/src/features/preferences/theme_manager.dart';
import 'package:tona/src/features/sequencer/drum_and_euclidean_matrix_panel.dart';
import 'package:tona/src/features/studio/live_studio_app_shell.dart';

import 'test_font_loader.dart';

class _RecordingWebAudioDriver extends WebAudioDriver
    implements WebAudioDriverNodeParameterSink {
  final List<(String, String, double)> nodeParamCalls =
      <(String, String, double)>[];
  final List<String> syncedSchedules = <String>[];

  @override
  bool get usesLookaheadScheduler => true;

  @override
  void init() {}

  @override
  void playDrum(String drumType, {double velocity = 0.85}) {}

  @override
  void playSynthNote(
    String noteName, {
    double durationSec = 0.35,
    String waveform = 'sawtooth',
    double velocity = 0.85,
  }) {}

  @override
  void setBpm(double bpm) {}

  @override
  void setFilterCutoff(double hz) {}

  @override
  void setPlaying(bool playing, double bpm) {}

  @override
  void setResonance(double q) {}

  @override
  void setNodeParameter(String nodeName, String paramName, double value) {
    nodeParamCalls.add((nodeName, paramName, value));
  }

  @override
  void syncSchedule(String scheduleJson) {
    syncedSchedules.add(scheduleJson);
  }
}

const String _kDrumScrubScript = '''
bpm: 126
kick = Drum(#kick)
snare = Drum(#snare)
clap = Drum(#clap)

#intro 1bars {
    kick [X _ _ _  X _ _ _  X _ _ _  X _ _ _]
    snare [_ _ _ _  X _ _ _  _ _ _ _  X _ _ _]
    clap [x(3, 8)]
}

song {
    1 #intro
}
''';

const String _kHonestEmptySectionsScript = '''
bpm: 128
kick = Drum(#kick)

#intro 2bars {
    kick [x x _ x  _ _ _ _  x x _ x  _ _ _ _]
}

#groove 2bars {
}

#drop 4bars {
}

song {
    1 #intro
    3 #groove
    5 #drop
}
''';

Future<void> _configureViewport(WidgetTester tester, Size size) async {
  await tester.binding.setSurfaceSize(size);
  tester.view.physicalSize = size;
  tester.view.devicePixelRatio = 1.0;
  addTearDown(() async {
    await tester.binding.setSurfaceSize(null);
    tester.view.resetPhysicalSize();
    tester.view.resetDevicePixelRatio();
  });
}

Future<(TonaStudioController, _RecordingWebAudioDriver)> _createTestRig(
  String tag, {
  required String script,
  bool initialIsPlaying = true,
}) async {
  final dir = Directory.systemTemp.createTempSync('tona_m41_10c_${tag}_');
  addTearDown(() {
    if (dir.existsSync()) {
      dir.deleteSync(recursive: true);
    }
  });
  final driver = _RecordingWebAudioDriver();
  final controller = TonaStudioController(
    bridge: TonaRustBridge.open(storageDirPath: dir.path),
    webAudioDriver: driver,
    initialIsPlaying: initialIsPlaying,
    initialScript: script,
  );
  addTearDown(controller.dispose);
  await controller.initialize(
    startTelemetryLoop: false,
    restoreFromDisk: false,
  );
  controller.loadScript(script, quantized: false, isProjectSwitch: true);
  driver.nodeParamCalls.clear();
  driver.syncedSchedules.clear();
  return (controller, driver);
}

Widget _wrapStudioSurface(TonaStudioController controller, Widget child) {
  return MaterialApp(
    home: Scaffold(
      body: StudioThemeScope(
        theme: controller.themeManager.theme,
        themeManager: controller.themeManager,
        child: SizedBox(width: 1280, height: 420, child: child),
      ),
    ),
  );
}

void main() {
  setUpAll(() async {
    await loadRealTestFonts();
  });

  group('M41.10c Live Drum Scrubbing & Honest Empty Sections', () {
    testWidgets(
      '1. Drum Matrix Swing slider scrubs live node parameters at 60 FPS without mid-drag .vs commits, committing once on release',
      (WidgetTester tester) async {
        await _configureViewport(tester, const Size(1280, 720));
        final (controller, driver) = await _createTestRig(
          'swing_scrub',
          script: _kDrumScrubScript,
        );
        final baselineSource = controller.sourceCode;

        await tester.pumpWidget(
          _wrapStudioSurface(
            controller,
            DrumMatrixTouchStudio(controller: controller),
          ),
        );
        await tester.pump();

        final swingSlider = find.byKey(const Key('drum_matrix_swing_slider'));
        expect(swingSlider, findsOneWidget);

        final rect = tester.getRect(swingSlider);
        final gesture = await tester.startGesture(
          Offset(rect.left + 4.0, rect.center.dy),
        );
        await tester.pump();

        await gesture.moveBy(Offset(rect.width * 0.35, 0.0));
        await tester.pump();
        await gesture.moveBy(Offset(rect.width * 0.25, 0.0));
        await tester.pump();

        // Mid-drag: live `swing` updates MUST hit active drum voice nodes, while `.vs` stays untouched!
        final swingCallsMidDrag = driver.nodeParamCalls
            .where(((String, String, double) c) => c.$2 == 'swing')
            .toList(growable: false);
        expect(
          swingCallsMidDrag,
          isNotEmpty,
          reason:
              'Dragging Swing slider must dispatch live setNodeParameter(voiceId, "swing", val) mid-drag',
        );
        final touchedVoices =
            swingCallsMidDrag.map(((String, String, double) c) => c.$1).toSet();
        expect(touchedVoices, containsAll(<String>['kick', 'snare', 'clap']));
        expect(
          controller.sourceCode,
          equals(baselineSource),
          reason:
              'Mid-drag Swing scrub must NOT rewrite .vs before pointer release',
        );

        // Stationary / zero-delta move must be deduped cleanly.
        final countBeforeStationary = swingCallsMidDrag.length;
        controller.scrubDrumPatternSwingLive(
          swing: swingCallsMidDrag.last.$3,
          activeVoiceIds: const <String>['kick', 'snare', 'clap'],
        );
        final countAfterStationary =
            driver.nodeParamCalls
                .where(((String, String, double) c) => c.$2 == 'swing')
                .length;
        expect(countAfterStationary, equals(countBeforeStationary));

        // Release pointer (`onChangeEnd`): commits `.swing(...)` once to `.vs`!
        await gesture.up();
        await tester.pump();

        expect(
          controller.sourceCode,
          contains('.swing('),
          reason:
              'Releasing Swing slider must commit canonical .swing(...) AST mutation once',
        );
      },
    );

    testWidgets(
      '2. Drum Matrix Euclidean sliders scrub Bjorklund steps live on integer tuple changes with 0 mid-pixel .vs commits',
      (WidgetTester tester) async {
        // Pure canonical Bjorklund verification against Rust `generate_euclidean_rhythm` + `rotate_right`.
        final e38 = DrumSequencerCodec.computeBjorklundSteps(hits: 3, steps: 8);
        expect(
          e38.map((DrumStepCell c) => c.state == DrumStepState.hit).toList(),
          equals(<bool>[true, false, false, true, false, false, true, false]),
        );
        final e38Rot1 = DrumSequencerCodec.computeBjorklundSteps(
          hits: 3,
          steps: 8,
          rotation: 1,
        );
        expect(
          e38Rot1
              .map((DrumStepCell c) => c.state == DrumStepState.hit)
              .toList(),
          equals(<bool>[false, true, false, false, true, false, false, true]),
        );

        await _configureViewport(tester, const Size(1280, 720));
        final (controller, driver) = await _createTestRig(
          'euclid_scrub',
          script: _kDrumScrubScript,
        );
        final baselineSource = controller.sourceCode;

        await tester.pumpWidget(
          _wrapStudioSurface(
            controller,
            DrumMatrixTouchStudio(controller: controller),
          ),
        );
        await tester.pump();

        final hitsSlider = find.byKey(const Key('drum_euclid_hits_slider_2'));
        expect(hitsSlider, findsOneWidget);
        final rect = tester.getRect(hitsSlider);

        final gesture = await tester.startGesture(rect.center);
        await tester.pump();

        // Scrub right across several integer hit divisions.
        await gesture.moveBy(Offset(rect.width * 0.35, 0.0));
        await tester.pump();

        expect(
          driver.syncedSchedules,
          isNotEmpty,
          reason:
              'Dragging Euclidean Hits slider must push live Bjorklund schedule to running WebAudio engine mid-drag',
        );
        final decodedSchedule =
            jsonDecode(driver.syncedSchedules.last) as Map<String, Object?>;
        final drumsList = decodedSchedule['drums']! as List<Object?>;
        final clapEntry = drumsList
            .whereType<Map<String, Object?>>()
            .firstWhere(
              (Map<String, Object?> d) => d['instrumentId'] == 'clap',
            );
        final clapSteps = clapEntry['steps']! as List<Object?>;
        final activeHitsMidDrag =
            clapSteps
                .whereType<Map<String, Object?>>()
                .where((Map<String, Object?> s) => s['active'] == true)
                .length;
        expect(activeHitsMidDrag, greaterThan(3));
        expect(
          controller.sourceCode,
          equals(baselineSource),
          reason:
              'Mid-drag Euclidean scrub must NOT commit .vs on sub-pixel / mid-drag movement',
        );

        // Identical integer tuple must emit 0 redundant schedule pushes.
        final scheduleCountBeforeDup = driver.syncedSchedules.length;
        controller.scrubDrumEuclideanLive(
          patternIndex: 2,
          instrumentId: 'clap',
          sectionName: 'intro',
          hits: activeHitsMidDrag,
          steps: 8,
          rotate: 0,
        );
        expect(driver.syncedSchedules.length, equals(scheduleCountBeforeDup));

        // Release commits single canonical `[x(hits, 8)]` AST edit.
        await gesture.up();
        await tester.pump();
        expect(controller.sourceCode, contains('[x($activeHitsMidDrag, 8)]'));

        // Also scrub Steps & Rotation sliders live and verify mid-drag schedule + single commit on release.
        driver.syncedSchedules.clear();
        final postHitsSource = controller.sourceCode;
        final stepsSlider = find.byKey(const Key('drum_euclid_steps_slider_2'));
        final stepsRect = tester.getRect(stepsSlider);
        final stepsThumbX =
            stepsRect.left + stepsRect.width * ((8.0 - 1.0) / 31.0);
        final stepsGesture = await tester.startGesture(
          Offset(stepsThumbX, stepsRect.center.dy),
        );
        await tester.pump();
        await stepsGesture.moveBy(Offset(stepsRect.width * 0.28, 0.0));
        await tester.pump();
        expect(driver.syncedSchedules, isNotEmpty);
        expect(controller.sourceCode, equals(postHitsSource));
        await stepsGesture.up();
        await tester.pump();

        driver.syncedSchedules.clear();
        final postStepsSource = controller.sourceCode;
        final rotSlider = find.byKey(
          const Key('drum_euclid_rotation_slider_2'),
        );
        final rotRect = tester.getRect(rotSlider);
        final rotGesture = await tester.startGesture(
          Offset(rotRect.left + 4.0, rotRect.center.dy),
        );
        await tester.pump();
        await rotGesture.moveBy(Offset(rotRect.width * 0.4, 0.0));
        await tester.pump();
        expect(driver.syncedSchedules, isNotEmpty);
        expect(controller.sourceCode, equals(postStepsSource));
        await rotGesture.up();
        await tester.pump();
        expect(controller.sourceCode, isNot(equals(postStepsSource)));
      },
    );

    testWidgets(
      '3. Empty #groove {} and #drop {} sections render 0 fake clip cards across Timeline, Session Matrix, and Live Launcher',
      (WidgetTester tester) async {
        await _configureViewport(tester, const Size(1280, 720));
        final (controller, _) = await _createTestRig(
          'honest_empty_sections',
          script: _kHonestEmptySectionsScript,
          initialIsPlaying: false,
        );

        // A. Arrangement Timeline clip derivation: ONLY `#intro` has a clip; `#groove` & `#drop` have 0 fake fallback cards!
        final kickClips = controller.clipsForTrack('kick');
        expect(kickClips, hasLength(1));
        expect(kickClips.single.label, contains('#intro'));

        // `parseArrangementClipsFromMetadata` emits empty lists when Rust sends 0 points / 0 peaks.
        final parsedEmptyMeta = parseArrangementClipsFromMetadata(
          <Object?, Object?>{
            'kick': <Object?>[
              <Object?, Object?>{
                'clip_id': 'kick_intro',
                'track_id': 'kick',
                'label': '#intro · kick [x x _ x]',
                'start_bar': 1.0,
                'length_bars': 2.0,
              },
            ],
          },
        );
        expect(parsedEmptyMeta!['kick']!.single.automationPoints, isEmpty);
        expect(parsedEmptyMeta['kick']!.single.previewSteps, isEmpty);

        // B. SessionClipMatrixView: Scene 0 (`#intro`) has clip, Scenes 1 (`#groove`) & 2 (`#drop`) render honest empty `Stop` cells!
        await tester.pumpWidget(
          _wrapStudioSurface(
            controller,
            SessionClipMatrixView(controller: controller),
          ),
        );
        await tester.pump();

        expect(
          find.byKey(const Key('session_clip_state_idle_0_kick')),
          findsOneWidget,
        );
        expect(
          find.byKey(const Key('session_clip_state_empty_stop_1_kick')),
          findsOneWidget,
        );
        expect(
          find.byKey(const Key('session_clip_state_empty_stop_2_kick')),
          findsOneWidget,
        );

        // C. LiveSceneClipLauncherGrid: Scene 1 (`#groove`) & Scene 2 (`#drop`) render honest empty stop icons!
        await tester.pumpWidget(
          _wrapStudioSurface(
            controller,
            LiveSceneClipLauncherGrid(controller: controller),
          ),
        );
        await tester.pump();

        expect(
          find.byKey(const Key('live_clip_empty_stop_1_kick')),
          findsOneWidget,
        );
        expect(
          find.byKey(const Key('live_clip_empty_stop_2_kick')),
          findsOneWidget,
        );
      },
    );

    testWidgets(
      '4. Drum Matrix section pill stays pinned on #groove during playback telemetry and materializes steps into #groove without mutating #intro',
      (WidgetTester tester) async {
        await _configureViewport(tester, const Size(1280, 720));
        final (controller, _) = await _createTestRig(
          'section_pill_pin_and_materialize',
          script: _kHonestEmptySectionsScript,
          initialIsPlaying: true,
        );

        await tester.pumpWidget(
          _wrapStudioSurface(
            controller,
            DrumMatrixTouchStudio(controller: controller),
          ),
        );
        await tester.pump();

        // Click `#groove` pill in Drum Matrix.
        await tester.tap(find.byKey(const Key('drum_matrix_section_groove')));
        await tester.pump(const Duration(milliseconds: 320));

        expect(
          find.byKey(const Key('drum_matrix_inactive_row_kick')),
          findsOneWidget,
        );

        // Pump 15 60-Hz telemetry frames still reporting `activeSection: 'intro'` during quantized playback!
        for (int i = 1; i <= 15; i++) {
          controller.telemetryNotifier.value = RuntimeTelemetryFrame(
            currentBeat: i * 0.125,
            loopLengthBeats: 32.0,
            bpm: 128.0,
            isRunning: true,
            activeSection: 'intro',
            peakL: 0.2,
            peakR: 0.2,
            rmsL: 0.1,
            rmsR: 0.1,
            phaseCorrelation: 1.0,
            scopeSamples: const <double>[],
            spectrumBins: const <double>[],
          );
          await tester.pump(const Duration(milliseconds: 16));
        }

        // Drum Matrix MUST stay pinned on `#groove`, NOT yanked back to `#intro`!
        expect(
          find.byKey(const Key('drum_matrix_inactive_row_kick')),
          findsOneWidget,
          reason:
              'Playback telemetry activeSection="intro" must NOT override explicit user-selected #groove pill',
        );
        expect(
          find.byKey(const Key('drum_step_cell_inactive_groove_kick_4')),
          findsOneWidget,
          reason:
              'Inactive #groove placeholder row must carry sentinel patternIndex: -1, never #intro patternIndex: 0',
        );

        // Toggle step 4 on the inactive `#groove` placeholder row!
        await tester.tap(
          find.byKey(const Key('drum_step_cell_inactive_groove_kick_4')),
        );
        await tester.pump();

        final updatedCode = controller.sourceCode;
        final introIdx = updatedCode.indexOf('#intro');
        final grooveIdx = updatedCode.indexOf('#groove');
        final dropIdx = updatedCode.indexOf('#drop');
        expect(introIdx, greaterThanOrEqualTo(0));
        expect(grooveIdx, greaterThan(introIdx));
        expect(dropIdx, greaterThan(grooveIdx));

        final introBlock = updatedCode.substring(introIdx, grooveIdx);
        final grooveBlock = updatedCode.substring(grooveIdx, dropIdx);
        expect(
          introBlock,
          contains('kick [x x _ x  _ _ _ _  x x _ x  _ _ _ _]'),
          reason:
              'Editing an inactive #groove row must NEVER overwrite #intro patternIndex: 0',
        );
        expect(
          grooveBlock,
          contains('kick [_ _ _ _  x _ _ _  _ _ _ _  _ _ _ _]'),
          reason:
              'Toggling step 4 on inactive #groove row must materialize kick pattern inside #groove { ... }',
        );
      },
    );

    testWidgets(
      '5. Mounted TonaLiveStudioApp with UI-added #intro track and explicit empty song {} projects #intro clip cleanly',
      (WidgetTester tester) async {
        await _configureViewport(tester, const Size(1440, 900));
        const emptySongIntroScript = '''
bpm: 122
kick = Drum(#kick)

#intro 1bars {
    kick [X _ X _  X _ X _  X _ X _  X _ X _]
}

song {
}
''';
        final (controller, _) = await _createTestRig(
          'mounted_shell_empty_song',
          script: emptySongIntroScript,
          initialIsPlaying: false,
        );

        await tester.pumpWidget(TonaLiveStudioApp(controller: controller));
        await tester.pump();
        await tester.pump(const Duration(milliseconds: 50));

        expect(tester.takeException(), isNull);
        final kickClips = controller.clipsForTrack('kick');
        expect(kickClips, hasLength(1));
        expect(kickClips.single.label, contains('#intro'));
      },
    );
  });
}
