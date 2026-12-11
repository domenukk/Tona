import 'dart:io';

import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:tona/src/core/bridge/tona_rust_bridge.dart';
import 'package:tona/src/core/constants/app_constants.dart';
import 'package:tona/src/core/icons/tona_icons.dart';
import 'package:tona/src/features/editor/tona_code_editor_panel.dart';
import 'package:tona/src/features/studio/docking_layout_engine.dart';
import 'package:tona/src/features/studio/live_studio_app_shell.dart';

import 'test_font_loader.dart';
import 'test_starter_fixtures.dart';

void _configureViewport(WidgetTester tester, Size size) {
  tester.view.physicalSize = size;
  tester.view.devicePixelRatio = 1.0;
  addTearDown(() {
    tester.view.resetPhysicalSize();
    tester.view.resetDevicePixelRatio();
  });
}

TonaRustBridge _openIsolatedBridge(String tag) {
  final baseDir = Directory('../target/m24_5_test_storage');
  baseDir.createSync(recursive: true);
  final dir = baseDir.createTempSync('case_${tag}_');
  addTearDown(() {
    if (dir.existsSync()) {
      dir.deleteSync(recursive: true);
    }
    if (baseDir.existsSync() && baseDir.listSync().isEmpty) {
      baseDir.deleteSync();
    }
  });
  return TonaRustBridge.open(storageDirPath: dir.path);
}

String _badgeText(WidgetTester tester, Finder badgeFinder) {
  final textFinder = find.descendant(
    of: badgeFinder,
    matching: find.byType(Text),
  );
  expect(textFinder, findsOneWidget);
  return tester.widget<Text>(textFinder).data ?? '';
}

Future<void> _scrollInspectorTo(WidgetTester tester, Finder target) async {
  final inspectorScroll =
      find
          .descendant(
            of: find.byKey(RightDockKeys.root),
            matching: find.byType(Scrollable),
          )
          .first;
  await tester.scrollUntilVisible(target, 100.0, scrollable: inspectorScroll);
  await tester.pumpAndSettle();
}

