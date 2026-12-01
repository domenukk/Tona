import 'dart:io';
import 'dart:math' as math;

import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:tona/src/core/bridge/tona_rust_bridge.dart';
import 'package:tona/src/core/constants/app_constants.dart';
import 'package:tona/src/core/icons/tona_icons.dart';
import 'package:tona/src/core/input/keymap_controller.dart' as input_km;
import 'package:tona/src/core/keymap/keymap_controller.dart';
import 'package:tona/src/core/models/sample_chop_models.dart';
import 'package:tona/src/core/models/studio_collab_models.dart';
import 'package:tona/src/core/models/studio_preferences_models.dart';
import 'package:tona/src/features/editor/tona_code_editor_panel.dart';
import 'package:tona/src/features/live_performance/remote_vst_viewport.dart';
import 'package:tona/src/features/preferences/preferences_modal.dart';
import 'package:tona/src/features/preferences/theme_manager.dart';
import 'package:tona/src/features/studio/adaptive_studio_viewport.dart';
import 'package:tona/src/features/studio/live_studio_app_shell.dart';
import 'package:tona/src/features/studio/track_instrument_picker_menu.dart';

import 'test_font_loader.dart';

const List<String> _kBannedUiTrademarks = <String>[
  'op-1',
  'op-xy',
  'ko-ii',
  'ableton',
  'skynet',
  'moog',
  'roland',
  'rhodes',
  'wurlitzer',
  'bitwig',
  'logic pro',
  'fl studio',
  'pro tools',
];

const List<String> _kBannedInternalJargon = <String>[
  'low_freq',
  'high_freq',
  'low_gain',
  'high_gain',
  'peak1_freq',
  'peak1_gain',
  'jj working copy',
  '.vibe / jj',
  'tier 1: live host',
  'tier 2:',
  'tier 3:',
  'ycocg',
  '.vstem',
  '⚙',
];

const String _kM407Script = '''
bpm: 126
root: C3
scale: #minor

kick = Drum()
sub = Sub(cutoff: 420hz, res: 0.25)
  .eq(low_freq: 110hz, low_gain: 2.0db, peak1_freq: 950hz, peak1_gain: -1.5db, high_freq: 7200hz, high_gain: 1.2db)
  .compress(thresh: -18db, ratio: 4.0)
lead = PolySynth(waveform: #saw, cutoff: 1800hz, res: 0.30)
  .reverb(room_size: 0.55, pre_delay: 18ms, mix: 0.28)
chop = Sample("cyber_synth_chop.wav", slices: 8)
rack = DrumRack(sample: "analog_kick")
pad = PolySynth(waveform: #triangle, cutoff: 1200hz)
hat = Drum()
snare = Drum()

kick -> sub.compress.sidechain

#intro 4bars {
    kick  [X _ _ _  X _ _ _  X _ _ _  X _ _ _]
    hat   [_ x _ x  _ x _ x  _ x _ x  _ x _ x]
    snare [_ _ _ _  X _ _ _  _ _ _ _  X _ _ _]
    sub   [C2 _ _ C2  Eb2 _ F2 _  C2 _ _ C2  G1 _ Bb1 _]
    lead  [C4 Eb4 G4 Bb4  C5 _ G4 _  F4 Ab4 C5 _  G4 _ Eb4 _]
    pad   [[C3 Eb3 G3] _ _ _  [F3 Ab3 C4] _ _ _]
}

#drop 4bars {
    kick  [X _ _ _  X _ _ _  X _ _ _  X _ _ _]
    snare [_ _ _ _  X _ _ _  _ _ _ _  X _ _ _]
    hat   [x x x x  x x x x  x x x x  x x x x]
    sub   [C2 C2 _ Eb2  F2 _ G2 _  C2 C2 _ Bb1  Ab1 _ G1 _]
    lead  [C5 _ Bb4 G4  F4 G4 Eb4 _  C5 _ D5 Eb5  Bb4 _ G4 _]
    pad   [[C3 G3 C4] _ _ _  [Ab2 Eb3 Ab3] _ _ _]
}

song {
    #intro
    #drop
}
''';

