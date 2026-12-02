import 'dart:io';

import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:tona/main.dart';

import 'test_font_loader.dart';

TonaRustBridge _openIsolatedBridge(String tag) {
  final dir = Directory.systemTemp.createTempSync('tona_m17_2_${tag}_');
  addTearDown(() {
    if (dir.existsSync()) {
      dir.deleteSync(recursive: true);
    }
  });
  return TonaRustBridge.open(storageDirPath: dir.path);
}

void _assertTransparentBorderlessContainer(
  WidgetTester tester,
  Finder finder, {
  required String label,
}) {
  expect(finder, findsWidgets, reason: 'Expected $label widget to be mounted');
  final element = finder.evaluate().first;
  final instanceFinder = find.byElementPredicate(
    (Element cand) => identical(cand, element),
  );
  final containerFinder =
      element.widget is Container
          ? instanceFinder
          : find.descendant(
            of: instanceFinder,
            matching: find.byType(Container),
          );
  expect(
    containerFinder,
    findsWidgets,
    reason: '$label must resolve to a Container',
  );
  final container = tester.widget<Container>(containerFinder.first);
  final decoration = container.decoration as BoxDecoration?;
  expect(decoration, isNotNull, reason: '$label must have a BoxDecoration');
  expect(
    decoration!.color,
    equals(Colors.transparent),
    reason: '$label must have color == Colors.transparent',
  );
  final border = decoration.border as Border?;
  if (border != null) {
    expect(
      border.top.color,
      equals(Colors.transparent),
      reason: '$label must have border.top.color == Colors.transparent',
    );
    expect(
      border.top.width,
      closeTo(0.8, 1e-3),
      reason: '$label must have border.top.width == 0.8',
    );
  }
}

Finder _findByKeyPrefix(String prefix) {
  return find.byWidgetPredicate((Widget w) {
    final k = w.key;
    return k is ValueKey<String> && k.value.startsWith(prefix);
  });
}

