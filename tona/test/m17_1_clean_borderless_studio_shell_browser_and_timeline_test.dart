import 'dart:io';

import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:tona/main.dart';
import 'package:tona/src/features/browser/browser_models.dart';
import 'package:tona/src/features/studio/arrangement_clip_painters.dart';

import 'test_font_loader.dart';

TonaRustBridge _openIsolatedBridge(String tag) {
  final dir = Directory.systemTemp.createTempSync('tona_m17_1_${tag}_');
  addTearDown(() {
    if (dir.existsSync()) {
      dir.deleteSync(recursive: true);
    }
  });
  return TonaRustBridge.open(storageDirPath: dir.path);
}

BoxDecoration _findTransparentBoxDecoration(
  WidgetTester tester,
  Finder finder, {
  required String label,
}) {
  expect(finder, findsWidgets, reason: 'Expected $label to be mounted');
  final element = finder.evaluate().first;
  if (element.widget is Container) {
    final container = element.widget as Container;
    if (container.decoration is BoxDecoration) {
      return container.decoration! as BoxDecoration;
    }
  }
  final instanceFinder = find.byElementPredicate(
    (Element cand) => identical(cand, element),
  );
  final containerFinder = find.descendant(
    of: instanceFinder,
    matching: find.byWidgetPredicate(
      (Widget w) => w is Container && w.decoration is BoxDecoration,
    ),
  );
  expect(
    containerFinder,
    findsWidgets,
    reason: '$label must contain a Container with BoxDecoration',
  );
  final container = tester.widget<Container>(containerFinder.first);
  return container.decoration! as BoxDecoration;
}

void _assertTransparentBorderlessBox(
  WidgetTester tester,
  Finder finder, {
  required String label,
}) {
  expect(finder, findsWidgets, reason: 'Expected $label to be mounted');
  final element = finder.evaluate().first;
  final instanceFinder = find.byElementPredicate(
    (Element cand) => identical(cand, element),
  );
  final decoratedFinder = find.descendant(
    of: instanceFinder,
    matching: find.byWidgetPredicate(
      (Widget w) => w is Container && w.decoration is BoxDecoration,
    ),
  );
  final isRootDecorated =
      element.widget is Container &&
      (element.widget as Container).decoration is BoxDecoration;
  if (!isRootDecorated && decoratedFinder.evaluate().isEmpty) {
    final containers = find.descendant(
      of: instanceFinder,
      matching: find.byType(Container),
    );
    expect(
      element.widget is Container || containers.evaluate().isNotEmpty,
      isTrue,
      reason: '$label must render a Container',
    );
    final raw =
        element.widget is Container
            ? element.widget as Container
            : tester.widget<Container>(containers.first);
    expect(
      raw.color == null || raw.color == Colors.transparent,
      isTrue,
      reason: '$label undecorated Container must be transparent',
    );
    expect(
      raw.decoration,
      isNull,
      reason: '$label undecorated Container must have no border decoration',
    );
    return;
  }
  final decoration = _findTransparentBoxDecoration(
    tester,
    finder,
    label: label,
  );
  expect(
    decoration.color,
    equals(Colors.transparent),
    reason: '$label BoxDecoration.color must be Colors.transparent',
  );
  final border = decoration.border;
  if (border != null) {
    expect(
      border,
      isA<Border>(),
      reason: '$label non-null border must be Border',
    );
    final boxBorder = border as Border;
    expect(
      boxBorder.top.color,
      equals(Colors.transparent),
      reason: '$label top border color must be Colors.transparent',
    );
    expect(
      boxBorder.bottom.color,
      equals(Colors.transparent),
      reason: '$label bottom border color must be Colors.transparent',
    );
    expect(
      boxBorder.top.width,
      closeTo(0.8, 1e-3),
      reason: '$label top border width must be 0.8px hairline',
    );
  }
}

