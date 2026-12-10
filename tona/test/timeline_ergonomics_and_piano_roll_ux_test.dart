import 'dart:io';

import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:tona/src/core/bridge/tona_rust_bridge.dart';
import 'package:tona/src/core/constants/app_constants.dart';
import 'package:tona/src/core/view_models/arranger_view_model.dart'
    show ClipDragGestureKind;
import 'package:tona/src/core/widgets/horizontal_edge_fade_mask.dart';
import 'package:tona/src/features/sequencer/piano_roll_and_drums_panel.dart';
import 'package:tona/src/features/studio/center_arrangement_timeline.dart';

TonaStudioController _createTestController({String? script}) {
  final dir = Directory.systemTemp.createTempSync('tona_ux_test_');
  addTearDown(() {
    if (dir.existsSync()) dir.deleteSync(recursive: true);
  });
  final controller = TonaStudioController(
    bridge: TonaRustBridge.open(storageDirPath: dir.path),
    initialIsPlaying: false,
  );
  if (script != null) {
    controller.loadScript(script);
  }
  return controller;
}

void main() {
  test(
    'automation overlay defaults off and zero-delta clip drags leave revision and source unchanged',
    () {
      final controller = _createTestController(
        script: AppConstants.defaultStarterScript,
      );
      addTearDown(controller.dispose);

      expect(controller.automationLanesExpanded, isFalse);

      final revBefore = controller.revision;
      final codeBefore = controller.sourceCode;
      final clip = controller.clipsForTrack('sub').first;

      controller.arranger.beginDragGeometry(
        clipId: clip.clipId,
        kind: ClipDragGestureKind.move,
        startBeat: clip.startBeat,
        startDur: clip.durationBeats,
        startOffset: clip.slipOffsetBeats,
        startX: 100.0,
        startY: 100.0,
        trackId: 'sub',
      );
      controller.arranger.endDragGeometry(commit: true);
      expect(controller.revision, equals(revBefore));
      expect(controller.sourceCode, equals(codeBefore));

      controller.arranger.beginDragGeometry(
        clipId: clip.clipId,
        kind: ClipDragGestureKind.trimEnd,
        startBeat: clip.startBeat,
        startDur: clip.durationBeats,
        startOffset: clip.slipOffsetBeats,
        startX: 200.0,
        startY: 100.0,
        trackId: 'sub',
      );
      controller.arranger.endDragGeometry(commit: true);
      expect(controller.revision, equals(revBefore));
      expect(controller.sourceCode, equals(codeBefore));
    },
  );

  testWidgets(
    'razor button toggles cleanly when playhead is outside clip and splits when inside',
    (WidgetTester tester) async {
      await tester.binding.setSurfaceSize(const Size(1280, 720));
      addTearDown(() => tester.binding.setSurfaceSize(null));

      final controller = _createTestController(
        script: AppConstants.defaultStarterScript,
      );
      addTearDown(controller.dispose);

      final subClipsBefore = controller.clipsForTrack('sub');
      final initialCount = subClipsBefore.length;
      final firstClip = subClipsBefore.first;
      controller.selectArrangementClip(firstClip.clipId, trackId: 'sub');
      controller.seekToBeat(firstClip.startBeat);

      await tester.pumpWidget(
        MaterialApp(
          home: Scaffold(
            body: SizedBox(
              width: 1200,
              height: 520,
              child: CenterArrangementTimeline(
                controller: controller,
                studioTheme: controller.themeManager.theme,
              ),
            ),
          ),
        ),
      );
      await tester.pumpAndSettle();

      final splitBtn = find.byKey(const Key('timeline_split_clip_btn'));
      expect(splitBtn, findsOneWidget);

      await tester.tap(splitBtn);
      await tester.pumpAndSettle();
      expect(controller.activeEditTool, equals('razor'));
      expect(controller.clipsForTrack('sub').length, equals(initialCount));

      await tester.tap(splitBtn);
      await tester.pumpAndSettle();
      expect(controller.activeEditTool, equals('pointer'));
      expect(controller.clipsForTrack('sub').length, equals(initialCount));

      controller.seekToBeat(firstClip.startBeat + 4.0);
      await tester.pumpAndSettle();
      await tester.tap(splitBtn);
      await tester.pumpAndSettle();
      expect(controller.clipsForTrack('sub').length, greaterThan(initialCount));
    },
  );

  testWidgets(
    'crossfade handle ignores sub-threshold 2px jitter and snaps deliberate drags',
    (WidgetTester tester) async {
      await tester.binding.setSurfaceSize(const Size(1280, 720));
      addTearDown(() => tester.binding.setSurfaceSize(null));

      final controller = _createTestController(
        script: AppConstants.defaultStarterScript,
      );
      addTearDown(controller.dispose);

      final hatClips = controller.clipsForTrack('hat');
      expect(hatClips.length, greaterThanOrEqualTo(2));
      final handleFinder = find.byKey(
        Key(
          'clip_crossfade_handle_${hatClips[0].clipId}_${hatClips[1].clipId}',
        ),
      );

      await tester.pumpWidget(
        MaterialApp(
          home: Scaffold(
            body: SizedBox(
              width: 1200,
              height: 520,
              child: CenterArrangementTimeline(
                controller: controller,
                studioTheme: controller.themeManager.theme,
              ),
            ),
          ),
        ),
      );
      await tester.pumpAndSettle();
      expect(handleFinder, findsOneWidget);

      await tester.drag(handleFinder, const Offset(2.0, 0.0));
      await tester.pumpAndSettle();
      expect(controller.clipsForTrack('hat')[0].fadeOutBeats, equals(0.0));
      expect(controller.clipsForTrack('hat')[1].fadeInBeats, equals(0.0));

      await tester.drag(handleFinder, const Offset(28.0, 0.0));
      await tester.pumpAndSettle();
      final snappedFade = controller.clipsForTrack('hat')[0].fadeOutBeats;
      expect(snappedFade, greaterThan(0.0));
      expect(
        (snappedFade * 16.0 - (snappedFade * 16.0).round()).abs(),
        lessThan(1e-4),
      );
    },
  );

  testWidgets(
    'double-clicking anywhere in empty Piano Roll creates a clip on the selected melodic track',
    (WidgetTester tester) async {
      await tester.binding.setSurfaceSize(const Size(1280, 720));
      addTearDown(() => tester.binding.setSurfaceSize(null));

      final controller = _createTestController(
        script: '''
bpm: 128
sub = PolySynth(waveform: #sine)
''',
      );
      addTearDown(controller.dispose);
      controller.selectTrackByIndex(0);

      await tester.pumpWidget(
        MaterialApp(
          home: Scaffold(
            body: SizedBox(
              width: 900,
              height: 360,
              child: PianoRollTouchStudio(controller: controller),
            ),
          ),
        ),
      );
      await tester.pumpAndSettle();

      final badgeFinder = find.byKey(const Key('piano_roll_empty_state_badge'));
      expect(badgeFinder, findsOneWidget);
      final badgeRect = tester.getRect(badgeFinder);
      final outsidePoint = Offset(badgeRect.left - 80.0, badgeRect.top - 40.0);

      await tester.tapAt(outsidePoint);
      await tester.pump(const Duration(milliseconds: 50));
      await tester.tapAt(outsidePoint);
      await tester.pumpAndSettle();

      expect(controller.clipsForTrack('sub'), isNotEmpty);
    },
  );

  testWidgets(
    'HorizontalEdgeFadeMask applies ShaderMask only when trailing overflow exists and updates on scroll and resize',
    (WidgetTester tester) async {
      final scrollController = ScrollController();
      addTearDown(scrollController.dispose);
      double viewportWidth = 120.0;
      late StateSetter outerSetState;

      await tester.pumpWidget(
        MaterialApp(
          home: Scaffold(
            body: StatefulBuilder(
              builder: (BuildContext context, StateSetter setState) {
                outerSetState = setState;
                return SizedBox(
                  width: viewportWidth,
                  height: 32.0,
                  child: HorizontalEdgeFadeMask(
                    child: SingleChildScrollView(
                      controller: scrollController,
                      scrollDirection: Axis.horizontal,
                      child: const SizedBox(width: 240.0, height: 32.0),
                    ),
                  ),
                );
              },
            ),
          ),
        ),
      );
      await tester.pumpAndSettle();

      // Overflowing at scroll offset 0: ShaderMask active.
      expect(find.byType(ShaderMask), findsOneWidget);

      // Scrolled all the way to the trailing edge: ShaderMask cleared and offset preserved.
      final maxExtent = scrollController.position.maxScrollExtent;
      scrollController.jumpTo(maxExtent);
      await tester.pumpAndSettle();
      expect(scrollController.offset, equals(maxExtent));
      expect(find.byType(ShaderMask), findsNothing);

      // Scrolled back to 0: ShaderMask returns.
      scrollController.jumpTo(0.0);
      await tester.pumpAndSettle();
      expect(find.byType(ShaderMask), findsOneWidget);

      // Expanded viewport fits full content: ShaderMask cleared without layout error.
      outerSetState(() => viewportWidth = 300.0);
      await tester.pumpAndSettle();
      expect(find.byType(ShaderMask), findsNothing);
    },
  );
}
