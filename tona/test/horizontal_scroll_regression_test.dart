import 'dart:io';

import 'package:flutter/gestures.dart';
import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:tona/main.dart';
import 'package:tona/src/core/widgets/tactile_log_fader.dart';
import 'package:tona/src/core/widgets/tactile_rotary_knob.dart';
import 'package:tona/src/features/live_arranger/live_scene_clip_launcher_grid.dart';
import 'package:tona/src/features/sequencer/piano_roll_and_drums_panel.dart';
import 'package:tona/src/features/studio/center_arrangement_timeline.dart';
import 'package:tona/src/features/studio/hardware_device_rack_strip.dart';

const Size _kStudioViewport = Size(1440.0, 900.0);

String _buildMultiTrackLongSongScript() {
  final tracks = List<String>.generate(
    16,
    (int i) => 'trk_${i + 1} = PolySynth(waveform: #saw, cutoff: 1200hz)',
  ).join('\n');
  final patterns = List<String>.generate(
    16,
    (int i) => '    trk_${i + 1} [C4 _ E4 _ G4 _ B4 _ | C5 _ G4 _ E4 _ C4 _]',
  ).join('\n');
  final sections = List<String>.generate(
    12,
    (int i) => '#sec_${i + 1} 8bars {\n$patterns\n}',
  ).join('\n\n');
  final songOrder = List<String>.generate(
    12,
    (int i) => '    #sec_${i + 1}',
  ).join('\n');
  return 'bpm: 150\nroot: C4\nscale: #major\n\n$tracks\n\n$sections\n\nsong {\n$songOrder\n}\n';
}

TonaStudioController _createController(String script) {
  final dir = Directory.systemTemp.createTempSync('tona_hscroll_test_');
  addTearDown(() {
    if (dir.existsSync()) {
      dir.deleteSync(recursive: true);
    }
  });
  final controller = TonaStudioController(
    bridge: TonaRustBridge.open(storageDirPath: dir.path),
    initialIsPlaying: false,
  );
  addTearDown(controller.dispose);
  controller.loadScript(script);
  return controller;
}

Future<void> _setViewport(WidgetTester tester) async {
  tester.view.physicalSize = _kStudioViewport;
  tester.view.devicePixelRatio = 1.0;
  addTearDown(() {
    tester.view.resetPhysicalSize();
    tester.view.resetDevicePixelRatio();
  });
}

Future<void> _sendTrackpadScroll(
  WidgetTester tester,
  Offset position,
  Offset scrollDelta,
) async {
  tester.binding.handlePointerEvent(
    PointerScrollEvent(position: position, scrollDelta: scrollDelta),
  );
  await tester.pump();
}