void main() {
  setUpAll(() async {
    TestWidgetsFlutterBinding.ensureInitialized();
    await loadRealTestFonts();
  });

  testWidgets(
    'M17.2: Mounted TonaLiveStudioApp renders clean borderless BottomDetailTray tabs/context/collapse, DeviceRack card/knob/empty badges, RightInspector labels/tabs, and AiCoProducerDrawer header/ready/context badges',
    (WidgetTester tester) async {
      await tester.binding.setSurfaceSize(const Size(1440, 900));
      tester.view.physicalSize = const Size(1440, 900);
      tester.view.devicePixelRatio = 1.0;
      addTearDown(() async {
        await tester.binding.setSurfaceSize(null);
        tester.view.resetPhysicalSize();
        tester.view.resetDevicePixelRatio();
      });

      final controller = TonaStudioController(
        bridge: _openIsolatedBridge('mounted_studio'),
        initialIsPlaying: false,
      );
      addTearDown(controller.dispose);
      await controller.initialize(
        startTelemetryLoop: false,
        restoreFromDisk: false,
      );

      final monolith = controller.presets.firstWhere(
        (p) => p.id == 'concrete_monolith',
      );
      controller.loadScript(monolith.code, quantized: false);

      await tester.pumpWidget(TonaLiveStudioApp(controller: controller));
      await tester.pump(const Duration(milliseconds: 250));
      expect(tester.takeException(), isNull);

      // 1. Bottom Detail Tray (shell-embedded): verify inactive pattern sub-pill, More menu pill, and active context pill
      _assertTransparentBorderlessContainer(
        tester,
        find.byKey(BottomDetailTrayKeys.patternSubModeDrumMatrix),
        label: 'pattern_submode_drum_matrix (inactive)',
      );
      _assertTransparentBorderlessContainer(
        tester,
        find.byKey(const Key('bottom_detail_more_menu')),
        label: 'bottom_detail_more_menu (inactive)',
      );
      _assertTransparentBorderlessContainer(
        tester,
        find.byKey(const Key('bottom_detail_active_context_pill')),
        label: 'bottom_detail_active_context_pill',
      );

      // 2. Device Rack: switch to Devices tab so full device cards & knobs are mounted
      await tester.tap(find.byKey(BottomDetailTrayKeys.tabDevices));
      await tester.pump(const Duration(milliseconds: 350));
      await tester.pumpAndSettle();
      expect(tester.takeException(), isNull);

      final cardTitleFinder = _findByKeyPrefix('device_card_title_badge_');
      expect(
        cardTitleFinder,
        findsWidgets,
        reason: 'Expected device_card_title_badge_* in mounted device rack',
      );
      _assertTransparentBorderlessContainer(
        tester,
        cardTitleFinder,
        label: 'device_card_title_badge_*',
      );

      final cardSlotFinder = _findByKeyPrefix('device_card_slot_badge_');
      expect(
        cardSlotFinder,
        findsWidgets,
        reason: 'Expected device_card_slot_badge_* in mounted device rack',
      );
      _assertTransparentBorderlessContainer(
        tester,
        cardSlotFinder,
        label: 'device_card_slot_badge_*',
      );

      final knobLabelFinder = _findByKeyPrefix('device_knob_label_badge_');
      expect(
        knobLabelFinder,
        findsWidgets,
        reason: 'Expected device_knob_label_badge_* in mounted device rack',
      );
      _assertTransparentBorderlessContainer(
        tester,
        knobLabelFinder,
        label: 'device_knob_label_badge_*',
      );

      final knobValueFinder = _findByKeyPrefix('device_knob_value_badge_');
      expect(
        knobValueFinder,
        findsWidgets,
        reason: 'Expected device_knob_value_badge_* in mounted device rack',
      );
      _assertTransparentBorderlessContainer(
        tester,
        knobValueFinder,
        label: 'device_knob_value_badge_*',
      );

      _assertTransparentBorderlessContainer(
        tester,
        find.byKey(const Key('device_rack_track_select_badge_1')),
        label: 'device_rack_track_select_badge_1 (inactive)',
      );

      // 3. Right Inspector (Track & Clip contexts)
      controller.dockingEngine.openRightDock(RightDockTab.inspector);
      await tester.pumpAndSettle();
      expect(tester.takeException(), isNull);

      _assertTransparentBorderlessContainer(
        tester,
        find.byKey(RightDockKeys.tabCode),
        label: 'right_dock_tab_code (inactive)',
      );
      _assertTransparentBorderlessContainer(
        tester,
        find.byKey(RightDockKeys.tabHistory),
        label: 'right_dock_tab_history (inactive)',
      );

      final sliderLabelFinder = _findByKeyPrefix(
        'inspector_slider_label_badge_',
      );
      expect(
        sliderLabelFinder,
        findsWidgets,
        reason: 'Expected inspector_slider_label_badge_* in Right Inspector',
      );
      _assertTransparentBorderlessContainer(
        tester,
        sliderLabelFinder,
        label: 'inspector_slider_label_badge_*',
      );

      // Switch to Clip context in Right Inspector
      await tester.tap(find.byKey(RightDockKeys.contextTabClip));
      await tester.pump(const Duration(milliseconds: 350));
      await tester.pumpAndSettle();
      expect(tester.takeException(), isNull);

      _assertTransparentBorderlessContainer(
        tester,
        find.byKey(RightDockKeys.contextTabTrack),
        label: 'inspector_context_track (inactive)',
      );
      _assertTransparentBorderlessContainer(
        tester,
        find.byKey(const Key('inspector_clip_title_badge')),
        label: 'inspector_clip_title_badge',
      );
      _assertTransparentBorderlessContainer(
        tester,
        find.byKey(const Key('inspector_fade_curve_label_badge')),
        label: 'inspector_fade_curve_label_badge',
      );
      _assertTransparentBorderlessContainer(
        tester,
        _findByKeyPrefix('inspector_section_header_badge_'),
        label: 'inspector_section_header_badge_*',
      );
      _assertTransparentBorderlessContainer(
        tester,
        _findByKeyPrefix('inspector_switch_label_badge_'),
        label: 'inspector_switch_label_badge_*',
      );
      _assertTransparentBorderlessContainer(
        tester,
        _findByKeyPrefix('inspector_clip_stat_label_badge_'),
        label: 'inspector_clip_stat_label_badge_*',
      );

      // 4. AI Co-Producer Drawer inside Right Dock (showHeaderRow: false omits duplicate header)
      await tester.tap(find.byKey(RightDockKeys.tabAi));
      await tester.pump(const Duration(milliseconds: 350));
      await tester.pumpAndSettle();
      expect(tester.takeException(), isNull);

      expect(find.byKey(const Key('ai_coproducer_header_badge')), findsNothing);
      expect(
        find.byKey(const Key('ai_coproducer_header_title_badge')),
        findsNothing,
      );
      _assertTransparentBorderlessContainer(
        tester,
        find.byKey(const Key('co_producer_ready_desc_badge')),
        label: 'co_producer_ready_desc_badge',
      );
      _assertTransparentBorderlessContainer(
        tester,
        find.byKey(const Key('ai_coproducer_context_badge')),
        label: 'ai_coproducer_context_badge',
      );

      // 5. Verify Standalone AiCoProducerDrawer(showHeaderRow: true), Empty Device Rack badges, and Standalone BottomDetailTray collapse button
      controller.loadScript('bpm: 128\n', quantized: false);
      await tester.pumpWidget(
        MaterialApp(
          theme: ThemeData.dark(useMaterial3: true),
          home: Scaffold(
            body: Column(
              children: <Widget>[
                SizedBox(
                  height: 180.0,
                  child: AiCoProducerDrawer(
                    controller: controller,
                    showHeaderRow: true,
                  ),
                ),
                Expanded(
                  child: HardwareDeviceRackStrip(
                    controller: controller,
                    studioTheme: StudioThemeData.nordicObsidian,
                  ),
                ),
                BottomDetailTray(
                  controller: controller,
                  isShellEmbedded: false,
                  initialTab: BottomDetailTab.devices,
                ),
              ],
            ),
          ),
        ),
      );
      await tester.pumpAndSettle();
      expect(tester.takeException(), isNull);

      _assertTransparentBorderlessContainer(
        tester,
        find.byKey(const Key('ai_coproducer_header_badge')),
        label: 'ai_coproducer_header_badge (standalone)',
      );
      _assertTransparentBorderlessContainer(
        tester,
        find.byKey(const Key('ai_coproducer_header_title_badge')),
        label: 'ai_coproducer_header_title_badge (standalone)',
      );

      _assertTransparentBorderlessContainer(
        tester,
        find.byKey(const Key('device_rack_empty_slot')),
        label: 'device_rack_empty_slot',
      );
      _assertTransparentBorderlessContainer(
        tester,
        find.byKey(const Key('device_rack_empty_title_badge')),
        label: 'device_rack_empty_title_badge',
      );
      _assertTransparentBorderlessContainer(
        tester,
        find.byKey(BottomDetailTrayKeys.collapseBtn),
        label: 'bottom_detail_collapse_btn',
      );
    },
  );
}
