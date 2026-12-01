import 'package:flutter/gestures.dart';
import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:tona/src/core/models/studio_preferences_models.dart';
import 'package:tona/src/core/widgets/tactile_rotary_knob.dart';

void main() {
  TestWidgetsFlutterBinding.ensureInitialized();

  group('M4.5: TactileRotaryKnob Live Readout & Direct Text Entry', () {
    testWidgets(
      'a) Displays formattedValue or formatted value + unit at rest with accessible keys',
      (WidgetTester tester) async {
        double currentVal = 120.0;

        await tester.pumpWidget(
          MaterialApp(
            home: Scaffold(
              body: Center(
                child: StatefulBuilder(
                  builder: (BuildContext context, StateSetter setState) {
                    return TactileRotaryKnob(
                      label: 'Cutoff',
                      value: currentVal,
                      min: 20.0,
                      max: 20000.0,
                      defaultValue: 1000.0,
                      unit: 'Hz',
                      onChanged: (double v) => setState(() => currentVal = v),
                    );
                  },
                ),
              ),
            ),
          ),
        );

        // Verify accessible keys exist
        expect(find.byKey(const Key('knob_Cutoff')), findsOneWidget);
        expect(
          find.byKey(const Key('knob_value_readout_Cutoff')),
          findsOneWidget,
        );

        // Verify formatted readout at rest with unit 'Hz'
        expect(find.text('120 Hz'), findsOneWidget);
        expect(find.text('Cutoff'), findsOneWidget);

        // Test explicit formattedValue override
        await tester.pumpWidget(
          MaterialApp(
            home: Scaffold(
              body: Center(
                child: StatefulBuilder(
                  builder: (BuildContext context, StateSetter setState) {
                    return TactileRotaryKnob(
                      label: 'Resonance',
                      value: 0.75,
                      min: 0.0,
                      max: 1.0,
                      defaultValue: 0.5,
                      formattedValue: '75.0 % (Q=4.0)',
                      onChanged: (double v) {},
                    );
                  },
                ),
              ),
            ),
          ),
        );

        expect(find.byKey(const Key('knob_Resonance')), findsOneWidget);
        expect(
          find.byKey(const Key('knob_value_readout_Resonance')),
          findsOneWidget,
        );
        expect(find.text('75.0 % (Q=4.0)'), findsOneWidget);
      },
    );

    testWidgets('b) Dragging knob updates value and formatted readout live', (
      WidgetTester tester,
    ) async {
      double currentVal = 500.0;

      await tester.pumpWidget(
        MaterialApp(
          home: Scaffold(
            body: Center(
              child: StatefulBuilder(
                builder: (BuildContext context, StateSetter setState) {
                  return TactileRotaryKnob(
                    label: 'Filter',
                    value: currentVal,
                    min: 0.0,
                    max: 1000.0,
                    defaultValue: 500.0,
                    unit: 'Hz',
                    onChanged: (double v) => setState(() => currentVal = v),
                  );
                },
              ),
            ),
          ),
        ),
      );

      expect(find.text('500 Hz'), findsOneWidget);

      // Normal sweep is 150 pixels for full range (0.0 -> 1000.0).
      // Dragging upward by 75 px should add (75 / 150) * 1000 = +500 -> 1000 Hz.
      final knobFinder = find.byKey(const Key('knob_Filter'));
      await tester.drag(knobFinder, const Offset(0.0, -75.0));
      await tester.pumpAndSettle();

      expect(currentVal, closeTo(1000.0, 1e-4));
      expect(find.text('1000 Hz'), findsOneWidget);
    });

    testWidgets(
      'c) Double-tapping / double-clicking knob resets to defaultValue',
      (WidgetTester tester) async {
        double currentVal = 0.85;

        await tester.pumpWidget(
          MaterialApp(
            home: Scaffold(
              body: Center(
                child: StatefulBuilder(
                  builder: (BuildContext context, StateSetter setState) {
                    return TactileRotaryKnob(
                      label: 'Drive',
                      value: currentVal,
                      min: 0.0,
                      max: 1.0,
                      defaultValue: 0.25,
                      onChanged: (double v) => setState(() => currentVal = v),
                    );
                  },
                ),
              ),
            ),
          ),
        );

        expect(currentVal, closeTo(0.85, 1e-4));

        final knobFinder = find.byKey(const Key('knob_Drive'));

        // 1. Gesture double tap
        await tester.tap(knobFinder);
        await tester.pump(const Duration(milliseconds: 50));
        await tester.tap(knobFinder);
        await tester.pumpAndSettle();

        expect(currentVal, closeTo(0.25, 1e-4));

        // Set value away from default again
        currentVal = 0.9;
        await tester.pumpWidget(
          MaterialApp(
            home: Scaffold(
              body: Center(
                child: StatefulBuilder(
                  builder: (BuildContext context, StateSetter setState) {
                    return TactileRotaryKnob(
                      label: 'Drive',
                      value: currentVal,
                      min: 0.0,
                      max: 1.0,
                      defaultValue: 0.25,
                      onChanged: (double v) => setState(() => currentVal = v),
                    );
                  },
                ),
              ),
            ),
          ),
        );
        expect(currentVal, closeTo(0.9, 1e-4));

        // 2. Mouse double click
        final mousePointer = TestPointer(2, PointerDeviceKind.mouse);
        final knobCenter = tester.getCenter(knobFinder);
        await tester.sendEventToBinding(mousePointer.down(knobCenter));
        await tester.sendEventToBinding(mousePointer.up());
        await tester.pump(const Duration(milliseconds: 50));
        await tester.sendEventToBinding(mousePointer.down(knobCenter));
        await tester.sendEventToBinding(mousePointer.up());
        await tester.pumpAndSettle();

        expect(currentVal, closeTo(0.25, 1e-4));
      },
    );

    testWidgets(
      'd) Tapping value readout opens direct text entry with StudioTextInputRegion, typing unit values parses via parseUnitValueInput',
      (WidgetTester tester) async {
        double currentVal = 1000.0;

        await tester.pumpWidget(
          MaterialApp(
            home: Scaffold(
              body: Center(
                child: StatefulBuilder(
                  builder: (BuildContext context, StateSetter setState) {
                    return TactileRotaryKnob(
                      label: 'Cutoff',
                      value: currentVal,
                      min: 20.0,
                      max: 20000.0,
                      defaultValue: 1000.0,
                      unit: 'Hz',
                      onChanged: (double v) => setState(() => currentVal = v),
                    );
                  },
                ),
              ),
            ),
          ),
        );

        final readoutFinder = find.byKey(
          const Key('knob_value_readout_Cutoff'),
        );
        expect(readoutFinder, findsOneWidget);
        expect(find.byType(TextField), findsNothing);

        // Tap readout pill to enter direct text entry mode
        await tester.tap(readoutFinder);
        await tester.pumpAndSettle();

        // Must display TextField wrapped in StudioTextInputRegion
        expect(find.byType(TextField), findsOneWidget);
        expect(find.byType(StudioTextInputRegion), findsOneWidget);

        // Type "2.4khz" and submit
        await tester.enterText(find.byType(TextField), '2.4khz');
        await tester.testTextInput.receiveAction(TextInputAction.done);
        await tester.pumpAndSettle();

        expect(currentVal, closeTo(2400.0, 1e-4));
        expect(find.byType(TextField), findsNothing);
        expect(find.text('2400 Hz'), findsOneWidget);

        // Test second direct input: dB unit
        double gainVal = 0.0;
        await tester.pumpWidget(
          MaterialApp(
            home: Scaffold(
              body: Center(
                child: StatefulBuilder(
                  builder: (BuildContext context, StateSetter setState) {
                    return TactileRotaryKnob(
                      label: 'Gain',
                      value: gainVal,
                      min: -60.0,
                      max: 12.0,
                      defaultValue: 0.0,
                      unit: 'dB',
                      onChanged: (double v) => setState(() => gainVal = v),
                    );
                  },
                ),
              ),
            ),
          ),
        );

        final gainReadout = find.byKey(const Key('knob_value_readout_Gain'));
        await tester.tap(gainReadout);
        await tester.pumpAndSettle();

        expect(find.byType(TextField), findsOneWidget);
        await tester.enterText(find.byType(TextField), '-6db');
        await tester.testTextInput.receiveAction(TextInputAction.done);
        await tester.pumpAndSettle();

        expect(gainVal, closeTo(-6.0, 1e-4));
        expect(find.text('-6.0 dB'), findsOneWidget);
      },
    );

    testWidgets('e) Shift-drag enables 10x fine scrub (fineSweepPixels)', (
      WidgetTester tester,
    ) async {
      double currentVal = 0.50;

      await tester.pumpWidget(
        MaterialApp(
          home: Scaffold(
            body: Center(
              child: StatefulBuilder(
                builder: (BuildContext context, StateSetter setState) {
                  return TactileRotaryKnob(
                    label: 'Pan',
                    value: currentVal,
                    min: 0.0,
                    max: 1.0,
                    defaultValue: 0.5,
                    onChanged: (double v) => setState(() => currentVal = v),
                  );
                },
              ),
            ),
          ),
        ),
      );

      final knobFinder = find.byKey(const Key('knob_Pan'));

      // Normal drag -75 px upward: (75 / 150) * 1.0 = +0.50 -> 1.0
      // Fine drag with Shift held: -75 px upward: (75 / 1500) * 1.0 = +0.05 -> 0.55
      await tester.sendKeyDownEvent(LogicalKeyboardKey.shiftLeft);
      await tester.drag(knobFinder, const Offset(0.0, -75.0));
      await tester.sendKeyUpEvent(LogicalKeyboardKey.shiftLeft);
      await tester.pumpAndSettle();

      expect(currentVal, closeTo(0.55, 1e-4));
    });
  });
}
