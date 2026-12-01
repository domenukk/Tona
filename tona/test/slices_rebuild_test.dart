import 'package:flutter/widgets.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:tona/src/core/bridge/tona_studio_slices_part.dart';
import 'package:tona/src/core/protocol/studio_protocol.g.dart';

void main() {
  testWidgets(
    'Granular slice delta rebuilds only listening widget and preserves unaffected panels',
    (tester) async {
      final slices = TonaStudioSliceNotifiers(
        initialWorkspace: const WorkspaceSlice(
          sliceVersion: SliceVersion(1),
          codeText: '// main',
          activeFile: 'main.tona',
        ),
        initialArrangement: const ArrangementSlice(
          sliceVersion: SliceVersion(1),
          clips: <ClipSummary>[],
          markers: <MarkerSummary>[],
          sections: <SectionSummary>[],
        ),
        initialDevices: const DevicesSlice(
          sliceVersion: SliceVersion(1),
          trackDevices: <TrackDevicesEntry>[],
        ),
        initialPatternEditor: const PatternEditorSlice(
          sliceVersion: SliceVersion(1),
          notes: <NoteEntry>[],
          drumPatterns: <DrumPatternEntry>[],
        ),
      );

      int arrangementRebuildCount = 0;
      int patternRebuildCount = 0;
      int devicesRebuildCount = 0;

      await tester.pumpWidget(
        Directionality(
          textDirection: TextDirection.ltr,
          child: Column(
            children: [
              ValueListenableBuilder<ArrangementSlice?>(
                valueListenable: slices.arrangementSliceNotifier,
                builder: (context, slice, child) {
                  arrangementRebuildCount++;
                  return Text('Arrangement: ${slice?.sliceVersion.value}');
                },
              ),
              ValueListenableBuilder<PatternEditorSlice?>(
                valueListenable: slices.patternEditorSliceNotifier,
                builder: (context, slice, child) {
                  patternRebuildCount++;
                  return Text('PatternEditor: ${slice?.sliceVersion.value}');
                },
              ),
              ValueListenableBuilder<DevicesSlice?>(
                valueListenable: slices.devicesSliceNotifier,
                builder: (context, slice, child) {
                  devicesRebuildCount++;
                  return Text('Devices: ${slice?.sliceVersion.value}');
                },
              ),
            ],
          ),
        ),
      );

      expect(arrangementRebuildCount, 1);
      expect(patternRebuildCount, 1);
      expect(devicesRebuildCount, 1);
      expect(find.text('Arrangement: 1'), findsOneWidget);
      expect(find.text('PatternEditor: 1'), findsOneWidget);
      expect(find.text('Devices: 1'), findsOneWidget);

      // Apply delta with ONLY DevicesSlice
      const devicesDelta = StateDelta(
        rev: Rev(2),
        changedSlices: [
          DevicesSlice(
            sliceVersion: SliceVersion(2),
            trackDevices: [
              TrackDevicesEntry(
                trackId: TrackId(1),
                devices: [
                  DeviceEntry(
                    id: DeviceId(10),
                    deviceType: 'synth',
                    slotIndex: 0,
                    bypassed: false,
                    params: [ParamEntry(id: ParamId(1), value: 0.85)],
                  ),
                ],
                modulators: <ModulatorEntry>[],
                automationLanes: <AutomationLaneEntry>[],
              ),
            ],
          ),
        ],
      );

      slices.applyDelta(devicesDelta);
      await tester.pump();

      // Verify timeline/arrangement and pattern editor did NOT rebuild!
      expect(
        arrangementRebuildCount,
        1,
        reason: 'Arrangement listener should not rebuild',
      );
      expect(
        patternRebuildCount,
        1,
        reason: 'Pattern editor listener should not rebuild',
      );
      // Verify devices widget DID rebuild to 2
      expect(devicesRebuildCount, 2, reason: 'Devices listener must rebuild');
      expect(find.text('Arrangement: 1'), findsOneWidget);
      expect(find.text('PatternEditor: 1'), findsOneWidget);
      expect(find.text('Devices: 2'), findsOneWidget);

      // Apply delta with ArrangementSlice + WorkspaceSlice
      const arrangementDelta = StateDelta(
        rev: Rev(3),
        changedSlices: [
          ArrangementSlice(
            sliceVersion: SliceVersion(2),
            clips: <ClipSummary>[],
            markers: <MarkerSummary>[],
            sections: <SectionSummary>[],
          ),
        ],
      );

      slices.applyDelta(arrangementDelta);
      await tester.pump();

      expect(
        arrangementRebuildCount,
        2,
        reason: 'Arrangement listener should rebuild on arrangement delta',
      );
      expect(
        patternRebuildCount,
        1,
        reason: 'Pattern editor listener should not rebuild',
      );
      expect(
        devicesRebuildCount,
        2,
        reason: 'Devices listener should not rebuild on arrangement delta',
      );

      slices.dispose();
    },
  );
}
