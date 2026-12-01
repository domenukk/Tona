import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:tona/src/features/studio/preset_browser_dialog.dart';

void main() {
  TestWidgetsFlutterBinding.ensureInitialized();

  group('M4.8: DevicePresetBrowserDialog Gate R Tests', () {
    testWidgets(
      'Dialog renders list of presets for device and supports filtering',
      (WidgetTester tester) async {
        await tester.pumpWidget(
          MaterialApp(
            home: Scaffold(
              body: Builder(
                builder: (BuildContext context) {
                  return ElevatedButton(
                    key: const Key('open_dialog_btn'),
                    onPressed: () {
                      showDialog<void>(
                        context: context,
                        builder:
                            (BuildContext ctx) =>
                                const DevicePresetBrowserDialog(
                                  deviceType: 'TinePiano',
                                ),
                      );
                    },
                    child: const Text('Open'),
                  );
                },
              ),
            ),
          ),
        );

        // Open dialog
        await tester.tap(find.byKey(const Key('open_dialog_btn')));
        await tester.pumpAndSettle();

        // Verify dialog is rendered
        expect(
          find.byKey(const Key('device_preset_browser_dialog')),
          findsOneWidget,
        );
        expect(find.textContaining('TinePiano Presets'), findsOneWidget);

        // Verify factory presets for TinePiano appear
        expect(
          find.byKey(const Key('preset_item_Warm Velvet')),
          findsOneWidget,
        );
        expect(
          find.byKey(const Key('preset_item_Classic Bell')),
          findsOneWidget,
        );

        // Test search filter
        await tester.enterText(
          find.byKey(const Key('input_preset_search')),
          'Velvet',
        );
        await tester.pumpAndSettle();

        expect(
          find.byKey(const Key('preset_item_Warm Velvet')),
          findsOneWidget,
        );
        expect(find.byKey(const Key('preset_item_Classic Bell')), findsNothing);

        // Clear search
        await tester.enterText(
          find.byKey(const Key('input_preset_search')),
          '',
        );
        await tester.pumpAndSettle();
        expect(
          find.byKey(const Key('preset_item_Classic Bell')),
          findsOneWidget,
        );
      },
    );

    testWidgets(
      'Selecting a preset triggers onSelectPreset callback and pops dialog',
      (WidgetTester tester) async {
        DevicePreset? selectedPreset;

        await tester.pumpWidget(
          MaterialApp(
            home: Scaffold(
              body: DevicePresetBrowserDialog(
                deviceType: 'Reverb',
                onSelectPreset: (DevicePreset preset) {
                  selectedPreset = preset;
                },
              ),
            ),
          ),
        );
        await tester.pumpAndSettle();

        expect(
          find.byKey(const Key('device_preset_browser_dialog')),
          findsOneWidget,
        );
        expect(find.byKey(const Key('preset_item_Deep Space')), findsOneWidget);

        // Tap preset item
        await tester.tap(find.byKey(const Key('preset_item_Deep Space')));
        await tester.pumpAndSettle();

        expect(selectedPreset, isNotNull);
        expect(selectedPreset!.name, 'Deep Space');
        expect(selectedPreset!.args, contains('room:'));
      },
    );

    testWidgets('Save Current as Preset prompts for name and saves', (
      WidgetTester tester,
    ) async {
      String? savedPresetName;
      final customPresets = <DevicePreset>[];

      await tester.pumpWidget(
        MaterialApp(
          home: Scaffold(
            body: StatefulBuilder(
              builder: (BuildContext context, StateSetter setState) {
                return DevicePresetBrowserDialog(
                  deviceType: 'TinePiano',
                  initialPresets: customPresets,
                  currentDeviceArgs: 'tine_mix: 0.8, drive: 0.2',
                  onSavePreset: (String name) {
                    savedPresetName = name;
                    setState(() {
                      customPresets.add(
                        DevicePreset(
                          name: name,
                          deviceType: 'TinePiano',
                          args: 'tine_mix: 0.8, drive: 0.2',
                          isUser: true,
                        ),
                      );
                    });
                  },
                );
              },
            ),
          ),
        ),
      );
      await tester.pumpAndSettle();

      // Tap "Save Current as Preset…"
      expect(find.byKey(const Key('btn_save_preset')), findsOneWidget);
      await tester.tap(find.byKey(const Key('btn_save_preset')));
      await tester.pumpAndSettle();

      // Name input dialog must appear
      expect(find.byKey(const Key('input_preset_name')), findsOneWidget);

      // Enter name and confirm
      await tester.enterText(
        find.byKey(const Key('input_preset_name')),
        'My Stage Velvet',
      );
      await tester.pumpAndSettle();

      expect(find.byKey(const Key('btn_confirm_save_preset')), findsOneWidget);
      await tester.tap(find.byKey(const Key('btn_confirm_save_preset')));
      await tester.pumpAndSettle();

      // Verify callback triggered
      expect(savedPresetName, 'My Stage Velvet');
      // Verify new preset appears in list
      expect(
        find.byKey(const Key('preset_item_My Stage Velvet')),
        findsOneWidget,
      );
    });
  });
}
