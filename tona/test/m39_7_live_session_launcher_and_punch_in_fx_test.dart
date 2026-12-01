import 'dart:io';

import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:tona/main.dart';
import 'package:tona/src/core/bridge/tona_studio_controller_live_session_part.dart';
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

const String _kTestSessionScript = '''
bpm: 120
lead = PolySynth(waveform: #saw)
bass = PolySynth(waveform: #sine)

#intro 2bars {
    lead [C5 _ E5 _]
    bass [C2 _ _ _]
}

#drop 2bars {
    lead [G5 _ B5 _]
    bass [G2 _ _ _]
}

live {
    launch: 1bar
    #intro then next
}

song {
    #intro
    #drop
}
''';

/// Collapses multi-space `tona_fmt` column alignment to single spaces for canonical row assertions.
String _collapseSpaces(String text) {
  final buf = StringBuffer();
  bool prevSpace = false;
  for (int i = 0; i < text.length; i++) {
    final c = text.codeUnitAt(i);
    if (c == 0x20 || c == 0x09) {
      if (!prevSpace) {
        buf.writeCharCode(0x20);
        prevSpace = true;
      }
    } else {
      buf.writeCharCode(c);
      prevSpace = false;
    }
  }
  return buf.toString();
}

Future<TonaStudioController> _mountLiveStudioApp(
  WidgetTester tester, {
  required String initialScript,
  bool liveView = true,
}) async {
  tester.view.physicalSize = const Size(1600, 1080);
  tester.view.devicePixelRatio = 1.0;
  addTearDown(() {
    tester.view.resetPhysicalSize();
    tester.view.resetDevicePixelRatio();
  });

  final dir = Directory.systemTemp.createTempSync('tona_m39_7_dart_');
  addTearDown(() {
    if (dir.existsSync()) dir.deleteSync(recursive: true);
  });
  final bridge = TonaRustBridge.open(storageDirPath: dir.path);
  expect(
    bridge.isNativeFfiBound,
    isTrue,
    reason: 'M39.7 Gate S requires real compiled Rust FFI (libtonalang.so)',
  );

  final controller = TonaStudioController(
    bridge: bridge,
    webAudioDriver: _SilentWebAudioDriver(),
    initialScript: initialScript,
    initialIsPlaying: false,
  );
  addTearDown(controller.dispose);
  await controller.initialize(
    startTelemetryLoop: false,
    restoreFromDisk: false,
  );
  controller.loadScript(initialScript, quantized: false);
  if (liveView) {
    controller.setViewMode(StudioViewMode.live);
  }
  await tester.pumpWidget(TonaLiveStudioApp(controller: controller));
  await tester.pumpAndSettle();
  return controller;
}

