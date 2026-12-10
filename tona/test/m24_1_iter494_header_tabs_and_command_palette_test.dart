import 'dart:async';
import 'dart:io';
import 'dart:ui' show Tristate;

import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:tona/src/core/bridge/tona_rust_bridge.dart';
import 'package:tona/src/core/constants/app_constants.dart';
import 'package:tona/src/core/models/studio_models.dart';
import 'package:tona/src/core/models/studio_preferences_models.dart';
import 'package:tona/src/features/editor/tona_code_editor_panel.dart';
import 'package:tona/src/features/preferences/theme_manager.dart';
import 'package:tona/src/features/studio/live_studio_app_shell.dart';

import 'test_font_loader.dart';

void _configureViewport(WidgetTester tester, Size size) {
  tester.view.physicalSize = size;
  tester.view.devicePixelRatio = 1.0;
  addTearDown(() {
    tester.view.resetPhysicalSize();
    tester.view.resetDevicePixelRatio();
  });
}

TonaRustBridge _openIsolatedBridge(String tag) {
  final dir = Directory.systemTemp.createTempSync('tona_m24_1_${tag}_');
  addTearDown(() {
    if (dir.existsSync()) {
      dir.deleteSync(recursive: true);
    }
  });
  return TonaRustBridge.open(storageDirPath: dir.path);
}