double _contrastRatio(Color a, Color b) {
  final l1 = a.computeLuminance();
  final l2 = b.computeLuminance();
  return (math.max(l1, l2) + 0.05) / (math.min(l1, l2) + 0.05);
}

void _expectCleanText(String text, {required String contextLabel}) {
  final lower = text.toLowerCase();
  for (final brand in _kBannedUiTrademarks) {
    expect(
      lower.contains(brand),
      isFalse,
      reason: '$contextLabel contains trademark "$brand": "$text"',
    );
  }
  for (final jargon in _kBannedInternalJargon) {
    expect(
      lower.contains(jargon),
      isFalse,
      reason: '$contextLabel contains internal jargon "$jargon": "$text"',
    );
  }
}

void _assertAllVisibleTextsClean(WidgetTester tester, String surfaceLabel) {
  for (final element in find.byType(Text).evaluate()) {
    final textWidget = element.widget as Text;
    final raw = textWidget.data ?? textWidget.textSpan?.toPlainText() ?? '';
    if (raw.trim().isEmpty) continue;
    // Skip raw Tona code lines rendered inside TonaCodeEditorPanel.
    bool insideCodeEditor = false;
    element.visitAncestorElements((Element ancestor) {
      if (ancestor.widget is TonaCodeEditorPanel) {
        insideCodeEditor = true;
        return false;
      }
      return true;
    });
    if (insideCodeEditor) continue;
    _expectCleanText(raw, contextLabel: '$surfaceLabel Text');
  }
}

Future<void> _settleUi(WidgetTester tester) async {
  await tester.pump();
  await tester.pump(const Duration(milliseconds: 360));
  await tester.pump(const Duration(milliseconds: 60));
}

Future<void> _configureViewport(WidgetTester tester, Size size) async {
  await tester.binding.setSurfaceSize(size);
  tester.view.physicalSize = size;
  tester.view.devicePixelRatio = 1.0;
  addTearDown(() async {
    await tester.binding.setSurfaceSize(null);
    tester.view.resetPhysicalSize();
    tester.view.resetDevicePixelRatio();
  });
}

Future<TonaStudioController> _createController(
  String tag, {
  String script = _kM407Script,
}) async {
  final dir = Directory.systemTemp.createTempSync('tona_m40_7_${tag}_');
  addTearDown(() {
    if (dir.existsSync()) {
      dir.deleteSync(recursive: true);
    }
  });
  final controller = TonaStudioController(
    bridge: TonaRustBridge.open(storageDirPath: dir.path),
    initialIsPlaying: false,
    initialScript: script,
  );
  addTearDown(controller.dispose);
  await controller.initialize(
    startTelemetryLoop: false,
    restoreFromDisk: false,
  );
  controller.loadScript(script, quantized: false);
  return controller;
}

BoxDecoration? _boxDecorationOf(WidgetTester tester, Key key) {
  final finder = find.byKey(key);
  expect(finder, findsOneWidget, reason: 'Expected Container with key $key');
  final container = tester.widget<Container>(finder);
  return container.decoration as BoxDecoration?;
}