void main() {
  setUpAll(() async {
    TestWidgetsFlutterBinding.ensureInitialized();
    await loadRealTestFonts();
  });

  testWidgets(
    'M17.1: TonaLiveStudioApp renders clean borderless top header, info HUD, left browser rows, 32px ruler left column, and clip header badges',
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
        bridge: _openIsolatedBridge('studio_shell'),
        initialIsPlaying: false,
      );
      addTearDown(controller.dispose);
      await controller.initialize(
        startTelemetryLoop: false,
        restoreFromDisk: false,
      );

      await tester.pumpWidget(
        SizedBox(
          width: 1440.0,
          height: 900.0,
          child: TonaLiveStudioApp(
            controller: controller,
            initialShowCodeEditor: false,
          ),
        ),
      );
      await tester.pump(const Duration(milliseconds: 250));
      expect(tester.takeException(), isNull);

      // 1. Top Header borderless styling (simplified primary bar + More overflow menu)
      for (final entry
          in <String, Finder>{
            'top_bar_project_title_badge': find.byKey(
              const Key('top_bar_project_title_badge'),
            ),
            'view_switcher_mix': find.byKey(const Key('view_switcher_mix')),
            'view_switcher_code': find.byKey(const Key('view_switcher_code')),
            'stopButton': find.byKey(AppConstants.stopButtonKey),
            'top_bar_record_button': find.byKey(
              const Key('top_bar_record_button'),
            ),
            'top_bar_bpm_scrubber_box': find.byKey(
              const Key('top_bar_bpm_scrubber_box'),
            ),
            'top_bar_position_readout': find.byKey(
              const Key('top_bar_position_readout'),
            ),
            'top_bar_toggle_browser_button': find.byKey(
              const Key('top_bar_toggle_browser_button'),
            ),
            'top_bar_export_button': find.byKey(
              const Key('top_bar_export_button'),
            ),
          }.entries) {
        _assertTransparentBorderlessBox(tester, entry.value, label: entry.key);
      }
      final moreMenuBtn = find.byKey(const Key('top_bar_more_menu'));
      expect(moreMenuBtn, findsOneWidget);
      final moreMenuOuterBox = tester.widget<Container>(
        find
            .descendant(of: moreMenuBtn, matching: find.byType(Container))
            .first,
      );
      expect(moreMenuOuterBox.decoration, isNull);
      expect(moreMenuOuterBox.color, isNull);
      expect(find.byKey(AppConstants.topBarMasterMeterKey), findsOneWidget);
      // Secondary controls moved into top_bar_more_menu for a calm top bar, while visible preset/inspector/preferences pills stay borderless
      expect(find.byKey(const Key('top_bar_meter_field')), findsNothing);
      expect(find.byKey(const Key('top_bar_root_scale_field')), findsNothing);
      for (final entry
          in <String, Finder>{
            'top_bar_preset_selector_box': find.byKey(
              const Key('top_bar_preset_selector_box'),
            ),
            'top_bar_toggle_inspector_button': find.byKey(
              const Key('top_bar_toggle_inspector_button'),
            ),
            'preferencesButton': find.byKey(AppConstants.preferencesButtonKey),
          }.entries) {
        _assertTransparentBorderlessBox(tester, entry.value, label: entry.key);
      }

      // 2. Left Browser header and idle item rows borderless styling (expand browser first per M18.11)
      controller.dockingEngine.setLeftCollapsed(false);
      await tester.pumpAndSettle();
      _assertTransparentBorderlessBox(
        tester,
        find.byKey(const Key('browser_header_title_badge')),
        label: 'browser_header_title_badge',
      );
      _assertTransparentBorderlessBox(
        tester,
        find.byKey(LeftCollapsibleBrowserKeys.toggleCollapseButton),
        label: 'browser_collapse_btn',
      );
      _assertTransparentBorderlessBox(
        tester,
        find.byKey(const Key('browser_item_row_tine_piano')),
        label: 'browser_item_row_tine_piano',
      );
      _assertTransparentBorderlessBox(
        tester,
        find.byKey(const Key('browser_item_name_badge_tine_piano')),
        label: 'browser_item_name_badge_tine_piano',
      );
      _assertTransparentBorderlessBox(
        tester,
        find.byKey(const Key('browser_item_category_badge_tine_piano')),
        label: 'browser_item_category_badge_tine_piano',
      );
      _assertTransparentBorderlessBox(
        tester,
        find.byKey(const Key('browser_audition_button_tine_piano')),
        label: 'browser_audition_button_tine_piano',
      );
      _assertTransparentBorderlessBox(
        tester,
        find.byKey(const Key('browser_add_button_tine_piano')),
        label: 'browser_add_button_tine_piano',
      );

      // 3. Arrangement Timeline 32px ruler left column & side-by-side layout
      final scrubBadgeFinder = find.byKey(
        const Key('timeline_scrub_ruler_header_badge'),
      );
      final addCueFinder = find.byKey(
        const Key('timeline_add_marker_header_btn'),
      );
      _assertTransparentBorderlessBox(
        tester,
        scrubBadgeFinder,
        label: 'timeline_scrub_ruler_header_badge',
      );
      _assertTransparentBorderlessBox(
        tester,
        addCueFinder,
        label: 'timeline_add_marker_header_btn',
      );
      if (find
          .byKey(const Key('timeline_master_tempo_lane'))
          .evaluate()
          .isEmpty) {
        await tester.tap(find.byKey(const Key('timeline_tools_overflow_menu')));
        await tester.pumpAndSettle();
        await tester.tap(find.textContaining('Tempo Lane'));
        await tester.pumpAndSettle();
      }
      _assertTransparentBorderlessBox(
        tester,
        find.byKey(const Key('timeline_master_tempo_badge')),
        label: 'timeline_master_tempo_badge',
      );
      _assertTransparentBorderlessBox(
        tester,
        find.byKey(const Key('timeline_time_signature_badge')),
        label: 'timeline_time_signature_badge',
      );

      final scrubRect = tester.getRect(scrubBadgeFinder);
      final cueRect = tester.getRect(addCueFinder);
      expect(
        (scrubRect.center.dy - cueRect.center.dy).abs(),
        lessThan(1.0),
        reason:
            'timeline_scrub_ruler_header_badge and timeline_add_marker_header_btn must sit side-by-side in a single 32px row',
      );
      expect(
        cueRect.left,
        greaterThanOrEqualTo(scrubRect.right - 1.0),
        reason:
            'timeline_add_marker_header_btn must be positioned to the right of timeline_scrub_ruler_header_badge',
      );

      final rulerLeftColFinder = find.ancestor(
        of: scrubBadgeFinder,
        matching: find.byWidgetPredicate(
          (Widget w) => w is Container && w.constraints?.maxHeight == 32.0,
        ),
      );
      expect(
        rulerLeftColFinder,
        findsWidgets,
        reason: '_buildRulerLeftColumn Container must have height 32.0px',
      );
      expect(
        tester.getSize(rulerLeftColFinder.first).height,
        closeTo(32.0, 1e-3),
      );

      // 4. InteractiveArrangementClipCard inner clip header badges borderless styling
      final firstClip = controller.arrangementClips.first;
      _assertTransparentBorderlessBox(
        tester,
        find.byKey(Key('clip_header_title_badge_${firstClip.clipId}')).first,
        label: 'clip_header_title_badge_${firstClip.clipId}',
      );
      _assertTransparentBorderlessBox(
        tester,
        find.byKey(Key('clip_mute_btn_${firstClip.clipId}')).first,
        label: 'clip_mute_btn_${firstClip.clipId}',
      );
      _assertTransparentBorderlessBox(
        tester,
        find.byKey(Key('clip_duplicate_btn_${firstClip.clipId}')).first,
        label: 'clip_duplicate_btn_${firstClip.clipId}',
      );

      // Also mount a wide genuinely-polymetric clip (5/4 on 4/4 song, >= 280px) so clip_polymeter_badge_* is visible and verified
      final strip = controller.arrangementTrackStrips.first;
      await tester.pumpWidget(
        MaterialApp(
          home: Scaffold(
            body: Center(
              child: SizedBox(
                width: 420.0,
                height: 84.0,
                child: InteractiveArrangementClipCard(
                  controller: controller,
                  strip: strip,
                  clip: firstClip.copyWith(polymeterBadge: '5/4'),
                  timelineTotalWidth: 1200.0,
                  totalTimelineBeats: 16.0,
                  trackRowHeight: 84.0,
                  visibleWidth: 420.0,
                ),
              ),
            ),
          ),
        ),
      );
      await tester.pump();
      expect(tester.takeException(), isNull);
      _assertTransparentBorderlessBox(
        tester,
        find.byKey(Key('clip_polymeter_badge_${firstClip.clipId}')),
        label: 'clip_polymeter_badge_${firstClip.clipId}',
      );
    },
  );
}