void main() {
  setUpAll(() async {
    TestWidgetsFlutterBinding.ensureInitialized();
    await loadRealTestFonts();
  });

  group('M24.1 (iter494): Desktop UX, Track-Ordered Tabs & Command Palette', () {
    testWidgets(
      '1. Mix mode honestly de-highlights <> Code, clicking <> Code from Mix reveals TonaCodeEditorPanel, and top-bar semantics have zero duplicate labels',
      (WidgetTester tester) async {
        _configureViewport(tester, const Size(1440, 900));
        final semanticsHandle = tester.ensureSemantics();
        try {
          final controller = TonaStudioController(
            bridge: _openIsolatedBridge('header_mix_code'),
            initialIsPlaying: false,
          );
          addTearDown(controller.dispose);
          await controller.initialize(
            startTelemetryLoop: false,
            restoreFromDisk: false,
          );

          for (final stem in const <String>[
            'sub',
            'lead',
            'kick',
            'snare',
            'hat',
            'clap',
          ]) {
            controller.spawnTrackFile('tracks/$stem.tona');
          }
          controller.selectTrackFile('main.tona');

          await tester.pumpWidget(
            TonaLiveStudioApp(
              controller: controller,
              initialShowCodeEditor: true,
            ),
          );
          await tester.pumpAndSettle();

          final arrangeBtn = find.byKey(const Key('view_switcher_arrange'));
          final mixBtn = find.byKey(const Key('view_switcher_mix'));
          final codeBtn = find.byKey(const Key('view_switcher_code'));

          // Initially Arrange + Code split is visible, so <> Code is active and Mix is inactive.
          expect(find.byType(TonaCodeEditorPanel), findsOneWidget);
          expect(
            tester
                    .getSemantics(codeBtn)
                    .getSemanticsData()
                    .flagsCollection
                    .isSelected ==
                Tristate.isTrue,
            isTrue,
          );
          expect(
            tester
                    .getSemantics(mixBtn)
                    .getSemanticsData()
                    .flagsCollection
                    .isSelected ==
                Tristate.isTrue,
            isFalse,
          );

          // Clean top-bar screen-reader semantics without duplicate label concatenation.
          expect(tester.getSemantics(arrangeBtn).label, equals('Arrange'));
          expect(tester.getSemantics(mixBtn).label, equals('Mix'));
          expect(tester.getSemantics(codeBtn).label, equals('<> Code'));
          expect(
            tester
                .getSemantics(find.byKey(const Key('top_bar_tona_brand_mark')))
                .label,
            equals('Tona'),
          );
          expect(
            find.byKey(const Key('top_bar_now_playing_section_badge')),
            findsNothing,
          );
          final moreSem = tester.getSemantics(
            find.byKey(const Key('top_bar_more_menu')),
          );
          expect(moreSem.label.contains('More Controls\nMore'), isFalse);
          expect(moreSem.tooltip, equals('More Controls'));
          expect(moreSem.label, isNot(contains('More')));

          // Switch to Mix -> Mix Console hides TonaCodeEditorPanel and de-highlights <> Code!
          await tester.tap(mixBtn);
          await tester.pumpAndSettle();
          expect(controller.inPlaceMixerVisible, isTrue);
          expect(find.byType(TonaCodeEditorPanel), findsNothing);
          expect(
            tester
                    .getSemantics(mixBtn)
                    .getSemanticsData()
                    .flagsCollection
                    .isSelected ==
                Tristate.isTrue,
            isTrue,
          );
          expect(
            tester
                    .getSemantics(codeBtn)
                    .getSemanticsData()
                    .flagsCollection
                    .isSelected ==
                Tristate.isTrue,
            isFalse,
          );

          // Clicking <> Code while in Mix switches back to Arrange with showCodeEditor = true!
          await tester.tap(codeBtn);
          await tester.pumpAndSettle();
          expect(controller.inPlaceMixerVisible, isFalse);
          expect(controller.codeDrawerVisible, isTrue);
          expect(find.byType(TonaCodeEditorPanel), findsOneWidget);
          expect(
            tester
                    .getSemantics(codeBtn)
                    .getSemanticsData()
                    .flagsCollection
                    .isSelected ==
                Tristate.isTrue,
            isTrue,
          );
          expect(
            tester
                    .getSemantics(mixBtn)
                    .getSemanticsData()
                    .flagsCollection
                    .isSelected ==
                Tristate.isTrue,
            isFalse,
          );
        } finally {
          semanticsHandle.dispose();
        }
      },
    );

    testWidgets(
      '2. Starter file tabs render in track order (main, sub, lead, kick, snare, hat, clap) unclipped (width >= 38px) at 1440x900 with compact playing-only badge',
      (WidgetTester tester) async {
        _configureViewport(tester, const Size(1440, 900));

        const sixTrackFixture = '''
bpm: 128
root: C2
scale: #minor

kick = Drum(#kick)
snare = Drum(#snare)
hat = Drum(#hat_closed)
clap = Drum(#clap)
sub = PolySynth(waveform: #saw, cutoff: 260hz)
lead = PolySynth(waveform: #saw, cutoff: 1400hz)

#main 4bars {
    kick  [X _ _ _  X _ _ _  X _ _ _  X _ _ _]
    snare [_ _ _ _  X _ _ _  _ _ _ _  X _ _ _]
    hat   [_ _ x _  _ _ x _  _ _ x _  _ _ x _]
    clap  [_ _ _ _  x _ _ _  _ _ _ _  x _ _ _]
    sub   [C2:4 _ _ _]
    lead  [G4:2 Eb4:2]
}
''';
        final controller = TonaStudioController(
          bridge: _openIsolatedBridge('tabs_1440'),
          initialIsPlaying: false,
          initialScript: sixTrackFixture,
        );
        addTearDown(controller.dispose);
        await controller.initialize(
          startTelemetryLoop: false,
          restoreFromDisk: false,
        );
        controller.loadScript(sixTrackFixture, quantized: false);

        for (final stem in const <String>[
          'sub',
          'lead',
          'kick',
          'snare',
          'hat',
          'clap',
        ]) {
          controller.spawnTrackFile('tracks/$stem.tona');
        }
        controller.selectTrackFile('main.tona');

        await tester.pumpWidget(
          TonaLiveStudioApp(
            controller: controller,
            initialShowCodeEditor: true,
          ),
        );
        await tester.pumpAndSettle();

        // Stopped (!isPlaying) -> editor_live_playing_status_badge is hidden.
        expect(
          find.byKey(const Key('editor_live_playing_status_badge')),
          findsNothing,
        );

        final tabStripFinder = find.byKey(AppConstants.trackFileTabStripKey);
        expect(tabStripFinder, findsOneWidget);
        final scrollViewFinder =
            find
                .ancestor(
                  of: find.byKey(const Key('track_file_tab_main.tona')),
                  matching: find.byType(SingleChildScrollView),
                )
                .first;
        expect(scrollViewFinder, findsOneWidget);
        final viewportRect = tester.getRect(scrollViewFinder);

        const expectedFiles = <String>[
          'main.tona',
          'kick.tona',
          'snare.tona',
          'hat.tona',
          'clap.tona',
          'sub.tona',
          'lead.tona',
        ];
        double previousRight = viewportRect.left - 1.0;
        for (final fileName in expectedFiles) {
          final tabFinder = find.byKey(Key('track_file_tab_$fileName'));
          expect(tabFinder, findsOneWidget, reason: 'Missing tab $fileName');
          final rect = tester.getRect(tabFinder);
          expect(
            rect.width,
            greaterThanOrEqualTo(38.0),
            reason: 'Tab $fileName must have width >= 38px (got ${rect.width})',
          );
          expect(
            rect.left,
            greaterThan(previousRight),
            reason: 'Tab $fileName is out of track arrangement order',
          );
          expect(
            rect.left,
            greaterThanOrEqualTo(viewportRect.left - 0.5),
            reason: 'Tab $fileName clipped on left',
          );
          expect(
            rect.right,
            lessThanOrEqualTo(viewportRect.right + 0.5),
            reason:
                'Tab $fileName clipped on right (${rect.right} > ${viewportRect.right})',
          );
          previousRight = rect.right;
        }

        // '+' (New Track Stem File) button also fits unclipped inside the 1440x900 split editor pane!
        final addBtnRect = tester.getRect(
          find.byKey(const Key('add_workspace_track_file_button')),
        );
        expect(addBtnRect.left, greaterThanOrEqualTo(previousRight - 0.5));
        expect(addBtnRect.right, lessThanOrEqualTo(viewportRect.right + 0.5));

        // When playing -> duplicate '▶ #intro' header badge remains omitted (top bar owns section readout).
        controller.triggerSynchronizedTransport(
          state: CollabTransportSyncState.playing,
          anchorBeat: 0.0,
        );
        controller.telemetryNotifier.value = RuntimeTelemetryFrame.idle
            .copyWith(currentBeat: 0.5, activeSection: 'intro');
        await tester.pump();

        expect(
          find.byKey(const Key('editor_live_playing_status_badge')),
          findsNothing,
        );
      },
    );

    testWidgets(
      '3. CommandPaletteModal deduplicates themes, ranks Switch Theme: Daylight Studio #1 for "Light" without dark themes, shortens hintText, and omits redundant Action badge',
      (WidgetTester tester) async {
        _configureViewport(tester, const Size(1440, 900));

        final controller = TonaStudioController(
          bridge: _openIsolatedBridge('palette_rank'),
          initialIsPlaying: false,
        );
        addTearDown(controller.dispose);
        await controller.initialize(
          startTelemetryLoop: false,
          restoreFromDisk: false,
        );

        for (final stem in const <String>[
          'sub',
          'lead',
          'kick',
          'snare',
          'hat',
          'clap',
        ]) {
          controller.spawnTrackFile('tracks/$stem.tona');
        }
        controller.selectTrackFile('main.tona');

        await tester.pumpWidget(
          TonaLiveStudioApp(
            controller: controller,
            initialShowCodeEditor: true,
          ),
        );
        await tester.pumpAndSettle();

        final navContext = tester.element(find.byType(Scaffold).first);
        unawaited(
          CommandPaletteModal.show<void>(navContext, controller: controller),
        );
        await tester.pumpAndSettle();

        final searchFieldFinder = find.byKey(
          const Key('command_palette_search_field'),
        );
        expect(searchFieldFinder, findsOneWidget);
        final searchField = tester.widget<TextField>(searchFieldFinder);
        expect(
          searchField.decoration?.hintText,
          equals('Search commands, devices, or #sections...'),
        );

        // Redundant 'Action' category label is removed from rows.
        expect(
          find.descendant(
            of: find.byKey(const Key('command_palette_modal')),
            matching: find.text('Action'),
          ),
          findsNothing,
        );

        final paletteState = tester.state<CommandPaletteModalState>(
          find.byType(CommandPaletteModal),
        );

        // Each StudioThemeMode appears exactly once (no duplicate Apply Theme Preset entries).
        for (final mode in StudioThemeMode.values) {
          final matchingThemes =
              paletteState.filteredItems
                  .where(
                    (CommandPaletteItem item) =>
                        item.title.contains(mode.displayName),
                  )
                  .toList();
          expect(
            matchingThemes.length,
            equals(1),
            reason: 'Expected single palette entry for ${mode.displayName}',
          );
          expect(
            matchingThemes.single.title,
            equals('Switch Theme: ${mode.displayName}'),
          );
        }

        // Typing 'Light' ranks 'Switch Theme: Daylight Studio' at index 0 without matching dark themes!
        await tester.enterText(searchFieldFinder, 'Light');
        await tester.pumpAndSettle();

        expect(paletteState.filteredItems, isNotEmpty);
        expect(
          paletteState.filteredItems.first.title,
          equals('Switch Theme: Daylight Studio'),
        );
        final matchedTitles =
            paletteState.filteredItems
                .map((CommandPaletteItem item) => item.title)
                .toList();
        for (final darkThemeName in const <String>[
          'OP-1 Nordic Pop',
          'OP-1 Arcade Pop',
          'Live Dark',
          'Neon Synthwave',
          'Warm Analog',
        ]) {
          expect(
            matchedTitles.any((String t) => t.contains(darkThemeName)),
            isFalse,
            reason: 'Dark theme "$darkThemeName" must not match "Light"',
          );
        }

        // Selecting 'Switch Theme: Daylight Studio' updates both StudioThemeManager and StudioPreferences.
        await tester.tap(find.text('Switch Theme: Daylight Studio'));
        await tester.pumpAndSettle();
        expect(
          controller.themeManager.mode,
          equals(StudioThemeMode.abletonLight),
        );
        expect(controller.themeMode, equals(StudioThemeMode.abletonLight));
        expect(
          controller.preferencesVm.preferences.theme.themePreset,
          equals(StudioThemePreset.abletonLight),
        );
        final postScaffoldCtx = tester.element(find.byType(Scaffold).first);
        expect(
          StudioThemeScope.maybeOf(postScaffoldCtx)?.theme.mode,
          equals(StudioThemeMode.abletonLight),
        );
        expect(Theme.of(postScaffoldCtx).brightness, equals(Brightness.light));
      },
    );
  });
}
