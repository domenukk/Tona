import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:tona/src/core/protocol/studio_protocol.g.dart';
import 'package:tona/src/features/studio/automation_lanes_view.dart';

void main() {
  group('M3.8 AutomationLanesView Widget Tests', () {
    _testCollapsibleLanes();
    _testPointCrudAndNaturalUnits();
    _testMidpointCurveTensionAndChips();
  });
}

void _testCollapsibleLanes() {
  testWidgets('Renders collapsible lanes for parameters (cutoff, gain, bpm)', (
    WidgetTester tester,
  ) async {
    final lanes = <AutomationLaneData>[
      AutomationLaneData(
        laneId: 0,
        parameterPath: 'lead.lpf.cutoff',
        unit: AutomationUnit.hz,
        minValue: 20.0,
        maxValue: 20000.0,
        defaultValue: 1000.0,
        points: <AutomationPointData>[
          const AutomationPointData(
            beat: 1.0,
            value: 200.0,
            curveType: '#smooth',
            tension: 0.0,
          ),
          const AutomationPointData(
            beat: 5.0,
            value: 4000.0,
            curveType: '#smooth',
            tension: 0.0,
          ),
        ],
      ),
      AutomationLaneData(
        laneId: 1,
        parameterPath: 'lead.gain',
        unit: AutomationUnit.db,
        minValue: -60.0,
        maxValue: 12.0,
        defaultValue: 0.0,
        points: <AutomationPointData>[
          const AutomationPointData(
            beat: 0.0,
            value: 0.0,
            curveType: '#lin',
            tension: 0.0,
          ),
        ],
      ),
      AutomationLaneData(
        laneId: 2,
        parameterPath: 'bpm',
        unit: AutomationUnit.bpm,
        minValue: 40.0,
        maxValue: 240.0,
        defaultValue: 120.0,
        points: <AutomationPointData>[
          const AutomationPointData(
            beat: 0.0,
            value: 120.0,
            curveType: '#step',
            tension: 0.0,
          ),
        ],
      ),
    ];

    await tester.pumpWidget(
      MaterialApp(
        home: Scaffold(
          body: SizedBox(
            width: 800,
            height: 600,
            child: AutomationLanesView(
              trackId: const TrackId(1),
              totalTimelineBeats: 32.0,
              lanes: lanes,
            ),
          ),
        ),
      ),
    );
    await tester.pumpAndSettle();

    expect(find.text('lead.lpf.cutoff'), findsOneWidget);
    expect(find.text('lead.gain'), findsOneWidget);
    expect(find.text('bpm'), findsOneWidget);

    final collapseBtn = find.byKey(const ValueKey<String>('collapse_toggle_0'));
    expect(collapseBtn, findsOneWidget);

    await tester.tap(collapseBtn);
    await tester.pumpAndSettle();

    await tester.tap(collapseBtn);
    await tester.pumpAndSettle();
  });
}

void _testPointCrudAndNaturalUnits() {
  testWidgets(
    'Double click adds point, dragging moves point in natural units, delete point',
    (WidgetTester tester) async {
      StudioIntent? postedIntent;
      final lane = AutomationLaneData(
        laneId: 0,
        parameterPath: 'lead.lpf.cutoff',
        unit: AutomationUnit.hz,
        minValue: 20.0,
        maxValue: 20000.0,
        defaultValue: 1000.0,
        points: <AutomationPointData>[
          const AutomationPointData(
            beat: 1.0,
            value: 200.0,
            curveType: '#smooth',
            tension: 0.0,
          ),
          const AutomationPointData(
            beat: 5.0,
            value: 4000.0,
            curveType: '#smooth',
            tension: 0.0,
          ),
        ],
      );

      await tester.pumpWidget(
        MaterialApp(
          home: Scaffold(
            body: SizedBox(
              width: 800,
              height: 400,
              child: AutomationLanesView(
                trackId: const TrackId(1),
                totalTimelineBeats: 16.0,
                lanes: <AutomationLaneData>[lane],
                onIntent: (StudioIntent intent) {
                  postedIntent = intent;
                },
              ),
            ),
          ),
        ),
      );
      await tester.pumpAndSettle();

      final canvasFinder = find.byKey(
        const ValueKey<String>('automation_canvas_0'),
      );
      expect(canvasFinder, findsOneWidget);

      await tester.tap(canvasFinder);
      await tester.pump(const Duration(milliseconds: 50));
      await tester.tap(canvasFinder);
      await tester.pumpAndSettle();

      expect(postedIntent, isA<StudioIntentUpsertAutomationPoint>());

      final pointHandle0 = find.byKey(
        const ValueKey<String>('point_handle_0_0'),
      );
      expect(pointHandle0, findsOneWidget);

      await tester.drag(pointHandle0, const Offset(30.0, -20.0));
      await tester.pumpAndSettle();

      expect(postedIntent, isA<StudioIntentMoveAutomationPoint>());

      final deleteBtn = find.byKey(const ValueKey<String>('delete_point_0_0'));
      expect(deleteBtn, findsOneWidget);
      await tester.tap(deleteBtn);
      await tester.pumpAndSettle();

      expect(postedIntent, isA<StudioIntentDeleteAutomationPoint>());
    },
  );
}

void _testMidpointCurveTensionAndChips() {
  testWidgets(
    'Dragging segment midpoint modifies curve tension and changes curve type',
    (WidgetTester tester) async {
      StudioIntent? postedIntent;
      final lane = AutomationLaneData(
        laneId: 0,
        parameterPath: 'lead.lpf.cutoff',
        unit: AutomationUnit.hz,
        minValue: 20.0,
        maxValue: 20000.0,
        defaultValue: 1000.0,
        points: <AutomationPointData>[
          const AutomationPointData(
            beat: 1.0,
            value: 200.0,
            curveType: '#smooth',
            tension: 0.0,
          ),
          const AutomationPointData(
            beat: 5.0,
            value: 4000.0,
            curveType: '#smooth',
            tension: 0.0,
          ),
        ],
      );

      await tester.pumpWidget(
        MaterialApp(
          home: Scaffold(
            body: SizedBox(
              width: 800,
              height: 400,
              child: AutomationLanesView(
                trackId: const TrackId(1),
                totalTimelineBeats: 16.0,
                lanes: <AutomationLaneData>[lane],
                onIntent: (StudioIntent intent) {
                  postedIntent = intent;
                },
              ),
            ),
          ),
        ),
      );
      await tester.pumpAndSettle();

      final midHandle = find.byKey(
        const ValueKey<String>('midpoint_handle_0_0'),
      );
      expect(midHandle, findsOneWidget);

      await tester.drag(midHandle, const Offset(0.0, -30.0));
      await tester.pumpAndSettle();

      expect(postedIntent, isA<StudioIntentSetAutomationCurve>());
      final curveIntent = postedIntent as StudioIntentSetAutomationCurve;
      expect(curveIntent.segmentIndex, 0);
      expect(curveIntent.tension, isNot(0.0));

      final expChip = find.byKey(
        const ValueKey<String>('curve_type_chip_0_#exp'),
      );
      expect(expChip, findsOneWidget);
      await tester.tap(expChip);
      await tester.pumpAndSettle();

      expect(postedIntent, isA<StudioIntentSetAutomationCurve>());
      final expIntent = postedIntent as StudioIntentSetAutomationCurve;
      expect(expIntent.curveType, '#exp');
    },
  );
}
