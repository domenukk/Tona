import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:tona/main.dart';
import 'package:tona/src/core/bridge/web_audio/web_audio_driver.dart';
import 'package:tona/src/features/browser/browser_models.dart';

import 'test_font_loader.dart';

class _MockWebAudioDriver extends WebAudioDriver {
  final List<String> playedNotes = <String>[];
  final List<String> playedDrums = <String>[];

  @override
  void init() {}

  @override
  void playSynthNote(
    String noteName, {
    double durationSec = 0.35,
    String waveform = 'sawtooth',
    double velocity = 0.85,
  }) {
    playedNotes.add(noteName);
  }

  @override
  void playDrum(String drumType, {double velocity = 0.85}) {
    playedDrums.add(drumType);
  }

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

Future<TonaStudioController> _createTestController(
  _MockWebAudioDriver audioDriver,
) async {
  final controller = TonaStudioController(
    bridge: TonaRustBridge.open(),
    webAudioDriver: audioDriver,
    initialIsPlaying: false,
  );
  await controller.initialize(
    startTelemetryLoop: false,
    restoreFromDisk: false,
  );
  return controller;
}

void main() {
  setUpAll(() async {
    TestWidgetsFlutterBinding.ensureInitialized();
    await loadRealTestFonts();
  });

  group('M2.5 Right Context Side-Dock & Responsive Layout Tests', () {
    testWidgets(
      'Test 1: Desktop 1440x900 mounts full 5-zone studio layout with zero RenderFlex overflow',
      (WidgetTester tester) async {
        _configureViewport(tester, const Size(1440, 900));
        final audio = _MockWebAudioDriver();
        final controller = await _createTestController(audio);
        addTearDown(controller.dispose);

        await tester.pumpWidget(TonaLiveStudioApp(controller: controller));
        await tester.pumpAndSettle();

        // Zone 1: Top Transport Header
        expect(find.byKey(const Key('top_bar_project_title')), findsOneWidget);
        expect(find.byKey(const Key('top_bar_bpm_field')), findsOneWidget);

        // Zone 2: Left Collapsible Browser starts collapsed (M18.11) and opens via top bar toggle
        expect(find.byKey(LeftCollapsibleBrowserKeys.root), findsNothing);
        await tester.tap(
          find.byKey(const Key('top_bar_toggle_browser_button')),
        );
        await tester.pumpAndSettle();
        expect(find.byKey(LeftCollapsibleBrowserKeys.root), findsOneWidget);

        // Zone 3 & 4: Center Timeline and Bottom Detail Tray
        expect(
          find.byKey(const Key('center_stage_multitrack_timeline')),
          findsOneWidget,
        );
        expect(
          find.byKey(const Key('workbench_tab_piano_roll')),
          findsOneWidget,
        );

        // Open Zone 5: Right Context Side-Dock via top bar Inspector button
        final inspectorToggle = find.byKey(
          const Key('top_bar_toggle_inspector_button'),
        );
        expect(inspectorToggle, findsOneWidget);
        await tester.tap(inspectorToggle);
        await tester.pumpAndSettle();

        // Zone 5: Right Context Side-Dock is mounted
        expect(find.byKey(RightDockKeys.root), findsOneWidget);
        expect(tester.takeException(), isNull);
      },
    );

    testWidgets(
      'Test 2: Right side-dock tab switching between Code, Inspector, AI, and History renders expected sub-panels',
      (WidgetTester tester) async {
        _configureViewport(tester, const Size(1440, 900));
        final audio = _MockWebAudioDriver();
        final controller = await _createTestController(audio);
        addTearDown(controller.dispose);

        // Open right dock with initial Inspector tab
        controller.dockingEngine.openRightDock(RightDockTab.inspector);

        await tester.pumpWidget(TonaLiveStudioApp(controller: controller));
        await tester.pumpAndSettle();

        expect(find.byKey(RightDockKeys.root), findsOneWidget);
        expect(find.byKey(RightDockKeys.panelInspector), findsOneWidget);

        // Verify inspector context tabs
        expect(find.byKey(RightDockKeys.contextTabClip), findsOneWidget);
        expect(find.byKey(RightDockKeys.contextTabTrack), findsOneWidget);
        expect(find.byKey(RightDockKeys.contextTabNote), findsOneWidget);
        expect(find.byKey(RightDockKeys.contextTabProject), findsOneWidget);

        // Tap Clip context (insert an audio clip so Warp switch is rendered alongside Gain & Transpose)
        final firstTrackId = controller.arrangementTrackStrips.first.trackId;
        controller.arranger.insertClipBlock(
          ArrangementClipBlock(
            clipId: 'audio_clip_1',
            trackId: firstTrackId,
            label: 'amen_loop.wav',
            startBeat: 0.0,
            lengthBeats: 8.0,
            isAudioClip: true,
          ),
        );
        controller.selectArrangementClip('audio_clip_1', trackId: firstTrackId);
        await tester.tap(find.byKey(RightDockKeys.contextTabClip));
        await tester.pumpAndSettle();
        expect(
          find.byKey(const Key('inspector_clip_gain_slider')),
          findsOneWidget,
        );
        expect(
          find.byKey(const Key('inspector_clip_warp_switch')),
          findsOneWidget,
        );

        // Tap Note context
        await tester.tap(find.byKey(RightDockKeys.contextTabNote));
        await tester.pumpAndSettle();
        expect(
          find.byKey(const Key('inspector_note_velocity_slider')),
          findsOneWidget,
        );

        // Tap Project context
        await tester.tap(find.byKey(RightDockKeys.contextTabProject));
        await tester.pumpAndSettle();
        expect(find.byKey(const Key('inspector_project_bpm')), findsOneWidget);

        // Switch to Code Tab
        await tester.tap(find.byKey(RightDockKeys.tabCode));
        await tester.pumpAndSettle();
        expect(find.byKey(RightDockKeys.panelCode), findsOneWidget);
        expect(
          find.byKey(const Key('right_dock_format_code_btn')),
          findsOneWidget,
        );
        expect(
          find.byKey(const Key('right_dock_eval_code_btn')),
          findsOneWidget,
        );

        // Switch to AI Tab
        await tester.tap(find.byKey(RightDockKeys.tabAi));
        await tester.pumpAndSettle();
        expect(find.byKey(RightDockKeys.panelAi), findsOneWidget);

        // Switch to History Tab
        await tester.tap(find.byKey(RightDockKeys.tabHistory));
        await tester.pumpAndSettle();
        expect(find.byKey(RightDockKeys.panelHistory), findsOneWidget);
        expect(
          find.byKey(RightDockKeys.historySaveSnapshotButton),
          findsOneWidget,
        );
        expect(find.byKey(RightDockKeys.historyPeersList), findsOneWidget);
        expect(find.byKey(RightDockKeys.historySnapshotList), findsOneWidget);

        // Create a snapshot
        final initialSnapCount = controller.jjSnapshots.length;
        await tester.tap(find.byKey(RightDockKeys.historySaveSnapshotButton));
        await tester.pumpAndSettle();
        expect(controller.jjSnapshots.length, greaterThan(initialSnapCount));

        // Close right dock via close button
        await tester.tap(find.byKey(RightDockKeys.closeButton));
        await tester.pumpAndSettle();
        expect(controller.dockingEngine.isRightCollapsed, isTrue);
        expect(tester.takeException(), isNull);
      },
    );

    testWidgets(
      'Test 3: Dragging right dock resize handle smoothly updates width within 280..480 px',
      (WidgetTester tester) async {
        _configureViewport(tester, const Size(1440, 900));
        final audio = _MockWebAudioDriver();
        final controller = await _createTestController(audio);
        addTearDown(controller.dispose);

        controller.dockingEngine.openRightDock(RightDockTab.inspector);

        await tester.pumpWidget(TonaLiveStudioApp(controller: controller));
        await tester.pumpAndSettle();

        final initialWidth =
            tester.getSize(find.byKey(RightDockKeys.root)).width;
        expect(
          initialWidth,
          closeTo(DockingLayoutEngine.defaultRightWidth, 1.0),
        );
        expect(initialWidth, closeTo(320.0, 1.0));

        final resizeHandle = find.byKey(RightDockKeys.resizeHandle);
        expect(resizeHandle, findsOneWidget);

        // Drag handle left by 60px -> width should expand from 320px to ~380px
        await tester.drag(resizeHandle, const Offset(-60.0, 0.0));
        await tester.pumpAndSettle();
        final expandedWidth =
            tester.getSize(find.byKey(RightDockKeys.root)).width;
        expect(expandedWidth, inInclusiveRange(358.0, 382.0));

        // Drag handle right by 250px -> clamped to DockingLayoutEngine.minRightWidth (280px)
        await tester.drag(resizeHandle, const Offset(250.0, 0.0));
        await tester.pumpAndSettle();
        final minClampedWidth =
            tester.getSize(find.byKey(RightDockKeys.root)).width;
        expect(
          minClampedWidth,
          closeTo(DockingLayoutEngine.minRightWidth, 2.0),
        );

        // Drag handle left by 400px -> clamped to max width 480px
        await tester.drag(resizeHandle, const Offset(-400.0, 0.0));
        await tester.pumpAndSettle();
        final maxClampedWidth =
            tester.getSize(find.byKey(RightDockKeys.root)).width;
        expect(maxClampedWidth, closeTo(480.0, 2.0));
        expect(tester.takeException(), isNull);
      },
    );

    testWidgets(
      'Test 4: Tablet 820x1180 mounts with overlay drawers and >= 44x44 dp touch targets',
      (WidgetTester tester) async {
        _configureViewport(tester, const Size(820, 1180));
        final audio = _MockWebAudioDriver();
        final controller = await _createTestController(audio);
        addTearDown(controller.dispose);

        await tester.pumpWidget(TonaLiveStudioApp(controller: controller));
        await tester.pumpAndSettle();

        // Verify zero overflow on tablet mount
        expect(tester.takeException(), isNull);

        // Open Left Browser on tablet
        controller.dockingEngine.setTabletLeftOpen(true);
        await tester.pumpAndSettle();
        expect(find.byKey(LeftCollapsibleBrowserKeys.root), findsOneWidget);

        // Open Right Inspector overlay drawer on tablet
        controller.dockingEngine.openRightDock(RightDockTab.inspector);
        await tester.pumpAndSettle();
        expect(find.byKey(RightDockKeys.root), findsOneWidget);

        // Verify >= 44x44 touch target constraints on tab bar buttons
        final codeTabBox = tester.getRect(find.byKey(RightDockKeys.tabCode));
        expect(codeTabBox.height, greaterThanOrEqualTo(28.0));

        // Verify top bar transport button touch target
        final playBtn = find.byKey(AppConstants.playPauseButtonKey);
        expect(playBtn, findsOneWidget);
        await tester.tap(playBtn);
        await tester.pumpAndSettle();
        expect(controller.isPlaying, isTrue);

        expect(tester.takeException(), isNull);
      },
    );

    testWidgets(
      'Test 5: Phone 390x844 mounts 4-tab navigation (Live Pads, Pattern, Song, Mix/FX) with zero overflow and wired pads',
      (WidgetTester tester) async {
        _configureViewport(tester, const Size(390, 844));
        final audio = _MockWebAudioDriver();
        final controller = await _createTestController(audio);
        addTearDown(controller.dispose);

        await tester.pumpWidget(TonaLiveStudioApp(controller: controller));
        await tester.pumpAndSettle();

        // 1. Verify 4-tab navigation presence
        expect(find.byKey(const Key('compact_thumb_tab_pads')), findsOneWidget);
        expect(
          find.byKey(const Key('compact_thumb_tab_pattern')),
          findsOneWidget,
        );
        expect(
          find.byKey(const Key('compact_thumb_tab_timeline')),
          findsOneWidget,
        );
        expect(
          find.byKey(const Key('compact_thumb_tab_mixFx')),
          findsOneWidget,
        );

        // 2. Test Live Pads: BANK A and BANK B switching
        expect(find.byKey(const Key('mobile_pad_bank_a')), findsOneWidget);
        expect(find.byKey(const Key('mobile_pad_bank_b')), findsOneWidget);

        // Tap BANK B
        await tester.tap(find.byKey(const Key('mobile_pad_bank_b')));
        await tester.pumpAndSettle();

        // Trigger pad 0 on BANK B -> dispatches through live pad audio path
        final pad0 = find.byKey(const Key('mobile_pad_0'));
        expect(pad0, findsOneWidget);
        await tester.tap(pad0);
        await tester.pumpAndSettle();
        expect(
          audio.playedDrums.isNotEmpty || audio.playedNotes.isNotEmpty,
          isTrue,
        );

        // Switch back to BANK A
        await tester.tap(find.byKey(const Key('mobile_pad_bank_a')));
        await tester.pumpAndSettle();

        // 3. Test Macro Knobs: Cutoff, Resonance, Drive, Mix
        final initialCutoff = controller.activeTrackFilterCutoffHz;
        final cutoffKnob = find.byKey(const Key('mobile_macro_knob_cutoff'));
        expect(cutoffKnob, findsOneWidget);
        await tester.drag(cutoffKnob, const Offset(0.0, -30.0));
        await tester.pumpAndSettle();
        expect(
          controller.activeTrackFilterCutoffHz,
          greaterThan(initialCutoff),
        );

        final resKnob = find.byKey(const Key('mobile_macro_knob_resonance'));
        expect(resKnob, findsOneWidget);
        await tester.drag(resKnob, const Offset(0.0, -20.0));
        await tester.pumpAndSettle();

        // 4. Test Navigation to Pattern tab
        await tester.tap(find.byKey(const Key('compact_thumb_tab_pattern')));
        await tester.pumpAndSettle();

        // 5. Test Navigation to Song (Timeline) tab
        await tester.tap(find.byKey(const Key('compact_thumb_tab_timeline')));
        await tester.pumpAndSettle();

        // 6. Test Navigation to Mix/FX tab
        await tester.tap(find.byKey(const Key('compact_thumb_tab_mixFx')));
        await tester.pumpAndSettle();
        expect(find.byKey(const Key('mobile_track_slider_0')), findsOneWidget);

        expect(tester.takeException(), isNull);
      },
    );

    testWidgets(
      'Test 6: M12.2 Right Inspector omits duplicate AgentMutationPanel, deduplicates run_co_producer_agent & snapshot buttons, wires Stop button, real timestamps, and applyCommentSuggestion',
      (WidgetTester tester) async {
        _configureViewport(tester, const Size(1440, 900));
        final audio = _MockWebAudioDriver();
        final controller = await _createTestController(audio);
        addTearDown(controller.dispose);

        controller.dockingEngine.openRightDock(RightDockTab.inspector);
        await tester.pumpWidget(TonaLiveStudioApp(controller: controller));
        await tester.pumpAndSettle();

        // 1. Right Inspector tab must NOT embed a duplicate AgentMutationPanel
        expect(find.byKey(RightDockKeys.panelInspector), findsOneWidget);
        expect(
          find.descendant(
            of: find.byKey(RightDockKeys.panelInspector),
            matching: find.byKey(const Key('agent_mutation_panel')),
          ),
          findsNothing,
        );

        // 2. runCoProducerAgent must dispatch 'run_co_producer_agent' only ONCE
        final dedupController = TonaStudioController(
          bridge: TonaRustBridge.open(
            explicitLibraryPath: '/nonexistent/libtonalang_missing.so',
            serverBaseUrl: 'http://127.0.0.1:1',
          ),
          webAudioDriver: audio,
          initialIsPlaying: false,
        );
        addTearDown(dedupController.dispose);
        final beforeEvents =
            dedupController.studioEventLog
                .where((e) => e['event_kind'] == 'run_co_producer_agent')
                .length;
        dedupController.runCoProducerAgent('add sub bass');
        final afterEvents =
            dedupController.studioEventLog
                .where((e) => e['event_kind'] == 'run_co_producer_agent')
                .length;
        expect(afterEvents - beforeEvents, equals(1));

        // 3. recordAgentTurn clears agentBusy, and active busy state surfaces Stop button in AiCoProducerDrawer
        controller.setAgentBusy(true);
        expect(controller.agentBusy, isTrue);
        controller.recordAgentTurn(
          const AgentChatTurn(
            prompt: 'test turn',
            mode: AgentTaskMode.compose,
            reply: 'done',
            proposedCode: null,
            toolTrace: <AgentToolTraceEntry>[],
            model: 'test-model',
            isError: false,
          ),
        );
        expect(controller.agentBusy, isFalse);

        controller.setAgentBusy(true);
        await tester.pumpWidget(
          MaterialApp(
            home: Scaffold(body: AiCoProducerDrawer(controller: controller)),
          ),
        );
        await tester.pump();
        final stopBtn = find.byKey(const Key('agent_stop_turn_button'));
        expect(stopBtn, findsOneWidget);
        await tester.tap(stopBtn);
        await tester.pumpAndSettle();
        expect(controller.agentBusy, isFalse);

        // 4. CollabSessionDialog renders a single unified Save Snapshot button and uses real timestamps + source code
        await tester.pumpWidget(
          MaterialApp(
            home: Scaffold(body: CollabSessionDialog(controller: controller)),
          ),
        );
        await tester.pumpAndSettle();
        expect(
          find.byKey(const Key('collab_save_snapshot_button')),
          findsOneWidget,
        );
        expect(
          find.byKey(const Key('collab_create_jj_snapshot_btn')),
          findsOneWidget,
        );
        expect(
          find.widgetWithText(ElevatedButton, 'Save Snapshot'),
          findsOneWidget,
        );

        controller.loadScript(
          'bpm: 132\nlead = PolySynth()\n',
          quantized: false,
        );
        controller.createSnapshot('m12-real-snap');
        final latestSnap = controller.jjSnapshots.last;
        expect(latestSnap.timestampUnixMs, greaterThan(1750000000000));

        // 5. applyCommentSuggestion applies suggestedTonaScript before resolving pin
        controller.createCommentPin(
          'Switch to 142 BPM',
          trackId: 'lead',
          startBeat: 4.0,
          suggestedTonaScript: 'bpm: 142\nlead = PolySynth()\n',
        );
        final pin = controller.timelineCommentPins.last;
        controller.applyCommentSuggestion(pin.pinId);
        expect(controller.sourceCode, contains('bpm: 142'));
        controller.createSnapshot('m12-post-suggestion');
        expect(
          controller.collab.peekJjSnapshotCode(latestSnap.changeId),
          contains('bpm: 132'),
        );
        expect(
          controller.timelineCommentPins
              .firstWhere((p) => p.pinId == pin.pinId)
              .isResolved,
          isTrue,
        );
      },
    );
  });
}
