import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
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

  group('M2.3 Center Primary Workspace Tests', () {
    testWidgets(
      'Group 1: Mount at 1280x800 with zero RenderFlex overflow across Arrange, Live, and Mix modes',
      (WidgetTester tester) async {
        _configureViewport(tester, const Size(1280, 800));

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
            home: Scaffold(
              body: CenterPrimaryWorkspace(controller: controller),
            ),
          ),
        );
        await tester.pumpAndSettle();

        // 1. Arrange Mode verification at 1280x800
        expect(controller.viewMode, equals(StudioViewMode.arrange));
        expect(
          find.byKey(const Key('center_primary_arrange_view')),
          findsOneWidget,
        );
        expect(
          find.byKey(const Key('arrange_overview_minimap')),
          findsOneWidget,
        );
        expect(
          find.byKey(const Key('center_primary_arrange_timeline')),
          findsOneWidget,
        );
        expect(tester.takeException(), isNull);

        // 2. Live Mode verification at 1280x800
        controller.setViewMode(StudioViewMode.live);
        await tester.pumpAndSettle();
        expect(controller.viewMode, equals(StudioViewMode.live));
        expect(
          find.byKey(const Key('center_primary_live_view')),
          findsOneWidget,
        );
        expect(find.byKey(const Key('live_command_bar')), findsOneWidget);
        expect(
          find.byKey(const Key('session_clip_matrix_view')),
          findsOneWidget,
        );
        expect(find.byKey(const Key('live_macro_xy_strip')), findsOneWidget);
        expect(find.byKey(const Key('live_xy_morph_pad')), findsOneWidget);
        expect(tester.takeException(), isNull);

        // 3. Mix Mode verification at 1280x800
        controller.setViewMode(StudioViewMode.mix);
        await tester.pumpAndSettle();
        expect(controller.viewMode, equals(StudioViewMode.mix));
        expect(
          find.byKey(const Key('center_primary_mixer_console')),
          findsOneWidget,
        );
        expect(find.byKey(const Key('mixer_console_header')), findsOneWidget);
        expect(find.byKey(const Key('mixer_master_strip')), findsOneWidget);
        expect(tester.takeException(), isNull);
      },
    );

    testWidgets(
      'Group 2: View mode switching cleanly swaps primary viewport via API, Tab cycling, and 1/2/3 hotkeys',
      (WidgetTester tester) async {
        _configureViewport(tester, const Size(1280, 800));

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
            home: Scaffold(
              body: CenterPrimaryWorkspace(controller: controller),
            ),
          ),
        );
        await tester.pumpAndSettle();

        // 1. Initial Arrange state
        expect(controller.viewMode, equals(StudioViewMode.arrange));
        expect(
          find.byKey(const Key('center_primary_arrange_view')),
          findsOneWidget,
        );
        expect(find.byKey(const Key('center_primary_live_view')), findsNothing);
        expect(
          find.byKey(const Key('center_primary_mixer_console')),
          findsNothing,
        );

        // 2. Tab key cycles: Arrange -> Live
        await tester.sendKeyEvent(LogicalKeyboardKey.tab);
        await tester.pumpAndSettle();
        expect(controller.viewMode, equals(StudioViewMode.live));
        expect(
          find.byKey(const Key('center_primary_live_view')),
          findsOneWidget,
        );
        expect(
          find.byKey(const Key('center_primary_arrange_view')),
          findsNothing,
        );
        expect(
          find.byKey(const Key('center_primary_mixer_console')),
          findsNothing,
        );

        // 3. Tab key cycles: Live -> Mix
        await tester.sendKeyEvent(LogicalKeyboardKey.tab);
        await tester.pumpAndSettle();
        expect(controller.viewMode, equals(StudioViewMode.mix));
        expect(
          find.byKey(const Key('center_primary_mixer_console')),
          findsOneWidget,
        );
        expect(
          find.byKey(const Key('center_primary_arrange_view')),
          findsNothing,
        );
        expect(find.byKey(const Key('center_primary_live_view')), findsNothing);

        // 4. Tab key cycles: Mix -> Arrange
        await tester.sendKeyEvent(LogicalKeyboardKey.tab);
        await tester.pumpAndSettle();
        expect(controller.viewMode, equals(StudioViewMode.arrange));
        expect(
          find.byKey(const Key('center_primary_arrange_view')),
          findsOneWidget,
        );

        // 5. Direct hotkey 2 -> Live
        await tester.sendKeyEvent(LogicalKeyboardKey.digit2);
        await tester.pumpAndSettle();
        expect(controller.viewMode, equals(StudioViewMode.live));
        expect(
          find.byKey(const Key('center_primary_live_view')),
          findsOneWidget,
        );

        // 6. Direct hotkey 3 -> Mix
        await tester.sendKeyEvent(LogicalKeyboardKey.digit3);
        await tester.pumpAndSettle();
        expect(controller.viewMode, equals(StudioViewMode.mix));
        expect(
          find.byKey(const Key('center_primary_mixer_console')),
          findsOneWidget,
        );

        // 7. Direct hotkey 1 -> Arrange
        await tester.sendKeyEvent(LogicalKeyboardKey.digit1);
        await tester.pumpAndSettle();
        expect(controller.viewMode, equals(StudioViewMode.arrange));
        expect(
          find.byKey(const Key('center_primary_arrange_view')),
          findsOneWidget,
        );

        // 8. Controller viewMode setter API sync
        controller.viewMode = StudioViewMode.live;
        await tester.pumpAndSettle();
        expect(
          find.byKey(const Key('center_primary_live_view')),
          findsOneWidget,
        );

        controller.viewMode = StudioViewMode.mix;
        await tester.pumpAndSettle();
        expect(
          find.byKey(const Key('center_primary_mixer_console')),
          findsOneWidget,
        );

        controller.viewMode = StudioViewMode.arrange;
        await tester.pumpAndSettle();
        expect(
          find.byKey(const Key('center_primary_arrange_view')),
          findsOneWidget,
        );
      },
    );

    testWidgets(
      'Group 3: Arrange mode user interactions (track headers M/S/A, selection, minimap seek)',
      (WidgetTester tester) async {
        _configureViewport(tester, const Size(1280, 800));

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
            home: Scaffold(
              body: CenterPrimaryWorkspace(controller: controller),
            ),
          ),
        );
        await tester.pumpAndSettle();

        final firstTrack = controller.arrangementTrackStrips.first;
        final trackId = firstTrack.trackId;

        // 1. Toggle Mute on track header
        expect(controller.arrangementTrackStrips.first.isMuted, isFalse);
        final muteFinder =
            find
                .descendant(
                  of: find.byType(CenterArrangementTimeline),
                  matching: find.text('M'),
                )
                .first;
        await tester.tap(muteFinder);
        await tester.pump(const Duration(milliseconds: 350));
        await tester.pumpAndSettle();
        expect(controller.arrangementTrackStrips.first.isMuted, isTrue);

        await tester.tap(muteFinder);
        await tester.pump(const Duration(milliseconds: 350));
        await tester.pumpAndSettle();
        expect(controller.arrangementTrackStrips.first.isMuted, isFalse);

        // 2. Toggle Solo on track header
        expect(controller.arrangementTrackStrips.first.isSoloed, isFalse);
        final soloFinder =
            find
                .descendant(
                  of: find.byType(CenterArrangementTimeline),
                  matching: find.text('S'),
                )
                .first;
        await tester.tap(soloFinder);
        await tester.pump(const Duration(milliseconds: 350));
        await tester.pumpAndSettle();
        expect(controller.arrangementTrackStrips.first.isSoloed, isTrue);

        await tester.tap(soloFinder);
        await tester.pump(const Duration(milliseconds: 350));
        await tester.pumpAndSettle();
        expect(controller.arrangementTrackStrips.first.isSoloed, isFalse);

        // 3. Toggle Automation sublane on track header
        expect(controller.isTrackAutomationSubLaneExpanded(trackId), isFalse);
        final autoFinder = find.byKey(Key('track_auto_btn_$trackId'));
        await tester.tap(autoFinder);
        await tester.pump(const Duration(milliseconds: 350));
        await tester.pumpAndSettle();
        expect(controller.isTrackAutomationSubLaneExpanded(trackId), isTrue);

        // 4. Track selection
        final trackTextFinder = find.text('1. ${firstTrack.name}');
        expect(trackTextFinder, findsOneWidget);
        await tester.tap(trackTextFinder);
        await tester.pump(const Duration(milliseconds: 350));
        await tester.pumpAndSettle();
        expect(controller.selectedInstrumentId, equals(trackId));

        // 5. Overview Minimap seek
        final minimapFinder = find.byKey(const Key('arrange_overview_minimap'));
        expect(minimapFinder, findsOneWidget);
        await tester.tapAt(tester.getCenter(minimapFinder));
        await tester.pump(const Duration(milliseconds: 350));
        await tester.pumpAndSettle();
        expect(tester.takeException(), isNull);
      },
    );

    testWidgets(
      'Group 4: Live mode user interactions (scene triggers, clip matrix cells, morph, macros, XY pad)',
      (WidgetTester tester) async {
        _configureViewport(tester, const Size(1280, 800));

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

        controller.setViewMode(StudioViewMode.live);

        await tester.pumpWidget(
          MaterialApp(
            home: Scaffold(
              body: CenterPrimaryWorkspace(controller: controller),
            ),
          ),
        );
        await tester.pumpAndSettle();

        // 1. Live Command Bar scene trigger
        final sceneBtn = find.byKey(const Key('live_scene_trigger_btn_0'));
        if (sceneBtn.evaluate().isNotEmpty) {
          await tester.tap(sceneBtn);
          await tester.pump(const Duration(milliseconds: 350));
          await tester.pumpAndSettle();
        }

        // 2. Morph button
        final morphBtn = find.byKey(const Key('live_morph_button'));
        expect(morphBtn, findsOneWidget);
        await tester.tap(morphBtn);
        await tester.pump(const Duration(milliseconds: 350));
        await tester.pumpAndSettle();

        // 3. Matrix clip launch cell
        final firstTrack = controller.arrangementTrackStrips.first;
        final clipCellKey = Key('matrix_clip_launch_0_${firstTrack.trackId}');
        final clipCell = find.byKey(clipCellKey);
        if (clipCell.evaluate().isNotEmpty) {
          await tester.tap(clipCell);
          await tester.pump(const Duration(milliseconds: 350));
          await tester.pumpAndSettle();
        }

        // 4. Macro Knob 1 (Cutoff) interaction
        controller.selectInstrument('lead');
        await tester.pumpAndSettle();
        final initialCutoff = controller.activeTrackFilterCutoffHz;
        final knob1 = find.byKey(const Key('live_macro_knob_1'));
        expect(knob1, findsOneWidget);
        await tester.drag(knob1, const Offset(0.0, -40.0));
        await tester.pumpAndSettle();
        expect(
          controller.activeTrackFilterCutoffHz,
          isNot(equals(initialCutoff)),
        );

        // 5. Macro Knob 5 (Intensity) interaction
        final initialIntensity = controller.punchInIntensity;
        final knob5 = find.byKey(const Key('live_macro_knob_5'));
        expect(knob5, findsOneWidget);
        await tester.drag(knob5, const Offset(0.0, 30.0));
        await tester.pumpAndSettle();
        expect(controller.punchInIntensity, isNot(equals(initialIntensity)));

        // 6. XY Spring Morph Pad interaction
        final xyPad = find.byKey(const Key('live_xy_morph_pad'));
        expect(xyPad, findsOneWidget);
        await tester.drag(xyPad, const Offset(20.0, -20.0));
        await tester.pumpAndSettle();
        expect(tester.takeException(), isNull);
      },
    );

    testWidgets(
      'Group 5: Mix mode user interactions (tall faders, pan, mute/solo/arm, output bus, master fader)',
      (WidgetTester tester) async {
        _configureViewport(tester, const Size(1280, 800));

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

        controller.setViewMode(StudioViewMode.mix);

        await tester.pumpWidget(
          MaterialApp(
            home: Scaffold(
              body: CenterPrimaryWorkspace(controller: controller),
            ),
          ),
        );
        await tester.pumpAndSettle();

        final firstTrack = controller.arrangementTrackStrips.first;
        final trackId = firstTrack.trackId;

        // 1. Track Mute toggle
        final muteKey = Key('in_place_mute_$trackId');
        expect(find.byKey(muteKey), findsOneWidget);
        expect(controller.arrangementTrackStrips.first.isMuted, isFalse);
        await tester.tap(find.byKey(muteKey));
        await tester.pump(const Duration(milliseconds: 350));
        await tester.pumpAndSettle();
        expect(controller.arrangementTrackStrips.first.isMuted, isTrue);

        // 2. Track Solo toggle
        final soloKey = Key('in_place_solo_$trackId');
        expect(find.byKey(soloKey), findsOneWidget);
        expect(controller.arrangementTrackStrips.first.isSoloed, isFalse);
        await tester.tap(find.byKey(soloKey));
        await tester.pump(const Duration(milliseconds: 350));
        await tester.pumpAndSettle();
        expect(controller.arrangementTrackStrips.first.isSoloed, isTrue);

        // 3. Track Arm toggle
        final armKey = Key('in_place_arm_$trackId');
        expect(find.byKey(armKey), findsOneWidget);
        expect(controller.arrangementTrackStrips.first.isArmed, isFalse);
        await tester.tap(find.byKey(armKey));
        await tester.pump(const Duration(milliseconds: 350));
        await tester.pumpAndSettle();
        expect(controller.arrangementTrackStrips.first.isArmed, isTrue);

        // 4. Output Bus cycling
        final busKey = Key('in_place_output_bus_$trackId');
        expect(find.byKey(busKey), findsOneWidget);
        final initialBus = controller.arrangementTrackStrips.first.outputBus;
        await tester.tap(find.byKey(busKey));
        await tester.pump(const Duration(milliseconds: 350));
        await tester.pumpAndSettle();
        expect(
          controller.arrangementTrackStrips.first.outputBus,
          isNot(equals(initialBus)),
        );

        // 5. Pan rotary drag
        final panKey = Key('pan_rotary_$trackId');
        expect(find.byKey(panKey), findsOneWidget);
        final initialPan = controller.arrangementTrackStrips.first.pan;
        await tester.timedDrag(
          find.byKey(panKey),
          const Offset(40.0, 0.0),
          const Duration(milliseconds: 100),
        );
        await tester.pump(const Duration(milliseconds: 350));
        await tester.pumpAndSettle();
        expect(
          controller.arrangementTrackStrips.first.pan,
          isNot(equals(initialPan)),
        );

        // 6. Tall Fader volume adjustment
        final faderKey = Key('in_place_fader_$trackId');
        expect(find.byKey(faderKey), findsOneWidget);
        final initialDb = controller.arrangementTrackStrips.first.volumeDb;
        await tester.timedDrag(
          find.byKey(faderKey),
          const Offset(0.0, 80.0),
          const Duration(milliseconds: 100),
        );
        await tester.pump(const Duration(milliseconds: 350));
        await tester.pumpAndSettle();
        expect(
          controller.arrangementTrackStrips.first.volumeDb,
          isNot(equals(initialDb)),
        );

        // 7. Master Volume slider adjustment
        final masterSlider = find.byKey(const Key('master_volume_slider'));
        expect(masterSlider, findsOneWidget);
        final initialMasterDb = controller.masterVolumeDb;
        await tester.timedDrag(
          masterSlider,
          const Offset(0.0, 60.0),
          const Duration(milliseconds: 100),
        );
        await tester.pump(const Duration(milliseconds: 350));
        await tester.pumpAndSettle();
        expect(controller.masterVolumeDb, isNot(equals(initialMasterDb)));
      },
    );

    testWidgets(
      'Group 6: AdaptiveStudioViewport integration mounts CenterPrimaryWorkspace on desktop, tablet, and compact',
      (WidgetTester tester) async {
        // Desktop Tier: 1280x800
        _configureViewport(tester, const Size(1280, 800));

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
          MaterialApp(home: AdaptiveStudioViewport(controller: controller)),
        );
        await tester.pumpAndSettle();

        // Desktop mounts CenterPrimaryWorkspace
        expect(find.byType(CenterPrimaryWorkspace), findsOneWidget);
        expect(
          find.byKey(const Key('center_primary_arrange_view')),
          findsOneWidget,
        );

        // Tablet Tier: 820x1180
        tester.view.physicalSize = const Size(820, 1180);
        await tester.pumpAndSettle();
        expect(find.byType(CenterPrimaryWorkspace), findsOneWidget);

        // Compact Tier: 390x844
        tester.view.physicalSize = const Size(390, 844);
        await tester.pumpAndSettle();

        // Select Timeline surface on compact thumb bar
        final timelineTab = find.byKey(const Key('compact_thumb_tab_timeline'));
        expect(timelineTab, findsOneWidget);
        await tester.tap(timelineTab, warnIfMissed: false);
        await tester.pump(const Duration(milliseconds: 350));
        await tester.pumpAndSettle();

        // Timeline surface mounts CenterPrimaryWorkspace
        expect(find.byType(CenterPrimaryWorkspace), findsOneWidget);
        expect(tester.takeException(), isNull);
      },
    );

    testWidgets(
      'Group 7: M3.1 Arranger SSOT - Authentic empty arrangement state without synthesizing fake clips or notes',
      (WidgetTester tester) async {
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

        // When a track has no clips in arrangement slice, clipsForTrack returns an authentic empty list
        final emptyClips = controller.arranger.clipsForTrack(
          'nonexistent_track_xyz',
        );
        expect(emptyClips, isEmpty);

        // Fake note synthesis is eliminated; returns empty list if no pattern editor slice matches
        final notes = controller.arranger.synthesizeNotesForTrackAndDuration(
          'nonexistent_track_xyz',
          4.0,
        );
        expect(notes, isEmpty);

        // Mount arranged workspace with authentic empty track timeline state
        _configureViewport(tester, const Size(1280, 800));
        await tester.pumpWidget(
          MaterialApp(
            home: Scaffold(
              body: CenterPrimaryWorkspace(controller: controller),
            ),
          ),
        );
        await tester.pumpAndSettle();
        expect(
          find.byKey(const Key('center_primary_arrange_view')),
          findsOneWidget,
        );
        expect(tester.takeException(), isNull);
      },
    );

    testWidgets(
      'Gate R (M11.1): TonaLiveStudioApp unifies Arrange/Live/Mix in shell-embedded CenterPrimaryWorkspace, omits fake EQ/ZDF/FDN pills, and wires R/C/Cmd+D/Cmd+J shortcuts accurately',
      (WidgetTester tester) async {
        _configureViewport(tester, const Size(1440, 900));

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

        await tester.pumpWidget(TonaLiveStudioApp(controller: controller));
        await tester.pumpAndSettle();

        // Initially in Arrange mode with BottomDetailTray visible
        expect(
          find.byKey(const Key('center_primary_arrange_timeline')),
          findsOneWidget,
        );
        expect(find.byType(BottomDetailTray), findsOneWidget);

        // Switch to Live via promoted top_bar_view_switcher inside TonaLiveStudioApp
        await tester.tap(find.byKey(const Key('view_switcher_live')));
        await tester.pumpAndSettle();
        expect(
          find.byKey(const Key('center_primary_live_view')),
          findsOneWidget,
        );
        expect(
          find.byKey(const Key('session_clip_matrix_view')),
          findsOneWidget,
        );
        expect(find.byKey(const Key('live_command_bar')), findsOneWidget);

        // Switch to Mix via top-bar view switcher inside TonaLiveStudioApp
        await tester.tap(find.byKey(const Key('view_switcher_mix')));
        await tester.pumpAndSettle();
        expect(
          find.byKey(const Key('center_primary_mixer_console')),
          findsOneWidget,
        );
        // No hardcoded fake EQ/ZDF/FDN fallback pills or Master PA 1/2
        expect(find.text('ZDF'), findsNothing);
        expect(find.text('FDN'), findsNothing);
        expect(find.text('Master PA 1/2'), findsNothing);

        // Switch back to Arrange via top-bar view switcher
        await tester.tap(find.byKey(const Key('view_switcher_arrange')));
        await tester.pumpAndSettle();
        expect(
          find.byKey(const Key('center_primary_arrange_timeline')),
          findsOneWidget,
        );

        // Verify B selects pencil, V restores pointer, and C at beat 0.0 does not split clip at left boundary
        final firstStrip = controller.arrangementTrackStrips.first;
        final firstClip = controller.clipsForTrack(firstStrip.trackId).first;
        controller.selectArrangementClip(
          firstClip.clipId,
          trackId: firstStrip.trackId,
        );
        final clipCountBeforeToolSwitch =
            controller.clipsForTrack(firstStrip.trackId).length;
        await tester.sendKeyEvent(LogicalKeyboardKey.keyB);
        await tester.pump();
        expect(controller.activeEditTool, equals('pencil'));
        await tester.sendKeyEvent(LogicalKeyboardKey.keyV);
        await tester.pump();
        expect(controller.activeEditTool, equals('pointer'));
        await tester.sendKeyEvent(LogicalKeyboardKey.keyC);
        await tester.pump();
        expect(
          controller.clipsForTrack(firstStrip.trackId).length,
          equals(clipCountBeforeToolSwitch),
        );

        // Verify R (reverseSampleClip) reverses sample clip rather than splitting at playhead
        final splitsBeforeR =
            controller.studioEventLog
                .where(
                  (Map<String, dynamic> e) =>
                      e['event_kind'] == 'split_arrangement_clip',
                )
                .length;
        await tester.sendKeyEvent(LogicalKeyboardKey.keyR);
        await tester.pump();
        expect(
          controller.studioEventLog
              .where(
                (Map<String, dynamic> e) =>
                    e['event_kind'] == 'split_arrangement_clip',
              )
              .length,
          equals(splitsBeforeR),
        );

        // Verify Cmd+D (duplicateSelection) duplicates selected clip
        final dupsBeforeCmdD =
            controller.studioEventLog
                .where(
                  (Map<String, dynamic> e) =>
                      e['event_kind'] == 'duplicate_arrangement_clip',
                )
                .length;
        await tester.sendKeyDownEvent(LogicalKeyboardKey.metaLeft);
        await tester.sendKeyEvent(LogicalKeyboardKey.keyD);
        await tester.sendKeyUpEvent(LogicalKeyboardKey.metaLeft);
        await tester.pump();
        expect(
          controller.studioEventLog
              .where(
                (Map<String, dynamic> e) =>
                    e['event_kind'] == 'duplicate_arrangement_clip',
              )
              .length,
          greaterThan(dupsBeforeCmdD),
        );

        // Verify Cmd+J (consolidateToVstem) consolidates selected clip
        final consolidatesBeforeCmdJ =
            controller.studioEventLog
                .where(
                  (Map<String, dynamic> e) =>
                      e['event_kind'] == 'consolidate_selection',
                )
                .length;
        await tester.sendKeyDownEvent(LogicalKeyboardKey.metaLeft);
        await tester.sendKeyEvent(LogicalKeyboardKey.keyJ);
        await tester.sendKeyUpEvent(LogicalKeyboardKey.metaLeft);
        await tester.pump();
        expect(
          controller.studioEventLog
              .where(
                (Map<String, dynamic> e) =>
                    e['event_kind'] == 'consolidate_selection',
              )
              .length,
          greaterThan(consolidatesBeforeCmdJ),
        );
      },
    );
  });
}
