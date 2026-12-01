import 'dart:async';
import 'dart:io';
import 'dart:ui' show Tristate;

import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:tona/main.dart';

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
  final dir = Directory.systemTemp.createTempSync('tona_m24_8_${tag}_');
  addTearDown(() {
    if (dir.existsSync()) {
      dir.deleteSync(recursive: true);
    }
  });
  return TonaRustBridge.open(storageDirPath: dir.path);
}

BorderSide _resolveButtonBorderSide(ButtonStyle style) {
  final directSide = style.side?.resolve(const <WidgetState>{});
  if (directSide != null) {
    return directSide;
  }
  final shape = style.shape?.resolve(const <WidgetState>{});
  if (shape is OutlinedBorder) {
    return shape.side;
  }
  return BorderSide.none;
}

void _assertMonochromeActionButton(
  WidgetTester tester, {
  required Key key,
  required StudioThemeData studioTheme,
  required Color accentColor,
  required String expectedLabel,
}) {
  final btnFinder = find.byKey(key);
  expect(
    btnFinder,
    findsOneWidget,
    reason: 'Expected action button $key ($expectedLabel)',
  );

  final widget = tester.widget(btnFinder);
  final ButtonStyle? style = switch (widget) {
    final ElevatedButton b => b.style,
    final OutlinedButton b => b.style,
    _ => null,
  };
  expect(style, isNotNull, reason: 'Expected ButtonStyle on $key');

  final bg = style!.backgroundColor?.resolve(const <WidgetState>{});
  final fg = style.foregroundColor?.resolve(const <WidgetState>{});
  final side = _resolveButtonBorderSide(style);

  expect(
    bg,
    equals(studioTheme.card),
    reason: '$expectedLabel ($key) idle background must be monochrome card',
  );
  expect(
    bg,
    isNot(equals(accentColor)),
    reason: '$expectedLabel ($key) idle background must not be accented',
  );
  expect(
    fg,
    equals(studioTheme.primaryText),
    reason: '$expectedLabel ($key) foreground must be primaryText',
  );
  expect(
    side,
    equals(BorderSide.none),
    reason:
        '$expectedLabel ($key) idle button must be borderless (BorderSide.none)',
  );

  final textFinder = find.descendant(
    of: btnFinder,
    matching: find.byType(Text),
  );
  expect(textFinder, findsOneWidget);
  final textWidget = tester.widget<Text>(textFinder);
  expect(textWidget.data, equals(expectedLabel));
  expect(textWidget.style?.color, equals(studioTheme.primaryText));
  expect(textWidget.style?.color, isNot(equals(accentColor)));

  final iconFinder = find.descendant(
    of: btnFinder,
    matching: find.byType(TonaSvgIcon),
  );
  expect(iconFinder, findsOneWidget);
  final iconWidget = tester.widget<TonaSvgIcon>(iconFinder);
  expect(
    iconWidget.color == studioTheme.primaryText ||
        iconWidget.color == studioTheme.secondaryText,
    isTrue,
    reason: '$expectedLabel ($key) icon must use monochrome text color',
  );
  expect(iconWidget.color, isNot(equals(accentColor)));
}

