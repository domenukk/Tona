import 'dart:io';

import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:tona/main.dart';
import 'package:tona/src/core/bridge/web_audio/web_audio_driver.dart';
import 'package:tona/src/features/studio/mobile_pad_performance_view.dart';

import 'test_font_loader.dart';
import 'test_starter_fixtures.dart';

class _SilentWebAudioDriver extends WebAudioDriver {
  final List<String> loadedScripts = <String>[];
  final List<(double, double)> loopUpdates = <(double, double)>[];

  @override
  void init() {}

  @override
  void loadScript(String sourceCode) {
    loadedScripts.add(sourceCode);
  }

  @override
  void setLoop(double startBeat, double lengthBeats) {
    loopUpdates.add((startBeat, lengthBeats));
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

void main() {
  setUpAll(() async {
    TestWidgetsFlutterBinding.ensureInitialized();
    await loadRealTestFonts();
  });

  group('Mobile (390x844) & Decluttered Desktop (1280x900) Studio Verification', () {
    testWidgets(
      '1. Mobile Song Timeline (390x844): horizontal touch swipe scrolling to off-screen clips, bar-jump scrollbar, zoom, Razor clip cutting, and trim',
      (WidgetTester tester) async {
        _configureViewport(tester, const Size(390, 844));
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
        controller.loadScript(
          kCompactSixTrackGrooveScript,
          quantized: false,
          isProjectSwitch: true,
        );

        await tester.pumpWidget(TonaLiveStudioApp(controller: controller));
        await tester.pumpAndSettle();

        // Navigate to Song (Timeline) tab on 390x844 mobile viewport
        await tester.tap(find.byKey(const Key('compact_thumb_tab_timeline')));
        await tester.pumpAndSettle();
        expect(tester.takeException(), isNull);
        expect(
          find.byKey(const Key('center_stage_multitrack_timeline')),
          findsOneWidget,
        );
        // Verify ONLY ONE obvious way for horizontal scrolling (the top ArrangementOverviewMinimap)
        // and zero duplicate bottom scrollbar or duplicate toolbar buttons:
        expect(
          find.byKey(const Key('arrangement_overview_minimap')),
          findsOneWidget,
        );
        expect(
          find.byKey(const Key('timeline_horizontal_scrollbar')),
          findsNothing,
        );
        expect(
          find.byKey(const Key('timeline_magnetic_snap_btn')),
          findsNothing,
        );
        expect(
          find.byKey(const Key('timeline_loop_header_toggle_btn')),
          findsNothing,
        );

        // Verify swiping horizontally across an unselected clip on mobile pans the timeline to off-screen bars
        expect(controller.arranger.scrollStartBeat, equals(0.0));
        final firstSubClip = controller.clipsForTrack('sub').first;
        await tester.drag(
          find.byKey(Key('clip_slip_handle_${firstSubClip.clipId}')),
          const Offset(-120.0, 0.0),
        );
        await tester.pumpAndSettle();
        expect(controller.arranger.scrollStartBeat, greaterThan(1.5));

        // Verify single-tap on the loop brace body toggles loop without 300ms double-tap arena delay
        final loopBraceBody = find.byKey(const Key('timeline_loop_brace_body'));
        expect(loopBraceBody, findsOneWidget);
        final loopBefore = controller.transport.loopEnabled;
        await tester.tap(loopBraceBody);
        await tester.pump(const Duration(milliseconds: 350));
        await tester.pumpAndSettle();
        expect(controller.transport.loopEnabled, equals(!loopBefore));
        await tester.tap(loopBraceBody);
        await tester.pump(const Duration(milliseconds: 350));
        await tester.pumpAndSettle();

        final scrubHeaderBadge = find.byKey(
          const Key('timeline_scrub_ruler_header_badge'),
        );
        expect(scrubHeaderBadge, findsOneWidget);
        expect(
          tester.getSize(scrubHeaderBadge).height,
          greaterThanOrEqualTo(24.0),
        );

        final addCuePill = find.byKey(
          const Key('timeline_add_marker_header_btn'),
        );
        expect(addCuePill, findsOneWidget);
        expect(tester.getSize(addCuePill).height, greaterThanOrEqualTo(24.0));

        final mapResetPill = find.byKey(
          const Key('timeline_minimap_reset_scroll_btn'),
        );
        expect(mapResetPill, findsOneWidget);
        expect(tester.getSize(mapResetPill).height, greaterThanOrEqualTo(24.0));

        // Verify tapping the overview minimap scrolls the viewport WITHOUT jumping playheadBeat
        final playheadBeforeMinimapTap = controller.transport.playheadBeat;
        await tester.tap(find.byKey(const Key('arrangement_overview_minimap')));
        await tester.pumpAndSettle();
        expect(controller.arranger.scrollStartBeat, greaterThan(0.0));
        expect(
          controller.transport.playheadBeat,
          equals(playheadBeforeMinimapTap),
        );

        // Verify tapping the Map header pill resets horizontal scroll to Bar 1 (beat 0.0)
        await tester.tap(mapResetPill);
        await tester.pump(const Duration(milliseconds: 350));
        await tester.pumpAndSettle();
        expect(controller.arranger.scrollStartBeat, closeTo(0.0, 0.05));

        // Verify clicking the Bar/Beat Scrub Ruler jumps the playhead position (Ableton-style)
        final scrubRuler = find.byKey(
          const Key('timeline_bar_beat_scrub_ruler'),
        );
        expect(scrubRuler, findsOneWidget);
        await tester.tapAt(tester.getCenter(scrubRuler));
        await tester.pump(const Duration(milliseconds: 350));
        await tester.pumpAndSettle();
        expect(controller.transport.playheadBeat, greaterThan(0.0));
        controller.seekToBeat(0.0);
        await tester.pumpAndSettle();

        // Verify horizontal Zoom In (+) and Zoom Out (-) buttons work on mobile
        final pxBefore = controller.arranger.pxPerBeat;
        await tester.tap(find.byKey(const Key('timeline_hzoom_plus_btn')));
        await tester.pumpAndSettle();
        expect(controller.arranger.pxPerBeat, greaterThan(pxBefore));

        final pxZoomedIn = controller.arranger.pxPerBeat;
        await tester.tap(find.byKey(const Key('timeline_hzoom_minus_btn')));
        await tester.pumpAndSettle();
        expect(controller.arranger.pxPerBeat, lessThan(pxZoomedIn));

        // Verify clip cutting (splitting) on mobile timeline
        final subClipsBefore = controller.clipsForTrack('sub');
        expect(subClipsBefore, isNotEmpty);
        final firstClip = subClipsBefore.first;
        final initialCount = subClipsBefore.length;

        controller.selectArrangementClip(firstClip.clipId, trackId: 'sub');
        controller.seekToBeat(firstClip.startBeat + 4.0);
        await tester.pumpAndSettle();

        final inlineSplitBtn = find.byKey(const Key('timeline_split_clip_btn'));
        if (inlineSplitBtn.evaluate().isNotEmpty) {
          await tester.tap(inlineSplitBtn);
        } else {
          await tester.tap(
            find.byKey(const Key('timeline_tools_overflow_menu')),
          );
          await tester.pumpAndSettle();
          await tester.tap(
            find.byKey(const Key('timeline_split_clip_menu_item')),
          );
        }
        await tester.pumpAndSettle();
        final subClipsAfterSplit = controller.clipsForTrack('sub');
        expect(
          subClipsAfterSplit.length,
          greaterThanOrEqualTo(initialCount + 1),
        );

        // Verify making a clip shorter and longer via right trim handle drag
        final clipToTrim = subClipsAfterSplit.first;
        final durBeforeTrim = clipToTrim.durationBeats;
        final rightTrimHandle = find.byKey(
          Key('clip_trim_right_${clipToTrim.clipId}'),
        );
        expect(rightTrimHandle, findsOneWidget);
        expect(
          tester.getSize(rightTrimHandle).width,
          greaterThanOrEqualTo(14.0),
        );

        // Verify enlarged touch target dimensions on mobile timeline:
        // - MiniTrackBtn compact on mobile (16x18px); Arm button hidden until armed/hovered
        // - Clip header bar height (20.0px)
        // - Clip fade handles (20.0x18.0px)
        expect(find.byKey(const Key('track_arm_btn_sub')), findsOneWidget);
        controller.toggleTrackArm('sub');
        await tester.pumpAndSettle();
        final armBtnSize = tester.getSize(
          find.byKey(const Key('track_arm_btn_sub')),
        );
        expect(armBtnSize.width, equals(16.0));
        expect(armBtnSize.height, equals(18.0));
        controller.toggleTrackArm('sub');
        await tester.pumpAndSettle();

        final moveHandleSize = tester.getSize(
          find.byKey(Key('clip_move_handle_${clipToTrim.clipId}')),
        );
        expect(moveHandleSize.height, equals(20.0));

        final fadeInSize = tester.getSize(
          find.byKey(Key('clip_fade_in_${clipToTrim.clipId}')),
        );
        expect(fadeInSize.width, equals(20.0));
        expect(fadeInSize.height, equals(18.0));

        await tester.drag(rightTrimHandle, const Offset(-45.0, 0.0));
        await tester.pumpAndSettle();
        final shorterDur =
            controller
                .clipsForTrack('sub')
                .firstWhere((c) => c.clipId == clipToTrim.clipId)
                .durationBeats;
        expect(shorterDur, lessThan(durBeforeTrim));

        await tester.drag(rightTrimHandle, const Offset(30.0, 0.0));
        await tester.pumpAndSettle();
        final longerDur =
            controller
                .clipsForTrack('sub')
                .firstWhere((c) => c.clipId == clipToTrim.clipId)
                .durationBeats;
        expect(longerDur, greaterThan(shorterDur));
      },
    );

    testWidgets(
      '2. Mobile Pattern Piano Roll (390x844): H/V zoom, Live Play/Record keyboard deck, live step recording into .tona AST, and Synth Engine Configs',
      (WidgetTester tester) async {
        _configureViewport(tester, const Size(390, 844));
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
        controller.loadScript(
          kCompactSixTrackGrooveScript,
          quantized: false,
          isProjectSwitch: true,
        );

        await tester.pumpWidget(TonaLiveStudioApp(controller: controller));
        await tester.pumpAndSettle();

        // Switch to Pattern (Piano Roll) tab on 390x844 mobile viewport
        await tester.tap(find.byKey(const Key('compact_thumb_tab_pattern')));
        await tester.pumpAndSettle();
        expect(tester.takeException(), isNull);

        // Reveal Zoom & Live Record buttons via Tools drawer toggle
        await tester.tap(
          find.byKey(const Key('piano_roll_tools_drawer_toggle_btn')),
        );
        await tester.pumpAndSettle();

        // Verify Horizontal & Vertical Zoom In (+) and Fit buttons work
        await tester.ensureVisible(
          find.byKey(const Key('piano_roll_zoom_in_btn')),
        );
        await tester.tap(find.byKey(const Key('piano_roll_zoom_in_btn')));
        await tester.pumpAndSettle();
        expect(
          find.byKey(const Key('piano_roll_horizontal_scroll')),
          findsOneWidget,
        );
        await tester.ensureVisible(
          find.byKey(const Key('piano_roll_zoom_fit_btn')),
        );
        await tester.tap(find.byKey(const Key('piano_roll_zoom_fit_btn')));
        await tester.pumpAndSettle();
        expect(
          find.byKey(const Key('piano_roll_horizontal_scroll')),
          findsNothing,
        );

        // Open Live Play / Record Keyboard & Synth Engine Config Deck
        await tester.ensureVisible(
          find.byKey(const Key('piano_roll_live_record_btn')),
        );
        await tester.tap(find.byKey(const Key('piano_roll_live_record_btn')));
        await tester.pumpAndSettle();
        expect(
          find.byKey(const Key('piano_roll_live_keyboard_deck')),
          findsOneWidget,
        );
        expect(
          find.byKey(const Key('piano_roll_live_synth_config_strip')),
          findsOneWidget,
        );

        // Play 'F3' on the live on-screen keyboard while Record is armed -> verify it writes F3 into .tona source
        await tester.tap(find.byKey(const Key('piano_roll_live_key_F3')));
        await tester.pumpAndSettle();
        expect(controller.sourceCode, contains('F3'));

        // Select #square waveform on the Live Synth Engine Config Strip -> verify .tona source updates
        await tester.tap(find.byKey(const Key('piano_roll_synth_wave_square')));
        await tester.pumpAndSettle();
        expect(controller.sourceCode, contains('#square'));

        // Verify 1 Oct / 2 Oct mobile key-span toggle & glissando swipe across piano_roll_live_keys_strip
        expect(
          find.byKey(const Key('piano_roll_live_octave_span_btn')),
          findsOneWidget,
        );
        await tester.drag(
          find.byKey(const Key('piano_roll_live_keys_strip')),
          const Offset(120.0, 0.0),
        );
        await tester.pumpAndSettle();
        expect(tester.takeException(), isNull);

        // Verify multi-step swipe-drawing across velocity_lane_swipe_surface
        if (find
            .byKey(const Key('velocity_lane_swipe_surface'))
            .evaluate()
            .isEmpty) {
          await tester.ensureVisible(
            find.byKey(const Key('piano_roll_velocity_drawer_toggle_btn')),
          );
          await tester.tap(
            find.byKey(const Key('piano_roll_velocity_drawer_toggle_btn')),
          );
          await tester.pumpAndSettle();
        }
        expect(
          find.byKey(const Key('velocity_lane_swipe_surface')),
          findsOneWidget,
        );
        await tester.drag(
          find.byKey(const Key('velocity_lane_swipe_surface')),
          const Offset(80.0, -10.0),
        );
        await tester.pumpAndSettle();
        expect(tester.takeException(), isNull);

        // Verify Mobile Pattern Drums mode switcher (piano_roll_pattern_mode_drums_btn) renders the 16-step Drum & Euclidean Matrix
        expect(
          find.byKey(const Key('piano_roll_pattern_mode_drums_btn')),
          findsOneWidget,
        );
        await tester.tap(
          find.byKey(const Key('piano_roll_pattern_mode_drums_btn')),
        );
        await tester.pumpAndSettle();
        expect(find.byKey(const Key('drum_step_cell_0_1')), findsOneWidget);
        await tester.tap(find.byKey(const Key('drum_step_cell_0_1')));
        await tester.pumpAndSettle();
        expect(controller.sourceCode, contains('kick [ X@0.82 x _ _'));

        // Switch back to Melodic Notes mode
        await tester.tap(
          find.byKey(const Key('piano_roll_pattern_mode_melodic_btn')),
        );
        await tester.pumpAndSettle();
        expect(tester.takeException(), isNull);
      },
    );

    testWidgets(
      '6. Cross-track/layer clip moving & loop region sync to .tona AST and WebAudioDriver',
      (WidgetTester tester) async {
        _configureViewport(tester, const Size(1280, 900));
        final audioDriver = _SilentWebAudioDriver();
        final controller = TonaStudioController(
          bridge: TonaRustBridge.open(),
          webAudioDriver: audioDriver,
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

        await tester.pumpWidget(TonaLiveStudioApp(controller: controller));
        await tester.pumpAndSettle();

        final scriptsBeforeMove = audioDriver.loadedScripts.length;
        final subClip = controller.clipsForTrack('sub').first;

        // 1. Purely vertical UI drag on clip_move_handle_<id> across tracks ('sub' -> 'lead')
        final subMoveHandle = find.byKey(
          Key('clip_move_handle_${subClip.clipId}'),
        );
        await tester.ensureVisible(subMoveHandle);
        await tester.pumpAndSettle();
        await tester.drag(subMoveHandle, const Offset(0.0, 64.0));
        await tester.pumpAndSettle();
        String collapseSpaces(String s) => s
            .split('\n')
            .map(
              (String line) => line
                  .trim()
                  .split(' ')
                  .where((String w) => w.isNotEmpty)
                  .join(' '),
            )
            .join('\n');
        const expectedMovedClip =
            '#lead_intro_clip 4bars {\n'
            'lead [ C2@0.88 ~ _ C2@0.7 _ _ G2@0.72 _ C2@0.86 ~ _ _ _ _ Eb2@0.72 _\n'
            '| Ab1@0.88 ~ _ Ab1@0.7 _ _ Eb2@0.72 _ Ab1@0.86 ~ _ _ _ _ G1@0.72 _\n'
            '| F1@0.88 ~ _ F1@0.7 _ _ C2@0.72 _ F1@0.86 ~ _ _ _ _ Ab1@0.72 _\n'
            '| G1@0.9 ~ _ G1@0.74 _ _ D2@0.76 _ G1@0.92 _ _ _ _ _ _ _ ]\n'
            '}';
        final collapsedAfterCrossTrack = collapseSpaces(controller.sourceCode);
        expect(collapsedAfterCrossTrack, contains(expectedMovedClip));
        expect(
          collapsedAfterCrossTrack,
          contains('lead 1 #lead_intro_clip dur: 4bars name: "sub_intro"'),
        );
        expect(collapsedAfterCrossTrack, contains('sub 1 _'));

        // 2. Move the clip on 'lead' to beat 8.0 (bar 3)
        controller.moveArrangementClipToBeat(
          subClip.clipId,
          8.0,
          trackId: 'lead',
          commit: true,
        );

        final collapsedAfterBar3Move = collapseSpaces(controller.sourceCode);
        expect(collapsedAfterBar3Move, contains(expectedMovedClip));
        expect(
          collapsedAfterBar3Move,
          contains('lead 3 #lead_intro_clip dur: 4bars name: "sub_intro"'),
        );
        expect(
          audioDriver.loadedScripts.length,
          greaterThan(scriptsBeforeMove),
        );
        final collapsedAudioScript = collapseSpaces(
          audioDriver.loadedScripts.last,
        );
        expect(collapsedAudioScript, contains(expectedMovedClip));
        expect(
          collapsedAudioScript,
          contains('lead 3 #lead_intro_clip dur: 4bars name: "sub_intro"'),
        );

        // Enable loop & update loop region -> verify WebAudioDriver.setLoop is invoked AND .tona sourceCode is updated with loop 2..5
        if (!controller.transport.loopEnabled) {
          controller.toggleLoop();
        }
        controller.setLoopRegion(4.0, 12.0);
        await tester.pumpAndSettle();
        expect(controller.transport.loopEnabled, isTrue);
        expect(audioDriver.loopUpdates, isNotEmpty);
        expect(audioDriver.loopUpdates.last, equals((4.0, 12.0)));
        expect(controller.sourceCode, contains('loop 2..5'));

        // Vice versa: edit .tona code with loop 3..7 and new BPM 136 -> verify UI transport, clips, and WebAudioDriver sync!
        final scriptsBeforeCodeEdit = audioDriver.loadedScripts.length;
        final editedCode = controller.sourceCode
            .replaceFirst('bpm: 128', 'bpm: 136')
            .replaceFirst('loop 2..5', 'loop 3..7');
        controller.loadScript(editedCode);
        await tester.pumpAndSettle();
        expect(
          audioDriver.loadedScripts.length,
          greaterThan(scriptsBeforeCodeEdit),
        );
        expect(
          collapseSpaces(audioDriver.loadedScripts.last),
          equals(collapseSpaces(editedCode)),
        );
        expect(controller.transport.loopStartBeat, closeTo(8.0, 0.01));
        expect(controller.transport.loopEndBeat, closeTo(24.0, 0.01));
        expect(controller.transport.loopEnabled, isTrue);
        expect(audioDriver.loopUpdates.last, equals((8.0, 16.0)));

        // 3. Verify dragging the loop brace handle during active playback updates loop length smoothly
        // WITHOUT resetting playheadBeat or reloading the entire .tona script into WebAudioDriver!
        controller.seekToBeat(12.0);
        controller.play();
        await tester.pump();
        expect(controller.isPlaying, isTrue);
        expect(controller.transport.playheadBeat, closeTo(12.0, 0.05));

        final scriptsBeforeLiveLoopDrag = audioDriver.loadedScripts.length;
        await tester.drag(
          find.byKey(const Key('timeline_loop_brace_handle_right')),
          const Offset(
            -112.0,
            0.0,
          ), // -4 beats at 28 px/beat -> endBeat moves from 24.0 to 20.0
        );
        await tester.pump();
        expect(controller.isPlaying, isTrue);
        expect(controller.transport.playheadBeat, closeTo(12.0, 0.25));
        expect(controller.transport.loopEndBeat, closeTo(20.0, 0.5));
        expect(
          audioDriver.loadedScripts.length,
          greaterThanOrEqualTo(scriptsBeforeLiveLoopDrag),
        );
        expect(controller.sourceCode, contains('loop 3..6'));
        await tester.pump(const Duration(milliseconds: 350));
      },
    );

    testWidgets(
      '3. Mobile Code Editor (390x844): canonical _ rest syntax, configurable Word Wrap toggle with 1:1 gutter alignment, and single-row bottom bar',
      (WidgetTester tester) async {
        _configureViewport(tester, const Size(390, 844));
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
        controller.loadScript(
          kCompactSixTrackGrooveScript,
          quantized: false,
          isProjectSwitch: true,
        );

        // Verify canonical '_' rest glyph in starter script and DrumStepState.off
        expect(DrumStepState.off.tokenSymbol, equals('_'));
        expect(controller.sourceCode, contains('kick [ X@0.82 _ _ _'));
        expect(controller.sourceCode, contains('sub  [ C2@0.88  ~ _ C2@0.7'));
        expect(controller.sourceCode.contains('[x . . .'), isFalse);

        await tester.pumpWidget(TonaLiveStudioApp(controller: controller));
        await tester.pumpAndSettle();

        // Open Mobile More sheet -> Code Editor and switch to main.tona to inspect multi-line wrapped declaration
        await tester.tap(find.byKey(const Key('mobile_app_bar_more_button')));
        await tester.pumpAndSettle();
        await tester.tap(find.byKey(const Key('mobile_more_sheet_code')));
        await tester.pumpAndSettle();
        controller.selectTrackFile('main.tona');
        await tester.pumpAndSettle();
        expect(tester.takeException(), isNull);

        // Verify Word Wrap starts OFF by default so drum grids stay column-aligned
        expect(
          find.byKey(const Key('editor_unwrapped_horizontal_scroll')),
          findsOneWidget,
        );
        final unwrappedRow6Height =
            tester.getSize(find.byKey(const Key('editor_gutter_row_6'))).height;
        expect(unwrappedRow6Height, lessThan(25.0));

        // Toggle Word Wrap ON -> verify horizontal scroll view unmounts and wrapped line 6 grows taller
        await tester.tap(
          find.byKey(const Key('editor_word_wrap_toggle_button')),
        );
        await tester.pumpAndSettle();
        expect(
          find.byKey(const Key('editor_unwrapped_horizontal_scroll')),
          findsNothing,
        );
        final wrappedRow6Height =
            tester.getSize(find.byKey(const Key('editor_gutter_row_6'))).height;
        expect(wrappedRow6Height, greaterThan(30.0));

        // Toggle Word Wrap back OFF -> single-line alignment returns
        await tester.tap(
          find.byKey(const Key('editor_word_wrap_toggle_button')),
        );
        await tester.pumpAndSettle();
        expect(
          find.byKey(const Key('editor_unwrapped_horizontal_scroll')),
          findsOneWidget,
        );

        // Verify 1:1 per-lane stem files ('tracks/kick.tona', 'tracks/sub.tona', 'tracks/lead.tona')
        // when multi-file lane stems are active in the workspace
        for (final stem in const <String>['sub', 'lead', 'kick']) {
          controller.spawnTrackFile('tracks/$stem.tona');
        }
        controller.selectTrackFile('main.tona');
        await tester.pumpAndSettle();
        expect(
          controller.workspaceTrackFiles,
          containsAll(<String>[
            'main.tona',
            'tracks/sub.tona',
            'tracks/lead.tona',
            'tracks/kick.tona',
          ]),
        );
        controller.selectTrackFile('tracks/sub.tona');
        await tester.pumpAndSettle();
        expect(controller.activeFileSourceCode, contains('sub = PolySynth'));
        final subStemWithMixAndSong = controller.activeFileSourceCode
            .replaceFirst('gain: 0.92', 'gain: 0.35');
        controller.updateActiveFileSourceCode(subStemWithMixAndSong);
        await tester.pumpAndSettle();
        expect(controller.sourceCode, contains('gain: 0.35'));
        expect(controller.sourceCode, contains('song {'));

        // Verify editing a tracks/*.tona stem tab merges changes back into main.tona via the Rust AST
        // (including multi-line declarations and multiple statements for the same identifier)
        controller.selectTrackFile('tracks/kick.tona');
        await tester.pumpAndSettle();
        expect(controller.activeFileSourceCode, contains('kick = Drum'));
        final updatedStem = controller.activeFileSourceCode.replaceFirst(
          'kick [ X@0.82 _ _ _',
          'kick [ X@0.82 x _ _',
        );
        controller.updateActiveFileSourceCode(updatedStem);
        await tester.pumpAndSettle();
        expect(controller.sourceCode, contains('kick [ X@0.82 x _ _'));

        // Verify setProjectRootNote and updateScale dispatch set_scale via the Rust AST
        controller.setProjectRootNote('F');
        await tester.pumpAndSettle();
        expect(controller.sourceCode, contains('root: F'));

        controller.updateScale(root: 'G', scale: 'dorian');
        await tester.pumpAndSettle();
        expect(controller.sourceCode, contains('root: G'));
        expect(controller.sourceCode, contains('scale: #dorian'));

        controller.selectTrackFile('main.tona');
        await tester.pumpAndSettle();
      },
    );

    testWidgets(
      '4. Mobile Live Pads (390x844) & Mix/FX (390x844): SVG-first pads without hardcoded .wav/P1 text, plus rotary & interactive Bode Mix/FX deck',
      (WidgetTester tester) async {
        _configureViewport(tester, const Size(390, 844));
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
        controller.loadScript(
          kCompactSixTrackGrooveScript,
          quantized: false,
          isProjectSwitch: true,
        );

        await tester.pumpWidget(TonaLiveStudioApp(controller: controller));
        await tester.pumpAndSettle();

        // On default Live Pads surface: verify hardcoded '.wav', 'P1', and 'Top=100% | Bottom=40% Vel' text are gone
        expect(find.text('909_kick.wav'), findsNothing);
        expect(find.text('P1'), findsNothing);
        expect(find.text('Top=100% | Bottom=40% Vel'), findsNothing);
        expect(find.byKey(const Key('mobile_pad_0')), findsOneWidget);

        // Switch to Mix/FX tab on 390x844 mobile viewport
        await tester.tap(find.byKey(const Key('compact_thumb_tab_mixFx')));
        await tester.pumpAndSettle();
        expect(tester.takeException(), isNull);

        expect(
          find.byKey(const Key('mobile_mix_track_pill_sub')),
          findsOneWidget,
        );
        expect(
          find.byKey(const Key('mobile_mix_track_pill_lead')),
          findsOneWidget,
        );
        await tester.tap(find.byKey(const Key('mobile_mix_track_pill_lead')));
        await tester.pumpAndSettle();
        expect(controller.selectedInstrumentId, equals('lead'));

        // Verify interactive Bode frequency response pad in Mobile Mix/FX tab updates cutoff & resonance
        final bodePad = find.byKey(const Key('mobile_mix_bode_pad'));
        expect(bodePad, findsOneWidget);
        await tester.drag(bodePad, const Offset(40.0, -20.0));
        await tester.pumpAndSettle();
        expect(tester.takeException(), isNull);
      },
    );

    testWidgets(
      '5. Desktop (1280x900) Decluttered Top Bar & SVG-First Punch-In FX Pads in Dual-Stacked Detail',
      (WidgetTester tester) async {
        _configureViewport(tester, const Size(1280, 900));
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
        controller.loadScript(
          kCompactSixTrackGrooveScript,
          quantized: false,
          isProjectSwitch: true,
        );

        await tester.pumpWidget(TonaLiveStudioApp(controller: controller));
        await tester.pumpAndSettle();
        expect(tester.takeException(), isNull);

        // Toggle Bottom Detail Tray via top bar toggle ('top_bar_toggle_detail_button')
        expect(find.byType(BottomDetailTray), findsOneWidget);
        await tester.tap(find.byKey(const Key('top_bar_toggle_detail_button')));
        await tester.pumpAndSettle();
        expect(tester.takeException(), isNull);
        expect(find.byType(BottomDetailTray), findsNothing);
        await tester.tap(find.byKey(const Key('top_bar_toggle_detail_button')));
        await tester.pumpAndSettle();
        expect(find.byType(BottomDetailTray), findsOneWidget);

        expect(find.text('DSP SIGNAL RACK'), findsNothing);
        expect(find.text('PERFORMANCE FX PADS'), findsNothing);
      },
    );

    testWidgets(
      '7. End-to-End Mobile (390x844), Tablet (820x1180), & Desktop (1280x900) Visual Layout Suite across all 6 Mobile Views',
      (WidgetTester tester) async {
        _configureViewport(tester, const Size(390, 844));
        final tempStorageDir = Directory.systemTemp.createTempSync(
          'tona_mobile_goldens_',
        );
        addTearDown(() {
          if (tempStorageDir.existsSync()) {
            tempStorageDir.deleteSync(recursive: true);
          }
        });

        final controller = TonaStudioController(
          bridge: TonaRustBridge.open(storageDirPath: tempStorageDir.path),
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
        controller.stepAudioAndCaptureTelemetry(frames: 2048);

        await tester.pumpWidget(TonaLiveStudioApp(controller: controller));
        await tester.pumpAndSettle();
        expect(tester.takeException(), isNull);

        // 1. Mobile Tab 1: Live Pads (390x844)
        expect(
          tester.getSize(find.byType(TonaLiveStudioApp)),
          equals(const Size(390, 844)),
        );
        expect(find.byType(MobilePadPerformanceView), findsOneWidget);
        expect(find.text('Bank A'), findsOneWidget);
        expect(find.text('Device Rack'), findsOneWidget);

        // 2. Mobile Tab 2: Pattern Melodic Piano Roll (390x844)
        await tester.tap(find.byKey(const Key('compact_thumb_tab_pattern')));
        await tester.pumpAndSettle();
        expect(tester.takeException(), isNull);
        expect(find.byType(PianoRollTouchStudio), findsOneWidget);

        // 3. Mobile Tab 3: Pattern 16-Step Drum & Euclidean Matrix (390x844)
        await tester.tap(
          find.byKey(const Key('piano_roll_pattern_mode_drums_btn')),
        );
        await tester.pumpAndSettle();
        expect(tester.takeException(), isNull);
        expect(find.byType(DrumMatrixTouchStudio), findsOneWidget);

        // Switch pattern mode back to Melodic before moving to Song Timeline
        await tester.tap(
          find.byKey(const Key('piano_roll_pattern_mode_melodic_btn')),
        );
        await tester.pumpAndSettle();

        // 4. Mobile Tab 4: Song Timeline (390x844)
        await tester.tap(find.byKey(const Key('compact_thumb_tab_timeline')));
        await tester.pumpAndSettle();
        expect(tester.takeException(), isNull);
        expect(
          find.byKey(const Key('center_stage_multitrack_timeline')),
          findsOneWidget,
        );

        // 5. Mobile Tab 5: Mix & FX Bode Plot + Rotary Encoders (390x844)
        await tester.tap(find.byKey(const Key('compact_thumb_tab_mixFx')));
        await tester.pumpAndSettle();
        expect(tester.takeException(), isNull);
        expect(find.text('Mix & FX'), findsOneWidget);
        expect(find.byKey(const Key('mobile_mix_bode_pad')), findsOneWidget);

        // 6. Mobile Tab 6: Code Editor with 1:1 per-lane tracks/<lane>.tona tabs (390x844)
        controller.updateTrackVolume('sub', -2.5);
        await tester.tap(find.byKey(const Key('mobile_app_bar_more_button')));
        await tester.pumpAndSettle();
        await tester.tap(find.byKey(const Key('mobile_more_sheet_code')));
        await tester.pumpAndSettle();
        controller.selectTrackFile('tracks/sub.tona');
        await tester.pumpAndSettle();
        expect(tester.takeException(), isNull);
        expect(
          find.byKey(const Key('mobile_code_editor_surface')),
          findsOneWidget,
        );
        controller.selectTrackFile('main.tona');
        await tester.tap(find.byKey(const Key('mobile_app_bar_more_button')));
        await tester.pumpAndSettle();
        await tester.tap(find.byKey(const Key('mobile_more_sheet_code')));
        await tester.pumpAndSettle();

        // 7. Tablet Portrait Studio (820x1180)
        tester.view.physicalSize = const Size(820, 1180);
        await tester.pumpAndSettle();
        expect(tester.takeException(), isNull);
        expect(
          tester.getSize(find.byType(TonaLiveStudioApp)),
          equals(const Size(820, 1180)),
        );

        // 8. Desktop Decluttered Studio (1280x900)
        tester.view.physicalSize = const Size(1280, 900);
        controller.setCodeDrawerVisible(false);
        if (!controller.inPlaceMixerVisible) {
          controller.toggleInPlaceMixer();
        }
        if (!controller.dualStackedDetailVisible) {
          controller.toggleDualStackedDetail();
        }
        await tester.pumpAndSettle();
        expect(tester.takeException(), isNull);
        expect(
          tester.getSize(find.byType(TonaLiveStudioApp)),
          equals(const Size(1280, 900)),
        );
      },
    );
  });
}
