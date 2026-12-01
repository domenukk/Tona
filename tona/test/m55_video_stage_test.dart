import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';

import 'package:tona/src/core/bridge/tona_rust_bridge.dart';
import 'package:tona/src/core/bridge/web_audio/web_audio_driver.dart';
import 'package:tona/src/core/protocol/studio_protocol.g.dart';
import 'package:tona/src/features/studio/bottom_detail_tray.dart';
import 'package:tona/src/features/studio/docking_layout_engine.dart';
import 'package:tona/src/features/studio/video_stage_panel.dart';
import 'package:tona/src/features/studio/window_stage_manager.dart';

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
  TestWidgetsFlutterBinding.ensureInitialized();

  group('M5.5: Video Track & Shader Stage UI & Timelines', () {
    testWidgets('VideoStagePanel renders preview, controls, and pop-out button', (
      WidgetTester tester,
    ) async {
      await tester.binding.setSurfaceSize(const Size(1600, 1000));
      addTearDown(() => tester.binding.setSurfaceSize(null));

      final controller = TonaStudioController(
        bridge: TonaRustBridge.open(),
        webAudioDriver: _SilentWebAudioDriver(),
        initialIsPlaying: false,
      );
      addTearDown(controller.dispose);
      await controller.initialize(
        startTelemetryLoop: false,
        restoreFromDisk: false,
      );

      await tester.pumpWidget(
        MaterialApp(
          theme: ThemeData.dark(),
          home: Scaffold(body: VideoStagePanel(controller: controller)),
        ),
      );
      await tester.pumpAndSettle();

      // 1. Verify Video Stage preview canvas is mounted
      expect(
        find.byKey(BottomDetailTrayKeys.videoStagePreview),
        findsOneWidget,
      );

      // 2. Verify Fullscreen stage toggle exists (phantom pop-out button removed)
      expect(
        find.byKey(BottomDetailTrayKeys.videoFullscreenToggle),
        findsOneWidget,
      );
      expect(find.byKey(BottomDetailTrayKeys.videoPopoutBtn), findsNothing);

      // 3. Verify Theme selector and macro sliders exist
      expect(
        find.byKey(BottomDetailTrayKeys.videoThemeSelector),
        findsOneWidget,
      );
      expect(find.byKey(BottomDetailTrayKeys.videoBloomSlider), findsOneWidget);
      expect(
        find.byKey(BottomDetailTrayKeys.videoStrobeSlider),
        findsOneWidget,
      );
    });

    testWidgets(
      'Fullscreen toggle expands stage in-place without popping out floating window',
      (WidgetTester tester) async {
        await tester.binding.setSurfaceSize(const Size(1600, 1000));
        addTearDown(() => tester.binding.setSurfaceSize(null));

        final controller = TonaStudioController(
          bridge: TonaRustBridge.open(),
          webAudioDriver: _SilentWebAudioDriver(),
          initialIsPlaying: false,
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
              body: WindowStageManager(
                dockingEngine: controller.dockingEngine,
                controller: controller,
                child: VideoStagePanel(controller: controller),
              ),
            ),
          ),
        );
        await tester.pumpAndSettle();

        expect(
          controller.dockingEngine.isPanelPoppedOut(
            StudioPanelId.gpuVisualizerAndPunchInDeck,
          ),
          isFalse,
        );

        // Fullscreen toggle should expand stage in-place without popping out floating window
        await tester.tap(
          find.byKey(BottomDetailTrayKeys.videoFullscreenToggle),
        );
        await tester.pumpAndSettle();
        expect(
          controller.dockingEngine.isPanelPoppedOut(
            StudioPanelId.gpuVisualizerAndPunchInDeck,
          ),
          isFalse,
        );
        expect(find.byKey(BottomDetailTrayKeys.videoBloomSlider), findsNothing);
        await tester.tap(
          find.byKey(BottomDetailTrayKeys.videoFullscreenToggle),
        );
        await tester.pumpAndSettle();
        expect(
          find.byKey(BottomDetailTrayKeys.videoBloomSlider),
          findsOneWidget,
        );

        // Updating bloom then dragging shader_param_p2 must NOT overwrite bloom
        controller.updateVideoOutStage(
          controller.videoStageState.copyWith(bloom: 0.82),
        );
        await tester.pumpAndSettle();
        await tester.drag(
          find.byKey(const Key('shader_param_p2')),
          const Offset(20.0, 0.0),
        );
        await tester.pumpAndSettle();
        expect(controller.videoStageState.bloom, closeTo(0.82, 0.01));
      },
    );

    test(
      'Video timeline crossfade schedule evaluates scenes and blend weights at exact beats',
      () async {
        const script = '''
visuals = VideoOut()

fn rings(p, t) {
    palette(length(p) - t * 0.1)
}

song {
    visuals  1   #minimal_spline
    visuals  17  rings           fade_in: 2beats  transition: #crossfade
    visuals  49  #neon_tunnel    fade_in: 2beats  transition: #portal
}
''';

        final controller = TonaStudioController(
          bridge: TonaRustBridge.open(),
          webAudioDriver: _SilentWebAudioDriver(),
          initialIsPlaying: false,
          initialScript: script,
        );
        addTearDown(controller.dispose);
        await controller.initialize(
          startTelemetryLoop: false,
          restoreFromDisk: false,
        );
        controller.loadScript(script, quantized: false);
        final schedule = VideoTimelineSchedule.fromController(controller);
        expect(schedule.hasEntries, isTrue);
        expect(schedule.entries.length, equals(3));

        // Bar 1 (beat 0.0) -> #minimal_spline
        final atBeat0 = schedule.evaluateAtBeat(0.0);
        expect(atBeat0.currentScene, equals('#minimal_spline'));
        expect(atBeat0.previousScene, isNull);
        expect(atBeat0.blendWeight, equals(1.0));

        // Bar 5 (beat 16.0) -> #minimal_spline
        final atBeat16 = schedule.evaluateAtBeat(16.0);
        expect(atBeat16.currentScene, equals('#minimal_spline'));
        expect(atBeat16.previousScene, isNull);
        expect(atBeat16.blendWeight, equals(1.0));

        // Bar 17 downbeat (beat 64.0) -> start of 2-beat crossfade into rings
        final atBeat64 = schedule.evaluateAtBeat(64.0);
        expect(atBeat64.currentScene, equals('rings'));
        expect(atBeat64.previousScene, equals('#minimal_spline'));
        expect(atBeat64.blendWeight, closeTo(0.0, 0.001));
        expect(atBeat64.transition, equals('crossfade'));

        // Bar 17 beat 2 (beat 65.0) -> midpoint of 2-beat crossfade (50% blend)
        final atBeat65 = schedule.evaluateAtBeat(65.0);
        expect(atBeat65.currentScene, equals('rings'));
        expect(atBeat65.previousScene, equals('#minimal_spline'));
        expect(atBeat65.blendWeight, closeTo(0.5, 0.001));

        // Bar 17 beat 3 (beat 66.0) -> crossfade complete (100% rings)
        final atBeat66 = schedule.evaluateAtBeat(66.0);
        expect(atBeat66.currentScene, equals('rings'));
        expect(atBeat66.previousScene, isNull);
        expect(atBeat66.blendWeight, equals(1.0));

        // Bar 49 downbeat (beat 192.0) -> portal transition into #neon_tunnel
        final atBeat192 = schedule.evaluateAtBeat(192.0);
        expect(atBeat192.currentScene, equals('#neon_tunnel'));
        expect(atBeat192.previousScene, equals('rings'));
        expect(atBeat192.blendWeight, closeTo(0.0, 0.001));
        expect(atBeat192.transition, equals('portal'));
      },
    );

    testWidgets(
      'BottomDetailTray displays VideoStagePanel when Video tab is selected',
      (WidgetTester tester) async {
        await tester.binding.setSurfaceSize(const Size(1600, 1000));
        addTearDown(() => tester.binding.setSurfaceSize(null));

        final controller = TonaStudioController(
          bridge: TonaRustBridge.open(),
          webAudioDriver: _SilentWebAudioDriver(),
          initialIsPlaying: false,
        );
        addTearDown(controller.dispose);
        await controller.initialize(
          startTelemetryLoop: false,
          restoreFromDisk: false,
        );

        final trayController = BottomDetailTrayController(
          initialTab: BottomDetailTab.video,
        );

        await tester.pumpWidget(
          MaterialApp(
            theme: ThemeData.dark(),
            home: Scaffold(
              body: BottomDetailTray(
                controller: controller,
                trayController: trayController,
              ),
            ),
          ),
        );
        await tester.pumpAndSettle();

        // Verify Video Stage Preview is mounted via VideoStagePanel
        expect(
          find.byKey(BottomDetailTrayKeys.videoStagePreview),
          findsOneWidget,
        );
        expect(
          find.byKey(BottomDetailTrayKeys.videoFullscreenToggle),
          findsOneWidget,
        );
        expect(find.byKey(BottomDetailTrayKeys.videoPopoutBtn), findsNothing);
      },
    );

    testWidgets(
      '60 FPS telemetry ticks evaluate cached timeline schedule without re-parsing sourceCode',
      (WidgetTester tester) async {
        await tester.binding.setSurfaceSize(const Size(1600, 1000));
        addTearDown(() => tester.binding.setSurfaceSize(null));

        const testScript = '''
visuals = VideoOut()

song {
    visuals  1   #minimal_spline
    visuals  5   #neon_tunnel    fade_in: 2beats  transition: #crossfade
}
''';

        final controller = TonaStudioController(
          bridge: TonaRustBridge.open(),
          webAudioDriver: _SilentWebAudioDriver(),
          initialIsPlaying: true,
          initialScript: testScript,
        );
        addTearDown(controller.dispose);
        await controller.initialize(
          startTelemetryLoop: false,
          restoreFromDisk: false,
          initialSessionHash: '#s=test_session_video_cache',
        );
        controller.loadScript(testScript, quantized: false);

        VideoTimelineSchedule.resetParseCallCount();

        await tester.pumpWidget(
          MaterialApp(
            theme: ThemeData.dark(),
            home: Scaffold(body: VideoStagePanel(controller: controller)),
          ),
        );
        await tester.pumpAndSettle();

        // 1. Initial build parses the script exactly once into cache
        expect(VideoTimelineSchedule.parseCallCount, equals(1));
        // At beat 0 (bar 1): initial scene is #minimal_spline
        expect(find.text('#minimal_spline'), findsOneWidget);

        // 2. Simulate 60 FPS playback telemetry ticks without code edits (60 frames)
        for (int frame = 0; frame < 60; frame++) {
          final beat = frame * 0.35; // advances through beats 0.0 -> ~20.65
          controller.handleServerEnvelope(
            ServerEnvelopeRealtimeTelemetry(
              playheadBeat: Beat(beat),
              bpm: 120.0,
              isPlaying: true,
              cpuLoad: 0.05,
              peakDb: const Db(-6.0),
              rmsDb: const Db(-12.0),
            ),
          );
          await tester.pump(const Duration(milliseconds: 16));
        }

        // 3. Crucial verification: parseFromScript was NEVER re-run during telemetry updates
        expect(VideoTimelineSchedule.parseCallCount, equals(1));

        // At beat ~20.65 (beyond bar 5 beat 16 + 2 beat fade = 18.0), active scene updated cleanly to #neon_tunnel
        expect(find.text('#neon_tunnel'), findsOneWidget);

        // 4. Source code update invalidates cache and triggers re-parse
        const updatedScript = '''
visuals = VideoOut()

song {
    visuals  1   #cyberpunk_spectrum
}
''';
        controller.loadScript(updatedScript, quantized: false);
        await tester.pumpAndSettle();

        expect(VideoTimelineSchedule.parseCallCount, equals(2));
        expect(find.text('#cyberpunk_spectrum'), findsOneWidget);
      },
    );

    test(
      'VideoTimelineSchedule.parseFromScript without bridge returns empty schedule without allocating engine',
      () {
        VideoTimelineSchedule.resetParseCallCount();
        final sched = VideoTimelineSchedule.parseFromScript(
          'visuals = VideoOut()\nsong { visuals 1 #minimal_spline }',
        );
        expect(VideoTimelineSchedule.parseCallCount, equals(1));
        expect(sched.hasEntries, isFalse);
        expect(sched.entries, isEmpty);
      },
    );

    test(
      'VideoTimelineSchedule.parseFromScript with native bridge compiles and extracts schedule',
      () {
        final bridge = TonaRustBridge.open();
        addTearDown(bridge.dispose);

        const script = '''
visuals = VideoOut()

song {
    visuals 1 #neon_tunnel
    visuals 5 #plasma_aurora
}
''';
        final sched = VideoTimelineSchedule.parseFromScript(
          script,
          bridge: bridge,
        );
        expect(sched.hasEntries, isTrue);
        expect(sched.entries.length, equals(2));
        expect(sched.entries[0].source, equals('#neon_tunnel'));
        expect(sched.entries[1].source, equals('#plasma_aurora'));
      },
    );

    test(
      'VideoTimelineSchedule.fromController is pure read-only and does not mutate arranger listeners',
      () async {
        const script = '''
visuals = VideoOut()

song {
    visuals 1 #cyberpunk_spectrum
}
''';
        final controller = TonaStudioController(
          bridge: TonaRustBridge.open(),
          webAudioDriver: _SilentWebAudioDriver(),
          initialIsPlaying: false,
          initialScript: script,
        );
        addTearDown(controller.dispose);
        await controller.initialize(
          startTelemetryLoop: false,
          restoreFromDisk: false,
        );
        controller.loadScript(script, quantized: false);

        int arrangerNotifyCount = 0;
        controller.arranger.addListener(() {
          arrangerNotifyCount++;
        });

        // Calling fromController must NOT notify arranger listeners or trigger mutations
        final sched = VideoTimelineSchedule.fromController(controller);
        expect(sched.hasEntries, isTrue);
        expect(sched.entries.length, equals(1));
        expect(sched.entries.first.source, equals('#cyberpunk_spectrum'));
        expect(arrangerNotifyCount, equals(0));
      },
    );

    test(
      'VideoTimelineSchedule.fromController falls back cleanly across priority hierarchy',
      () async {
        final controller = TonaStudioController(
          bridge: TonaRustBridge.open(),
          webAudioDriver: _SilentWebAudioDriver(),
          initialIsPlaying: false,
          initialScript: '',
        );
        addTearDown(controller.dispose);
        await controller.initialize(
          startTelemetryLoop: false,
          restoreFromDisk: false,
        );

        // 1. With no script loaded, schedule is empty
        final emptySched = VideoTimelineSchedule.fromController(controller);
        expect(emptySched.hasEntries, isFalse);
        expect(emptySched.entries, isEmpty);

        // 2. Load script with sections but no video/visuals tracks
        const sectionScript = '''
lead = Saw()

#intro 4bars {
  lead [C4]
}

#verse 4bars {
  lead [E4]
}
''';
        controller.loadScript(sectionScript, quantized: false);
        final sectionSched = VideoTimelineSchedule.fromController(controller);
        expect(sectionSched.hasEntries, isTrue);
        expect(sectionSched.entries.length, equals(2));
        expect(sectionSched.entries[0].source, equals('#intro'));
        expect(sectionSched.entries[1].source, equals('#verse'));
      },
    );
  });
}
