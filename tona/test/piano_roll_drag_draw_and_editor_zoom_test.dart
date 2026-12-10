import 'dart:io';

import 'package:flutter/gestures.dart';
import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:tona/src/core/bridge/tona_rust_bridge.dart';
import 'package:tona/src/core/widgets/editor_zoom_surface.dart';
import 'package:tona/src/features/sequencer/piano_roll_and_drums_panel.dart';
import 'package:tona/src/features/sequencer/sampler_chop_panel.dart';
import 'package:tona/src/features/studio/automation_lanes_view.dart';
import 'package:tona/src/features/studio/bottom_detail_tray.dart';

const String _kMelodicAndDrumScript = '''
bpm: 120
root: C4
scale: #major

kick = Drum(#kick)
lead = PolySynth(waveform: #saw)

#main 1bar {
    kick [X _ _ _ X _ _ _ X _ _ _ X _ _ _]
    lead [C4 _ _ _ _ _ _ _ _ _ _ _ _ _ _ _]
}

song {
    #main
}
''';

const String _kSamplerAndAutoScript = '''
bpm: 120
root: C4
scale: #minor

lead = PolySynth(waveform: #saw, cutoff: 1200hz)
lead [C4 _ E4 _ G4 _ _ _]
lead.cutoff 400hz -> 3200hz over 2bars
brk = Sample("drum_break_120bpm.wav", slices: 8)
brk [0 1 2 3 4 5 6 7]
''';

const Size _kDesktopViewport = Size(1280.0, 720.0);
const double _kWheelNotchUp = -100.0;
const double _kWheelNotchDown = 100.0;