void main() {
  setUpAll(() async {
    TestWidgetsFlutterBinding.ensureInitialized();
    await loadRealTestFonts();
  });

  group('M39.7 Gate S Mounted TonaLiveStudioApp (100% Rust FFI SSOT)', () {
    testWidgets(
      'Independent per-track clip launch does NOT jump global transport, supports quantized queue, per-track stop, distinct follow actions, Back-to-Arrangement, and Session recording via Rust SSOT',
      (WidgetTester tester) async {
        final controller = await _mountLiveStudioApp(
          tester,
          initialScript: _kTestSessionScript,
        );

        // Move playhead to beat 1.5 (mid-bar 1) so 1-bar quantization queues to beat 4.0.
        controller.seekToBeat(1.5);
        await tester.pump();
        final double beatBeforeClipLaunch = controller.transport.playheadBeat;

        // 1. Click Track 1 ('lead') clip in Scene 0 (#intro) while quantized to 1 Bar
        final leadIntroFinder = find.byKey(
          const Key('matrix_clip_launch_0_lead'),
        );
        expect(leadIntroFinder, findsOneWidget);
        await tester.tap(leadIntroFinder);
        await tester.pump();

        // MUST NOT jump global song transport playhead!
        expect(
          controller.transport.playheadBeat,
          closeTo(beatBeforeClipLaunch, 1e-4),
          reason:
              'Launching a single track clip slot must never jump global song transport',
        );
        expect(
          controller.trackSessionState('lead').isSlotQueued(0),
          isTrue,
          reason:
              '1-bar quantized clip launch at beat 1.5 must enter queued state',
        );
        expect(
          controller.hasSessionOverrides,
          isTrue,
          reason:
              'Back-to-Arrangement indicator must activate when any track is overridden',
        );

        // Advance playhead across bar boundary (beat 4.0) -> queued clip promotes to playingClip!
        controller.live.advanceQueuedLaunches(4.0);
        await tester.pump();
        expect(controller.trackSessionState('lead').isSlotPlaying(0), isTrue);

        // 2. Launch Track 2 ('bass') clip in Scene 1 (#drop) immediately (now: true)
        controller.launchClipSlot('bass', 1, now: true);
        await tester.pump();
        expect(controller.trackSessionState('lead').isSlotPlaying(0), isTrue);
        expect(controller.trackSessionState('bass').isSlotPlaying(1), isTrue);
        expect(
          controller.transport.playheadBeat,
          closeTo(beatBeforeClipLaunch, 1e-4),
          reason:
              'Independent Track 2 clip launch must not jump transport or cancel Track 1',
        );

        // 3. Stop ONLY Track 1 ('lead') via Track Stop button -> Track 2 ('bass') stays playing!
        final stopLeadBtn = find.byKey(const Key('live_track_stop_btn_lead'));
        expect(stopLeadBtn, findsOneWidget);
        await tester.tap(stopLeadBtn);
        await tester.pump();
        expect(controller.trackSessionState('lead').isStopped, isTrue);
        expect(
          controller.trackSessionState('bass').isSlotPlaying(1),
          isTrue,
          reason:
              'Stopping Track 1 must leave sibling Track 2 playing uninterrupted',
        );

        // 4. Distinct Follow Action cycling (Next -> Repeat -> Random -> First) via Rust SSOT!
        final followBtn = find.byKey(const Key('scene_follow_action_btn_0'));
        expect(followBtn, findsOneWidget);
        await tester.tap(followBtn);
        await tester.pumpAndSettle();
        await tester.pump(const Duration(milliseconds: 400));
        expect(controller.sceneFollowActions[0], equals('Repeat'));
        expect(
          _collapseSpaces(controller.sourceCode),
          contains('#intro then repeat'),
        );
        expect(controller.lens.diagnostics.where((d) => d.isError), isEmpty);

        await tester.tap(followBtn);
        await tester.pumpAndSettle();
        await tester.pump(const Duration(milliseconds: 400));
        expect(controller.sceneFollowActions[0], equals('Random'));
        expect(
          _collapseSpaces(controller.sourceCode),
          contains('#intro then random'),
        );
        expect(controller.lens.diagnostics.where((d) => d.isError), isEmpty);

        await tester.tap(followBtn);
        await tester.pumpAndSettle();
        await tester.pump(const Duration(milliseconds: 400));
        expect(controller.sceneFollowActions[0], equals('First'));
        expect(
          _collapseSpaces(controller.sourceCode),
          contains('#intro then first'),
        );
        expect(controller.lens.diagnostics.where((d) => d.isError), isEmpty);

        // 5. Back to Arrangement clears ALL track session overrides
        final backBtn = find.byKey(const Key('live_back_to_arrangement_btn'));
        expect(backBtn, findsOneWidget);
        await tester.tap(backBtn);
        await tester.pump();
        expect(controller.hasSessionOverrides, isFalse);
        expect(
          controller.trackSessionState('lead').mode,
          equals(LiveTrackSlotMode.arrangement),
        );
        expect(
          controller.trackSessionState('bass').mode,
          equals(LiveTrackSlotMode.arrangement),
        );

        // 6. Session-to-Arrangement Recording captures spans and commits via Rust SSOT (`commit_session_recording`)
        final recBtn = find.byKey(const Key('live_session_record_btn'));
        expect(recBtn, findsOneWidget);
        controller.seekToBeat(0.0);
        await tester.tap(recBtn);
        await tester.pump();
        expect(controller.sessionRecordArmed, isTrue);

        controller.launchClipSlot('lead', 0, now: true);
        controller.seekToBeat(8.0);
        controller.launchClipSlot('bass', 1, now: true);
        controller.seekToBeat(16.0);

        await tester.tap(recBtn);
        await tester.pumpAndSettle();
        expect(controller.sessionRecordArmed, isFalse);
        final normCommitted = _collapseSpaces(controller.sourceCode);
        expect(normCommitted, contains('lead 1 #intro dur: 4bars'));
        expect(normCommitted, contains('bass 3 #drop dur: 2bars'));
        expect(controller.lens.diagnostics.where((d) => d.isError), isEmpty);
      },
    );

    testWidgets(
      'Independent multi-pad Punch-In FX hold/release and live-beat Bake to Script in mounted TonaLiveStudioApp',
      (WidgetTester tester) async {
        final controller = await _mountLiveStudioApp(
          tester,
          initialScript: _kTestSessionScript,
        );

        // Open Punch-In FX workbench tab inside the real mounted shell bottom tray
        final moreMenu = find.byKey(const Key('bottom_detail_more_menu'));
        expect(moreMenu, findsOneWidget);
        await tester.tap(moreMenu);
        await tester.pumpAndSettle();
        final punchInTab = find.byKey(
          const Key('workbench_tab_fx_and_punch_in'),
        );
        expect(punchInTab, findsOneWidget);
        await tester.tap(punchInTab);
        await tester.pumpAndSettle();

        // Position live playhead at beat 10.0 (Bar 3.3 in 4/4) — NOT bar 1!
        controller.seekToBeat(10.0);
        await tester.pump();

        final padA = find.byKey(const Key('punch_in_pad_stutter16'));
        final padB = find.byKey(const Key('punch_in_pad_bit_crush'));
        expect(padA, findsOneWidget);
        expect(padB, findsOneWidget);

        // Press Pad A and Pad B concurrently using two distinct pointers
        final gestureA = await tester.startGesture(
          tester.getCenter(padA),
          pointer: 1,
        );
        await tester.pump();
        final gestureB = await tester.startGesture(
          tester.getCenter(padB),
          pointer: 2,
        );
        await tester.pump();

        expect(
          controller.activePunchInPads.contains(PunchInFxKind.stutter16),
          isTrue,
        );
        expect(
          controller.activePunchInPads.contains(PunchInFxKind.bitCrush),
          isTrue,
        );
        expect(find.text('2 Active'), findsOneWidget);

        // Release Pad A ONLY -> Pad B MUST remain active!
        await gestureA.up();
        await tester.pump();
        expect(
          controller.activePunchInPads.contains(PunchInFxKind.stutter16),
          isFalse,
        );
        expect(
          controller.activePunchInPads.contains(PunchInFxKind.bitCrush),
          isTrue,
          reason: 'Releasing Pad A must NEVER cancel held Pad B',
        );
        expect(find.text('1 Active'), findsOneWidget);

        await gestureB.up();
        await tester.pump();
        expect(controller.activePunchInPads, isEmpty);

        // Bake Stutter16 at live playhead beat 10.0 -> Rust SSOT writes at Bar 3.3, NOT hardcoded bar 1!
        final bakeBtn = find.byKey(const Key('bake_punch_in_stutter16'));
        expect(bakeBtn, findsOneWidget);
        await tester.tap(bakeBtn);
        await tester.pumpAndSettle();

        final normBaked = _collapseSpaces(controller.sourceCode);
        expect(
          normBaked,
          contains('marker 3.3 "Punch-In: stutter16'),
          reason:
              'Bake must record live playhead position 3.3 via Rust SSOT:\n${controller.sourceCode}',
        );
        expect(normBaked, contains('master.comp_ratio 3.3:'));
        expect(controller.lens.diagnostics.where((d) => d.isError), isEmpty);
      },
    );

    testWidgets(
      'Mounted LiveCommandBar executes per-track play, stop <track>, smooth morph without snap, and back',
      (WidgetTester tester) async {
        final controller = await _mountLiveStudioApp(
          tester,
          initialScript: _kTestSessionScript,
        );
        controller.seekToBeat(2.0);
        await tester.pump();

        final input = find.byKey(const Key('live_command_input'));
        expect(input, findsOneWidget);

        await tester.enterText(input, 'play lead #drop now');
        await tester.testTextInput.receiveAction(TextInputAction.done);
        await tester.pump();

        expect(controller.trackSessionState('lead').isSlotPlaying(1), isTrue);
        expect(controller.transport.playheadBeat, closeTo(2.0, 1e-4));

        // Smooth morph_to_section MUST NOT snap playhead beat like a plain seek!
        controller.morphToSection('drop', morphBars: 2.0);
        await tester.pump();
        expect(
          controller.transport.playheadBeat,
          closeTo(2.0, 1e-4),
          reason:
              'morphToSection must route through smooth morph without snapping playhead beat',
        );

        await tester.enterText(input, 'stop lead now');
        await tester.testTextInput.receiveAction(TextInputAction.done);
        await tester.pump();
        expect(controller.trackSessionState('lead').isStopped, isTrue);

        await tester.enterText(input, 'back now');
        await tester.testTextInput.receiveAction(TextInputAction.done);
        await tester.pump();
        expect(controller.hasSessionOverrides, isFalse);
      },
    );
  });
}
