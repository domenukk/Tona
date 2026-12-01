import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:tona/src/core/bridge/tona_rust_bridge.dart';
import 'package:tona/src/core/constants/app_constants.dart';
import 'package:tona/src/features/studio/docking_layout_engine.dart';
import 'package:tona/src/features/studio/live_studio_app_shell.dart';

void main() {
  group('M18.11: Declutter Studio to the 4 Core Pillars', () {
    test(
      '1. DockingLayoutEngine starts with left browser and right inspector collapsed by default',
      () {
        final engine = DockingLayoutEngine();
        expect(engine.isLeftCollapsed, isTrue);
        expect(engine.isRightCollapsed, isTrue);
        expect(engine.isBottomCollapsed, isFalse);

        engine.toggleLeftCollapsed();
        expect(engine.isLeftCollapsed, isFalse);
        engine.applyPreset(WorkspaceLayoutPreset.arrangerFocus);
        expect(engine.isLeftCollapsed, isTrue);
      },
    );

    testWidgets(
      '2. Shell-embedded BottomDetailTray shows only Devices, Notes, Drums, and More overflow menu',
      (WidgetTester tester) async {
        final bridge = TonaRustBridge.open();
        final controller = TonaStudioController(bridge: bridge);
        addTearDown(controller.dispose);
        await controller.initialize(
          startTelemetryLoop: false,
          restoreFromDisk: false,
        );

        await tester.pumpWidget(
          MaterialApp(
            home: Scaffold(
              body: SizedBox(
                width: 1440.0,
                height: 360.0,
                child: BottomDetailTray(
                  controller: controller,
                  isShellEmbedded: true,
                ),
              ),
            ),
          ),
        );
        await tester.pump();

        expect(find.byKey(BottomDetailTrayKeys.tabDevices), findsOneWidget);
        expect(
          find.byKey(BottomDetailTrayKeys.patternSubModePianoRoll),
          findsOneWidget,
        );
        expect(
          find.byKey(BottomDetailTrayKeys.patternSubModeDrumMatrix),
          findsOneWidget,
        );
        expect(
          find.byKey(const Key('bottom_detail_more_menu')),
          findsOneWidget,
        );

        // At >= 680px, 4 core tabs (Devices, Notes, Drums, Audio) are inline while Video, Automation, and auxiliary tools stay in More
        expect(find.byKey(BottomDetailTrayKeys.tabAudio), findsOneWidget);
        expect(find.byKey(BottomDetailTrayKeys.tabVideo), findsNothing);
        expect(find.byKey(BottomDetailTrayKeys.tabAutomation), findsNothing);
        expect(
          find.byKey(const Key('workbench_tab_fx_and_punch_in')),
          findsNothing,
        );

        await tester.tap(find.byKey(const Key('bottom_detail_more_menu')));
        await tester.pumpAndSettle();

        expect(find.byKey(BottomDetailTrayKeys.tabVideo), findsOneWidget);
        expect(find.byKey(BottomDetailTrayKeys.tabAutomation), findsOneWidget);
        expect(
          find.byKey(const Key('workbench_tab_fx_and_punch_in')),
          findsOneWidget,
        );
        expect(find.byKey(const Key('workbench_tab_arranger')), findsOneWidget);
        expect(
          find.byKey(const Key('workbench_tab_module_library')),
          findsOneWidget,
        );
        await tester.tapAt(const Offset(4.0, 4.0));
        await tester.pumpAndSettle();

        // At < 680px, Audio/Video/Automation tuck into bottom_detail_more_menu
        await tester.pumpWidget(
          MaterialApp(
            home: Scaffold(
              body: Align(
                alignment: Alignment.topLeft,
                child: SizedBox(
                  width: 600.0,
                  height: 360.0,
                  child: BottomDetailTray(
                    controller: controller,
                    isShellEmbedded: true,
                  ),
                ),
              ),
            ),
          ),
        );
        await tester.pumpAndSettle();

        expect(find.byKey(BottomDetailTrayKeys.tabAudio), findsNothing);
        expect(find.byKey(BottomDetailTrayKeys.tabVideo), findsNothing);
        expect(find.byKey(BottomDetailTrayKeys.tabAutomation), findsNothing);

        await tester.tap(find.byKey(const Key('bottom_detail_more_menu')));
        await tester.pumpAndSettle();
        await tester.tap(find.byKey(BottomDetailTrayKeys.tabAudio));
        await tester.pumpAndSettle();
        expect(find.textContaining('More · Audio'), findsOneWidget);
      },
    );

    testWidgets(
      '3. Top header bar keeps Arrange/Mix/Code & primary transport while moving Live, Undo/Redo, Metronome, Quantize, Snap, Share, AI & Search into top_bar_more_menu',
      (WidgetTester tester) async {
        tester.view.physicalSize = const Size(1920.0, 1080.0);
        tester.view.devicePixelRatio = 1.0;
        addTearDown(() {
          tester.view.resetPhysicalSize();
          tester.view.resetDevicePixelRatio();
        });

        final bridge = TonaRustBridge.open();
        final controller = TonaStudioController(bridge: bridge);
        addTearDown(controller.dispose);
        await controller.initialize(
          startTelemetryLoop: false,
          restoreFromDisk: false,
        );

        await tester.pumpWidget(
          MaterialApp(
            home: TonaLiveStudioApp(
              controller: controller,
              initialShowCodeEditor: true,
            ),
          ),
        );
        await tester.pump();

        expect(find.byKey(const Key('view_switcher_arrange')), findsOneWidget);
        expect(find.byKey(const Key('view_switcher_live')), findsOneWidget);
        expect(find.byKey(const Key('view_switcher_mix')), findsOneWidget);
        expect(find.byKey(const Key('view_switcher_code')), findsOneWidget);
        expect(find.byKey(const Key('top_bar_more_menu')), findsOneWidget);
        expect(
          find.byKey(const Key('top_bar_toggle_browser_button')),
          findsOneWidget,
        );
        expect(find.byKey(const Key('top_bar_export_button')), findsOneWidget);
        expect(find.byKey(AppConstants.preferencesButtonKey), findsOneWidget);

        // Secondary top-bar controls are inside top_bar_more_menu until opened
        expect(find.byKey(const Key('top_bar_undo_button')), findsNothing);
        expect(find.byKey(const Key('top_bar_redo_button')), findsNothing);
        expect(find.byKey(const Key('top_bar_click_button')), findsNothing);
        expect(
          find.byKey(const Key('top_bar_quantize_selector')),
          findsNothing,
        );
        expect(find.byKey(const Key('top_bar_snap_button')), findsNothing);
        expect(find.byKey(const Key('top_bar_cpu_badge')), findsNothing);
        expect(find.byKey(const Key('top_bar_peer_count_badge')), findsNothing);

        await tester.tap(find.byKey(const Key('top_bar_more_menu')));
        await tester.pumpAndSettle();

        expect(
          find.byKey(const Key('top_bar_more_live_launcher')),
          findsNothing,
        );
        expect(find.byKey(const Key('top_bar_undo_button')), findsOneWidget);
        expect(find.byKey(const Key('top_bar_redo_button')), findsOneWidget);
        expect(find.byKey(const Key('top_bar_click_button')), findsOneWidget);
        expect(
          find.byKey(const Key('top_bar_quantize_selector')),
          findsOneWidget,
        );
        expect(find.byKey(const Key('top_bar_snap_button')), findsOneWidget);
        expect(find.byKey(const Key('top_bar_meter_field')), findsOneWidget);
        expect(
          find.byKey(const Key('top_bar_root_scale_field')),
          findsOneWidget,
        );
        expect(
          find.byKey(AppConstants.toggleCoProducerButtonKey),
          findsOneWidget,
        );
        expect(
          find.byKey(const Key('top_bar_command_palette_button')),
          findsOneWidget,
        );
        expect(find.byKey(AppConstants.preferencesButtonKey), findsOneWidget);
        expect(
          find.byKey(const Key('top_bar_sync_and_cpu_menu_item')),
          findsOneWidget,
        );
        expect(find.byKey(const Key('top_bar_cpu_badge')), findsOneWidget);
        expect(
          find.byKey(const Key('top_bar_peer_count_badge')),
          findsOneWidget,
        );
      },
    );
  });
}
