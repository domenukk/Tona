import 'dart:io';

import 'package:flutter/material.dart';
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

TonaRustBridge _openIsolatedBridge(String prefix) {
  final dir = Directory.systemTemp.createTempSync('tona_${prefix}_');
  addTearDown(() {
    if (dir.existsSync()) {
      dir.deleteSync(recursive: true);
    }
  });
  return TonaRustBridge.open(storageDirPath: dir.path);
}

void main() {
  setUpAll(() async {
    TestWidgetsFlutterBinding.ensureInitialized();
    await loadRealTestFonts();
  });

  group(
    'M33.4 Top Bar Live Promotion, Click-to-Type BPM, & Empty-Lane Clip Creation',
    () {
      testWidgets(
        '1. Live is directly tappable in top_bar_view_switcher without opening More, and click-to-type BPM commits exact tempo',
        (WidgetTester tester) async {
          _configureViewport(tester, const Size(1440, 900));

          final controller = TonaStudioController(
            bridge: _openIsolatedBridge('m33_4_live_and_bpm'),
            webAudioDriver: _SilentWebAudioDriver(),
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

          // 1. Live is directly inside top_bar_view_switcher (Arrange | Live | Mix | Code)
          final liveInSwitcher = find.descendant(
            of: find.byKey(const Key('top_bar_view_switcher')),
            matching: find.byKey(const Key('view_switcher_live')),
          );
          expect(liveInSwitcher, findsOneWidget);
          expect(controller.sessionMatrixMode, isFalse);

          await tester.tap(liveInSwitcher);
          await tester.pumpAndSettle();
          expect(controller.sessionMatrixMode, isTrue);
          expect(
            find.byKey(const Key('center_primary_live_view')),
            findsOneWidget,
          );

          // Return to Arrange directly
          await tester.tap(find.byKey(const Key('view_switcher_arrange')));
          await tester.pumpAndSettle();
          expect(controller.sessionMatrixMode, isFalse);
          expect(
            find.byKey(const Key('center_primary_arrange_timeline')),
            findsOneWidget,
          );

          // 2. Click-to-type BPM updates controller.transport.bpm
          final bpmFieldFinder = find.byKey(const Key('top_bar_bpm_field'));
          expect(bpmFieldFinder, findsOneWidget);

          await tester.tap(bpmFieldFinder);
          await tester.pump(const Duration(milliseconds: 350));

          final bpmInputFinder = find.byKey(const Key('top_bar_bpm_input'));
          expect(bpmInputFinder, findsOneWidget);

          await tester.enterText(bpmInputFinder, '142.5');
          await tester.testTextInput.receiveAction(TextInputAction.done);
          await tester.pumpAndSettle();

          expect(controller.transport.bpm, closeTo(142.5, 0.05));
          expect(find.text('142.5 BPM'), findsOneWidget);

          // Double-tap resets BPM to 120.0
          await tester.tap(bpmFieldFinder);
          await tester.pump(const Duration(milliseconds: 40));
          await tester.tap(bpmFieldFinder);
          await tester.pump(const Duration(milliseconds: 350));
          expect(controller.transport.bpm, closeTo(120.0, 0.05));
        },
      );

      testWidgets(
        '2. Pencil single-click and Pointer double-tap on empty Arrange track lane snap to bar boundary and create new clips, and multi-clip duplicate iterates selectedClipIds',
        (WidgetTester tester) async {
          _configureViewport(tester, const Size(1440, 900));

          final controller = TonaStudioController(
            bridge: _openIsolatedBridge('m33_4_empty_lane_clip_create'),
            webAudioDriver: _SilentWebAudioDriver(),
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

          final targetStrip = controller.arrangementTrackStrips.first;
          final trackId = targetStrip.trackId;
          final initialClips = controller.clipsForTrack(trackId);
          final initialCount = initialClips.length;
          double maxEndBeat = 0.0;
          for (final c in initialClips) {
            if (c.startBeat + c.lengthBeats > maxEndBeat) {
              maxEndBeat = c.startBeat + c.lengthBeats;
            }
          }

          // Scroll timeline so empty grid space past maxEndBeat is visible in viewport
          final emptyBarStartBeat = ((maxEndBeat / 4.0).ceil() + 1) * 4.0;
          controller.arranger.scrollToBeat(emptyBarStartBeat - 4.0);
          await tester.pumpAndSettle();

          final emptyGridFinder = find.byKey(
            Key('timeline_empty_lane_grid_$trackId'),
          );
          expect(emptyGridFinder, findsOneWidget);
          final gridRect = tester.getRect(emptyGridFinder);
          final pxPerBeat = controller.arranger.pxPerBeat;

          // 1. Pencil tool single-click at (emptyBarStartBeat + 1.3 beats) -> snaps to active timeline grid
          controller.selectEditTool('pencil');
          await tester.pump();

          final expectedPencilBeat = controller.arranger.snapBeatToGrid(
            emptyBarStartBeat + 1.3,
            magneticSnapEnabled: controller.magneticSnapEnabled,
          );
          final pencilTapPos = Offset(
            gridRect.left + (4.0 + 1.3) * pxPerBeat,
            gridRect.center.dy,
          );
          await tester.tapAt(pencilTapPos);
          await tester.pump(const Duration(milliseconds: 350));

          final afterPencilClips = controller.clipsForTrack(trackId);
          expect(afterPencilClips.length, equals(initialCount + 1));
          final createdByPencil = afterPencilClips.last;
          expect(createdByPencil.startBeat, closeTo(expectedPencilBeat, 0.01));
          expect(controller.activeClipId, equals(createdByPencil.clipId));

          // 2. Pointer tool double-tap at (emptyBarStartBeat + 8.0 + 2.1 beats) -> snaps to active timeline grid
          controller.selectEditTool('pointer');
          await tester.pump();

          final expectedDoubleTapBeat = controller.arranger.snapBeatToGrid(
            emptyBarStartBeat + 8.0 + 2.1,
            magneticSnapEnabled: controller.magneticSnapEnabled,
          );
          final currentGridRect = tester.getRect(emptyGridFinder);
          final doubleTapPos = Offset(
            currentGridRect.left + (12.0 + 2.1) * pxPerBeat,
            currentGridRect.center.dy,
          );
          await tester.tapAt(doubleTapPos);
          await tester.pump(const Duration(milliseconds: 50));
          await tester.tapAt(doubleTapPos);
          await tester.pump(const Duration(milliseconds: 350));

          final afterDoubleTapClips = controller.clipsForTrack(trackId);
          expect(afterDoubleTapClips.length, equals(initialCount + 2));
          final createdByDoubleTap = afterDoubleTapClips.last;
          expect(
            createdByDoubleTap.startBeat,
            closeTo(expectedDoubleTapBeat, 0.01),
          );
          expect(controller.activeClipId, equals(createdByDoubleTap.clipId));

          // 3. Multi-clip selection duplicate iterates selectedClipIds
          controller.selectAllClips();
          final totalBeforeMultiDup = controller.arrangementTrackStrips
              .fold<int>(
                0,
                (int sum, s) =>
                    sum + controller.clipsForTrack(s.trackId).length,
              );
          expect(controller.selectedClipIds.length, greaterThanOrEqualTo(2));
          expect(controller.arranger.duplicateSelectedClips(), isTrue);
          final totalAfterMultiDup = controller.arrangementTrackStrips
              .fold<int>(
                0,
                (int sum, s) =>
                    sum + controller.clipsForTrack(s.trackId).length,
              );
          expect(
            totalAfterMultiDup,
            greaterThan(totalBeforeMultiDup + 1),
            reason:
                'duplicateSelectedClips must duplicate all selectedClipIds, not only 1 activeClipId',
          );
        },
      );
    },
  );
}