bool _isBorderless(BoxDecoration? deco) {
  if (deco == null || deco.border == null) return true;
  final border = deco.border;
  if (border is Border) {
    return border.top.color.a == 0.0 &&
        border.bottom.color.a == 0.0 &&
        border.left.color.a == 0.0 &&
        border.right.color.a == 0.0;
  }
  return false;
}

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
          _expectCleanText(
            mode.displayName,
            contextLabel: 'StudioThemeMode.${mode.name}.displayName',
          );
          _expectCleanText(
            mode.description,
            contextLabel: 'StudioThemeMode.${mode.name}.description',
          );
        }
        for (final preset in StudioThemePreset.values) {
          _expectCleanText(
            preset.displayName,
            contextLabel: 'StudioThemePreset.${preset.name}.displayName',
          );
          _expectCleanText(
            preset.description,
            contextLabel: 'StudioThemePreset.${preset.name}.description',
          );
        }
        for (final km in input_km.KeymapProfilePreset.values) {
          _expectCleanText(
            km.displayName,
            contextLabel: 'KeymapProfilePreset.${km.name}.displayName',
          );
          _expectCleanText(
            km.description,
            contextLabel: 'KeymapProfilePreset.${km.name}.description',
          );
        }
        for (final dawKm in input_km.DawKeymapPreset.values) {
          _expectCleanText(
            dawKm.displayName,
            contextLabel: 'DawKeymapPreset.${dawKm.name}.displayName',
          );
          _expectCleanText(
            dawKm.description,
            contextLabel: 'DawKeymapPreset.${dawKm.name}.description',
          );
        }
        for (final profile in KeymapProfile.values) {
          _expectCleanText(
            profile.displayName,
            contextLabel: 'KeymapProfile.${profile.name}.displayName',
          );
          _expectCleanText(
            profile.description,
            contextLabel: 'KeymapProfile.${profile.name}.description',
          );
        }
        for (final knob in KnobDragMode.values) {
          _expectCleanText(
            knob.description,
            contextLabel: 'KnobDragMode.${knob.name}.description',
          );
        }
        for (final backend in StudioBackendMode.values) {
          _expectCleanText(
            backend.description,
            contextLabel: 'StudioBackendMode.${backend.name}.description',
          );
        }
        for (final icon in TonaIcon.values) {
          _expectCleanText(
            icon.semanticLabel,
            contextLabel: 'TonaIcon.${icon.name}.semanticLabel',
          );
        }
        for (final sample in StudioSampleCatalogEntry.defaultCatalog) {
          _expectCleanText(
            sample.fileName,
            contextLabel: 'StudioSampleCatalogEntry.fileName',
          );
          _expectCleanText(
            sample.title,
            contextLabel: 'StudioSampleCatalogEntry.title',
          );
          _expectCleanText(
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
          _expectCleanText(
            action.label,
            contextLabel: 'StudioAction.${action.name}.label',
          );
        }
        expect(
          input_km.StudioAction.consolidateToVstem.label,
          equals('Consolidate to 24-bit Audio Stem'),
        );
        for (final choice in TrackInstrumentChoice.values) {
          _expectCleanText(
            choice.label,
            contextLabel: 'TrackInstrumentChoice.${choice.name}.label',
          );
          _expectCleanText(
            choice.tonaExpr,
            contextLabel: 'TrackInstrumentChoice.${choice.name}.tonaExpr',
          );
          expect(choice.tonaExpr.contains('909'), isFalse);
          expect(choice.tonaExpr.contains('808'), isFalse);
        }
        for (final tier in RemoteVstTier.values) {
          _expectCleanText(
            tier.label,
            contextLabel: 'RemoteVstTier.${tier.name}.label',
          );
        }
        for (final mode in RemoteVstDisplayMode.values) {
          _expectCleanText(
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
        _expectCleanText(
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
          expect(_contrastRatio(meter, daylight.background), greaterThan(3.0));
          expect(_contrastRatio(meter, daylight.surface), greaterThan(3.0));
          expect(_contrastRatio(meter, daylight.card), greaterThan(3.0));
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
          _contrastRatio(clampedLight.meterGreen, clampedLight.card),
          greaterThan(3.5),
        );
        expect(
          _contrastRatio(clampedLight.meterYellow, clampedLight.card),
          greaterThan(3.5),
        );
        expect(
          _contrastRatio(clampedLight.meterRed, clampedLight.card),
          greaterThan(4.0),
        );

        const dark = StudioThemeData.nordicObsidian;
        for (final meter in <Color>[
          dark.meterGreen,
          dark.meterYellow,
          dark.meterRed,
        ]) {
          expect(_contrastRatio(meter, dark.faderTrack), greaterThan(4.5));
          expect(_contrastRatio(meter, dark.background), greaterThan(4.5));
        }
      },
    );

    testWidgets(
      '3. Mounted PreferencesModal & CommandPaletteModal are borderless-tabbed, monochrome when inactive, and 100% brand/jargon-free',
      (WidgetTester tester) async {
        await _configureViewport(tester, const Size(1440, 900));
        final controller = await _createController('prefs_palette');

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
        await _settleUi(tester);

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
          final deco = _boxDecorationOf(tester, tabKey);
          expect(
            _isBorderless(deco),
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
          _isBorderless(
            _boxDecorationOf(tester, const Key('pref_modal_close_btn')),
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
          await _settleUi(tester);
          expect(tester.takeException(), isNull);
          _assertAllVisibleTextsClean(tester, 'Preferences[$tabName]');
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
        await _settleUi(tester);
        await tester.enterText(find.byType(TextField).first, 'Version History');
        await _settleUi(tester);
        expect(find.text('Toggle Version History'), findsOneWidget);
        _assertAllVisibleTextsClean(tester, 'CommandPalette');

        // Verify controller .als export banner is brand-free.
        final alsBytes = await controller.exportAbletonAls();
        expect(alsBytes, isNotEmpty);
        expect(controller.lastStatusBanner, equals('Exported Live Set (.als)'));
        _expectCleanText(
          controller.lastStatusBanner ?? '',
          contextLabel: 'exportAbletonAls.lastStatusBanner',
        );
      },
    );

    testWidgets(
      '4. Mounted TonaLiveStudioApp (1440x900 Dark & Daylight): borderless surfaces, monochrome idle states, clean EQ labels, deduplicated More & Semantics, and >= 24px targets',
      (WidgetTester tester) async {
        final semanticsHandle = tester.ensureSemantics();
        await _configureViewport(tester, const Size(1440, 900));
        final controller = await _createController('desktop_1440');

        await tester.pumpWidget(
          TonaLiveStudioApp(
            controller: controller,
            initialShowCodeEditor: false,
          ),
        );
        await _settleUi(tester);
        expect(tester.takeException(), isNull);

        for (final themeMode in <StudioThemeMode>[
          StudioThemeMode.nordicObsidian,
          StudioThemeMode.abletonLight,
        ]) {
          controller.setTheme(themeMode);
          await _settleUi(tester);
          expect(tester.takeException(), isNull);
          final theme = controller.themeManager.theme;

          // Verify top-bar borderless clusters, >= 24px targets, and unique button semantics.
          expect(
            _isBorderless(
              _boxDecorationOf(tester, const Key('top_bar_view_switcher')),
            ),
            isTrue,
          );
          expect(
            _isBorderless(
              _boxDecorationOf(tester, const Key('top_bar_transport_cluster')),
            ),
            isTrue,
          );
          final topBarButtons = <Key>[
            const Key('top_bar_projects_button'),
            const Key('view_switcher_arrange'),
            const Key('view_switcher_live'),
            const Key('view_switcher_mix'),
            const Key('view_switcher_code'),
            AppConstants.playPauseButtonKey,
            AppConstants.stopButtonKey,
            const Key('top_bar_record_button'),
            const Key('top_bar_loop_button'),
            const Key('top_bar_toggle_browser_button'),
            const Key('top_bar_export_button'),
            const Key('top_bar_more_menu'),
          ];
          expect(
            find.byKey(const Key('top_bar_recording_controls')),
            findsNothing,
          );
          expect(find.byKey(const Key('top_bar_cpu_meter_pill')), findsNothing);
          expect(find.byKey(const Key('top_bar_lufs_readout')), findsNothing);
          final seenSemantics = <String>{};
          for (final key in topBarButtons) {
            final rect = tester.getRect(find.byKey(key));
            expect(
              rect.width,
              greaterThanOrEqualTo(24.0),
              reason: '$key width < 24px in ${themeMode.name}',
            );
            expect(
              rect.height,
              greaterThanOrEqualTo(24.0),
              reason: '$key height < 24px in ${themeMode.name}',
            );
            expect(
              rect.left,
              greaterThanOrEqualTo(0.0),
              reason: '$key clipped left in ${themeMode.name}',
            );
            expect(
              rect.right,
              lessThanOrEqualTo(1440.0),
              reason: '$key clipped right in ${themeMode.name}',
            );
            final sem = tester.getSemantics(find.byKey(key));
            if (sem.label.isNotEmpty) {
              expect(
                sem.label.contains('\n'),
                isFalse,
                reason: '$key has stacked duplicate semantics: "${sem.label}"',
              );
              expect(
                seenSemantics.add(sem.label),
                isTrue,
                reason: 'Duplicate top-bar Semantics label: "${sem.label}"',
              );
            }
          }

          // Unselected view switcher tabs are strictly monochrome.
          for (final idleViewKey in <Key>[
            const Key('view_switcher_live'),
            const Key('view_switcher_mix'),
            const Key('view_switcher_code'),
          ]) {
            final label = tester.widget<Text>(
              find.descendant(
                of: find.byKey(idleViewKey),
                matching: find.byType(Text),
              ),
            );
            expect(label.style?.color, equals(theme.secondaryText));
          }

          // Desktop More menu hosts secondary controls cleanly while omitting live launcher and latency comp.
          await tester.tap(find.byKey(const Key('top_bar_more_menu')));
          await _settleUi(tester);
          expect(
            find.byKey(const Key('top_bar_more_live_launcher')),
            findsNothing,
          );
          expect(
            find.byKey(const Key('top_bar_more_latency_comp_toggle')),
            findsNothing,
          );
          expect(
            find.byKey(const Key('top_bar_more_projects_manager')),
            findsOneWidget,
          );
          expect(
            find.byKey(const Key('top_bar_more_monitor_toggle')),
            findsOneWidget,
          );
          expect(
            find.byKey(const Key('top_bar_more_count_in_toggle')),
            findsOneWidget,
          );
          expect(
            find.byKey(const Key('top_bar_more_auto_punch_toggle')),
            findsOneWidget,
          );
          expect(find.byKey(const Key('top_bar_more_export')), findsOneWidget);
          expect(find.byKey(const Key('top_bar_undo_button')), findsOneWidget);
          // Dismiss popup menu.
          await tester.tapAt(const Offset(700.0, 300.0));
          await _settleUi(tester);

          // Top bar stereo meter contrast in both Dark & Daylight when playing.
          controller.play();
          controller.telemetryNotifier.value = const RuntimeTelemetryFrame(
            isRunning: true,
            bpm: 126.0,
            currentBeat: 2.0,
            loopLengthBeats: 32.0,
            activeSection: 'intro',
            peakL: 0.55,
            peakR: 0.80,
            rmsL: 0.35,
            rmsR: 0.42,
            phaseCorrelation: 0.85,
            integratedLufs: -14.2,
            cpuLoadPercent: 12.0,
            spectrumBins: <double>[],
            scopeSamples: <double>[],
            trackPeaks: <String, (double, double)>{'sub': (0.60, 0.78)},
          );
          await tester.pump();
          final slotL =
              _boxDecorationOf(tester, const Key('top_bar_master_meter_L'))!;
          final fillL =
              _boxDecorationOf(
                tester,
                const Key('top_bar_master_meter_fill_L'),
              )!;
          final fillR =
              _boxDecorationOf(
                tester,
                const Key('top_bar_master_meter_fill_R'),
              )!;
          expect(_isBorderless(slotL), isTrue);
          expect(
            _contrastRatio(fillL.color!, slotL.color!),
            greaterThan(3.0),
            reason: 'L green meter contrast < 3:1 in ${themeMode.name}',
          );
          expect(
            _contrastRatio(fillR.color!, slotL.color!),
            greaterThan(3.0),
            reason: 'R yellow meter contrast < 3:1 in ${themeMode.name}',
          );
          controller.stop();
          await tester.pump();

          // Devices tab: Slot-0 & EQ/Compressor cards borderless, formatted EQ labels, sidechain ON.
          controller.selectInstrument('sub');
          await tester.tap(find.byKey(BottomDetailTrayKeys.tabDevices));
          await _settleUi(tester);
          expect(tester.takeException(), isNull);
          _assertAllVisibleTextsClean(tester, 'Devices[${themeMode.name}]');
          expect(find.text('low_freq'), findsNothing);
          expect(find.text('high_freq'), findsNothing);
          expect(find.byKey(const Key('knob_low_freq')), findsOneWidget);
          expect(
            find.text('Low Freq').evaluate().isNotEmpty ||
                find.text('LOW FREQ').evaluate().isNotEmpty,
            isTrue,
          );
          expect(
            _isBorderless(
              _boxDecorationOf(tester, const Key('device_card_Sub')),
            ),
            isTrue,
          );
          final slot0Badge = find.byKey(
            const Key('device_rack_slot0_instrument_badge_sub'),
          );
          if (slot0Badge.evaluate().isNotEmpty) {
            expect(
              _isBorderless(
                _boxDecorationOf(
                  tester,
                  const Key('device_rack_slot0_instrument_badge_sub'),
                ),
              ),
              isTrue,
            );
            expect(
              tester.getSize(slot0Badge).height,
              greaterThanOrEqualTo(24.0),
            );
          }
          for (final rackKey in <Key>[
            const Key('device_rack_add_track_btn'),
            const Key('device_rack_track_select_badge_0'),
            const Key('device_rack_macros_toggle_btn'),
          ]) {
            final rf = find.byKey(rackKey);
            if (rf.evaluate().isNotEmpty) {
              final rSize = tester.getSize(rf.first);
              expect(
                rSize.width,
                greaterThanOrEqualTo(24.0),
                reason: '$rackKey',
              );
              expect(
                rSize.height,
                greaterThanOrEqualTo(24.0),
                reason: '$rackKey',
              );
            }
          }

          // Piano Roll: borderless sequence pills, octave >= 24px, & expression lane badges.
          await tester.tap(
            find.byKey(BottomDetailTrayKeys.patternSubModePianoRoll),
          );
          await _settleUi(tester);
          expect(tester.takeException(), isNull);
          _assertAllVisibleTextsClean(tester, 'PianoRoll[${themeMode.name}]');
          expect(
            _isBorderless(
              _boxDecorationOf(
                tester,
                const Key('piano_roll_seq_pill_badge_0'),
              ),
            ),
            isTrue,
          );
          if (find
              .byKey(const Key('piano_roll_live_keys_mode_btn'))
              .evaluate()
              .isEmpty) {
            await tester.tap(
              find.byKey(const Key('piano_roll_tools_drawer_toggle_btn')),
            );
            await _settleUi(tester);
          }
          await tester.tap(
            find.byKey(const Key('piano_roll_live_keys_mode_btn')),
          );
          await _settleUi(tester);
          for (final octKey in <Key>[
            const Key('piano_roll_live_octave_down_btn'),
            const Key('piano_roll_live_octave_up_btn'),
          ]) {
            final octSize = tester.getSize(find.byKey(octKey));
            expect(
              octSize.width,
              greaterThanOrEqualTo(24.0),
              reason: '$octKey',
            );
            expect(
              octSize.height,
              greaterThanOrEqualTo(24.0),
              reason: '$octKey',
            );
          }
          await tester.tap(
            find.byKey(const Key('piano_roll_live_keys_mode_btn')),
          );
          await _settleUi(tester);
          final propLane = find.byKey(
            const Key('piano_roll_prop_lane_badge_velocity'),
          );
          if (propLane.evaluate().isNotEmpty) {
            expect(
              _isBorderless(
                _boxDecorationOf(
                  tester,
                  const Key('piano_roll_prop_lane_badge_velocity'),
                ),
              ),
              isTrue,
            );
          }

          // Drum Matrix & DrumRack + Sampler Chop: brand-free titles, monochrome unselected file badge, no '4s'/'8s'.
          controller.selectInstrument('rack');
          await tester.tap(
            find.byKey(BottomDetailTrayKeys.patternSubModeDrumMatrix),
          );
          await _settleUi(tester);
          expect(tester.takeException(), isNull);
          _assertAllVisibleTextsClean(tester, 'DrumRack[${themeMode.name}]');

          controller.selectInstrument('chop');
          final audioTab = find.byKey(BottomDetailTrayKeys.tabAudio);
          if (audioTab.evaluate().isNotEmpty) {
            await tester.tap(audioTab);
            await _settleUi(tester);
            expect(tester.takeException(), isNull);
            _assertAllVisibleTextsClean(
              tester,
              'SamplerChop[${themeMode.name}]',
            );
            expect(find.text('4s'), findsNothing);
            expect(find.text('8s'), findsNothing);
            expect(find.text('16s'), findsNothing);
            expect(find.text('32s'), findsNothing);
            final idleFileBadge = find.byKey(
              const Key('disk_sample_file_badge_drum_break_120bpm.wav'),
            );
            if (idleFileBadge.evaluate().isNotEmpty) {
              final badgeTxt = tester.widget<Text>(
                find.descendant(of: idleFileBadge, matching: find.byType(Text)),
              );
              expect(badgeTxt.style?.color, equals(theme.secondaryText));
            }
          }

          // Video Stage: borderless preview, export pill, fullscreen toggle >= 24px.
          final directVideoTab = find.byKey(BottomDetailTrayKeys.tabVideo);
          if (directVideoTab.evaluate().isEmpty) {
            await tester.tap(find.byKey(const Key('bottom_detail_more_menu')));
            await _settleUi(tester);
          }
          await tester.tap(find.byKey(BottomDetailTrayKeys.tabVideo));
          await _settleUi(tester);
          expect(tester.takeException(), isNull);
          _assertAllVisibleTextsClean(tester, 'VideoStage[${themeMode.name}]');
          expect(
            _isBorderless(
              _boxDecorationOf(tester, BottomDetailTrayKeys.videoStagePreview),
            ),
            isTrue,
          );
          expect(
            _isBorderless(
              _boxDecorationOf(
                tester,
                const Key('video_stage_export_mp4_badge'),
              ),
            ),
            isTrue,
          );
          final fsSize = tester.getSize(
            find.byKey(BottomDetailTrayKeys.videoFullscreenToggle),
          );
          expect(fsSize.width, greaterThanOrEqualTo(24.0));
          expect(fsSize.height, greaterThanOrEqualTo(24.0));

          // Mix Console: borderless channel pills, monochrome SAFE, 24x24 M/S/R, stereo meter contrast.
          await tester.tap(find.byKey(const Key('view_switcher_mix')));
          await _settleUi(tester);
          if (find
              .byKey(const Key('mixer_return_solo_safe_a'))
              .evaluate()
              .isEmpty) {
            await tester.tap(
              find.byKey(const Key('mixer_toggle_advanced_io_btn')),
            );
            await _settleUi(tester);
          }
          expect(tester.takeException(), isNull);
          _assertAllVisibleTextsClean(tester, 'MixConsole[${themeMode.name}]');
          expect(
            _isBorderless(
              _boxDecorationOf(tester, const Key('mixer_device_slots_sub')),
            ),
            isTrue,
          );
          expect(
            _isBorderless(
              _boxDecorationOf(tester, const Key('mixer_return_solo_safe_a')),
            ),
            isTrue,
          );
          final safeText = tester.widget<Text>(
            find.descendant(
              of: find.byKey(const Key('mixer_return_solo_safe_a')),
              matching: find.byType(Text),
            ),
          );
          expect(safeText.style?.color, equals(theme.secondaryText));
          final muteSize = tester.getSize(
            find.byKey(const Key('in_place_mute_sub')),
          );
          expect(muteSize.width, greaterThanOrEqualTo(24.0));
          expect(muteSize.height, greaterThanOrEqualTo(24.0));
          final phaseSize = tester.getSize(
            find.byKey(const Key('mixer_phase_invert_sub')),
          );
          expect(phaseSize.width, greaterThanOrEqualTo(24.0));
          expect(phaseSize.height, greaterThanOrEqualTo(24.0));

          final faderCol =
              _boxDecorationOf(tester, const Key('fader_meter_col_L_sub'))!;
          final faderFill =
              _boxDecorationOf(tester, const Key('fader_meter_fill_L_sub'))!;
          expect(_isBorderless(faderCol), isTrue);
          expect(
            _contrastRatio(faderFill.color!, faderCol.color!),
            greaterThan(3.0),
          );

          // Return to Arrange for next theme iteration.
          await tester.tap(find.byKey(const Key('view_switcher_arrange')));
          await _settleUi(tester);
        }
        semanticsHandle.dispose();
      },
    );

    testWidgets(
      '5. Responsive zero-overflow at 1280x720 (>= 20 visible code editor lines) and 390x844 mobile (>= 40px touch targets) in Dark & Daylight',
      (WidgetTester tester) async {
        final controller = await _createController('responsive_1280_390');

        // --- 1280x720 Desktop (Dark & Daylight) ---
        await _configureViewport(tester, const Size(1280, 720));
        await tester.pumpWidget(
          TonaLiveStudioApp(
            controller: controller,
            initialShowCodeEditor: false,
          ),
        );
        await _settleUi(tester);
        expect(tester.takeException(), isNull);

        for (final mode in <StudioThemeMode>[
          StudioThemeMode.nordicObsidian,
          StudioThemeMode.abletonLight,
        ]) {
          controller.setTheme(mode);
          await _settleUi(tester);
          expect(tester.takeException(), isNull);

          // Export & More menu buttons fit cleanly inside 1280px width without horizontal overflow.
          final moreRect = tester.getRect(
            find.byKey(const Key('top_bar_more_menu')),
          );
          expect(moreRect.right, lessThanOrEqualTo(1280.0));
          expect(moreRect.width, greaterThanOrEqualTo(24.0));
          expect(moreRect.height, greaterThanOrEqualTo(24.0));

          // Switch to Code view and verify >= 20 visible code editor lines at 1280x720.
          await tester.tap(find.byKey(const Key('view_switcher_code')));
          await _settleUi(tester);
          expect(tester.takeException(), isNull);
          final editorFinder = find.byType(TonaCodeEditorPanel);
          expect(editorFinder, findsOneWidget);
          final editableFinder = find.descendant(
            of: editorFinder,
            matching: find.byType(EditableText),
          );
          expect(editableFinder, findsOneWidget);
          final editable = tester.widget<EditableText>(editableFinder);
          final editableRect = tester.getRect(editableFinder);
          final fontSize = editable.style.fontSize ?? 13.0;
          final lineHeight = fontSize * (editable.style.height ?? 1.4);
          final visibleLines = editableRect.height / lineHeight;
          expect(
            visibleLines,
            greaterThanOrEqualTo(20.0),
            reason:
                'Expected >= 20 visible code lines at 1280x720 (${mode.name}), got ${visibleLines.toStringAsFixed(1)} (editorH=${editableRect.height}, lineH=$lineHeight)',
          );

          // Switch to Mix Console at 1280x720 -> zero overflow.
          await tester.tap(find.byKey(const Key('view_switcher_mix')));
          await _settleUi(tester);
          expect(tester.takeException(), isNull);

          await tester.tap(find.byKey(const Key('view_switcher_arrange')));
          await _settleUi(tester);
          expect(tester.takeException(), isNull);
        }

        // --- 390x844 Mobile (Dark & Daylight) ---
        await tester.binding.setSurfaceSize(const Size(390, 844));
        tester.view.physicalSize = const Size(390, 844);
        await _settleUi(tester);
        expect(tester.takeException(), isNull);

        for (final mode in <StudioThemeMode>[
          StudioThemeMode.nordicObsidian,
          StudioThemeMode.abletonLight,
        ]) {
          controller.setTheme(mode);
          await _settleUi(tester);
          expect(tester.takeException(), isNull);
          _assertAllVisibleTextsClean(tester, 'Mobile390x844[${mode.name}]');

          // Verify all 4 mobile thumb navigation targets meet >= 40px touch floor and stay within 390px.
          for (final surface in CompactThumbSurface.values) {
            final tabFinder = find.byKey(
              Key('compact_thumb_tab_${surface.name}'),
            );
            expect(tabFinder, findsOneWidget);
            final rect = tester.getRect(tabFinder);
            expect(
              rect.width,
              greaterThanOrEqualTo(40.0),
              reason:
                  'compact_thumb_tab_${surface.name} width < 40px (${mode.name})',
            );
            expect(
              rect.height,
              greaterThanOrEqualTo(40.0),
              reason:
                  'compact_thumb_tab_${surface.name} height < 40px (${mode.name})',
            );
            expect(rect.left, greaterThanOrEqualTo(0.0));
            expect(rect.right, lessThanOrEqualTo(390.0));
            await tester.tap(tabFinder);
            await _settleUi(tester);
            expect(
              tester.takeException(),
              isNull,
              reason: 'Overflow on mobile ${surface.name} in ${mode.name}',
            );
            _assertAllVisibleTextsClean(
              tester,
              'Mobile390x844[${mode.name}/${surface.name}]',
            );
          }
        }
      },
    );
  });
}
