import 'dart:io';

import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:tona/src/core/bridge/tona_rust_bridge.dart';
import 'package:tona/src/core/icons/tona_icons.dart';
import 'package:tona/src/core/input/keymap_controller.dart' as input_km;
import 'package:tona/src/core/keymap/keymap_controller.dart';
import 'package:tona/src/core/models/sample_chop_models.dart';
import 'package:tona/src/core/models/studio_preferences_models.dart';
import 'package:tona/src/features/live_performance/remote_vst_viewport.dart';
import 'package:tona/src/features/preferences/preferences_modal.dart';
import 'package:tona/src/features/preferences/theme_manager.dart';
import 'package:tona/src/features/studio/live_studio_app_shell.dart';
import 'package:tona/src/features/studio/track_instrument_picker_menu.dart';

import 'test_font_loader.dart';
import 'm40_7_visual_craft_brand_free_and_responsive_test_harness.dart';

void main() {
  setUpAll(() async {
    TestWidgetsFlutterBinding.ensureInitialized();
    await loadRealTestFonts();
  });

  group('M40.7 — Visual Craft, Brand-Free Labels & Responsive Perfection', () {
    test(
      '1. All theme/keymap/icon/sample/tier enums are 100% brand-free and jargon-free while migrating legacy keys',
      () {
        for (final mode in StudioThemeMode.values) {
          expectCleanText(
            mode.displayName,
            contextLabel: 'StudioThemeMode.${mode.name}.displayName',
          );
          expectCleanText(
            mode.description,
            contextLabel: 'StudioThemeMode.${mode.name}.description',
          );
        }
        for (final preset in StudioThemePreset.values) {
          expectCleanText(
            preset.displayName,
            contextLabel: 'StudioThemePreset.${preset.name}.displayName',
          );
          expectCleanText(
            preset.description,
            contextLabel: 'StudioThemePreset.${preset.name}.description',
          );
        }
        for (final km in input_km.KeymapProfilePreset.values) {
          expectCleanText(
            km.displayName,
            contextLabel: 'KeymapProfilePreset.${km.name}.displayName',
          );
          expectCleanText(
            km.description,
            contextLabel: 'KeymapProfilePreset.${km.name}.description',
          );
        }
        for (final dawKm in input_km.DawKeymapPreset.values) {
          expectCleanText(
            dawKm.displayName,
            contextLabel: 'DawKeymapPreset.${dawKm.name}.displayName',
          );
          expectCleanText(
            dawKm.description,
            contextLabel: 'DawKeymapPreset.${dawKm.name}.description',
          );
        }
        for (final profile in KeymapProfile.values) {
          expectCleanText(
            profile.displayName,
            contextLabel: 'KeymapProfile.${profile.name}.displayName',
          );
          expectCleanText(
            profile.description,
            contextLabel: 'KeymapProfile.${profile.name}.description',
          );
        }
        for (final knob in KnobDragMode.values) {
          expectCleanText(
            knob.description,
            contextLabel: 'KnobDragMode.${knob.name}.description',
          );
        }
        for (final backend in StudioBackendMode.values) {
          expectCleanText(
            backend.description,
            contextLabel: 'StudioBackendMode.${backend.name}.description',
          );
        }
        for (final icon in TonaIcon.values) {
          expectCleanText(
            icon.semanticLabel,
            contextLabel: 'TonaIcon.${icon.name}.semanticLabel',
          );
        }
        for (final sample in StudioSampleCatalogEntry.defaultCatalog) {
          expectCleanText(
            sample.fileName,
            contextLabel: 'StudioSampleCatalogEntry.fileName',
          );
          expectCleanText(
            sample.title,
            contextLabel: 'StudioSampleCatalogEntry.title',
          );
          expectCleanText(
            sample.description,
            contextLabel: 'StudioSampleCatalogEntry.description',
          );
        }
        expect(
          StudioSampleCatalogEntry.defaultCatalog.any(
            (StudioSampleCatalogEntry s) =>
                s.fileName == 'cyber_synth_chop.wav',
          ),
          isTrue,
        );
        expect(
          File('../assets/samples/cyber_synth_chop.wav').existsSync(),
          isTrue,
        );
        expect(
          File('../assets/samples/skynet_awakens_chop.wav').existsSync(),
          isFalse,
        );
        for (final action in input_km.StudioAction.values) {
          expectCleanText(
            action.label,
            contextLabel: 'StudioAction.${action.name}.label',
          );
        }
        expect(
          input_km.StudioAction.consolidateToVstem.label,
          equals('Consolidate to 24-bit Audio Stem'),
        );
        for (final choice in TrackInstrumentChoice.values) {
          expectCleanText(
            choice.label,
            contextLabel: 'TrackInstrumentChoice.${choice.name}.label',
          );
          expectCleanText(
            choice.tonaExpr,
            contextLabel: 'TrackInstrumentChoice.${choice.name}.tonaExpr',
          );
          expect(choice.tonaExpr.contains('909'), isFalse);
          expect(choice.tonaExpr.contains('808'), isFalse);
        }
        for (final tier in RemoteVstTier.values) {
          expectCleanText(
            tier.label,
            contextLabel: 'RemoteVstTier.${tier.name}.label',
          );
        }
        for (final mode in RemoteVstDisplayMode.values) {
          expectCleanText(
            mode.label,
            contextLabel: 'RemoteVstDisplayMode.${mode.name}.label',
          );
        }
        expect(RemoteVstTier.tier1LiveHost.label, equals('Live Plugin Host'));
        expect(TonaIcon.link.semanticLabel, equals('Tempo Link Sync'));

        // Parameter label humanization
        expect(formatDeviceParamLabel('low_freq'), equals('Low Freq'));
        expect(formatDeviceParamLabel('high_freq'), equals('High Freq'));
        expect(formatDeviceParamLabel('peak1_freq'), equals('Mid Freq'));
        expect(formatDeviceParamLabel('low_gain'), equals('Low Gain'));
        expect(formatDeviceParamLabel('high_gain'), equals('High Gain'));
        expect(formatDeviceParamLabel('pre_delay'), equals('Pre-Delay'));
        expect(formatDeviceParamLabel('lfo_rate'), equals('LFO Rate'));

        // Backwards-compatible legacy theme & keymap migration
        expect(
          StudioThemeMode.fromName('OP-1 Nordic Pop'),
          equals(StudioThemeMode.nordicObsidian),
        );
        expect(
          StudioThemeMode.fromName('Nordic Synth Dark'),
          equals(StudioThemeMode.nordicObsidian),
        );
        expect(
          StudioThemeMode.fromName('OP-1 Arcade Pop'),
          equals(StudioThemeMode.arcadePop),
        );
        expect(
          StudioThemeMode.fromName('OP-XY'),
          equals(StudioThemeMode.arcadePop),
        );
        expect(
          StudioThemeMode.fromName('KO-II'),
          equals(StudioThemeMode.arcadePop),
        );
        expect(
          StudioThemeMode.fromName('Arcade Synth Dark'),
          equals(StudioThemeMode.arcadePop),
        );
        expect(
          StudioThemeMode.fromName('Ableton Classic Light'),
          equals(StudioThemeMode.abletonLight),
        );
        expect(
          StudioThemeMode.fromName('Studio Daylight'),
          equals(StudioThemeMode.abletonLight),
        );
        expect(
          StudioThemeMode.fromName('Ableton Modern Dark'),
          equals(StudioThemeMode.abletonDark),
        );
        expect(
          StudioThemeMode.fromName('Studio Graphite'),
          equals(StudioThemeMode.abletonDark),
        );

        expect(
          input_km.KeymapProfilePreset.fromName('Ableton Live 12 Match'),
          equals(input_km.KeymapProfilePreset.abletonLive12),
        );
        expect(
          input_km.KeymapProfilePreset.fromName('Studio Live'),
          equals(input_km.KeymapProfilePreset.abletonLive12),
        );
        expect(
          KeymapProfile.fromName('Ableton'),
          equals(KeymapProfile.ableton),
        );
        expect(
          KeymapProfile.fromName('Bitwig Studio 5 Match'),
          equals(KeymapProfile.bitwig),
        );
        expect(
          KeymapProfile.fromName('Logic Pro 11 Match'),
          equals(KeymapProfile.logicPro11),
        );
        expect(
          KeymapProfile.fromName('FL Studio 24 Match'),
          equals(KeymapProfile.flStudio24),
        );
        expect(
          input_km.KeymapProfilePreset.fromName('Pro Tools Match'),
          equals(input_km.KeymapProfilePreset.proTools),
        );

        // Persisted JSON preference migration
        final migratedUser = UserPrefs.fromJson(<String, Object?>{
          'theme_preset': 'OP-1 Arcade Pop',
          'keymap_profile': 'Ableton Live 12 Match',
        });
        expect(migratedUser.themePreset, equals(StudioThemePreset.arcadePop));
        expect(migratedUser.keymapProfile, equals('Studio Live'));

        final migratedDisplay = DisplayAndInputPreferences.fromJson(
          <String, Object?>{'keymap_profile': 'Bitwig Studio 5 Match'},
        );
        expect(migratedDisplay.keymapProfile, equals('Modular Grid'));

        final customUser = UserPrefs.fromJson(<String, Object?>{
          'keymap_profile': 'Vim',
        });
        expect(customUser.keymapProfile, equals('Vim'));

        final migratedPlugin =
            PluginAndVstPreferences.fromJson(<String, Object?>{
              'preferred_gui_stream_mode':
                  'Mode A (Vector Knobs) + Mode B (60 FPS YCoCg-R)',
            });
        expectCleanText(
          migratedPlugin.preferredGuiStreamMode,
          contextLabel: 'PluginAndVstPreferences.preferredGuiStreamMode',
        );
      },
    );

    test(
      '2. Daylight Studio and Dark theme stereo meters enforce >= 3.0:1 WCAG contrast including fromRustSpec neon clamping',
      () {
        const daylight = StudioThemeData.abletonLight;
        for (final meter in <Color>[
          daylight.meterGreen,
          daylight.meterYellow,
          daylight.meterRed,
        ]) {
          expect(contrastRatio(meter, daylight.background), greaterThan(3.0));
          expect(contrastRatio(meter, daylight.surface), greaterThan(3.0));
          expect(contrastRatio(meter, daylight.card), greaterThan(3.0));
        }

        // Simulate a Rust palette payload sending pastel/neon dark-mode meter colors for abletonLight.
        final clampedLight = StudioThemeData.fromRustSpec(<String, Object?>{
          'theme_id': 'abletonLight',
          'background_hex': '#D6D6D6',
          'surface_hex': '#E2E2E2',
          'card_hex': '#EDEDED',
          'meter_green_hex': '#06D6A0',
          'meter_yellow_hex': '#FFD166',
          'meter_red_hex': '#FF8FA3',
        });
        expect(
          contrastRatio(clampedLight.meterGreen, clampedLight.card),
          greaterThan(3.5),
        );
        expect(
          contrastRatio(clampedLight.meterYellow, clampedLight.card),
          greaterThan(3.5),
        );
        expect(
          contrastRatio(clampedLight.meterRed, clampedLight.card),
          greaterThan(4.0),
        );

        const dark = StudioThemeData.nordicObsidian;
        for (final meter in <Color>[
          dark.meterGreen,
          dark.meterYellow,
          dark.meterRed,
        ]) {
          expect(contrastRatio(meter, dark.faderTrack), greaterThan(4.5));
          expect(contrastRatio(meter, dark.background), greaterThan(4.5));
        }
      },
    );

    testWidgets(
      '3. Mounted PreferencesModal & CommandPaletteModal are borderless-tabbed, monochrome when inactive, and 100% brand/jargon-free',
      (WidgetTester tester) async {
        await configureViewport(tester, const Size(1440, 900));
        final controller = await createController('prefs_palette');

        await tester.pumpWidget(
          MaterialApp(
            home: Scaffold(
              body: StudioThemeScope(
                theme: controller.themeManager.theme,
                themeManager: controller.themeManager,
                child: PreferencesModal(
                  initialPreferences: controller.preferences,
                  onSavePreferences: controller.updatePreferences,
                  controller: controller,
                ),
              ),
            ),
          ),
        );
        await settleUi(tester);

        final theme = controller.themeManager.theme;
        // Sidebar tabs: borderless & unselected tabs strictly monochrome.
        for (final tabName in <String>[
          'display',
          'theme',
          'audio',
          'midi',
          'workspace',
          'video',
          'collab',
          'agent',
          'keymap',
        ]) {
          final tabKey = Key('pref_sidebar_tab_$tabName');
          final deco = boxDecorationOf(tester, tabKey);
          expect(
            isBorderless(deco),
            isTrue,
            reason: 'Preferences tab $tabName must be borderless',
          );
          final size = tester.getSize(find.byKey(tabKey));
          expect(size.height, greaterThanOrEqualTo(28.0));
          if (tabName != 'audio') {
            expect(deco?.color, equals(Colors.transparent));
            final text = tester.widget<Text>(
              find.descendant(
                of: find.byKey(tabKey),
                matching: find.byType(Text),
              ),
            );
            expect(text.style?.color, equals(theme.secondaryText));
            final icon = tester.widget<TonaSvgIcon>(
              find.descendant(
                of: find.byKey(tabKey),
                matching: find.byType(TonaSvgIcon),
              ),
            );
            expect(icon.color, equals(theme.secondaryText));
          }
        }
        expect(
          isBorderless(
            boxDecorationOf(tester, const Key('pref_modal_close_btn')),
          ),
          isTrue,
        );

        // Visit every Preferences tab and verify zero trademarks or internal jargon.
        for (final tabName in <String>[
          'display',
          'theme',
          'audio',
          'midi',
          'workspace',
          'warp',
          'video',
          'collab',
          'keymap',
        ]) {
          await tester.tap(find.byKey(Key('pref_tab_$tabName')));
          await settleUi(tester);
          expect(tester.takeException(), isNull);
          assertAllVisibleTextsClean(tester, 'Preferences[$tabName]');
          if (tabName == 'midi') {
            expect(find.text('MIDI & Tempo Link Sync'), findsOneWidget);
            expect(find.text('Tempo Link Sync'), findsOneWidget);
          } else if (tabName == 'workspace') {
            expect(find.text('Export Live Set (.als)'), findsOneWidget);
            expect(find.text('Import Live Set (.als)'), findsOneWidget);
            expect(find.text('Project Snapshot'), findsOneWidget);
            expect(find.text('Version History'), findsOneWidget);
            expect(find.text('JJ Working Copy'), findsNothing);
          } else if (tabName == 'video') {
            expect(find.text('Video & Social Export Settings'), findsOneWidget);
            final headerIcon = tester.widget<TonaSvgIcon>(
              find.descendant(
                of: find.byKey(const Key('pref_video_export_header_badge')),
                matching: find.byType(TonaSvgIcon),
              ),
            );
            expect(headerIcon.color, equals(theme.secondaryText));
          } else if (tabName == 'keymap') {
            expect(find.text('Studio Live'), findsOneWidget);
            expect(find.text('Modular Grid'), findsOneWidget);
            expect(find.text('Linear Composer'), findsOneWidget);
            expect(find.text('Pattern Studio'), findsOneWidget);
          }
        }

        // Verify Command Palette has brand-free & jargon-free labels.
        await tester.pumpWidget(
          MaterialApp(
            home: Scaffold(
              body: StudioThemeScope(
                theme: theme,
                themeManager: controller.themeManager,
                child: CommandPaletteModal(controller: controller),
              ),
            ),
          ),
        );
        await settleUi(tester);
        await tester.enterText(find.byType(TextField).first, 'Version History');
        await settleUi(tester);
        expect(find.text('Toggle Version History'), findsOneWidget);
        assertAllVisibleTextsClean(tester, 'CommandPalette');

        // Verify controller .als export banner is brand-free.
        final alsBytes = await controller.exportAbletonAls();
        expect(alsBytes, isNotEmpty);
        expect(controller.lastStatusBanner, equals('Exported Live Set (.als)'));
        expectCleanText(
          controller.lastStatusBanner ?? '',
          contextLabel: 'exportAbletonAls.lastStatusBanner',
        );
      },
    );
  });
}
