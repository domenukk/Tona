import 'dart:io';

import 'package:flutter/foundation.dart';
import 'package:flutter/gestures.dart';
import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:tona/main.dart';
import 'package:tona/src/features/studio/mobile_pad_performance_view.dart';
import 'package:tona/src/features/studio/track_header_column.dart';

TonaStudioController _createIsolatedController() {
  final dir = Directory.systemTemp.createTempSync('tona_scrollbar_test_');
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
  return controller;
}

Finder _findAnyScrollbarDescendant(Finder ancestor) => find.descendant(
  of: ancestor,
  matching: find.byWidgetPredicate(
    (Widget widget) => widget is RawScrollbar || widget is Scrollbar,
  ),
);

void main() {
  testWidgets(
    'code editor line-number gutter never mounts a desktop/web scrollbar overlay',
    (WidgetTester tester) async {
      debugDefaultTargetPlatformOverride = TargetPlatform.linux;
      try {
        final controller = _createIsolatedController();
        final longScript = List<String>.generate(
          60,
          (int i) =>
              '// line ${i + 1}\nsub_${i + 1} = PolySynth(cutoff: 1.2khz)',
        ).join('\n');
        controller.updateSourceCode(longScript);

        await tester.pumpWidget(
          MaterialApp(
            theme: ThemeData(platform: TargetPlatform.linux),
            home: Scaffold(
              body: SizedBox(
                width: 640,
                height: 300,
                child: TonaCodeEditorPanel(controller: controller),
              ),
            ),
          ),
        );
        await tester.pump();

        final gutterListFinder = find.ancestor(
          of: find.byKey(const Key('editor_gutter_row_1')),
          matching: find.byType(ListView),
        );
        expect(gutterListFinder, findsOneWidget);

        expect(
          _findAnyScrollbarDescendant(gutterListFinder),
          findsNothing,
          reason:
              'Line-number gutter must not paint an overlay scrollbar over line digits',
        );

        final gutterBox = find.byKey(const Key('editor_line_number_gutter'));
        expect(gutterBox, findsOneWidget);
        final gutterCenter = tester.getCenter(gutterBox);
        final pointer = TestPointer(1, PointerDeviceKind.mouse);
        await tester.sendEventToBinding(pointer.hover(gutterCenter));
        await tester.sendEventToBinding(
          pointer.scroll(const Offset(0.0, 96.0)),
        );
        await tester.pump();

        final textField = tester.widget<TextField>(
          find.byKey(AppConstants.codeEditorTextFieldKey),
        );
        expect(textField.scrollController!.offset, greaterThan(0.0));
        expect(
          _findAnyScrollbarDescendant(gutterListFinder),
          findsNothing,
          reason:
              'Scrolling via gutter wheel must never show a gutter scrollbar',
        );
      } finally {
        debugDefaultTargetPlatformOverride = null;
      }
    },
  );

  testWidgets(
    'track header column never mounts a duplicate desktop/web scrollbar overlay',
    (WidgetTester tester) async {
      debugDefaultTargetPlatformOverride = TargetPlatform.linux;
      try {
        final controller = _createIsolatedController();
        final scrollController = ScrollController();
        addTearDown(scrollController.dispose);
        final strips = List<ArrangementTrackStrip>.generate(
          12,
          (int i) => ArrangementTrackStrip(
            trackId: 'track_$i',
            name: 'Track ${i + 1}',
            color: AppConstants.accentCyan,
            volumeDb: 0.0,
            pan: 0.0,
            isMuted: false,
            isSoloed: false,
            isArmed: false,
            sendADb: -60.0,
            sendBDb: -60.0,
            peakLevelL: 0.0,
            peakLevelR: 0.0,
            activePeerTouchHalo: null,
          ),
        );

        await tester.pumpWidget(
          MaterialApp(
            theme: ThemeData(platform: TargetPlatform.linux),
            home: Scaffold(
              body: SizedBox(
                width: 220,
                height: 240,
                child: TrackHeaderColumn(
                  tracks: strips,
                  controller: controller,
                  scrollController: scrollController,
                  headerWidth: 200,
                  selectedIndex: 0,
                  expandedTrackId: null,
                  onToggleMute: (_) {},
                  onToggleSolo: (_) {},
                  onToggleAutomation: (_) {},
                ),
              ),
            ),
          ),
        );
        await tester.pump();

        final headerScrollFinder = find.byKey(
          const Key('track_header_scroll_view'),
        );
        expect(headerScrollFinder, findsOneWidget);
        expect(
          _findAnyScrollbarDescendant(headerScrollFinder),
          findsNothing,
          reason:
              'Synchronized track header column must not paint a scrollbar over track controls',
        );
      } finally {
        debugDefaultTargetPlatformOverride = null;
      }
    },
  );

  testWidgets(
    'piano roll velocity lane suppresses duplicate horizontal scrollbars on desktop/web',
    (WidgetTester tester) async {
      debugDefaultTargetPlatformOverride = TargetPlatform.linux;
      try {
        final controller = _createIsolatedController();
        final hScroll = ScrollController();
        addTearDown(hScroll.dispose);
        const seq = MelodicSequenceLens(
          sequenceIndex: 0,
          instrumentId: 'lead',
          methodName: 'play',
          sectionName: 'main',
          stepDurationBeats: 0.25,
          arraySpan: SourceByteSpan(
            startByte: 0,
            endByte: 10,
            line: 1,
            column: 1,
          ),
          steps: <PianoRollStep>[
            PianoRollStep(
              stepIndex: 0,
              isRest: false,
              pitches: <PianoRollPitch>[
                PianoRollPitch(noteName: 'C4', midi: 60, freqHz: 261.63),
              ],
              chordSymbol: null,
              velocity: 0.8,
              durationSteps: 1.0,
              probability: 1.0,
            ),
          ],
        );

        await tester.pumpWidget(
          MaterialApp(
            theme: ThemeData(platform: TargetPlatform.linux),
            home: Scaffold(
              body: SizedBox(
                width: 480,
                height: 160,
                child: DawVelocityAndArticulationLane(
                  seq: seq,
                  controller: controller,
                  horizontalScrollController: hScroll,
                  horizontalZoom: 2.0,
                ),
              ),
            ),
          ),
        );
        await tester.pump();

        expect(
          _findAnyScrollbarDescendant(
            find.byType(DawVelocityAndArticulationLane),
          ),
          findsNothing,
          reason:
              'Velocity lane header strip and synced stalk row must not paint duplicate scrollbars',
        );
      } finally {
        debugDefaultTargetPlatformOverride = null;
      }
    },
  );

  testWidgets('mobile 4x4 pad grid never mounts a scrollbar on desktop/web', (
    WidgetTester tester,
  ) async {
    debugDefaultTargetPlatformOverride = TargetPlatform.linux;
    try {
      final controller = _createIsolatedController();

      await tester.pumpWidget(
        MaterialApp(
          theme: ThemeData(platform: TargetPlatform.linux),
          home: Scaffold(
            body: SizedBox(
              width: 420,
              height: 540,
              child: MobilePadPerformanceView(
                controller: controller,
                onPadTriggered: (_, _, _) {},
                onOpenDeviceDrawer: () {},
              ),
            ),
          ),
        ),
      );
      await tester.pump();

      final gridFinder = find.byType(GridView);
      expect(gridFinder, findsOneWidget);
      expect(_findAnyScrollbarDescendant(gridFinder), findsNothing);
    } finally {
      debugDefaultTargetPlatformOverride = null;
    }
  });

  testWidgets(
    'TonaStudioScrollBehavior suppresses NeverScrollableScrollPhysics scrollbars while preserving normal vertical scrollbars',
    (WidgetTester tester) async {
      debugDefaultTargetPlatformOverride = TargetPlatform.linux;
      try {
        await tester.pumpWidget(
          MaterialApp(
            scrollBehavior: const TonaStudioScrollBehavior(),
            theme: ThemeData(
              platform: TargetPlatform.linux,
              scrollbarTheme: buildTonaScrollbarTheme(AppConstants.accentCyan),
            ),
            home: Scaffold(
              body: Column(
                children: <Widget>[
                  SizedBox(
                    key: const Key('never_scroll_box'),
                    height: 80,
                    child: ListView(
                      physics: const NeverScrollableScrollPhysics(),
                      children: const <Widget>[
                        SizedBox(height: 200, child: Text('Non-scrollable')),
                      ],
                    ),
                  ),
                  SizedBox(
                    key: const Key('normal_scroll_box'),
                    height: 80,
                    child: ListView(
                      children: const <Widget>[
                        SizedBox(height: 200, child: Text('Scrollable')),
                      ],
                    ),
                  ),
                ],
              ),
            ),
          ),
        );
        await tester.pump();

        expect(
          _findAnyScrollbarDescendant(
            find.byKey(const Key('never_scroll_box')),
          ),
          findsNothing,
        );
        expect(
          _findAnyScrollbarDescendant(
            find.byKey(const Key('normal_scroll_box')),
          ),
          findsWidgets,
        );
      } finally {
        debugDefaultTargetPlatformOverride = null;
      }
    },
  );
}
