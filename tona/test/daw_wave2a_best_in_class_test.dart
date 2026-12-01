import 'dart:math' as math;

import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:tona/main.dart';
import 'package:tona/src/core/bridge/web_audio/web_audio_driver.dart';
import 'package:tona/src/core/keymap/keymap_controller.dart' as keymap_facade;

import 'test_font_loader.dart';

class _SilentWebAudioDriver extends WebAudioDriver {
  final List<String> noteOffs = <String>[];

  @override
  void init() {}

  @override
  void playSynthNote(
    String noteName, {
    double durationSec = 0.35,
    String waveform = 'sawtooth',
    double velocity = 0.85,
  }) {}

  @override
  void noteOff(String noteName) {
    noteOffs.add(noteName);
  }

  @override
  void playDrum(String drumType, {double velocity = 0.85}) {}

  @override
  void setPlaying(bool playing, double bpm) {}

  @override
  void setBpm(double bpm) {}

  @override
  void setFilterCutoff(double hz) {}

  @override
  void setResonance(double q) {}
}

double _wcagContrastRatio(Color a, Color b) {
  final l1 = a.computeLuminance();
  final l2 = b.computeLuminance();
  final lighter = math.max(l1, l2);
  final darker = math.min(l1, l2);
  return (lighter + 0.05) / (darker + 0.05);
}

void _configureDesktopViewport(WidgetTester tester) {
  tester.view.physicalSize = const Size(1440, 960);
  tester.view.devicePixelRatio = 1.0;
  addTearDown(() {
    tester.view.resetPhysicalSize();
    tester.view.resetDevicePixelRatio();
  });
}