void main() {
  setUpAll(() async {
    TestWidgetsFlutterBinding.ensureInitialized();
    await loadRealTestFonts();
  });

  group(
    'M24.8 (iter499): Preferences Auto-Scroll, Monochrome Export/Import Actions & Mobile Nav Semantics',
    () {
      testWidgets(
        '1. Opening PreferencesModal on File & Workspace (or Video & Stem Export) at 390x844 auto-scrolls the active tab pill into visible viewport bounds',
        (WidgetTester tester) async {
          _configureViewport(tester, const Size(390, 844));
          final controller = TonaStudioController(
            bridge: _openIsolatedBridge('compact_prefs_autoscroll'),
            initialIsPlaying: false,
          );
          addTearDown(controller.dispose);
          await controller.initialize(
            startTelemetryLoop: false,
            restoreFromDisk: false,
          );

          await tester.pumpWidget(
            TonaLiveStudioApp(
              controller: controller,
              initialShowCodeEditor: false,
            ),
          );
          await tester.pumpAndSettle();

          // Mobile AppBar keeps monochrome Export pill and More sheet (•••) Preferences item.
          expect(
            find.byKey(const Key('mobile_app_bar_export_button')),
            findsOneWidget,
          );
          final mobileMoreBtn = find.byKey(
            const Key('mobile_app_bar_more_button'),
          );
          expect(mobileMoreBtn, findsOneWidget);
          await tester.tap(mobileMoreBtn);
          await tester.pumpAndSettle();
          final morePrefsItem = find.byKey(
            const Key('mobile_more_sheet_preferences'),
          );
          expect(morePrefsItem, findsOneWidget);
          await Scrollable.ensureVisible(tester.element(morePrefsItem));
          await tester.pumpAndSettle();
          await tester.tap(morePrefsItem);
          await tester.pumpAndSettle();
          expect(
            find.byKey(const Key('pref_compact_tab_strip')),
            findsOneWidget,
          );
          await tester.tap(find.byKey(const Key('pref_cancel_btn')));
          await tester.pumpAndSettle();

          // Open PreferencesModal directly on 'workspace' at 390x844 and verify auto-scroll brings tab into view.
          final navCtx = tester.element(find.byType(Scaffold).first);
          unawaited(
            PreferencesModal.show(
              navCtx,
              currentPreferences: controller.preferencesData,
              onSavePreferences: controller.updatePreferences,
              controller: controller,
              initialTabName: 'workspace',
            ),
          );
          await tester.pumpAndSettle();

          expect(
            find.byKey(const Key('pref_compact_tab_strip')),
            findsOneWidget,
          );
          final workspacePill = find.byKey(const Key('pref_tab_workspace'));
          expect(workspacePill, findsOneWidget);
          final workspaceRect = tester.getRect(workspacePill);
          expect(
            workspaceRect.left,
            greaterThanOrEqualTo(0.0),
            reason:
                'Active File & Workspace tab left edge (${workspaceRect.left}) must be >= 0 at 390x844',
          );
          expect(
            workspaceRect.right,
            lessThanOrEqualTo(390.0),
            reason:
                'Active File & Workspace tab right edge (${workspaceRect.right}) must be <= 390 at 390x844',
          );

          // Selecting neighboring tabs (e.g. Plugins -> Record & Warp -> Video & Stem Export)
          // keeps scrolling each newly selected active tab into [0, 390].
          for (final nextKey in const <String>[
            'pref_tab_plugins',
            'pref_tab_warp',
            'pref_tab_video_export',
            'pref_tab_collab',
            'pref_tab_agent',
            'pref_tab_keymap',
          ]) {
            final nextFinder = find.byKey(Key(nextKey));
            await Scrollable.ensureVisible(tester.element(nextFinder));
            await tester.pumpAndSettle();
            await tester.tap(nextFinder);
            await tester.pumpAndSettle();
            final activeRect = tester.getRect(nextFinder);
            expect(
              activeRect.left,
              greaterThanOrEqualTo(0.0),
              reason: '$nextKey left edge (${activeRect.left}) must be >= 0',
            );
            expect(
              activeRect.right,
              lessThanOrEqualTo(390.0),
              reason:
                  '$nextKey right edge (${activeRect.right}) must be <= 390',
            );
          }

          // Double-tapping Keymap resets active tab to Audio Engine and scrolls strip back so Audio Engine is visible!
          final keymapTab = find.byKey(const Key('pref_tab_keymap'));
          await tester.tap(keymapTab);
          await tester.pump(const Duration(milliseconds: 50));
          await tester.tap(keymapTab);
          await tester.pumpAndSettle();

          final audioRect = tester.getRect(
            find.byKey(const Key('pref_tab_audio')),
          );
          expect(audioRect.left, greaterThanOrEqualTo(0.0));
          expect(audioRect.right, lessThanOrEqualTo(390.0));
        },
      );

      testWidgets(
        '2. Export WAV Master, Import .tona Bundle, Import Audio Sample, and Export main.tona use monochrome idle surface/border while 16-Bit WAV radio pill and Save CTA remain accented',
        (WidgetTester tester) async {
          _configureViewport(tester, const Size(390, 844));
          final controller = TonaStudioController(
            bridge: _openIsolatedBridge('monochrome_exports'),
            initialIsPlaying: false,
          );
          addTearDown(controller.dispose);
          await controller.initialize(
            startTelemetryLoop: false,
            restoreFromDisk: false,
          );

          for (final mode in const <StudioThemeMode>[
            StudioThemeMode.nordicObsidian,
            StudioThemeMode.abletonLight,
          ]) {
            controller.setTheme(mode);
            await tester.pumpWidget(
              MaterialApp(
                home: Scaffold(
                  body: PreferencesModal(
                    key: Key('prefs_monochrome_${mode.name}'),
                    initialPreferences: controller.preferencesData,
                    onSavePreferences: controller.updatePreferences,
                    controller: controller,
                    initialTabName: 'workspace',
                  ),
                ),
              ),
            );
            await tester.pumpAndSettle();

            final studioTheme = controller.themeManager.theme;
            final isLight =
                studioTheme.mode == StudioThemeMode.abletonLight ||
                studioTheme.background.computeLuminance() > 0.45;
            final accentColor =
                isLight ? const Color(0xFF075985) : studioTheme.accentCyan;

            // Verify all non-radio Export/Import action buttons are clean monochrome.
            _assertMonochromeActionButton(
              tester,
              key: const Key('pref_export_wav_master_btn'),
              studioTheme: studioTheme,
              accentColor: accentColor,
              expectedLabel: 'Export WAV Master',
            );
            _assertMonochromeActionButton(
              tester,
              key: const Key('pref_export_wav_stems_btn'),
              studioTheme: studioTheme,
              accentColor: accentColor,
              expectedLabel: 'Export WAV Stems',
            );
            _assertMonochromeActionButton(
              tester,
              key: const Key('pref_import_tona_v3_btn'),
              studioTheme: studioTheme,
              accentColor: accentColor,
              expectedLabel: 'Import .tona Bundle',
            );
            _assertMonochromeActionButton(
              tester,
              key: const Key('pref_import_sample_wav_btn'),
              studioTheme: studioTheme,
              accentColor: accentColor,
              expectedLabel: 'Import Audio Sample',
            );
            _assertMonochromeActionButton(
              tester,
              key: const Key('pref_export_track_vs_btn'),
              studioTheme: studioTheme,
              accentColor: accentColor,
              expectedLabel: 'Export main.tona',
            );

            // Verify active radio ChoiceChips (16-Bit WAV, Full Song, Master Mix) remain accented.
            for (final radioKey in const <Key>[
              Key('pref_wav_bit_depth_16'),
              Key('pref_export_range_full'),
              Key('pref_export_track_all'),
            ]) {
              final chip = tester.widget<ChoiceChip>(find.byKey(radioKey));
              expect(chip.selected, isTrue);
              expect(chip.side?.color, equals(accentColor));
              expect(chip.checkmarkColor, equals(accentColor));
              expect(chip.labelStyle?.color, equals(accentColor));
            }

            // Verify modal bottom-right Save CTA remains accented.
            final saveBtn = tester.widget<ElevatedButton>(
              find.byKey(const Key('pref_save_apply_btn')),
            );
            expect(
              saveBtn.style?.backgroundColor?.resolve(const <WidgetState>{}),
              equals(accentColor),
            );
            expect(
              _resolveButtonBorderSide(saveBtn.style!).color,
              equals(accentColor),
            );
          }
        },
      );

      testWidgets(
        '3. Mobile bottom nav tabs (Live Pads, Pattern, Song, Mix/FX) expose SemanticsFlag.isButton + isSelected without duplicate labels',
        (WidgetTester tester) async {
          _configureViewport(tester, const Size(390, 844));
          final semanticsHandle = tester.ensureSemantics();
          try {
            final controller = TonaStudioController(
              bridge: _openIsolatedBridge('mobile_nav_semantics'),
              initialIsPlaying: false,
            );
            addTearDown(controller.dispose);
            await controller.initialize(
              startTelemetryLoop: false,
              restoreFromDisk: false,
            );

            await tester.pumpWidget(
              TonaLiveStudioApp(
                controller: controller,
                initialShowCodeEditor: false,
              ),
            );
            await tester.pumpAndSettle();

            const tabs = <(String, String)>[
              ('compact_thumb_tab_pads', 'Live Pads'),
              ('compact_thumb_tab_pattern', 'Pattern'),
              ('compact_thumb_tab_timeline', 'Song'),
              ('compact_thumb_tab_mixFx', 'Mix/FX'),
            ];

            void assertActiveTabSemantics(String expectedSelectedKey) {
              for (final (String keyName, String expectedLabel) in tabs) {
                final tabFinder = find.byKey(Key(keyName));
                expect(tabFinder, findsOneWidget);
                final semData =
                    tester.getSemantics(tabFinder).getSemanticsData();
                expect(
                  semData.flagsCollection.isButton,
                  isTrue,
                  reason: '$expectedLabel ($keyName) must expose isButton',
                );
                expect(
                  semData.label,
                  equals(expectedLabel),
                  reason:
                      '$expectedLabel ($keyName) must expose exact single label without duplication',
                );
                expect(semData.label.contains('\n'), isFalse);
                final expectedSelected =
                    keyName == expectedSelectedKey
                        ? Tristate.isTrue
                        : Tristate.isFalse;
                expect(
                  semData.flagsCollection.isSelected,
                  equals(expectedSelected),
                  reason:
                      '$expectedLabel ($keyName) isSelected mismatch when $expectedSelectedKey is active',
                );
              }
            }

            // Initial mobile surface is Live Pads.
            assertActiveTabSemantics('compact_thumb_tab_pads');

            // Switch across Pattern -> Song -> Mix/FX -> Live Pads and verify Semantics update cleanly.
            await tester.tap(
              find.byKey(const Key('compact_thumb_tab_pattern')),
            );
            await tester.pumpAndSettle();
            assertActiveTabSemantics('compact_thumb_tab_pattern');

            await tester.tap(find.byKey(const Key('compact_thumb_tab_song')));
            await tester.pumpAndSettle();
            assertActiveTabSemantics('compact_thumb_tab_timeline');

            await tester.tap(find.byKey(const Key('compact_thumb_tab_mix_fx')));
            await tester.pumpAndSettle();
            assertActiveTabSemantics('compact_thumb_tab_mixFx');

            await tester.tap(find.byKey(const Key('compact_thumb_tab_pads')));
            await tester.pumpAndSettle();
            assertActiveTabSemantics('compact_thumb_tab_pads');
          } finally {
            semanticsHandle.dispose();
          }
        },
      );
    },
  );
}