void main() {
  testWidgets(
    'CenterArrangementTimeline scrolls horizontally on real trackpad swipe with non-zero dy without vertical wobble',
    (WidgetTester tester) async {
      await _setViewport(tester);
      final controller = _createController(_buildMultiTrackLongSongScript());
      final vScroll = ScrollController();
      addTearDown(vScroll.dispose);

      await tester.pumpWidget(
        MaterialApp(
          scrollBehavior: const TonaStudioScrollBehavior(),
          home: Scaffold(
            body: CenterArrangementTimeline(
              controller: controller,
              studioTheme: controller.themeManager.theme,
              scrollController: vScroll,
            ),
          ),
        ),
      );
      await tester.pumpAndSettle();

      expect(controller.arranger.scrollStartBeat, 0.0);
      expect(vScroll.hasClients, isTrue);
      expect(vScroll.position.maxScrollExtent, greaterThan(0.0));

      final timelineCenter = tester.getCenter(
        find.byKey(const Key('center_stage_multitrack_timeline')),
      );

      // Real trackpad horizontal swipe: large dx (+220 px) with realistic minor dy (+3.5 px).
      await _sendTrackpadScroll(
        tester,
        timelineCenter,
        const Offset(220.0, 3.5),
      );
      expect(
        controller.arranger.scrollStartBeat,
        greaterThan(4.0),
        reason:
            'Horizontal trackpad swipe with non-zero dy must pan timeline right instead of being swallowed by vertical ListView',
      );
      expect(
        vScroll.offset,
        0.0,
        reason:
            'Predominantly horizontal swipe must not cause vertical track-row jitter',
      );

      final scrolledRightBeat = controller.arranger.scrollStartBeat;

      // Swipe back left with minor negative dy (-2.5 px).
      await _sendTrackpadScroll(
        tester,
        timelineCenter,
        const Offset(-140.0, -2.5),
      );
      expect(controller.arranger.scrollStartBeat, lessThan(scrolledRightBeat));

      // Diagonal two-finger pan (dy dominant, dx also non-zero) pans BOTH axes smoothly.
      final prevBeat = controller.arranger.scrollStartBeat;
      await _sendTrackpadScroll(
        tester,
        timelineCenter,
        const Offset(112.0, 180.0),
      );
      expect(vScroll.offset, greaterThan(100.0));
      expect(controller.arranger.scrollStartBeat, greaterThan(prevBeat + 2.0));
    },
  );

  testWidgets(
    'CenterArrangementTimeline renders interactive bottom horizontal scrollbar that drags left and right',
    (WidgetTester tester) async {
      await _setViewport(tester);
      final controller = _createController(_buildMultiTrackLongSongScript());

      await tester.pumpWidget(
        MaterialApp(
          scrollBehavior: const TonaStudioScrollBehavior(),
          home: Scaffold(
            body: CenterArrangementTimeline(
              controller: controller,
              studioTheme: controller.themeManager.theme,
            ),
          ),
        ),
      );
      await tester.pumpAndSettle();

      final barFinder = find.byKey(const Key('timeline_horizontal_scrollbar'));
      expect(barFinder, findsOneWidget);
      expect(controller.arranger.scrollStartBeat, 0.0);

      // Grabbing the thumb off-center must NOT snap-jump on pointer down or drag-start arena win.
      final thumbFinder = find.byKey(
        const Key('timeline_horizontal_scrollbar_thumb'),
      );
      expect(thumbFinder, findsOneWidget);
      final thumbRect = tester.getRect(thumbFinder);
      final offCenterThumbPt = Offset(
        thumbRect.left + thumbRect.width * 0.8,
        thumbRect.center.dy,
      );
      final gesture = await tester.startGesture(offCenterThumbPt);
      await tester.pump();
      expect(
        controller.arranger.scrollStartBeat,
        0.0,
        reason: 'Off-center thumb pointer-down must not snap-jump scroll beat',
      );
      await gesture.moveBy(const Offset(24.0, 0.0));
      await tester.pump();
      final afterFirstMove = controller.arranger.scrollStartBeat;
      expect(afterFirstMove, greaterThan(0.0));
      await gesture.moveBy(const Offset(216.0, 0.0));
      await gesture.up();
      await tester.pump();

      expect(
        controller.arranger.scrollStartBeat,
        greaterThan(12.0),
        reason: 'Dragging bottom horizontal scrollbar thumb must scroll right',
      );
    },
  );

  testWidgets(
    'Zoomed PianoRollAndDrumsPanel scrolls horizontally on real trackpad swipe with non-zero dy',
    (WidgetTester tester) async {
      await _setViewport(tester);
      final controller = _createController(_buildMultiTrackLongSongScript());

      await tester.pumpWidget(
        MaterialApp(
          scrollBehavior: const TonaStudioScrollBehavior(),
          home: Scaffold(
            body: SizedBox(
              width: 960.0,
              height: 280.0,
              child: PianoRollTouchStudio(controller: controller),
            ),
          ),
        ),
      );
      await tester.pumpAndSettle();

      final surface = find.byKey(const Key('piano_roll_zoom_surface'));
      expect(surface, findsOneWidget);
      final center = tester.getCenter(surface);

      // Zoom in horizontally first via Ctrl + wheel up so horizontal scroll becomes active.
      await tester.sendKeyDownEvent(LogicalKeyboardKey.controlLeft);
      await _sendTrackpadScroll(tester, center, const Offset(0.0, -240.0));
      await tester.sendKeyUpEvent(LogicalKeyboardKey.controlLeft);
      await tester.pumpAndSettle();

      final hScrollFinder = find.byKey(
        const Key('piano_roll_horizontal_scroll'),
      );
      expect(hScrollFinder, findsOneWidget);
      final hScrollView = tester.widget<SingleChildScrollView>(hScrollFinder);
      final hCtrl = hScrollView.controller!;
      final beforeOffset = hCtrl.offset;

      // Real trackpad horizontal swipe with non-zero dy over the left piano keyboard
      // gutter (where ONLY vertical _pitchScrollController is under the pointer!)
      // AND over the pitch grid.
      final surfaceRect = tester.getRect(surface);
      final leftKeyboardPos = Offset(
        surfaceRect.left + 16.0,
        surfaceRect.center.dy,
      );
      await _sendTrackpadScroll(
        tester,
        leftKeyboardPos,
        const Offset(160.0, 3.0),
      );
      expect(
        hCtrl.offset,
        greaterThan(beforeOffset + 80.0),
        reason:
            'Zoomed piano roll must scroll horizontally on real trackpad swipe even over vertical pitch rows',
      );
    },
  );

  testWidgets(
    'Unwrapped TonaCodeEditorPanel scrolls horizontally on real trackpad swipe with non-zero dy',
    (WidgetTester tester) async {
      await _setViewport(tester);
      final longUnwrapped = List<String>.generate(
        80,
        (int i) =>
            'trk_${i + 1} = [C4@0.9 _ _ _ E4@0.9 _ _ _ G4@0.9 _ _ _ B4@0.9 _ _ _ C5@0.9 _ _ _ D5@0.9 _ _ _ E5@0.9 _ _ _ F5@0.9 _ _ _ G5@0.9 _ _ _ A5@0.9 _ _ _]',
      ).join('\n');
      final controller = _createController(longUnwrapped);

      await tester.pumpWidget(
        MaterialApp(
          scrollBehavior: const TonaStudioScrollBehavior(),
          home: Scaffold(
            body: SizedBox(
              width: 520.0,
              height: 320.0,
              child: TonaCodeEditorPanel(
                controller: controller,
                initialWordWrap: false,
              ),
            ),
          ),
        ),
      );
      await tester.pumpAndSettle();

      final hScrollFinder = find.byKey(
        const Key('editor_unwrapped_horizontal_scroll'),
      );
      expect(hScrollFinder, findsOneWidget);
      final hCtrl =
          tester.widget<SingleChildScrollView>(hScrollFinder).controller!;
      expect(hCtrl.position.maxScrollExtent, greaterThan(50.0));
      expect(hCtrl.offset, 0.0);

      final editorCenter = tester.getCenter(hScrollFinder);
      await _sendTrackpadScroll(tester, editorCenter, const Offset(180.0, 3.0));
      expect(
        hCtrl.offset,
        greaterThan(80.0),
        reason:
            'Unwrapped code editor must scroll horizontally on trackpad swipe with minor dy instead of being stolen by vertical TextField',
      );
    },
  );

  testWidgets(
    'TactileRotaryKnob and TactileLogFader yield horizontal swipes and Shift+wheel to parent horizontal scroll view',
    (WidgetTester tester) async {
      await _setViewport(tester);
      final hCtrl = ScrollController();
      addTearDown(hCtrl.dispose);
      double knobVal = 0.5;
      double faderDb = 0.0;

      await tester.pumpWidget(
        MaterialApp(
          scrollBehavior: const TonaStudioScrollBehavior(),
          home: Scaffold(
            body: SizedBox(
              width: 260.0,
              height: 220.0,
              child: SingleChildScrollView(
                controller: hCtrl,
                scrollDirection: Axis.horizontal,
                child: Row(
                  children: <Widget>[
                    SizedBox(
                      width: 220.0,
                      child: TactileRotaryKnob(
                        key: const Key('test_knob'),
                        label: 'Cutoff',
                        value: knobVal,
                        min: 0.0,
                        max: 1.0,
                        defaultValue: 0.5,
                        onChanged: (double v) => knobVal = v,
                      ),
                    ),
                    SizedBox(
                      width: 220.0,
                      child: TactileLogFader(
                        key: const Key('test_fader'),
                        label: 'Ch 1',
                        volumeDb: faderDb,
                        onChanged: (double v) => faderDb = v,
                      ),
                    ),
                    const SizedBox(width: 400.0, height: 180.0),
                  ],
                ),
              ),
            ),
          ),
        ),
      );
      await tester.pumpAndSettle();

      final knobCenter = tester.getCenter(find.byKey(const Key('test_knob')));
      await _sendTrackpadScroll(tester, knobCenter, const Offset(140.0, 2.0));
      expect(
        knobVal,
        0.5,
        reason:
            'Horizontal trackpad swipe over knob must not mutate knob value',
      );
      expect(
        hCtrl.offset,
        greaterThan(80.0),
        reason: 'Horizontal trackpad swipe over knob must scroll parent shelf',
      );

      // Shift + vertical wheel over knob must also scroll parent shelf without mutating knob.
      final prevOffset = hCtrl.offset;
      await tester.sendKeyDownEvent(LogicalKeyboardKey.shiftLeft);
      await _sendTrackpadScroll(tester, knobCenter, const Offset(0.0, 120.0));
      await tester.sendKeyUpEvent(LogicalKeyboardKey.shiftLeft);
      expect(knobVal, 0.5);
      expect(hCtrl.offset, greaterThan(prevOffset + 50.0));

      final faderCenter = tester.getCenter(find.byKey(const Key('test_fader')));
      final beforeFaderScroll = hCtrl.offset;
      await _sendTrackpadScroll(tester, faderCenter, const Offset(120.0, 1.5));
      expect(
        faderDb,
        0.0,
        reason:
            'Horizontal trackpad swipe over fader must not mutate fader level',
      );
      expect(hCtrl.offset, greaterThan(beforeFaderScroll + 50.0));
    },
  );

  testWidgets(
    'HardwareDeviceRackStrip scrolls horizontally via unmodified vertical mouse wheel over rack background',
    (WidgetTester tester) async {
      await _setViewport(tester);
      final controller = _createController('''
bpm: 150
lead = PolySynth(waveform: #supersaw, cutoff: 8khz)
    .hpf(220hz)
    .eq(peak1_freq: 1.4khz, peak1_gain: 2db, high_freq: 9khz, high: 3db)
    .chorus(#ensemble, mix: 0.3)
    .stereo_imager(width: 1.6)
    .ping_pong(200ms, mix: 0.3)
    .reverb(#hall, decay: 2.8s, mix: 0.3)
lead [C4 E4 G4 C5]
''');
      controller.selectInstrument('lead');

      await tester.pumpWidget(
        MaterialApp(
          scrollBehavior: const TonaStudioScrollBehavior(),
          home: Scaffold(
            body: SizedBox(
              width: 420.0,
              height: 240.0,
              child: HardwareDeviceRackStrip(
                controller: controller,
                studioTheme: controller.themeManager.theme,
                compactSplitPane: true,
              ),
            ),
          ),
        ),
      );
      await tester.pumpAndSettle();

      final rackScrollFinder = find.byKey(
        const Key('hardware_device_rack_horizontal_scroll'),
      );
      expect(rackScrollFinder, findsOneWidget);
      final rackCtrl =
          tester.widget<SingleChildScrollView>(rackScrollFinder).controller!;
      expect(rackCtrl.position.maxScrollExtent, greaterThan(100.0));
      expect(rackCtrl.offset, 0.0);

      // Hover near top edge of device card header (away from knobs) and use normal vertical mouse wheel!
      final rackRect = tester.getRect(rackScrollFinder);
      final headerPos = Offset(rackRect.left + 40.0, rackRect.top + 10.0);
      await _sendTrackpadScroll(tester, headerPos, const Offset(0.0, 140.0));
      expect(
        rackCtrl.offset,
        greaterThan(60.0),
        reason:
            'Spinning standard vertical mouse wheel over horizontal device rack shelf must scroll left/right',
      );
    },
  );

  testWidgets(
    'LiveSceneClipLauncherGrid scrolls vertically on real vertical trackpad swipe with minor dx drift without trapping inside TonaHorizontalWheelShelf',
    (WidgetTester tester) async {
      await _setViewport(tester);
      final controller = _createController(_buildMultiTrackLongSongScript());

      await tester.pumpWidget(
        MaterialApp(
          scrollBehavior: const TonaStudioScrollBehavior(),
          home: Scaffold(
            body: SizedBox(
              width: 760.0,
              height: 320.0,
              child: LiveSceneClipLauncherGrid(controller: controller),
            ),
          ),
        ),
      );
      await tester.pumpAndSettle();

      final scrollViews =
          tester
              .widgetList<SingleChildScrollView>(
                find.descendant(
                  of: find.byKey(const Key('live_scene_clip_launcher_grid')),
                  matching: find.byType(SingleChildScrollView),
                ),
              )
              .toList();
      final vScroll = scrollViews.firstWhere(
        (SingleChildScrollView s) => s.scrollDirection == Axis.vertical,
      );
      final hScroll = scrollViews.firstWhere(
        (SingleChildScrollView s) =>
            s.scrollDirection == Axis.horizontal && s.controller != null,
      );
      final vPos =
          tester
              .state<ScrollableState>(
                find
                    .descendant(
                      of: find.byWidget(vScroll),
                      matching: find.byType(Scrollable),
                    )
                    .first,
              )
              .position;
      final hCtrl = hScroll.controller!;
      expect(vPos.maxScrollExtent, greaterThan(50.0));
      expect(hCtrl.position.maxScrollExtent, greaterThan(50.0));

      final gridCenter = tester.getCenter(
        find.byKey(const Key('live_scene_clip_launcher_grid')),
      );

      // Vertical-dominant trackpad swipe with realistic minor dx drift (dx = 3.0, dy = 150.0)
      await _sendTrackpadScroll(tester, gridCenter, const Offset(3.0, 150.0));
      expect(
        vPos.pixels,
        greaterThan(60.0),
        reason:
            'Vertical trackpad swipe with minor dx drift must scroll scenes vertically instead of being trapped by inner horizontal shelf',
      );

      // Horizontal-dominant trackpad swipe (dx = 160.0, dy = 3.0) scrolls columns horizontally
      final beforeH = hCtrl.offset;
      await _sendTrackpadScroll(tester, gridCenter, const Offset(160.0, 3.0));
      expect(hCtrl.offset, greaterThan(beforeH + 60.0));
    },
  );
}
