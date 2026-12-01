import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:tona/src/features/studio/sidechain_picker_card.dart';

void main() {
  TestWidgetsFlutterBinding.ensureInitialized();

  group('M4.9: SidechainSourcePicker Widget Tests', () {
    testWidgets(
      'Renders label, dropdown, and displays inactive status when unrouted',
      (WidgetTester tester) async {
        await tester.pumpWidget(
          const MaterialApp(
            home: Scaffold(
              body: SidechainSourcePicker(
                targetTrack: 'bass',
                targetDevice: 'compress',
                availableSources: <String>['kick', 'snare', 'lead'],
                currentSource: null,
              ),
            ),
          ),
        );

        expect(find.text('Sidechain From:'), findsOneWidget);
        expect(
          find.byKey(const Key('sidechain_picker_dropdown')),
          findsOneWidget,
        );
        // When unrouted (null or None/Off), routed indicator should indicate inactive/off
        expect(find.text('None (Off)'), findsOneWidget);
        expect(
          find.byKey(const Key('sidechain_active_indicator')),
          findsOneWidget,
        );
        expect(find.text('OFF'), findsOneWidget);
      },
    );

    testWidgets(
      'Populates track list and selecting source triggers onSourceChanged',
      (WidgetTester tester) async {
        String? changedSource = 'initial';

        await tester.pumpWidget(
          MaterialApp(
            home: Scaffold(
              body: SidechainSourcePicker(
                targetTrack: 'bass',
                targetDevice: 'compress',
                availableSources: const <String>['kick', 'snare', 'lead'],
                currentSource: null,
                onSourceChanged: (String? source) {
                  changedSource = source;
                },
              ),
            ),
          ),
        );

        // Open dropdown
        await tester.tap(find.byKey(const Key('sidechain_picker_dropdown')));
        await tester.pumpAndSettle();

        // Verify choices appear
        expect(find.byKey(const Key('sidechain_item_none')), findsWidgets);
        expect(find.byKey(const Key('sidechain_item_kick')), findsWidgets);
        expect(find.byKey(const Key('sidechain_item_snare')), findsWidgets);
        expect(find.byKey(const Key('sidechain_item_lead')), findsWidgets);

        // Select 'kick'
        await tester.tap(
          find.byKey(const Key('sidechain_item_kick')).last,
          warnIfMissed: false,
        );
        await tester.pumpAndSettle();

        expect(changedSource, equals('kick'));
      },
    );

    testWidgets(
      'Displays active routed indicator and allows clearing source to None',
      (WidgetTester tester) async {
        String? changedSource = 'kick';

        await tester.pumpWidget(
          MaterialApp(
            home: Scaffold(
              body: SidechainSourcePicker(
                targetTrack: 'bass',
                targetDevice: 'compress',
                availableSources: const <String>['kick', 'snare', 'lead'],
                currentSource: 'kick',
                isDucking: true,
                onSourceChanged: (String? source) {
                  changedSource = source;
                },
              ),
            ),
          ),
        );

        // Should show 'kick' as selected value
        expect(find.text('kick'), findsOneWidget);
        // Active indicator should show active routing / ducking
        expect(find.text('ACTIVE'), findsOneWidget);

        // Open dropdown to clear
        await tester.tap(find.byKey(const Key('sidechain_picker_dropdown')));
        await tester.pumpAndSettle();

        // Select 'None (Off)'
        await tester.tap(
          find.byKey(const Key('sidechain_item_none')).last,
          warnIfMissed: false,
        );
        await tester.pumpAndSettle();

        expect(changedSource, isNull);
      },
    );

    testWidgets(
      'SidechainPickerCard wraps picker with card header and device metadata',
      (WidgetTester tester) async {
        String? selectedSource;

        await tester.pumpWidget(
          MaterialApp(
            home: Scaffold(
              body: SidechainPickerCard(
                targetTrack: 'bass',
                targetDevice: 'gate',
                availableSources: const <String>['kick', 'snare'],
                currentSource: 'kick',
                onSourceChanged: (String? source) {
                  selectedSource = source;
                },
              ),
            ),
          ),
        );

        expect(find.textContaining('SIDECHAIN ROUTING'), findsOneWidget);
        expect(
          tester.getSize(find.textContaining('SIDECHAIN ROUTING')).width,
          greaterThan(0.0),
        );
        expect(find.text('CLEAR'), findsOneWidget);
        expect(tester.getSize(find.text('CLEAR')).width, greaterThan(0.0));
        expect(find.textContaining('bass.gate'), findsOneWidget);
        expect(find.text('kick'), findsOneWidget);

        // Quick-clear action button
        await tester.tap(find.byKey(const Key('sidechain_quick_clear_btn')));
        await tester.pumpAndSettle();

        expect(selectedSource, isNull);
      },
    );
  });
}
