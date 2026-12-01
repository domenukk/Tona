import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:tona/main.dart';
import 'package:tona/src/core/bridge/studio_bridge_web.dart';

import 'headless_message_pipe_transport.dart';
import 'test_font_loader.dart';
import 'm64_inspector_and_loop_shortcut_test_harness.dart';

void main() {
  setUpAll(() async {
    TestWidgetsFlutterBinding.ensureInitialized();
    await loadRealTestFonts();
  });

  group('M64 DAW Fixes: Loop Toggle & Header Inspector & Web State Retention', () {
    testWidgets(
      'StudioAction.toggleLoop calls transport.toggleLoop() without seeking playhead to 0',
      (WidgetTester tester) async {
        configureDesktopViewport(tester);

        final controller = TonaStudioController(
          bridge: TonaRustBridge.open(),
          webAudioDriver: SilentWebAudioDriver(),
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

        // 1. Move playhead to beat 12.0 and capture initial loop state
        controller.seekToBeat(12.0);
        await tester.pump();
        expect(controller.transport.playheadBeat, equals(12.0));
        final initialLoop = controller.transport.loopEnabled;

        // 2. Trigger Meta+L keyboard shortcut (StudioAction.toggleLoop)
        await tester.sendKeyDownEvent(LogicalKeyboardKey.meta);
        await tester.sendKeyDownEvent(LogicalKeyboardKey.keyL);
        await tester.sendKeyUpEvent(LogicalKeyboardKey.keyL);
        await tester.sendKeyUpEvent(LogicalKeyboardKey.meta);
        await tester.pumpAndSettle();

        // Loop should now be flipped, playhead MUST remain at 12.0 (NOT reset to 0.0)
        expect(controller.transport.loopEnabled, equals(!initialLoop));
        expect(controller.transport.playheadBeat, equals(12.0));

        // 3. Trigger Control+L keyboard shortcut to toggle loop back
        await tester.sendKeyDownEvent(LogicalKeyboardKey.control);
        await tester.sendKeyDownEvent(LogicalKeyboardKey.keyL);
        await tester.sendKeyUpEvent(LogicalKeyboardKey.keyL);
        await tester.sendKeyUpEvent(LogicalKeyboardKey.control);
        await tester.pumpAndSettle();

        // Loop should return to initialLoop, playhead MUST still remain at 12.0
        expect(controller.transport.loopEnabled, equals(initialLoop));
        expect(controller.transport.playheadBeat, equals(12.0));
      },
    );

    testWidgets(
      'Top bar inspector button toggles dockingEngine.activeRightDockTab == RightDockTab.inspector and does NOT toggle coProducerDrawerOpen',
      (WidgetTester tester) async {
        configureDesktopViewport(tester);

        final controller = TonaStudioController(
          bridge: TonaRustBridge.open(),
          webAudioDriver: SilentWebAudioDriver(),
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

        final inspectorButton = find.byKey(
          const Key('top_bar_toggle_inspector_button'),
        );
        expect(inspectorButton, findsOneWidget);

        final moreMenu = find.byKey(const Key('top_bar_more_menu'));
        expect(moreMenu, findsOneWidget);

        // Initial state: right dock is collapsed, coProducer drawer is closed
        expect(controller.dockingEngine.isRightCollapsed, isTrue);
        expect(controller.coProducerDrawerOpen, isFalse);

        // 1. Tap Top Bar Inspector button -> opens right dock to inspector tab
        await tester.tap(inspectorButton);
        await tester.pumpAndSettle();

        expect(controller.dockingEngine.isRightCollapsed, isFalse);
        expect(
          controller.dockingEngine.activeRightDockTab,
          equals(RightDockTab.inspector),
        );
        // Crucially, coProducerDrawerOpen MUST remain false!
        expect(controller.coProducerDrawerOpen, isFalse);

        // 2. Tap Top Bar Inspector button again -> collapses right dock
        await tester.tap(inspectorButton);
        await tester.pumpAndSettle();

        expect(controller.dockingEngine.isRightCollapsed, isTrue);
        expect(controller.coProducerDrawerOpen, isFalse);

        // 3. Verify AI Co-Producer button (inside top_bar_more_menu since M18.11) opens AI dock
        await tester.tap(moreMenu);
        await tester.pumpAndSettle();
        final aiButton = find.byKey(AppConstants.toggleCoProducerButtonKey);
        expect(aiButton, findsOneWidget);
        await tester.tap(aiButton);
        await tester.pumpAndSettle();

        expect(controller.coProducerDrawerOpen, isTrue);

        // Tapping Inspector button switches dock tab to inspector
        await tester.tap(inspectorButton);
        await tester.pumpAndSettle();

        expect(controller.dockingEngine.isRightCollapsed, isFalse);
        expect(
          controller.dockingEngine.activeRightDockTab,
          equals(RightDockTab.inspector),
        );
      },
    );

    test(
      'StudioBridgeWeb retains script code in load_script -> get_studio_state',
      () async {
        final bridge = StudioBridgeWeb(
          transport: HeadlessMessagePipeTransport(),
        );
        addTearDown(bridge.dispose);

        const testScript = 'track("Acid303") {\n  note(60, duration: 0.25);\n}';
        const testRev = 7;

        // 1. Initially persistedCode is empty
        expect(bridge.persistedCode, isEmpty);

        // 2. Dispatch load_script with custom code & revision
        final loadResp = await bridge.executeCommand(<String, dynamic>{
          'cmd': 'load_script',
          'code': testScript,
          'revision': testRev,
        });

        expect(loadResp['status'], equals('document_updated'));
        expect(loadResp['code'], equals(testScript));
        expect(loadResp['revision'], equals(testRev));
        expect(bridge.persistedCode, equals(testScript));
        expect(bridge.persistedRev, equals(testRev));

        // 3. Dispatch get_studio_state -> must return persisted code and revision
        final stateResp = await bridge.executeCommand(<String, dynamic>{
          'cmd': 'get_studio_state',
        });

        expect(stateResp['status'], equals('document_updated'));
        expect(stateResp['code'], equals(testScript));
        expect(stateResp['source'], equals(testScript));
        expect(stateResp['revision'], equals(testRev));
        final studioState = stateResp['studio_state'] as Map<String, dynamic>;
        expect(studioState['source'], equals(testScript));
        expect(studioState['revision'], equals(testRev));

        // 4. Dispatch format_script with new code -> verifies format also updates persistence
        const formattedScript =
            'track("Acid303") {\n  note(60, duration: 0.50);\n  note(63);\n}';
        const formattedRev = 8;

        final formatResp = await bridge.executeCommand(<String, dynamic>{
          'cmd': 'format_script',
          'code': formattedScript,
          'revision': formattedRev,
        });

        expect(formatResp['status'], equals('document_updated'));
        expect(formatResp['code'], equals(formattedScript));
        expect(bridge.persistedCode, equals(formattedScript));
        expect(bridge.persistedRev, equals(formattedRev));

        final stateResp2 = await bridge.executeCommand(<String, dynamic>{
          'cmd': 'get_studio_state',
        });
        expect(stateResp2['code'], equals(formattedScript));
        expect(stateResp2['revision'], equals(formattedRev));
      },
    );

    test(
      'TonaStudioController.initialize() restores non-empty code returned by get_studio_state',
      () async {
        final webBridge = StudioBridgeWeb(
          transport: HeadlessMessagePipeTransport(),
        );
        addTearDown(webBridge.dispose);

        const savedSongScript =
            '// Restored song script\ntrack("Lead") { note(64); }';
        await webBridge.executeCommand(<String, dynamic>{
          'cmd': 'load_script',
          'code': savedSongScript,
          'revision': 12,
        });

        // Verify bridge has the code ready in get_studio_state
        final checkState = await webBridge.executeCommand(<String, dynamic>{
          'cmd': 'get_studio_state',
        });
        expect(checkState['code'], equals(savedSongScript));

        // Initialize a new controller with webBridge
        final controller = TonaStudioController(
          bridge: TonaRustBridge.open(),
          webBridge: webBridge,
          webAudioDriver: SilentWebAudioDriver(),
          initialIsPlaying: false,
        );
        addTearDown(controller.dispose);

        await controller.initialize(
          startTelemetryLoop: false,
          restoreFromDisk: false,
        );

        // Verify the controller restored the existing code from get_studio_state
        expect(controller.sourceCode, equals(savedSongScript));
      },
    );

    test(
      'TonaStudioController.initialize() routes get_module_catalog and get_workspace_lens through webBridge without invoking HTTP endpoints',
      () async {
        final dispatchedWebCommands = <String>[];
        final transport = HeadlessMessagePipeTransport(
          onPostMessage: (Object msg) {
            if (msg is Map<String, dynamic>) {
              if (msg['type'] == 'bridge_command') {
                final req = msg['request'];
                if (req is Map<String, dynamic>) {
                  final cmd = req['cmd'] as String?;
                  if (cmd != null) {
                    dispatchedWebCommands.add(cmd);
                  }
                }
              }
            }
          },
        );
        final webBridge = StudioBridgeWeb(transport: transport);
        addTearDown(webBridge.dispose);

        // Explicitly set an unreachable serverBaseUrl and non-existent library path
        // so any erroneous HTTP invocation or missing webBridge routing fails immediately.
        final bridge = TonaRustBridge.open(
          explicitLibraryPath: '/dev/null/libtonalang_offline_test.so',
          serverBaseUrl: 'http://127.0.0.1:9',
        );
        addTearDown(bridge.dispose);
        expect(bridge.isNativeFfiBound, isFalse);

        final controller = TonaStudioController(
          bridge: bridge,
          webBridge: webBridge,
          webAudioDriver: SilentWebAudioDriver(),
          initialIsPlaying: false,
        );
        addTearDown(controller.dispose);

        await controller.initialize(
          startTelemetryLoop: false,
          restoreFromDisk: false,
        );

        // Verify that initial discovery commands were routed strictly through webBridge
        expect(dispatchedWebCommands, contains('get_module_catalog'));
        expect(dispatchedWebCommands, contains('get_workspace_lens'));
        expect(
          dispatchedWebCommands,
          containsAllInOrder(<String>[
            'get_studio_state',
            'get_module_catalog',
            'get_workspace_lens',
          ]),
        );
        expect(controller.errorMessage, isNull);
      },
    );

    test(
      'StudioBridgeWeb persists script and revision to browser storage across simulated reloads',
      () async {
        browserStorageClear();

        // 1. Initial storage is empty
        expect(browserStorageGetItem(kStudioStorageCodeKey), isNull);
        expect(browserStorageGetItem(kStudioStorageRevKey), isNull);

        // 2. First bridge instance saves a script
        final bridge1 = StudioBridgeWeb(
          transport: HeadlessMessagePipeTransport(),
        );
        addTearDown(bridge1.dispose);

        const savedScript =
            'track("Bassline") {\n  note(36, duration: 1.0);\n}';
        const savedRev = 42;

        await bridge1.executeCommand(<String, dynamic>{
          'cmd': 'load_script',
          'code': savedScript,
          'revision': savedRev,
        });

        // Verify browser storage was populated
        expect(
          browserStorageGetItem(kStudioStorageCodeKey),
          equals(savedScript),
        );
        expect(
          browserStorageGetItem(kStudioStorageRevKey),
          equals('$savedRev'),
        );

        // 3. Simulate browser page reload by disposing bridge1 and creating bridge2
        bridge1.dispose();

        final bridge2 = StudioBridgeWeb(
          transport: HeadlessMessagePipeTransport(),
        );
        addTearDown(bridge2.dispose);

        // bridge2 should have loaded persisted script and revision from storage on init
        expect(bridge2.persistedCode, equals(savedScript));
        expect(bridge2.persistedRev, equals(savedRev));

        // get_studio_state should restore the persisted script even without load_script called on bridge2
        final restoreResp = await bridge2.executeCommand(<String, dynamic>{
          'cmd': 'get_studio_state',
        });

        expect(restoreResp['status'], equals('document_updated'));
        expect(restoreResp['code'], equals(savedScript));
        expect(restoreResp['revision'], equals(savedRev));
        final studioState = restoreResp['studio_state'] as Map<String, dynamic>;
        expect(studioState['source'], equals(savedScript));
        expect(studioState['revision'], equals(savedRev));

        // Also verify save_project command persists to browser storage
        const savedScript2 =
            'track("Bassline") {\n  note(38, duration: 2.0);\n}';
        await bridge2.executeCommand(<String, dynamic>{
          'cmd': 'save_project',
          'code': savedScript2,
          'revision': 43,
        });
        expect(
          browserStorageGetItem(kStudioStorageCodeKey),
          equals(savedScript2),
        );
        expect(browserStorageGetItem(kStudioStorageRevKey), equals('43'));
      },
    );

    testWidgets(
      'stepAudioAndCaptureTelemetry does not trigger controller notifyListeners or CenterArrangementTimeline rebuilds',
      (WidgetTester tester) async {
        configureDesktopViewport(tester);

        final controller = TonaStudioController(
          bridge: TonaRustBridge.open(),
          webAudioDriver: SilentWebAudioDriver(),
          initialIsPlaying: false,
        );
        addTearDown(controller.dispose);
        await controller.initialize(
          startTelemetryLoop: false,
          restoreFromDisk: false,
        );

        int controllerNotifyCount = 0;
        controller.addListener(() {
          controllerNotifyCount++;
        });

        await tester.pumpWidget(
          TonaLiveStudioApp(
            controller: controller,
            initialShowCodeEditor: false,
          ),
        );
        await tester.pumpAndSettle();

        final timelineFinder = find.byType(CenterArrangementTimeline);
        expect(timelineFinder, findsOneWidget);
        final timelineElement = tester.element(timelineFinder);
        expect(timelineElement.dirty, isFalse);

        // Reset controller notification count from initial widget mount
        controllerNotifyCount = 0;

        // Simulate 60 Hz telemetry audio frame tick
        controller.stepAudioAndCaptureTelemetry(simulatedElapsedMicros: 16666);

        // 1. Controller should NOT notify listeners (eliminates 60 Hz storm)
        expect(
          controllerNotifyCount,
          equals(0),
          reason:
              'stepAudioAndCaptureTelemetry must not notify controller listeners',
        );

        // 2. Timeline element should NOT be marked dirty by telemetry changes
        expect(
          timelineElement.dirty,
          isFalse,
          reason:
              '_onTelemetryChanged must not call setState or mark timeline dirty',
        );

        // 3. Pump to let telemetry visualizer RepaintBoundary update
        await tester.pump();
        expect(timelineElement.dirty, isFalse);
      },
    );

    testWidgets(
      'StudioAction.popOutFloatingWindow pops out StudioPanelId.gpuVisualizerAndPunchInDeck',
      (WidgetTester tester) async {
        configureDesktopViewport(tester);

        final controller = TonaStudioController(
          bridge: TonaRustBridge.open(),
          webAudioDriver: SilentWebAudioDriver(),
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

        expect(
          controller.dockingEngine.isPanelPoppedOut(
            StudioPanelId.gpuVisualizerAndPunchInDeck,
          ),
          isFalse,
        );

        // Trigger Alt+Meta+W shortcut (StudioAction.popOutFloatingWindow)
        await tester.sendKeyDownEvent(LogicalKeyboardKey.alt);
        await tester.sendKeyDownEvent(LogicalKeyboardKey.meta);
        await tester.sendKeyDownEvent(LogicalKeyboardKey.keyW);
        await tester.sendKeyUpEvent(LogicalKeyboardKey.keyW);
        await tester.sendKeyUpEvent(LogicalKeyboardKey.meta);
        await tester.sendKeyUpEvent(LogicalKeyboardKey.alt);
        await tester.pumpAndSettle();

        expect(
          controller.dockingEngine.isPanelPoppedOut(
            StudioPanelId.gpuVisualizerAndPunchInDeck,
          ),
          isTrue,
        );
      },
    );

    test(
      'transport.setBpm(140.0) lowers StudioIntentSetTempoBpm to sourceCode and persists across webBridge reload',
      () async {
        browserStorageClear();
        final bridge1 = StudioBridgeWeb(
          transport: HeadlessMessagePipeTransport(),
        );
        addTearDown(bridge1.dispose);

        const commentLine = '// bpm: 128 in comment must not be touched';
        final controller1 = TonaStudioController(
          bridge: TonaRustBridge.open(),
          webBridge: bridge1,
          initialScript: '$commentLine\n${AppConstants.defaultStarterScript}',
          webAudioDriver: SilentWebAudioDriver(),
          initialIsPlaying: false,
        );
        addTearDown(controller1.dispose);
        await controller1.initialize(
          startTelemetryLoop: false,
          restoreFromDisk: false,
        );

        expect(controller1.sourceCode, contains(commentLine));
        expect(controller1.sourceCode, contains('bpm: 128'));
        controller1.transport.setBpm(140.0);

        expect(controller1.sourceCode, contains(commentLine));
        expect(controller1.sourceCode, contains('bpm: 140'));
        expect(controller1.lens.bpm, equals(140.0));
        expect(
          browserStorageGetItem(kStudioStorageCodeKey),
          contains(commentLine),
        );
        expect(
          browserStorageGetItem(kStudioStorageCodeKey),
          contains('bpm: 140'),
        );

        // Simulate reload with a fresh StudioBridgeWeb and TonaStudioController
        final bridge2 = StudioBridgeWeb(
          transport: HeadlessMessagePipeTransport(),
        );
        addTearDown(bridge2.dispose);
        final controller2 = TonaStudioController(
          bridge: TonaRustBridge.open(),
          webBridge: bridge2,
          webAudioDriver: SilentWebAudioDriver(),
          initialIsPlaying: false,
        );
        addTearDown(controller2.dispose);
        await controller2.initialize(
          startTelemetryLoop: false,
          restoreFromDisk: false,
        );

        expect(controller2.sourceCode, contains(commentLine));
        expect(controller2.sourceCode, contains('bpm: 140'));
        expect(controller2.transport.bpm, equals(140.0));
        expect(controller2.lens.bpm, equals(140.0));
      },
    );
  });
}