TonaStudioController _createController(String script) {
  final dir = Directory.systemTemp.createTempSync('tona_pr_zoom_test_');
  addTearDown(() {
    if (dir.existsSync()) dir.deleteSync(recursive: true);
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
  tester.view.physicalSize = _kDesktopViewport;
  tester.view.devicePixelRatio = 1.0;
  addTearDown(() {
    tester.view.resetPhysicalSize();
    tester.view.resetDevicePixelRatio();
  });
}

Future<void> _sendWheel(
  WidgetTester tester,
  Offset position,
  Offset scrollDelta,
) async {
  tester.binding.handlePointerEvent(
    PointerScrollEvent(position: position, scrollDelta: scrollDelta),
  );
  await tester.pump();
}

Future<void> _withKeyHeld(
  WidgetTester tester,
  LogicalKeyboardKey key,
  Future<void> Function() body,
) async {
  await tester.sendKeyDownEvent(key);
  try {
    await body();
  } finally {
    await tester.sendKeyUpEvent(key);
  }
}

void main() {
  group('Pure drag-draw & zoom helpers', () {
    test(
      'computePianoRollDrawnNoteSpan handles forward, backward, single-cell, and clamped drags',
      () {
        final single = computePianoRollDrawnNoteSpan(
          anchorStepIndex: 4,
          localDx: 12.0,
          stepWidthPx: 40.0,
          totalSteps: 16,
        );
        expect(single.startStep, 4);
        expect(single.durationSteps, 1);

        final forward = computePianoRollDrawnNoteSpan(
          anchorStepIndex: 2,
          localDx: 135.0,
          stepWidthPx: 40.0,
          totalSteps: 16,
        );
        expect(forward.startStep, 2);
        expect(forward.durationSteps, 4);

        final backward = computePianoRollDrawnNoteSpan(
          anchorStepIndex: 5,
          localDx: -65.0,
          stepWidthPx: 40.0,
          totalSteps: 16,
        );
        expect(backward.startStep, 3);
        expect(backward.durationSteps, 3);

        final clampedRight = computePianoRollDrawnNoteSpan(
          anchorStepIndex: 13,
          localDx: 400.0,
          stepWidthPx: 40.0,
          totalSteps: 16,
        );
        expect(clampedRight.startStep, 13);
        expect(clampedRight.durationSteps, 3);

        final clampedLeft = computePianoRollDrawnNoteSpan(
          anchorStepIndex: 1,
          localDx: -400.0,
          stepWidthPx: 40.0,
          totalSteps: 16,
        );
        expect(clampedLeft.startStep, 0);
        expect(clampedLeft.durationSteps, 2);
      },
    );

    test(
      'computeWheelZoomScaleFactor and computeAnchoredScrollOffset preserve anchor',
      () {
        expect(
          computeWheelZoomScaleFactor(_kWheelNotchUp),
          closeTo(kEditorWheelZoomBase, 1e-6),
        );
        expect(
          computeWheelZoomScaleFactor(_kWheelNotchDown),
          closeTo(1.0 / kEditorWheelZoomBase, 1e-6),
        );
        final finePinch = computeWheelZoomScaleFactor(-10.0);
        expect(finePinch, greaterThan(1.0));
        expect(finePinch, lessThan(1.05));

        const viewport = 800.0;
        const cursor = 300.0;
        const oldZoom = 2.0;
        const newZoom = 4.0;
        const oldOffset = 200.0;
        final nextOffset = computeAnchoredScrollOffset(
          currentOffset: oldOffset,
          cursorPixel: cursor,
          oldZoom: oldZoom,
          newZoom: newZoom,
          viewportExtent: viewport,
        );
        const oldFrac = (oldOffset + cursor) / (viewport * oldZoom);
        final newFrac = (nextOffset + cursor) / (viewport * newZoom);
        expect(newFrac, closeTo(oldFrac, 1e-6));
      },
    );
  });

  group('EditorZoomSurface pointer dispatch', () {
    testWidgets(
      'Ctrl+wheel zooms horizontally and suppresses inner ListView scroll; Alt+wheel zooms vertically; Shift+wheel pans; pinch scales',
      (WidgetTester tester) async {
        final vScroll = ScrollController(initialScrollOffset: 100.0);
        addTearDown(vScroll.dispose);
        final hZooms = <(double, double)>[];
        final vZooms = <(double, double)>[];
        final hPans = <double>[];

        await tester.pumpWidget(
          MaterialApp(
            home: Scaffold(
              body: SizedBox(
                width: 400.0,
                height: 200.0,
                child: EditorZoomSurface(
                  leftGutterWidth: 50.0,
                  onHorizontalZoom: (double x, double f) => hZooms.add((x, f)),
                  onVerticalZoom: (double y, double f) => vZooms.add((y, f)),
                  onHorizontalPan: hPans.add,
                  child: ListView.builder(
                    controller: vScroll,
                    itemExtent: 40.0,
                    itemCount: 30,
                    itemBuilder:
                        (_, int i) =>
                            SizedBox(height: 40.0, child: Text('R$i')),
                  ),
                ),
              ),
            ),
          ),
        );
        const pos = Offset(200.0, 100.0);

        await _withKeyHeld(tester, LogicalKeyboardKey.controlLeft, () async {
          await _sendWheel(tester, pos, const Offset(0.0, _kWheelNotchUp));
        });
        expect(hZooms, hasLength(1));
        expect(hZooms.first.$1, closeTo(150.0, 1e-6));
        expect(hZooms.first.$2, closeTo(kEditorWheelZoomBase, 1e-6));
        expect(vScroll.offset, closeTo(100.0, 0.5));

        await _withKeyHeld(tester, LogicalKeyboardKey.altLeft, () async {
          await _sendWheel(tester, pos, const Offset(0.0, _kWheelNotchUp));
        });
        expect(vZooms, hasLength(1));
        expect(vZooms.first.$2, closeTo(kEditorWheelVerticalZoomBase, 1e-6));
        expect(vScroll.offset, closeTo(100.0, 0.5));

        await _withKeyHeld(tester, LogicalKeyboardKey.shiftLeft, () async {
          await _sendWheel(tester, pos, const Offset(0.0, 60.0));
        });
        expect(hPans, equals(<double>[-60.0]));
        expect(vScroll.offset, closeTo(100.0, 0.5));

        tester.binding.handlePointerEvent(
          const PointerPanZoomStartEvent(position: pos, pointer: 7),
        );
        tester.binding.handlePointerEvent(
          const PointerPanZoomUpdateEvent(
            position: pos,
            pointer: 7,
            scale: 1.5,
          ),
        );
        tester.binding.handlePointerEvent(
          const PointerPanZoomEndEvent(position: pos, pointer: 7),
        );
        await tester.pump();
        expect(hZooms, hasLength(2));
        expect(hZooms.last.$2, closeTo(1.5, 1e-6));
      },
    );

    testWidgets(
      'Alt+wheel falls back to horizontal zoom when no vertical zoom callback exists',
      (WidgetTester tester) async {
        final hZooms = <double>[];
        await tester.pumpWidget(
          MaterialApp(
            home: Scaffold(
              body: SizedBox(
                width: 300.0,
                height: 120.0,
                child: EditorZoomSurface(
                  onHorizontalZoom: (_, double f) => hZooms.add(f),
                  child: const SizedBox.expand(),
                ),
              ),
            ),
          ),
        );
        await _withKeyHeld(tester, LogicalKeyboardKey.altLeft, () async {
          await _sendWheel(
            tester,
            const Offset(120.0, 60.0),
            const Offset(0.0, _kWheelNotchUp),
          );
        });
        expect(hZooms, hasLength(1));
        expect(hZooms.first, closeTo(kEditorWheelZoomBase, 1e-6));
      },
    );
  });

  group('Piano Roll drag-to-draw longer notes & cursor-anchored zoom', () {
    testWidgets(
      'click-and-drag right draws a 4-step sustained note with live ghost preview, and drag left draws backward',
      (WidgetTester tester) async {
        await _setViewport(tester);
        final controller = _createController(_kMelodicAndDrumScript);

        await tester.pumpWidget(
          MaterialApp(
            home: Scaffold(
              body: SizedBox(
                width: 1280.0,
                height: 420.0,
                child: PianoRollTouchStudio(controller: controller),
              ),
            ),
          ),
        );
        await tester.pumpAndSettle();

        final step2 = find.byKey(const Key('piano_roll_cell_0_2_C4'));
        final step5 = find.byKey(const Key('piano_roll_cell_0_5_C4'));
        expect(step2, findsOneWidget);
        expect(step5, findsOneWidget);

        final start = tester.getCenter(step2);
        final end = tester.getCenter(step5);
        final gesture = await tester.startGesture(
          start,
          kind: PointerDeviceKind.mouse,
        );
        await gesture.moveTo(Offset(start.dx + 12.0, start.dy));
        await tester.pump();
        await gesture.moveTo(end);
        await tester.pump();

        expect(
          find.byKey(const Key('piano_roll_live_drag_ghost_note')),
          findsOneWidget,
        );
        expect(find.textContaining(':4'), findsWidgets);

        await gesture.up();
        await tester.pumpAndSettle();

        final seqAfterRight = controller.lens.melodicSequences.first;
        final drawnRight = seqAfterRight.steps[2];
        expect(drawnRight.isRest, isFalse);
        expect(drawnRight.pitches.any((p) => p.noteName == 'C4'), isTrue);
        final rightDur =
            drawnRight.pitches
                .firstWhere((p) => p.noteName == 'C4')
                .durationSteps ??
            drawnRight.durationSteps;
        expect(rightDur, closeTo(4.0, 0.05));

        // Backward drag from step 12 to step 10 inserts a 3-step note at step 10.
        final step12 = find.byKey(const Key('piano_roll_cell_0_12_C4'));
        final step10 = find.byKey(const Key('piano_roll_cell_0_10_C4'));
        final backGesture = await tester.startGesture(
          tester.getCenter(step12),
          kind: PointerDeviceKind.mouse,
        );
        await backGesture.moveTo(tester.getCenter(step10));
        await tester.pump();
        await backGesture.up();
        await tester.pumpAndSettle();

        final seqAfterLeft = controller.lens.melodicSequences.first;
        final drawnLeft = seqAfterLeft.steps[10];
        expect(drawnLeft.isRest, isFalse);
        expect(drawnLeft.pitches.any((p) => p.noteName == 'C4'), isTrue);
        final leftDur =
            drawnLeft.pitches
                .firstWhere((p) => p.noteName == 'C4')
                .durationSteps ??
            drawnLeft.durationSteps;
        expect(leftDur, closeTo(3.0, 0.05));
      },
    );

    testWidgets(
      'Ctrl+wheel zooms past 3x, ruler vertical drag zooms, drag-draw still works while zoomed, and Ctrl+0 resets',
      (WidgetTester tester) async {
        await _setViewport(tester);
        final controller = _createController(_kMelodicAndDrumScript);

        await tester.pumpWidget(
          MaterialApp(
            home: Scaffold(
              body: SizedBox(
                width: 1280.0,
                height: 420.0,
                child: PianoRollTouchStudio(controller: controller),
              ),
            ),
          ),
        );
        await tester.pumpAndSettle();

        final surface = find.byKey(const Key('piano_roll_zoom_surface'));
        expect(surface, findsOneWidget);
        expect(
          find.byKey(const Key('piano_roll_horizontal_scroll')),
          findsNothing,
        );

        final center = tester.getCenter(surface);
        // 6 notches of 1.25x = ~3.81x (exceeds legacy 3.0x cap).
        await _withKeyHeld(tester, LogicalKeyboardKey.controlLeft, () async {
          for (int i = 0; i < 6; i++) {
            await _sendWheel(tester, center, const Offset(0.0, _kWheelNotchUp));
          }
        });
        await tester.pumpAndSettle();

        final hScrollFinder = find.byKey(
          const Key('piano_roll_horizontal_scroll'),
        );
        expect(hScrollFinder, findsOneWidget);
        final hScroll = tester.widget<SingleChildScrollView>(hScrollFinder);
        final contentWidth = (hScroll.child as SizedBox).width ?? 0.0;
        const viewportWidth = 1280.0 - kPianoKeyboardColumnWidth;
        expect(contentWidth, greaterThan(viewportWidth * 3.5));
        // Cursor-anchored zoom at viewport center shifts scroll offset past 0.
        expect(hScroll.controller?.offset ?? 0.0, greaterThan(100.0));

        // Reset with Ctrl+0 after focusing the visible ruler center.
        final ruler = find.byKey(const Key('piano_roll_ruler_drag_zoom'));
        await tester.tapAt(tester.getCenter(ruler));
        await tester.pump();
        await _withKeyHeld(tester, LogicalKeyboardKey.controlLeft, () async {
          await tester.sendKeyDownEvent(LogicalKeyboardKey.digit0);
          await tester.sendKeyUpEvent(LogicalKeyboardKey.digit0);
        });
        await tester.pumpAndSettle();
        expect(hScrollFinder, findsNothing);

        // Ableton-style vertical drag downward on the beat ruler zooms in.
        final rulerStart = tester.getCenter(ruler);
        final rulerDrag = await tester.startGesture(
          rulerStart,
          kind: PointerDeviceKind.mouse,
        );
        for (int step = 1; step <= 4; step++) {
          await rulerDrag.moveTo(
            Offset(rulerStart.dx, rulerStart.dy + step * 25.0),
          );
          await tester.pump();
        }
        await rulerDrag.up();
        await tester.pumpAndSettle();
        expect(hScrollFinder, findsOneWidget);

        // Scroll back to bar 1 and confirm drag-draw works while zoomed (no marquee).
        tester
            .widget<SingleChildScrollView>(hScrollFinder)
            .controller
            ?.jumpTo(0.0);
        await tester.pumpAndSettle();
        final step2 = find.byKey(const Key('piano_roll_cell_0_2_C4'));
        final step4 = find.byKey(const Key('piano_roll_cell_0_4_C4'));
        expect(step2, findsOneWidget);
        expect(step4, findsOneWidget);
        final draw = await tester.startGesture(
          tester.getCenter(step2),
          kind: PointerDeviceKind.mouse,
        );
        await draw.moveTo(tester.getCenter(step4));
        await tester.pump();
        expect(find.byKey(const Key('piano_roll_marquee_box')), findsNothing);
        await draw.up();
        await tester.pumpAndSettle();
        final drawn = controller.lens.melodicSequences.first.steps[2];
        expect(drawn.isRest, isFalse);
        final dur =
            drawn.pitches.firstWhere((p) => p.noteName == 'C4').durationSteps ??
            drawn.durationSteps;
        expect(dur, closeTo(3.0, 0.05));

        // Alt+wheel zooms pitch row height vertically.
        final beforeRowH =
            tester
                .getSize(find.byKey(const Key('piano_roll_cell_0_0_C4')))
                .height;
        await _withKeyHeld(tester, LogicalKeyboardKey.altLeft, () async {
          for (int i = 0; i < 4; i++) {
            await _sendWheel(tester, center, const Offset(0.0, _kWheelNotchUp));
          }
        });
        await tester.pumpAndSettle();
        final afterRowH =
            tester
                .getSize(find.byKey(const Key('piano_roll_cell_0_0_C4')))
                .height;
        expect(afterRowH, greaterThan(beforeRowH));
      },
    );
  });

  group('Sampler, Automation, and Drum Matrix zoom', () {
    testWidgets(
      'Sampler waveform zooms past 400% via Ctrl+wheel and zoom scrollbar scrubs horizontally',
      (WidgetTester tester) async {
        await _setViewport(tester);
        final controller = _createController(_kSamplerAndAutoScript);
        await tester.pumpWidget(
          MaterialApp(
            home: Scaffold(
              body: SizedBox(
                width: 1280.0,
                height: 360.0,
                child: BottomDetailTray(
                  controller: controller,
                  defaultHeight: 360.0,
                  initialTab: BottomDetailTab.audio,
                ),
              ),
            ),
          ),
        );
        await tester.pumpAndSettle();

        final zoomSurface = find.byKey(
          const Key('sampler_waveform_zoom_surface'),
        );
        expect(zoomSurface, findsOneWidget);
        final center = tester.getCenter(zoomSurface);

        // 8 notches of 1.25x = ~5.96x (596%, past the legacy 400% cap).
        await _withKeyHeld(tester, LogicalKeyboardKey.controlLeft, () async {
          for (int i = 0; i < 8; i++) {
            await _sendWheel(tester, center, const Offset(0.0, _kWheelNotchUp));
          }
        });
        await tester.pumpAndSettle();

        expect(
          find.byKey(const Key('sampler_waveform_horizontal_scroll')),
          findsOneWidget,
        );
        final panel = tester.widget<SamplerChopStudioPanel>(
          find.byType(SamplerChopStudioPanel),
        );
        expect(panel.zoomFactor, greaterThan(5.0));

        // Tapping near the right side of the scrollbar scrubs offset rightward.
        final scrollbar = find.byKey(
          const Key('sampler_waveform_zoom_scrollbar'),
        );
        expect(scrollbar, findsOneWidget);
        final barRect = tester.getRect(scrollbar);
        await tester.tapAt(Offset(barRect.right - 8.0, barRect.center.dy));
        await tester.pumpAndSettle();

        final scrollView = tester.widget<SingleChildScrollView>(
          find.byKey(const Key('sampler_waveform_horizontal_scroll')),
        );
        expect(scrollView.controller?.offset ?? 0.0, greaterThan(100.0));
      },
    );

    testWidgets(
      'Automation detail tab zooms via Ctrl+wheel and toolbar reset button',
      (WidgetTester tester) async {
        await _setViewport(tester);
        final controller = _createController(_kSamplerAndAutoScript);
        await tester.pumpWidget(
          MaterialApp(
            home: Scaffold(
              body: SizedBox(
                width: 1280.0,
                height: 320.0,
                child: BottomDetailTray(
                  controller: controller,
                  defaultHeight: 320.0,
                  initialTab: BottomDetailTab.automation,
                ),
              ),
            ),
          ),
        );
        await tester.pumpAndSettle();

        final beforeView = tester.widget<AutomationLanesView>(
          find.byType(AutomationLanesView),
        );
        expect(beforeView.pxPerBeat, isNull);

        final zoomSurface = find.byKey(
          const Key('automation_canvas_zoom_surface'),
        );
        expect(zoomSurface, findsOneWidget);
        await _withKeyHeld(tester, LogicalKeyboardKey.controlLeft, () async {
          await _sendWheel(
            tester,
            tester.getCenter(zoomSurface),
            const Offset(0.0, _kWheelNotchUp),
          );
          await _sendWheel(
            tester,
            tester.getCenter(zoomSurface),
            const Offset(0.0, _kWheelNotchUp),
          );
        });
        await tester.pumpAndSettle();

        final zoomedView = tester.widget<AutomationLanesView>(
          find.byType(AutomationLanesView),
        );
        expect(zoomedView.pxPerBeat, isNotNull);
        expect(zoomedView.pxPerBeat, greaterThan(0.0));

        await tester.tap(
          find.byKey(BottomDetailTrayKeys.automationZoomResetBtn),
        );
        await tester.pumpAndSettle();
        final resetView = tester.widget<AutomationLanesView>(
          find.byType(AutomationLanesView),
        );
        expect(resetView.pxPerBeat, isNull);
        expect(resetView.scrollStartBeat, closeTo(0.0, 1e-6));
      },
    );

    testWidgets(
      'Drum Matrix zooms horizontally via Ctrl+wheel and resets on badge double-tap',
      (WidgetTester tester) async {
        await _setViewport(tester);
        final controller = _createController(_kMelodicAndDrumScript);
        await tester.pumpWidget(
          MaterialApp(
            home: Scaffold(
              body: SizedBox(
                width: 1280.0,
                height: 320.0,
                child: DrumMatrixTouchStudio(controller: controller),
              ),
            ),
          ),
        );
        await tester.pumpAndSettle();

        expect(
          find.byKey(const Key('drum_matrix_horizontal_scroll')),
          findsNothing,
        );
        final surface = find.byKey(const Key('drum_matrix_zoom_surface'));
        expect(surface, findsOneWidget);

        await _withKeyHeld(tester, LogicalKeyboardKey.controlLeft, () async {
          await _sendWheel(
            tester,
            tester.getCenter(surface),
            const Offset(0.0, _kWheelNotchUp),
          );
          await _sendWheel(
            tester,
            tester.getCenter(surface),
            const Offset(0.0, _kWheelNotchUp),
          );
        });
        await tester.pumpAndSettle();
        expect(
          find.byKey(const Key('drum_matrix_horizontal_scroll')),
          findsOneWidget,
        );

        final badge = find.byKey(const Key('drum_matrix_title_badge'));
        await tester.tap(badge);
        await tester.pump(const Duration(milliseconds: 50));
        await tester.tap(badge);
        await tester.pumpAndSettle();
        expect(
          find.byKey(const Key('drum_matrix_horizontal_scroll')),
          findsNothing,
        );
      },
    );
  });
}