void main() {
  setUpAll(() async {
    TestWidgetsFlutterBinding.ensureInitialized();
    await loadRealTestFonts();
  });

  group(
    'M24.5 (iter497): Honest Right Inspector Sends/Buttons/Resonance, 3-Pane Scrollable Tabs, Tablet Boot-Into-Arrange & Piano Roll Expression Pills',
    () {
      testWidgets(
        '1. LiveStudioRightInspector Track tab defaults Send A/B to -inf dB (-60.0 min thumb) when absent in mix {}, syncs real send levels, keeps unselected [Mute][Solo][Arm][Delete] icons monochrome, and formats normalized Resonance as 15%',
        (WidgetTester tester) async {
          _configureViewport(tester, const Size(1440, 1200));

          final controller = TonaStudioController(
            bridge: _openIsolatedBridge('inspector_truth'),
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

          final trackId = controller.arrangementTrackStrips.first.trackId;
          controller.selectInstrument(trackId);
          controller.dockingEngine.openRightDock(RightDockTab.inspector);
          await tester.pumpAndSettle();

          await tester.tap(find.byKey(RightDockKeys.contextTabTrack));
          await tester.pumpAndSettle();

          // Unselected [Mute] [Solo] [Arm] [Delete] icons are monochrome (secondaryText), coloring only when active.
          final expectedMonochrome =
              controller.themeManager.theme.secondaryText;
          final muteBtn = find.byKey(const Key('inspector_track_mute'));
          final soloBtn = find.byKey(const Key('inspector_track_solo'));
          final armBtn = find.byKey(const Key('inspector_track_arm'));
          final deleteBtn = find.byKey(
            RightDockKeys.inspectorDeleteTrackButton,
          );
          await _scrollInspectorTo(tester, muteBtn);

          for (final btn in <Finder>[muteBtn, soloBtn, armBtn, deleteBtn]) {
            final icon = tester.widget<TonaSvgIcon>(
              find.descendant(of: btn, matching: find.byType(TonaSvgIcon)),
            );
            expect(icon.color, equals(expectedMonochrome));
          }

          await tester.tap(muteBtn);
          await tester.pumpAndSettle();
          final activeMuteIcon = tester.widget<TonaSvgIcon>(
            find.descendant(of: muteBtn, matching: find.byType(TonaSvgIcon)),
          );
          expect(activeMuteIcon.color, isNot(equals(expectedMonochrome)));
          for (final btn in <Finder>[soloBtn, armBtn, deleteBtn]) {
            final icon = tester.widget<TonaSvgIcon>(
              find.descendant(of: btn, matching: find.byType(TonaSvgIcon)),
            );
            expect(icon.color, equals(expectedMonochrome));
          }

          await tester.tap(muteBtn);
          await tester.pumpAndSettle();

          // Starter script has zero send_1/send_2 in mix {} -> both sliders sit at -60.0 (-inf dB).
          final sendAFinder = find.byKey(
            const Key('inspector_track_send_a_slider'),
          );
          final sendBFinder = find.byKey(
            const Key('inspector_track_send_b_slider'),
          );
          await _scrollInspectorTo(tester, sendBFinder);

          Slider sendASlider = tester.widget<Slider>(sendAFinder);
          Slider sendBSlider = tester.widget<Slider>(sendBFinder);
          expect(sendASlider.min, equals(-60.0));
          expect(sendASlider.max, equals(0.0));
          expect(sendASlider.value, equals(-60.0));
          expect(sendBSlider.min, equals(-60.0));
          expect(sendBSlider.max, equals(0.0));
          expect(sendBSlider.value, equals(-60.0));

          expect(
            _badgeText(
              tester,
              find.byKey(const Key('inspector_slider_badge_Send A (Reverb)')),
            ),
            equals('-inf dB'),
          );
          expect(
            _badgeText(
              tester,
              find.byKey(const Key('inspector_slider_badge_Send B (Delay)')),
            ),
            equals('-inf dB'),
          );

          // Updating actual send level on controller.mixer syncs Send A while Send B remains -inf dB.
          controller.setTrackSend(trackId, 0, -14.5);
          await tester.pumpAndSettle();
          sendASlider = tester.widget<Slider>(sendAFinder);
          sendBSlider = tester.widget<Slider>(sendBFinder);
          expect(sendASlider.value, closeTo(-14.5, 0.05));
          expect(
            _badgeText(
              tester,
              find.byKey(const Key('inspector_slider_badge_Send A (Reverb)')),
            ),
            equals('-14.5 dB'),
          );
          expect(sendBSlider.value, equals(-60.0));
          expect(
            _badgeText(
              tester,
              find.byKey(const Key('inspector_slider_badge_Send B (Delay)')),
            ),
            equals('-inf dB'),
          );

          // Normalized 0..1 Resonance formats as percentage ('15%' instead of '0.15').
          controller.updateActiveDeviceResonance(0.15, trackId: trackId);
          await tester.pumpAndSettle();
          final resBadgeFinder = find.byKey(
            const Key('inspector_slider_badge_Resonance'),
          );
          await _scrollInspectorTo(tester, resBadgeFinder);
          expect(_badgeText(tester, resBadgeFinder), equals('15%'));
        },
      );

      testWidgets(
        '2. 3-Pane layout at 1440x900 wraps file tabs in horizontally scrollable SingleChildScrollView inside Expanded without overflowing or colliding with [wrap][format][AI]',
        (WidgetTester tester) async {
          _configureViewport(tester, const Size(1440, 900));

          final controller = TonaStudioController(
            bridge: _openIsolatedBridge('tabs_3pane'),
            initialIsPlaying: false,
          );
          addTearDown(controller.dispose);
          await controller.initialize(
            startTelemetryLoop: false,
            restoreFromDisk: false,
          );
          controller.loadScript(kCompactSixTrackGrooveScript, quantized: false);

          for (final stem in const <String>[
            'sub',
            'lead',
            'kick',
            'snare',
            'hat',
            'clap',
          ]) {
            controller.spawnTrackFile('tracks/$stem.tona');
          }
          controller.selectTrackFile('main.tona');

          await tester.pumpWidget(
            TonaLiveStudioApp(
              controller: controller,
              initialShowCodeEditor: true,
            ),
          );
          await tester.pumpAndSettle();

          // Open Right Inspector as a 3rd pane at 1440x900 (shrinking editorWidth to ~450px).
          controller.dockingEngine.openRightDock(RightDockTab.inspector);
          await tester.pumpAndSettle();
          expect(tester.takeException(), isNull);

          final tabStripFinder = find.byKey(AppConstants.trackFileTabStripKey);
          expect(tabStripFinder, findsOneWidget);
          final scrollViewFinder =
              find
                  .ancestor(
                    of: find.byKey(const Key('track_file_tab_main.tona')),
                    matching: find.byType(SingleChildScrollView),
                  )
                  .first;
          expect(scrollViewFinder, findsOneWidget);
          final viewportRect = tester.getRect(scrollViewFinder);
          final wrapRect = tester.getRect(
            find.byKey(const Key('editor_word_wrap_toggle_button')),
          );
          expect(viewportRect.right, lessThanOrEqualTo(wrapRect.left));

          const expectedFiles = <String>[
            'main.tona',
            'kick.tona',
            'snare.tona',
            'hat.tona',
            'clap.tona',
            'sub.tona',
            'lead.tona',
          ];
          double prevRight = viewportRect.left - 1.0;
          for (final fileName in expectedFiles) {
            final tabRect = tester.getRect(
              find.byKey(Key('track_file_tab_$fileName')),
            );
            expect(tabRect.width, greaterThanOrEqualTo(38.0));
            expect(tabRect.left, greaterThan(prevRight));
            prevRight = tabRect.right;
          }

          final scrollableFinder = find.descendant(
            of: scrollViewFinder,
            matching: find.byType(Scrollable),
          );
          final scrollableState = tester.state<ScrollableState>(
            scrollableFinder,
          );
          expect(scrollableState.position.maxScrollExtent, greaterThan(0.0));

          // Drag horizontally to scroll clap.tona and '+' cleanly into viewport without colliding with [find][wrap][format][AI].
          await tester.drag(
            scrollViewFinder,
            Offset(-(scrollableState.position.maxScrollExtent + 60.0), 0.0),
          );
          await tester.pumpAndSettle();
          expect(tester.takeException(), isNull);
          expect(scrollableState.position.pixels, greaterThan(0.0));
          expect(
            scrollableState.position.pixels,
            closeTo(scrollableState.position.maxScrollExtent, 1.0),
          );

          final clapRect = tester.getRect(
            find.byKey(const Key('track_file_tab_clap.tona')),
          );
          final addBtnFinder = find.byKey(
            const Key('add_workspace_track_file_button'),
          );
          final addRect = tester.getRect(addBtnFinder);
          expect(clapRect.right, lessThanOrEqualTo(viewportRect.right + 0.5));
          expect(addRect.right, lessThanOrEqualTo(viewportRect.right + 0.5));
          expect(addRect.right, lessThanOrEqualTo(wrapRect.left));
        },
      );

      testWidgets(
        '3. Tablet (820x1180) boots into Arrange instead of full-screen Code even with initialShowCodeEditor: true, while honoring <> Code taps and post-boot setCodeDrawerVisible(true)',
        (WidgetTester tester) async {
          _configureViewport(tester, const Size(820, 1180));

          final controller = TonaStudioController(
            bridge: _openIsolatedBridge('tablet_boot'),
            initialIsPlaying: false,
          );
          addTearDown(controller.dispose);
          await controller.initialize(
            startTelemetryLoop: false,
            restoreFromDisk: false,
          );
          controller.loadScript(kCompactSixTrackGrooveScript, quantized: false);

          for (final stem in const <String>[
            'sub',
            'lead',
            'kick',
            'snare',
            'hat',
            'clap',
          ]) {
            controller.spawnTrackFile('tracks/$stem.tona');
          }
          controller.selectTrackFile('main.tona');

          await tester.pumpWidget(
            TonaLiveStudioApp(
              controller: controller,
              initialShowCodeEditor: true,
            ),
          );
          await tester.pumpAndSettle();

          expect(tester.takeException(), isNull);
          expect(controller.codeDrawerVisible, isFalse);
          expect(find.byType(CenterPrimaryWorkspace), findsOneWidget);
          expect(find.byType(CenterArrangementTimeline), findsOneWidget);
          expect(find.byType(TonaCodeEditorPanel), findsNothing);

          // Clicking <> Code opens TonaCodeEditorPanel on Tablet.
          await tester.tap(find.byKey(const Key('view_switcher_code')));
          await tester.pumpAndSettle();
          expect(controller.codeDrawerVisible, isTrue);
          expect(find.byType(TonaCodeEditorPanel), findsOneWidget);

          // Clicking Arrange returns to CenterArrangementTimeline.
          await tester.tap(find.byKey(const Key('view_switcher_arrange')));
          await tester.pumpAndSettle();
          expect(controller.codeDrawerVisible, isFalse);
          expect(find.byType(CenterArrangementTimeline), findsOneWidget);

          // Explicit programmatic setCodeDrawerVisible(true) after boot is preserved.
          controller.setCodeDrawerVisible(true);
          await tester.pumpAndSettle();
          expect(controller.codeDrawerVisible, isTrue);
          expect(find.byType(TonaCodeEditorPanel), findsOneWidget);
        },
      );

      testWidgets(
        '4. Piano Roll expression/gate pills replace misleading 1x with compact property values (90%, 100%, C, 50%, 0st) and cycle step durations (2st -> 3st -> 4st -> 90%)',
        (WidgetTester tester) async {
          _configureViewport(tester, const Size(1440, 1080));

          final controller = TonaStudioController(
            bridge: _openIsolatedBridge('velocity_pills'),
            initialIsPlaying: false,
          );
          addTearDown(controller.dispose);
          await controller.initialize(
            startTelemetryLoop: false,
            restoreFromDisk: false,
          );
          controller.loadScript('''
bpm: 120
sub = Saw().lpf(cutoff: 1.2khz)

#intro 1bar {
    sub [C2@0.9 _ G2@0.8 _  C2@0.85 _ Eb2@0.75 _  C2@0.9 _ G2@0.8 _  Eb2@0.8 _ C2@0.7 _]
}
''', quantized: false);
          controller.dockingEngine.resizeBottomZone(460.0);

          await tester.pumpWidget(
            TonaLiveStudioApp(
              controller: controller,
              initialShowCodeEditor: false,
            ),
          );
          await tester.pumpAndSettle();
          final prTab = find.byKey(
            BottomDetailTrayKeys.patternSubModePianoRoll,
          );
          if (prTab.evaluate().isNotEmpty) {
            await tester.tap(prTab);
            await tester.pump(const Duration(milliseconds: 350));
            await tester.pumpAndSettle();
          }

          final seq = controller.activeMelodicSequence!;
          final activeStep = seq.steps.firstWhere(
            (s) => !s.isRest && !s.isTie && s.durationSteps <= 1.05,
          );
          final pillKey = Key(
            'piano_roll_gate_pill_${seq.sequenceIndex}_${activeStep.stepIndex}',
          );
          final badgeKey = Key(
            'piano_roll_gate_badge_${seq.sequenceIndex}_${activeStep.stepIndex}',
          );

          expect(find.text('1x'), findsNothing);
          final expectedVelLabel = '${(activeStep.velocity * 100).round()}%';
          expect(
            _badgeText(tester, find.byKey(badgeKey)),
            equals(expectedVelLabel),
          );

          // Switch active expression lane across Chance, Pan, Cutoff, MPE Pitch.
          await tester.tap(
            find.byKey(const Key('piano_roll_prop_lane_chance')),
          );
          await tester.pump(const Duration(milliseconds: 350));
          await tester.pumpAndSettle();
          expect(
            _badgeText(tester, find.byKey(badgeKey)),
            equals('${(activeStep.probability * 100).round()}%'),
          );

          await tester.tap(find.byKey(const Key('piano_roll_prop_lane_pan')));
          await tester.pump(const Duration(milliseconds: 350));
          await tester.pumpAndSettle();
          expect(_badgeText(tester, find.byKey(badgeKey)), equals('C'));

          await tester.tap(
            find.byKey(const Key('piano_roll_prop_lane_cutoff')),
          );
          await tester.pump(const Duration(milliseconds: 350));
          await tester.pumpAndSettle();
          expect(_badgeText(tester, find.byKey(badgeKey)), endsWith('%'));

          await tester.tap(
            find.byKey(const Key('piano_roll_prop_lane_mpePitch')),
          );
          await tester.pump(const Duration(milliseconds: 350));
          await tester.pumpAndSettle();
          expect(_badgeText(tester, find.byKey(badgeKey)), equals('0st'));

          // Return to Velocity lane and cycle step duration onTap: 1 -> 2st -> 3st -> 4st -> 1 (expectedVelLabel).
          await tester.tap(
            find.byKey(const Key('piano_roll_prop_lane_velocity')),
          );
          await tester.pump(const Duration(milliseconds: 350));
          await tester.pumpAndSettle();
          expect(
            _badgeText(tester, find.byKey(badgeKey)),
            equals(expectedVelLabel),
          );

          await tester.tap(find.byKey(pillKey));
          await tester.pump(const Duration(milliseconds: 350));
          await tester.pumpAndSettle();
          expect(_badgeText(tester, find.byKey(badgeKey)), equals('2st'));

          await tester.tap(find.byKey(pillKey));
          await tester.pump(const Duration(milliseconds: 350));
          await tester.pumpAndSettle();
          expect(_badgeText(tester, find.byKey(badgeKey)), equals('3st'));

          await tester.tap(find.byKey(pillKey));
          await tester.pump(const Duration(milliseconds: 350));
          await tester.pumpAndSettle();
          expect(_badgeText(tester, find.byKey(badgeKey)), equals('4st'));

          await tester.tap(find.byKey(pillKey));
          await tester.pump(const Duration(milliseconds: 350));
          await tester.pumpAndSettle();
          expect(
            _badgeText(tester, find.byKey(badgeKey)),
            equals(expectedVelLabel),
          );
        },
      );
    },
  );
}
