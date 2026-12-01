import 'package:flutter/gestures.dart';
import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:tona/main.dart' hide ArrangementOverviewMinimap;
import 'package:tona/src/core/bridge/web_audio/web_audio_driver.dart';
import 'package:tona/src/core/view_models/arranger_view_model.dart';
import 'package:tona/src/features/studio/arrangement_minimap.dart';

import 'test_font_loader.dart';

class _SilentAudioDriver extends WebAudioDriver {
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

void main() {
  setUpAll(() async {
    TestWidgetsFlutterBinding.ensureInitialized();
    await loadRealTestFonts();
  });

  group('ArrangerViewModel Unit Tests', () {
    late TonaStudioController controller;
    late ArrangerViewModel arranger;

    setUp(() async {
      controller = TonaStudioController(
        bridge: TonaRustBridge.open(),
        webAudioDriver: _SilentAudioDriver(),
        initialIsPlaying: false,
      );
      await controller.initialize(
        startTelemetryLoop: false,
        restoreFromDisk: false,
      );
      arranger = controller.arranger;
    });

    tearDown(() {
      controller.dispose();
    });

    test(
      'Default pxPerBeat is 28.0, scrollStartBeat is 0.0, followPlayhead is true',
      () {
        expect(arranger.pxPerBeat, equals(28.0));
        expect(arranger.scrollStartBeat, equals(0.0));
        expect(arranger.followPlayhead, isTrue);
        expect(arranger.verticalTrackScrollOffset, equals(0.0));
      },
    );

    test(
      'zoomAtBeat at bar 9 keeps bar 9 anchored, clamps between 8.0 and 256.0',
      () {
        // Bar 9 starts at beat 32.0 (8 bars * 4 beats/bar).
        const bar9Beat = 32.0;
        final initialPixelX =
            (bar9Beat - arranger.scrollStartBeat) * arranger.pxPerBeat;
        expect(initialPixelX, equals(896.0));

        // Zoom in by factor 2.0: pxPerBeat goes from 28.0 to 56.0
        arranger.zoomAtBeat(bar9Beat, 2.0);
        expect(arranger.pxPerBeat, equals(56.0));
        expect(arranger.scrollStartBeat, equals(16.0));

        final newPixelX =
            (bar9Beat - arranger.scrollStartBeat) * arranger.pxPerBeat;
        expect(newPixelX, equals(initialPixelX));

        // Zoom out to minimum clamp: 8.0
        arranger.zoomAtBeat(0.0, 0.01);
        expect(arranger.pxPerBeat, equals(8.0));

        // Zoom in to maximum clamp: 256.0
        arranger.zoomAtBeat(0.0, 1000.0);
        expect(arranger.pxPerBeat, equals(256.0));
      },
    );

    test('scrollToBeat and scrollByBeats update scrollStartBeat', () {
      expect(arranger.scrollStartBeat, equals(0.0));

      arranger.scrollToBeat(16.0);
      expect(arranger.scrollStartBeat, equals(16.0));

      arranger.scrollByBeats(8.0);
      expect(arranger.scrollStartBeat, equals(24.0));

      arranger.scrollByBeats(-10.0);
      expect(arranger.scrollStartBeat, equals(14.0));

      // Clamping to >= 0.0
      arranger.scrollToBeat(-5.0);
      expect(arranger.scrollStartBeat, equals(0.0));
    });

    test('followPlayhead auto-disengages upon manual user scroll', () {
      expect(arranger.followPlayhead, isTrue);

      // Manual scrollToBeat disengages follow
      arranger.scrollToBeat(20.0, userInitiated: true);
      expect(arranger.scrollStartBeat, equals(20.0));
      expect(arranger.followPlayhead, isFalse);

      // Re-enable follow
      arranger.toggleFollowPlayhead(true);
      expect(arranger.followPlayhead, isTrue);

      // Manual scrollByBeats disengages follow
      arranger.scrollByBeats(4.0, userInitiated: true);
      expect(arranger.scrollStartBeat, equals(24.0));
      expect(arranger.followPlayhead, isFalse);

      // Non-user initiated scroll preserves follow
      arranger.toggleFollowPlayhead(true);
      arranger.scrollToBeat(30.0, userInitiated: false);
      expect(arranger.followPlayhead, isTrue);
    });

    test('updatePlayhead follows playhead when followPlayhead is enabled', () {
      expect(arranger.followPlayhead, isTrue);
      expect(arranger.scrollStartBeat, equals(0.0));

      // Playhead moves forward past viewport (viewportBeats = 32.0)
      arranger.updatePlayhead(48.0, viewportBeats: 32.0);
      expect(arranger.scrollStartBeat, greaterThan(0.0));
      expect(
        48.0 >= arranger.scrollStartBeat &&
            48.0 <= arranger.scrollStartBeat + 32.0,
        isTrue,
      );

      // Disengage followPlayhead and advance playhead
      arranger.toggleFollowPlayhead(false);
      final frozenScroll = arranger.scrollStartBeat;
      arranger.updatePlayhead(100.0, viewportBeats: 32.0);
      expect(arranger.scrollStartBeat, equals(frozenScroll));
    });
  });

  group('M3.6 Widget Tests: Minimap, Ruler, and Timeline', () {
    late TonaStudioController controller;

    setUp(() async {
      controller = TonaStudioController(
        bridge: TonaRustBridge.open(),
        webAudioDriver: _SilentAudioDriver(),
        initialIsPlaying: false,
      );
      await controller.initialize(
        startTelemetryLoop: false,
        restoreFromDisk: false,
      );
    });

    tearDown(() {
      controller.dispose();
    });

    testWidgets(
      'Standalone ArrangementOverviewMinimap renders viewport rect and responds to drag and tap',
      (WidgetTester tester) async {
        _configureViewport(tester, const Size(800, 200));

        double scrolledBeat = 0.0;
        await tester.pumpWidget(
          MaterialApp(
            home: Scaffold(
              body: ArrangementOverviewMinimap(
                scrollStartBeat: 0.0,
                visibleBeats: 32.0,
                totalBeats: 256.0,
                tracks: controller.arrangementTrackStrips,
                clipsForTrack: controller.clipsForTrack,
                onScrollBeatChanged: (double b) => scrolledBeat = b,
                playheadBeat: 16.0,
              ),
            ),
          ),
        );
        await tester.pumpAndSettle();

        expect(
          find.byKey(const Key('arrangement_overview_minimap')),
          findsOneWidget,
        );
        expect(
          find.byKey(const Key('arrangement_minimap_viewport')),
          findsOneWidget,
        );

        // Tap at 50% width -> should scroll toward 128.0 - 16.0 = 112.0
        final minimapFinder = find.byKey(
          const Key('arrangement_overview_minimap'),
        );
        await tester.tap(minimapFinder);
        await tester.pumpAndSettle();
        expect(scrolledBeat, greaterThan(0.0));

        // Drag viewport horizontally
        await tester.drag(minimapFinder, const Offset(50.0, 0.0));
        await tester.pumpAndSettle();
        expect(scrolledBeat, greaterThan(0.0));
      },
    );

    testWidgets(
      'a) Zooming with Ctrl+Wheel at bar 9 keeps bar 9 anchored under cursor, increases pxPerBeat, and reveals 1/16 grid lines',
      (WidgetTester tester) async {
        _configureViewport(tester, const Size(1280, 800));

        await tester.pumpWidget(
          MaterialApp(
            home: Scaffold(
              body: CenterArrangementTimeline(
                controller: controller,
                studioTheme: StudioThemeData.nordicObsidian,
              ),
            ),
          ),
        );
        await tester.pumpAndSettle();

        final timelineFinder = find.byType(CenterArrangementTimeline);
        expect(timelineFinder, findsOneWidget);

        final state = tester.state<CenterArrangementTimelineState>(
          timelineFinder,
        );
        expect(state.pxPerBeat, equals(28.0));
        expect(state.scrollStartBeat, equals(0.0));

        // Bar 9 starts at beat 32.0 (8 bars * 4 beats/bar).
        const bar9Beat = 32.0;
        final initialBar9PixelX =
            (bar9Beat - state.scrollStartBeat) * state.pxPerBeat;
        expect(initialBar9PixelX, equals(896.0));

        // 1. Zoom in anchored at initialBar9PixelX using zoomAtCursor
        state.zoomAtCursor(cursorPixelX: initialBar9PixelX, scaleFactor: 8.0);
        await tester.pumpAndSettle();

        // Verify pxPerBeat increased up to clamp limit (224.0 or 256.0)
        expect(state.pxPerBeat, greaterThan(200.0));
        expect(state.pxPerBeat, lessThanOrEqualTo(256.0));

        // Verify bar 9 remains anchored under cursor (within 1 px tolerance)
        final newBar9PixelX =
            (bar9Beat - state.scrollStartBeat) * state.pxPerBeat;
        expect((newBar9PixelX - initialBar9PixelX).abs(), lessThan(1.0));

        // Verify 1/16 grid lines are revealed
        expect(
          state.finestSubdivision,
          equals(TimelineSubdivision.oneSixteenth),
        );
        expect(
          find.byKey(const Key('timeline_grid_subdivision_1_16')),
          findsWidgets,
        );

        // Also test pointer signal zoom simulation (Ctrl+Wheel)
        final centerTimeline = tester.getCenter(timelineFinder);

        await tester.sendEventToBinding(
          PointerScrollEvent(
            position: centerTimeline,
            scrollDelta: const Offset(0.0, -100.0),
          ),
        );
        await tester.pumpAndSettle();
        // Since clamp is 256, verify it stays within bounds
        expect(state.pxPerBeat, lessThanOrEqualTo(256.0));
      },
    );

    testWidgets('b) Dragging the minimap viewport scrolls across the timeline', (
      WidgetTester tester,
    ) async {
      _configureViewport(tester, const Size(1280, 800));

      await tester.pumpWidget(
        MaterialApp(
          home: Scaffold(
            body: CenterArrangementTimeline(
              controller: controller,
              studioTheme: StudioThemeData.nordicObsidian,
            ),
          ),
        ),
      );
      await tester.pumpAndSettle();

      // Overview minimap is visible by default and toggles cleanly via Timeline Options overflow menu
      expect(
        find.byKey(const Key('arrangement_overview_minimap')),
        findsOneWidget,
      );
      await tester.tap(find.byKey(const Key('timeline_tools_overflow_menu')));
      await tester.pumpAndSettle();
      await tester.tap(find.textContaining('Overview Map'));
      await tester.pumpAndSettle();
      expect(
        find.byKey(const Key('arrangement_overview_minimap')),
        findsNothing,
      );
      await tester.tap(find.byKey(const Key('timeline_tools_overflow_menu')));
      await tester.pumpAndSettle();
      await tester.tap(find.textContaining('Overview Map'));
      await tester.pumpAndSettle();

      expect(
        find.byKey(const Key('arrangement_overview_minimap')),
        findsOneWidget,
      );
      expect(
        find.byKey(const Key('arrangement_minimap_viewport')),
        findsOneWidget,
      );

      final state = tester.state<CenterArrangementTimelineState>(
        find.byType(CenterArrangementTimeline),
      );
      expect(state.scrollStartBeat, equals(0.0));

      // Drag the viewport to the right
      final viewportFinder = find.byKey(
        const Key('arrangement_minimap_viewport'),
      );
      await tester.drag(viewportFinder, const Offset(60.0, 0.0));
      await tester.pumpAndSettle();

      // Verify the timeline horizontal view scrolled forward
      expect(state.scrollStartBeat, greaterThan(0.0));

      // Drag back to the left
      final scrolledBeat = state.scrollStartBeat;
      await tester.drag(viewportFinder, const Offset(-30.0, 0.0));
      await tester.pumpAndSettle();

      expect(state.scrollStartBeat, lessThan(scrolledBeat));
    });

    testWidgets(
      'c) Follow playhead advances viewport when playing, and disengages when user scrolls manually',
      (WidgetTester tester) async {
        _configureViewport(tester, const Size(1280, 800));

        await tester.pumpWidget(
          MaterialApp(
            home: Scaffold(
              body: CenterArrangementTimeline(
                controller: controller,
                studioTheme: StudioThemeData.nordicObsidian,
                followPlayheadInitial: true,
              ),
            ),
          ),
        );
        await tester.pumpAndSettle();

        final state = tester.state<CenterArrangementTimelineState>(
          find.byType(CenterArrangementTimeline),
        );
        expect(state.followPlayhead, isTrue);
        expect(state.scrollStartBeat, equals(0.0));

        // 1. Advance playhead far beyond visible beats (with loop wrap off so beat 64 does not wrap to 0)
        if (controller.transport.loopEnabled) {
          controller.transport.toggleLoop();
        }
        controller.seekToBeat(64.0);
        await tester.pumpAndSettle();

        // Viewport should advance to follow the playhead
        expect(state.scrollStartBeat, greaterThan(0.0));
        expect(state.isBeatVisible(64.0), isTrue);

        // 2. User manually scrolls
        state.panByPixels(-100.0);
        await tester.pumpAndSettle();

        // Follow playhead must auto-disengage!
        expect(state.followPlayhead, isFalse);

        final manualScrollBeat = state.scrollStartBeat;

        // 3. Move playhead again
        controller.seekToBeat(120.0);
        await tester.pumpAndSettle();

        // Scroll should remain at manual position since follow is disengaged
        expect(state.scrollStartBeat, equals(manualScrollBeat));

        // 4. Re-engage follow playhead via Timeline Options overflow menu
        await tester.tap(find.byKey(const Key('timeline_tools_overflow_menu')));
        await tester.pumpAndSettle();
        final followBtn = find.byKey(const Key('timeline_follow_playhead_btn'));
        expect(followBtn, findsOneWidget);
        await tester.tap(followBtn);
        await tester.pumpAndSettle();

        expect(state.followPlayhead, isTrue);
        // Once re-engaged, viewport updates to include the playhead
        expect(state.isBeatVisible(120.0), isTrue);
      },
    );

    testWidgets(
      'd) Ruler adapts subdivisions based on pxPerBeat (4 bars -> 1 bar -> 1 beat -> 1/4 -> 1/16)',
      (WidgetTester tester) async {
        _configureViewport(tester, const Size(1280, 800));

        await tester.pumpWidget(
          MaterialApp(
            home: Scaffold(
              body: CenterArrangementTimeline(
                controller: controller,
                studioTheme: StudioThemeData.nordicObsidian,
              ),
            ),
          ),
        );
        await tester.pumpAndSettle();

        final state = tester.state<CenterArrangementTimelineState>(
          find.byType(CenterArrangementTimeline),
        );

        // 1. Low zoom: pxPerBeat < 16.0 -> fourBars
        controller.arranger.setPxPerBeat(12.0);
        await tester.pumpAndSettle();
        expect(state.finestSubdivision, equals(TimelineSubdivision.fourBars));
        expect(
          find.byKey(const Key('timeline_grid_subdivision_4_bars')),
          findsWidgets,
        );

        // 2. Normal zoom: 16.0 <= pxPerBeat < 40.0 -> oneBar
        controller.arranger.setPxPerBeat(28.0);
        await tester.pumpAndSettle();
        expect(state.finestSubdivision, equals(TimelineSubdivision.oneBar));
        expect(
          find.byKey(const Key('timeline_grid_subdivision_1_bar')),
          findsWidgets,
        );

        // 3. Moderate zoom: 40.0 <= pxPerBeat < 80.0 -> oneBeat
        controller.arranger.setPxPerBeat(60.0);
        await tester.pumpAndSettle();
        expect(state.finestSubdivision, equals(TimelineSubdivision.oneBeat));
        expect(
          find.byKey(const Key('timeline_grid_subdivision_1_beat')),
          findsWidgets,
        );

        // 4. High zoom: 80.0 <= pxPerBeat < 160.0 -> oneQuarter
        controller.arranger.setPxPerBeat(100.0);
        await tester.pumpAndSettle();
        expect(state.finestSubdivision, equals(TimelineSubdivision.oneQuarter));
        expect(
          find.byKey(const Key('timeline_grid_subdivision_1_4')),
          findsWidgets,
        );

        // 5. Maximum zoom: pxPerBeat >= 160.0 -> oneSixteenth
        controller.arranger.setPxPerBeat(200.0);
        await tester.pumpAndSettle();
        expect(
          state.finestSubdivision,
          equals(TimelineSubdivision.oneSixteenth),
        );
        expect(
          find.byKey(const Key('timeline_grid_subdivision_1_16')),
          findsWidgets,
        );

        for (final Element el
            in find
                .byKey(const Key('timeline_grid_subdivision_1_16'))
                .evaluate()) {
          final box = el.renderObject as RenderBox;
          expect(box.size.width, greaterThan(0.0));
          expect(box.size.height, greaterThan(0.0));
        }

        final rulerPaintFinder = find.descendant(
          of: find.byKey(const Key('timeline_ruler_tick_band')),
          matching: find.byType(CustomPaint),
        );
        final rulerPaint = tester.widget<CustomPaint>(rulerPaintFinder.first);
        final rulerPainter = rulerPaint.painter as TimelineRulerPainter;
        expect(
          rulerPainter.finestSubdivision,
          equals(TimelineSubdivision.oneSixteenth),
        );
      },
    );

    testWidgets(
      'e) With timeSignature == 3/4, bar ticks in TimelineRulerPainter and TimelineGridPainter align to 3.0-beat boundaries',
      (WidgetTester tester) async {
        _configureViewport(tester, const Size(1280, 800));
        controller.transport.setTimeSignature('3/4', emitIntent: false);

        await tester.pumpWidget(
          MaterialApp(
            home: Scaffold(
              body: CenterArrangementTimeline(
                controller: controller,
                studioTheme: StudioThemeData.nordicObsidian,
              ),
            ),
          ),
        );
        await tester.pumpAndSettle();

        final rulerPaintFinder = find.descendant(
          of: find.byKey(const Key('timeline_ruler_tick_band')),
          matching: find.byType(CustomPaint),
        );
        final rulerPaint = tester.widget<CustomPaint>(rulerPaintFinder.first);
        final rulerPainter = rulerPaint.painter as TimelineRulerPainter;
        expect(rulerPainter.beatsPerBar, closeTo(3.0, 1e-4));
        final barBeats = rulerPainter.computeBarStartBeats(
          const Size(600.0, 28.0),
        );
        expect(barBeats.take(4).toList(), equals(<double>[0.0, 3.0, 6.0, 9.0]));

        final gridPaintFinder = find.byKey(
          const Key('timeline_grid_subdivision_1_bar'),
        );
        expect(gridPaintFinder, findsWidgets);
        final gridPaint = tester.widget<CustomPaint>(gridPaintFinder.first);
        final gridPainter = gridPaint.painter as TimelineGridPainter;
        expect(gridPainter.beatsPerBar, closeTo(3.0, 1e-4));
      },
    );
  });
}
