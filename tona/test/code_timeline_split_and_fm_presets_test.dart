import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:tona/src/features/studio/docking_layout_engine.dart';
import 'package:tona/src/features/studio/preset_browser_dialog.dart';

void main() {
  group('DockingLayoutEngine code/timeline split', () {
    test('defaults, resizes with clamping, and resets cleanly', () {
      final engine = DockingLayoutEngine();
      expect(engine.codeSplitRatio, DockingLayoutEngine.defaultCodeSplitRatio);

      int notifications = 0;
      engine.addListener(() => notifications++);

      engine.resizeCodeTimelineSplit(deltaPx: 100.0, totalWidth: 1000.0);
      expect(engine.codeSplitRatio, closeTo(0.68, 1e-6));
      expect(notifications, 1);

      engine.resizeCodeTimelineSplit(deltaPx: 900.0, totalWidth: 1000.0);
      expect(engine.codeSplitRatio, DockingLayoutEngine.maxCodeSplitRatio);

      engine.resizeCodeTimelineSplit(deltaPx: -2000.0, totalWidth: 1000.0);
      expect(engine.codeSplitRatio, DockingLayoutEngine.minCodeSplitRatio);

      engine.resetSplitterDefaults();
      expect(engine.codeSplitRatio, DockingLayoutEngine.defaultCodeSplitRatio);
    });
  });

  group('Tondaw FM factory presets & category filtering', () {
    test(
      'getBuiltInDevicePresets exposes all 21 categorized brand-free FM presets',
      () {
        final fm = getBuiltInDevicePresets('Fm');
        final fmAlias = getBuiltInDevicePresets('FmSynth');
        expect(fm.length, 21);
        expect(
          fmAlias.map((p) => p.name).toList(),
          fm.map((p) => p.name).toList(),
        );

        final categories = fm.map((p) => p.category).toSet();
        expect(
          categories,
          containsAll(<String>[
            'Pad',
            'Pluck',
            'Stab',
            'Melody',
            'Keys',
            'Bass',
            'Bell',
            'Brass',
          ]),
        );

        for (final preset in fm) {
          final combined = '${preset.name} ${preset.description}'.toLowerCase();
          for (final brand in const <String>[
            'dx7',
            'yamaha',
            'roland',
            'korg',
            'moog',
            'rhodes',
          ]) {
            expect(combined, isNot(contains(brand)));
          }
          expect(preset.args, isNot(contains('resonance:')));
        }
      },
    );

    testWidgets(
      'DevicePresetBrowserDialog filters FM presets by category chip',
      (WidgetTester tester) async {
        await tester.pumpWidget(
          const MaterialApp(
            home: Scaffold(body: DevicePresetBrowserDialog(deviceType: 'Fm')),
          ),
        );

        expect(find.byKey(const Key('device_preset_cat_all')), findsOneWidget);
        expect(find.byKey(const Key('device_preset_cat_Pad')), findsOneWidget);
        expect(
          find.byKey(const Key('device_preset_cat_Pluck')),
          findsOneWidget,
        );
        expect(find.text('Fm Presets (21)'), findsOneWidget);

        await tester.tap(find.byKey(const Key('device_preset_cat_Pad')));
        await tester.pumpAndSettle();

        expect(find.text('Fm Presets (3)'), findsOneWidget);
        expect(find.text('Shimmer Glass Pad'), findsOneWidget);
        expect(find.text('Solid Punch Bass'), findsNothing);
      },
    );
  });
}