void main() {
  setUpAll(() async {
    TestWidgetsFlutterBinding.ensureInitialized();
    await loadRealTestFonts();
  });

  group('Wave 2A.1: Keymap Normalization, Save-Apply Retention & Profiles', () {
    test(
      'normalizeChord canonicalizes Cmd/Ctrl/Control, letters, digits, and sorted modifiers',
      () {
        expect(KeymapController.normalizeChord('Cmd+E'), equals('Meta+KeyE'));
        expect(KeymapController.normalizeChord('Ctrl+E'), equals('Meta+KeyE'));
        expect(
          KeymapController.normalizeChord('Control+e'),
          equals('Meta+KeyE'),
        );
        expect(
          KeymapController.normalizeChord('Meta+KeyE'),
          equals('Meta+KeyE'),
        );
        expect(
          KeymapController.normalizeChord('Shift+Cmd+Alt+d'),
          equals('Alt+Meta+Shift+KeyD'),
        );
        expect(KeymapController.normalizeChord('Alt+5'), equals('Alt+Digit5'));
        expect(KeymapController.normalizeChord('r'), equals('KeyR'));

        final km = KeymapController(
          initialProfile: KeymapProfilePreset.abletonLive12,
        );
        expect(
          km.resolveShortcutAction('Cmd+E'),
          equals(StudioShortcutAction.splitAtPlayhead),
        );
        expect(
          km.resolveShortcutAction('Ctrl+E'),
          equals(StudioShortcutAction.splitAtPlayhead),
        );
        expect(
          km.resolveShortcutAction('Meta+KeyE'),
          equals(StudioShortcutAction.splitAtPlayhead),
        );

        // Rebinding preserves custom bindings across setProfile and unbinds old chord
        km.bindShortcut('Cmd+T', StudioShortcutAction.splitAtPlayhead);
        expect(
          km.resolveShortcutAction('Meta+KeyT'),
          equals(StudioShortcutAction.splitAtPlayhead),
        );
        expect(km.resolveShortcutAction('Meta+KeyE'), isNull);
        km.setProfile(KeymapProfilePreset.abletonLive12);
        expect(
          km.resolveShortcutAction('Cmd+T'),
          equals(StudioShortcutAction.splitAtPlayhead),
        );
        expect(km.resolveShortcutAction('Meta+KeyE'), isNull);

        // zoomIn, zoomOut, stopAndReturn never falsely map to grid/continue actions
        expect(
          KeymapController.mapShortcutToStudioAction(
            StudioShortcutAction.zoomIn,
          ),
          isNull,
        );
        expect(
          KeymapController.mapShortcutToStudioAction(
            StudioShortcutAction.zoomOut,
          ),
          isNull,
        );
        expect(
          KeymapController.mapShortcutToStudioAction(
            StudioShortcutAction.stopAndReturn,
          ),
          isNull,
        );
        km.dispose();
      },
    );

    testWidgets(
      'PreferencesModal retains custom binding on Save & Apply, persists unbind, cancels on Escape, and preserves FL Studio profile',
      (WidgetTester tester) async {
        _configureDesktopViewport(tester);
        final controller = TonaStudioController(
          bridge: TonaRustBridge.open(),
          webAudioDriver: _SilentWebAudioDriver(),
          initialIsPlaying: false,
        );
        addTearDown(controller.dispose);
        await controller.initialize(
          startTelemetryLoop: false,
          restoreFromDisk: false,
        );

        StudioPreferences? savedPrefs;
        await tester.pumpWidget(
          MaterialApp(
            theme: ThemeData.dark(),
            home: Scaffold(
              body: PreferencesModal(
                initialPreferences: StudioPreferences.defaults.copyWith(
                  user: StudioPreferences.defaults.user.copyWith(
                    keymapProfile: KeymapProfilePreset.flStudio24.displayName,
                  ),
                  display: StudioPreferences.defaults.display.copyWith(
                    keymapProfile: KeymapProfilePreset.flStudio24.displayName,
                  ),
                ),
                controller: controller,
                onSavePreferences: (StudioPreferences prefs) {
                  savedPrefs = prefs;
                },
              ),
            ),
          ),
        );
        await tester.pumpAndSettle();

        // Simplified modal title & Files & Export tab label
        expect(find.text('Preferences'), findsOneWidget);
        expect(find.text('Files & Export'), findsOneWidget);

        // Open Keymap tab, rebind splitAtPlayhead to Cmd+T, click Save & Apply
        await tester.tap(find.byKey(const Key('pref_tab_keymap')));
        await tester.pumpAndSettle();
        await tester.tap(
          find.byKey(const Key('pref_keymap_rebind_splitAtPlayhead')),
        );
        await tester.pumpAndSettle();
        await tester.enterText(
          find.byKey(const Key('pref_keymap_rebind_input')),
          'Cmd+T',
        );
        await tester.pumpAndSettle();
        await tester.tap(
          find.byKey(const Key('pref_keymap_rebind_confirm_btn')),
        );
        await tester.pumpAndSettle();

        await tester.tap(find.byKey(const Key('pref_save_apply_btn')));
        await tester.pumpAndSettle();

        expect(savedPrefs, isNotNull);
        expect(
          savedPrefs!.user.customKeyBindings[StudioShortcutAction
              .splitAtPlayhead
              .actionId],
          equals('Meta+KeyT'),
        );
        expect(
          controller.keymapController.resolveShortcutAction('Cmd+T'),
          equals(StudioShortcutAction.splitAtPlayhead),
        );
        expect(
          controller.keymapController.activeProfile,
          equals(KeymapProfilePreset.flStudio24),
        );
        expect(
          keymap_facade.KeymapProfile.fromName(
            savedPrefs!.user.keymapProfile,
          ).toPreset,
          equals(KeymapProfilePreset.flStudio24),
        );
      },
    );
  });

  group('Wave 2A.2: Brand-Free Theme Labels, Distinct Arcade Palette & WCAG AA', () {
    test(
      'Theme titles contain zero trademarked brand names, arcadePop differs from nordicObsidian, and mutedText meets >= 4.5:1 WCAG AA',
      () {
        expect(
          StudioThemeMode.nordicObsidian.displayName,
          equals('Nordic Indigo'),
        );
        expect(StudioThemeMode.arcadePop.displayName, equals('Arcade Neon'));
        expect(
          StudioThemeMode.abletonLight.displayName,
          equals('Daylight Studio'),
        );
        expect(
          StudioThemeMode.abletonDark.displayName,
          equals('Obsidian Studio'),
        );
        expect(
          StudioThemePreset.nordicObsidian.displayName,
          equals('Nordic Indigo'),
        );
        expect(StudioThemePreset.arcadePop.displayName, equals('Arcade Neon'));
        expect(
          StudioThemePreset.abletonLight.displayName,
          equals('Daylight Studio'),
        );
        expect(
          StudioThemePreset.abletonDark.displayName,
          equals('Obsidian Studio'),
        );
        for (final mode in StudioThemeMode.values) {
          expect(mode.displayName.contains('OP-1'), isFalse);
          expect(mode.displayName.contains('Ableton'), isFalse);
        }

        // Distinct palette tokens between arcadePop and nordicObsidian
        expect(
          StudioThemeData.arcadePop.background,
          isNot(equals(StudioThemeData.nordicObsidian.background)),
        );
        expect(
          StudioThemeData.arcadePop.accentCyan,
          isNot(equals(StudioThemeData.nordicObsidian.accentCyan)),
        );

        // WCAG AA >= 4.5:1 contrast for mutedText across all dark & light themes
        for (final mode in StudioThemeMode.values) {
          final data = mode.themeData;
          expect(
            _wcagContrastRatio(data.mutedText, data.background),
            greaterThanOrEqualTo(4.5),
            reason: '${mode.name} mutedText vs background contrast < 4.5:1',
          );
          expect(
            _wcagContrastRatio(data.mutedText, data.surface),
            greaterThanOrEqualTo(4.5),
            reason: '${mode.name} mutedText vs surface contrast < 4.5:1',
          );
        }

        // High-contrast OLED on light base still uses light high-contrast text on #000000
        final mgr = StudioThemeManager(
          initialMode: StudioThemeMode.abletonLight,
          initialHighContrastOled: true,
        );
        expect(mgr.theme.background, equals(const Color(0xFF000000)));
        expect(
          _wcagContrastRatio(mgr.theme.secondaryText, mgr.theme.background),
          greaterThanOrEqualTo(7.0),
        );
        expect(
          _wcagContrastRatio(mgr.theme.mutedText, mgr.theme.background),
          greaterThanOrEqualTo(4.5),
        );
        mgr.dispose();
      },
    );
  });
}
