import 'dart:io';

import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:tona/main.dart';

import 'test_font_loader.dart';

final Directory _kStorageRoot = Directory('../target/m24_10_test_storage');

void _configureViewport(WidgetTester tester, Size size) {
  tester.view.physicalSize = size;
  tester.view.devicePixelRatio = 1.0;
  addTearDown(() {
    tester.view.resetPhysicalSize();
    tester.view.resetDevicePixelRatio();
  });
}

TonaRustBridge _openIsolatedBridge(String tag) {
  if (!_kStorageRoot.existsSync()) {
    _kStorageRoot.createSync(recursive: true);
  }
  final dir = _kStorageRoot.createTempSync('m24_10_${tag}_');
  addTearDown(() {
    if (dir.existsSync()) {
      dir.deleteSync(recursive: true);
    }
  });
  return TonaRustBridge.open(storageDirPath: dir.path);
}

Text _badgeText(WidgetTester tester, Key badgeKey) {
  final finder = find.descendant(
    of: find.byKey(badgeKey),
    matching: find.byType(Text),
  );
  expect(finder, findsOneWidget, reason: 'Expected Text inside $badgeKey');
  return tester.widget<Text>(finder);
}

void main() {
  setUpAll(() async {
    TestWidgetsFlutterBinding.ensureInitialized();
    await loadRealTestFonts();
  });

  tearDownAll(() {
    if (_kStorageRoot.existsSync()) {
      _kStorageRoot.deleteSync(recursive: true);
    }
  });

  testWidgets(
    'M24.10 (1): PreferencesModal exposes Keymap Profile exclusively on Keymap & Shortcuts with crisp dark/daylight active pill state and synchronized Save & Apply',
    (WidgetTester tester) async {
      _configureViewport(tester, const Size(1440, 900));
      final controller = TonaStudioController(
        bridge: _openIsolatedBridge('canonical_keymap'),
      );
      addTearDown(controller.dispose);
      await controller.initialize(startTelemetryLoop: false);

      StudioPreferences? savedPrefs;
      await tester.pumpWidget(
        MaterialApp(
          theme: ThemeData.dark(),
          home: Scaffold(
            body: StudioThemeScope(
              theme: controller.themeManager.theme,
              themeManager: controller.themeManager,
              child: PreferencesModal(
                initialPreferences: StudioPreferences.defaults,
                controller: controller,
                onSavePreferences: (StudioPreferences prefs) {
                  savedPrefs = prefs;
                },
              ),
            ),
          ),
        ),
      );
      await tester.pumpAndSettle();

      // 1. Display & Input tab must have ZERO duplicate keymap profile controls.
      await tester.tap(find.byKey(const Key('pref_tab_display')));
      await tester.pumpAndSettle();
      expect(
        find.byKey(const Key('pref_general_keymap_profile_dropdown')),
        findsNothing,
      );
      expect(
        find.byKey(
          const Key('pref_dropdown_label_badge_Active Keymap Profile'),
        ),
        findsNothing,
      );
      expect(find.text('Active Keymap Profile'), findsNothing);
      expect(find.text('DAW Keymap Profile & Shortcuts'), findsNothing);
      expect(find.text('Tona Pro'), findsNothing);
      expect(find.text('Ableton Live 12 Match'), findsNothing);
      expect(find.text('Bitwig Studio 5 Match'), findsNothing);
      expect(
        find.byKey(const Key('pref_dropdown_label_badge_UI Scale Factor')),
        findsOneWidget,
      );

      // 2. Canonical Keymap & Shortcuts tab must highlight exactly one active profile in Dark mode.
      await tester.tap(find.byKey(const Key('pref_tab_keymap')));
      await tester.pumpAndSettle();
      expect(
        find.byKey(const Key('pref_keymap_profile_dropdown')),
        findsOneWidget,
      );

      final defaultChipDark = tester.widget<ChoiceChip>(
        find.byKey(const Key('pref_keymap_preset_Default')),
      );
      final abletonChipDark = tester.widget<ChoiceChip>(
        find.byKey(const Key('pref_keymap_preset_Studio Live')),
      );
      final bitwigChipDark = tester.widget<ChoiceChip>(
        find.byKey(const Key('pref_keymap_preset_Modular Grid')),
      );
      expect(defaultChipDark.selected, isFalse);
      expect(abletonChipDark.selected, isTrue);
      expect(bitwigChipDark.selected, isFalse);
      expect(abletonChipDark.selectedColor!.a, closeTo(1.0, 0.001));
      expect(
        abletonChipDark.selectedColor,
        isNot(equals(abletonChipDark.backgroundColor)),
      );
      expect(abletonChipDark.side!.width, closeTo(0.8, 0.001));
      expect(
        abletonChipDark.side!.color,
        isNot(equals(defaultChipDark.side!.color)),
      );

      // 3. Switch to Daylight theme (Live Light) inside ThemeData.dark() host and verify opaque light active chip fill.
      await tester.tap(find.byKey(const Key('pref_tab_theme')));
      await tester.pumpAndSettle();
      await tester.tap(find.byKey(const Key('pref_theme_card_abletonLight')));
      await tester.pumpAndSettle();

      await tester.tap(find.byKey(const Key('pref_tab_keymap')));
      await tester.pumpAndSettle();
      final abletonChipLight = tester.widget<ChoiceChip>(
        find.byKey(const Key('pref_keymap_preset_Studio Live')),
      );
      final defaultChipLight = tester.widget<ChoiceChip>(
        find.byKey(const Key('pref_keymap_preset_Default')),
      );
      expect(abletonChipLight.selected, isTrue);
      expect(abletonChipLight.selectedColor!.a, closeTo(1.0, 0.001));
      expect(
        abletonChipLight.selectedColor!.computeLuminance(),
        greaterThan(0.55),
        reason:
            'Daylight active keymap chip fill must blend over light StudioTheme.card without dark Material surface bleed',
      );
      expect(
        abletonChipLight.selectedColor!.computeLuminance(),
        greaterThan(abletonChipDark.selectedColor!.computeLuminance() + 0.40),
      );
      expect(
        abletonChipLight.side!.color,
        isNot(equals(defaultChipLight.side!.color)),
      );

      // 4. Select Modular Grid and Save & Apply -> both user and display keymapProfile persist 'Modular Grid'.
      await tester.tap(
        find.byKey(const Key('pref_keymap_preset_Modular Grid')),
      );
      await tester.pump(const Duration(milliseconds: 320));
      expect(
        tester
            .widget<ChoiceChip>(
              find.byKey(const Key('pref_keymap_preset_Modular Grid')),
            )
            .selected,
        isTrue,
      );
      expect(
        tester
            .widget<ChoiceChip>(
              find.byKey(const Key('pref_keymap_preset_Studio Live')),
            )
            .selected,
        isFalse,
      );

      await tester.tap(find.byKey(const Key('pref_save_apply_btn')));
      await tester.pumpAndSettle();
      expect(savedPrefs, isNotNull);
      expect(savedPrefs!.user.keymapProfile, equals('Modular Grid'));
      expect(savedPrefs!.display.keymapProfile, equals('Modular Grid'));
      expect(
        controller.keymapController.activeProfile,
        equals(KeymapProfilePreset.bitwigStudio5),
      );
      expect(tester.takeException(), isNull);
    },
  );

  testWidgets(
    'M24.10 (2): Audio Engine Buffer Size slider badge shows both sample buffer size and computed ms latency across desktop and mobile viewports',
    (WidgetTester tester) async {
      _configureViewport(tester, const Size(1440, 900));
      await tester.pumpWidget(
        MaterialApp(
          theme: ThemeData.dark(),
          home: Scaffold(
            body: PreferencesModal(
              initialPreferences: StudioPreferences.defaults,
              onSavePreferences: (_) {},
            ),
          ),
        ),
      );
      await tester.pumpAndSettle();

      final initialBadge = _badgeText(
        tester,
        const Key('pref_slider_badge_Buffer Size'),
      );
      expect(initialBadge.data, equals('128 samples · Latency: 5.33 ms'));

      final sliderFinder = find.descendant(
        of: find.byType(PreferencesModal),
        matching: find.byType(Slider),
      );
      expect(sliderFinder, findsOneWidget);

      // Step to 64 samples (index 0), 512 samples (index 3), and 2048 samples (index 5) @ 48 kHz round-trip.
      tester.widget<Slider>(sliderFinder).onChanged?.call(0.0);
      await tester.pump();
      expect(
        _badgeText(tester, const Key('pref_slider_badge_Buffer Size')).data,
        equals('64 samples · Latency: 2.67 ms'),
      );

      tester.widget<Slider>(sliderFinder).onChanged?.call(3.0);
      await tester.pump();
      expect(
        _badgeText(tester, const Key('pref_slider_badge_Buffer Size')).data,
        equals('512 samples · Latency: 21.33 ms'),
      );

      tester.widget<Slider>(sliderFinder).onChanged?.call(5.0);
      await tester.pump();
      expect(
        _badgeText(tester, const Key('pref_slider_badge_Buffer Size')).data,
        equals('2048 samples · Latency: 85.33 ms'),
      );
      expect(tester.takeException(), isNull);

      // Verify zero overflow on compact 390x844 mobile viewport at widest 2048-sample readout.
      tester.view.physicalSize = const Size(390, 844);
      await tester.pumpAndSettle();
      expect(
        _badgeText(tester, const Key('pref_slider_badge_Buffer Size')).data,
        equals('2048 samples · Latency: 85.33 ms'),
      );
      expect(tester.takeException(), isNull);
    },
  );

  testWidgets(
    'M24.10 (3): Note Inspector formats Velocity (Mean) as normalized 90% matching Tona @0.9 and Velocity Spread as ±0% with interactive slider updates',
    (WidgetTester tester) async {
      _configureViewport(tester, const Size(1440, 900));
      const script = '''
bpm: 124
root: C3
scale: #minor
lead = PolySynth(waveform: #saw, cutoff: 2200hz, res: 0.25)

#main 4bars {
    lead [C4@0.9 E4@0.9 G4@0.9 B4@0.9]
}

song {
    #main
}
''';
      final controller = TonaStudioController(
        bridge: _openIsolatedBridge('note_velocity_pct'),
        initialScript: script,
      );
      addTearDown(controller.dispose);
      await controller.initialize(startTelemetryLoop: false);
      controller.loadScript(script, quantized: false);
      controller.selectInstrument('lead');
      controller.dockingEngine.openRightDock(RightDockTab.inspector);

      await tester.pumpWidget(
        MaterialApp(
          theme: ThemeData.dark(),
          home: Scaffold(
            body: StudioThemeScope(
              theme: controller.themeManager.theme,
              themeManager: controller.themeManager,
              child: SizedBox(
                width: 320,
                height: 820,
                child: LiveStudioRightInspector(
                  controller: controller,
                  initialTab: RightDockTab.inspector,
                ),
              ),
            ),
          ),
        ),
      );
      await tester.pumpAndSettle();

      await tester.tap(find.byKey(RightDockKeys.contextTabNote));
      await tester.pump(const Duration(milliseconds: 350));
      await tester.pumpAndSettle();

      expect(
        _badgeText(
          tester,
          const Key('inspector_slider_badge_Velocity (Mean)'),
        ).data,
        equals('90%'),
      );
      expect(
        _badgeText(
          tester,
          const Key('inspector_slider_badge_Velocity Spread'),
        ).data,
        equals('±0%'),
      );
      expect(
        _badgeText(tester, const Key('inspector_slider_badge_Chance (%)')).data,
        equals('100%'),
      );

      // Drag / invoke Velocity (Mean) slider to 50% (63.5 / 127) and Velocity Spread to ±25% (32 / 127).
      final velSliderFinder = find.byKey(
        const Key('inspector_note_velocity_slider'),
      );
      expect(velSliderFinder, findsOneWidget);
      tester.widget<Slider>(velSliderFinder).onChanged?.call(63.5);
      await tester.pump();
      expect(
        _badgeText(
          tester,
          const Key('inspector_slider_badge_Velocity (Mean)'),
        ).data,
        equals('50%'),
      );
      expect(controller.sourceCode, contains('@0.5'));

      final spreadSliderFinder = find.byKey(
        const Key('inspector_note_velocity_spread_slider'),
      );
      expect(spreadSliderFinder, findsOneWidget);
      tester.widget<Slider>(spreadSliderFinder).onChanged?.call(32.0);
      await tester.pump();
      expect(
        _badgeText(
          tester,
          const Key('inspector_slider_badge_Velocity Spread'),
        ).data,
        equals('±25%'),
      );
      expect(tester.takeException(), isNull);
    },
  );

  testWidgets(
    'M24.10 (4): PianoRollTouchStudio live synth deck octave up/down buttons fire at 0ms single-tap latency and reset to C3 on double-tap',
    (WidgetTester tester) async {
      _configureViewport(tester, const Size(1280, 800));
      final controller = TonaStudioController(
        bridge: _openIsolatedBridge('piano_roll_octave_0ms'),
        initialScript: '''
bpm: 126
root: D3
scale: #dorian
lead = PolySynth(waveform: #saw, cutoff: 2400hz, res: 0.35)

#main 4bars {
    lead [D3 F3 A3 C4]
}

song {
    #main
}
''',
      );
      addTearDown(controller.dispose);
      await controller.initialize(startTelemetryLoop: false);

      await tester.pumpWidget(
        MaterialApp(
          theme: ThemeData.dark(),
          home: Scaffold(
            body: StudioThemeScope(
              theme: controller.themeManager.theme,
              themeManager: controller.themeManager,
              child: SizedBox(
                width: 1280,
                height: 760,
                child: PianoRollTouchStudio(controller: controller),
              ),
            ),
          ),
        ),
      );
      await tester.pumpAndSettle();

      if (find
          .byKey(const Key('piano_roll_live_keys_mode_btn'))
          .evaluate()
          .isEmpty) {
        await tester.tap(
          find.byKey(const Key('piano_roll_tools_drawer_toggle_btn')),
        );
        await tester.pumpAndSettle();
      }
      await tester.tap(find.byKey(const Key('piano_roll_live_keys_mode_btn')));
      await tester.pumpAndSettle();

      final octaveLabel = find.byKey(const Key('piano_roll_live_octave_label'));
      final upBtn = find.byKey(const Key('piano_roll_live_octave_up_btn'));
      final downBtn = find.byKey(const Key('piano_roll_live_octave_down_btn'));

      expect(tester.widget<Text>(octaveLabel).data, equals('C3'));

      // Single tap fires immediately after 16ms frame (no 300ms DoubleTapGestureRecognizer delay).
      await tester.tap(upBtn);
      await tester.pump(const Duration(milliseconds: 16));
      expect(tester.widget<Text>(octaveLabel).data, equals('C4'));

      await tester.pump(const Duration(milliseconds: 350));
      await tester.tap(upBtn);
      await tester.pump(const Duration(milliseconds: 16));
      expect(tester.widget<Text>(octaveLabel).data, equals('C5'));

      // Rapid double-tap (50ms <= 300ms) resets back to C3.
      await tester.pump(const Duration(milliseconds: 350));
      await tester.tap(upBtn);
      await tester.pump(const Duration(milliseconds: 50));
      await tester.tap(upBtn);
      await tester.pump(const Duration(milliseconds: 16));
      expect(tester.widget<Text>(octaveLabel).data, equals('C3'));

      // Single tap down fires immediately at 0ms latency too.
      await tester.pump(const Duration(milliseconds: 350));
      await tester.tap(downBtn);
      await tester.pump(const Duration(milliseconds: 16));
      expect(tester.widget<Text>(octaveLabel).data, equals('C2'));
      expect(tester.takeException(), isNull);
    },
  );
}
