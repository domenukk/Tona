import 'dart:io';

import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:tona/src/core/bridge/tona_rust_bridge.dart';
import 'package:tona/src/core/constants/app_constants.dart';
import 'package:tona/src/core/icons/tona_icons.dart';
import 'package:tona/src/features/live_arranger/live_command_bar.dart';
import 'package:tona/src/features/live_arranger/live_scene_clip_launcher_grid.dart';
import 'package:tona/src/features/live_performance/live_arranger_fx_and_library_panel.dart';
import 'package:tona/src/features/preferences/theme_manager.dart';
import 'package:tona/src/features/studio/center_primary_workspace.dart';
import 'package:tona/src/features/studio/web_embed_player_card.dart';

import 'test_font_loader.dart';
import 'test_starter_fixtures.dart';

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

TonaRustBridge _openIsolatedBridge(String tag) {
  final root = Directory('../target/m24_7_test_storage')
    ..createSync(recursive: true);
  final dir = Directory(
    '${root.path}/${tag}_${DateTime.now().microsecondsSinceEpoch}',
  )..createSync(recursive: true);
  addTearDown(() {
    if (dir.existsSync()) {
      dir.deleteSync(recursive: true);
    }
    if (root.existsSync() && root.listSync().isEmpty) {
      root.deleteSync();
    }
  });
  return TonaRustBridge.open(storageDirPath: dir.path);
}

BoxDecoration _decorationOfKey(WidgetTester tester, Key key) {
  final finder = find.byKey(key);
  expect(finder, findsOneWidget, reason: 'Expected widget with key $key');
  final Element elem = finder.evaluate().single;
  if (elem.widget is Container) {
    final c = elem.widget as Container;
    if (c.decoration is BoxDecoration) {
      return c.decoration! as BoxDecoration;
    }
  }
  final desc = find.descendant(of: finder, matching: find.byType(Container));
  expect(desc, findsWidgets, reason: 'Expected Container inside $key');
  return tester.widget<Container>(desc.first).decoration! as BoxDecoration;
}

Text _firstTextInside(WidgetTester tester, Key key) {
  final finder = find.descendant(
    of: find.byKey(key),
    matching: find.byType(Text),
  );
  expect(finder, findsWidgets, reason: 'Expected Text inside $key');
  return tester.widget<Text>(finder.first);
}

Future<void> _doubleTapZeroLatency(WidgetTester tester, Finder finder) async {
  await tester.tap(finder);
  await tester.pump(const Duration(milliseconds: 50));
  await tester.tap(finder);
  await tester.pump();
}

void main() {
  setUpAll(() async {
    TestWidgetsFlutterBinding.ensureInitialized();
    await loadRealTestFonts();
  });

  testWidgets(
    'M24.7 (1): LiveSceneClipLauncherGrid renders + Add Scene row, 15% Resonance in 8-knob macro strip, monochrome unselected [~ Morph], and 0ms single-tap actions',
    (WidgetTester tester) async {
      await _configureViewport(tester, const Size(1440, 900));
      final controller = TonaStudioController(
        bridge: _openIsolatedBridge('launcher_macro'),
      );
      addTearDown(controller.dispose);
      await controller.initialize(
        startTelemetryLoop: false,
        restoreFromDisk: false,
      );
      controller.loadScript(kCompactSixTrackGrooveScript, quantized: false);
      controller.setViewMode(StudioViewMode.live);
      controller.selectInstrument('sub');
      await tester.pump();

      const theme = StudioThemeData.nordicObsidian;
      await tester.pumpWidget(
        MaterialApp(
          home: StudioThemeScope(
            theme: theme,
            themeManager: controller.themeManager,
            child: Scaffold(
              body: SizedBox(
                width: 1440.0,
                height: 900.0,
                child: CenterPrimaryWorkspace(controller: controller),
              ),
            ),
          ),
        ),
      );
      await tester.pumpAndSettle();

      // 1. 8-knob macro strip formats normalized 0..1 Resonance as percentage (never decimal).
      final resKnobFinder = find.byKey(const Key('live_macro_knob_2'));
      expect(resKnobFinder, findsOneWidget);
      final expectedResPct =
          '${(controller.activeDeviceResonance.clamp(0.0, 1.0) * 100).round()}%';
      expect(
        find.descendant(of: resKnobFinder, matching: find.text(expectedResPct)),
        findsOneWidget,
      );
      expect(
        find.descendant(
          of: resKnobFinder,
          matching: find.text(
            controller.activeDeviceResonance.toStringAsFixed(2),
          ),
        ),
        findsNothing,
      );

      // 2. `+ Add Scene` row is rendered below `#drop` with monochrome styling.
      final addSceneBtn = find.byKey(const Key('live_launcher_add_scene_btn'));
      expect(addSceneBtn, findsOneWidget);
      expect(find.text('+ Add Scene'), findsOneWidget);
      final addSceneDeco = _decorationOfKey(
        tester,
        const Key('live_launcher_add_scene_badge'),
      );
      expect(addSceneDeco.color, equals(theme.card));
      if (addSceneDeco.border != null) {
        expect(
          (addSceneDeco.border! as Border).top.color,
          equals(theme.divider),
        );
        expect((addSceneDeco.border! as Border).top.width, closeTo(0.8, 1e-3));
      }

      // 3. Unselected `[~ Morph]` pills are borderless monochrome (`card` + `secondaryText`).
      final idleMorph0Deco = _decorationOfKey(
        tester,
        const Key('scene_morph_btn_0'),
      );
      expect(idleMorph0Deco.color, equals(theme.card));
      expect(idleMorph0Deco.border, isNull);
      expect(
        _firstTextInside(tester, const Key('scene_morph_btn_0')).style?.color,
        equals(theme.secondaryText),
      );
      final idleMorph0Icon = tester.widget<TonaSvgIcon>(
        find.descendant(
          of: find.byKey(const Key('scene_morph_btn_0')),
          matching: find.byType(TonaSvgIcon),
        ),
      );
      expect(idleMorph0Icon.color, equals(theme.secondaryText));

      // 4. Single taps fire immediately at 0ms (`await tester.pump()` with zero duration!).
      await tester.tap(find.byKey(const Key('session_quantize_div1_4')));
      await tester.pump();
      expect(controller.live.quantizeDivision, equals('1/4'));

      await tester.tap(find.byKey(const Key('live_scene_launch_btn_1')));
      await tester.pump();
      expect(
        controller.telemetry.activeSection?.replaceFirst('#', ''),
        equals('drop'),
      );

      await tester.tap(find.byKey(const Key('session_scene_morph_0')));
      await tester.pump();
      final activeMorph0Deco = _decorationOfKey(
        tester,
        const Key('scene_morph_btn_0'),
      );
      expect(
        activeMorph0Deco.color,
        equals(AppConstants.accentLavender.withValues(alpha: 0.20)),
      );
      expect(
        (activeMorph0Deco.border! as Border).top.color,
        equals(AppConstants.accentLavender),
      );
      final activeMorph0Icon = tester.widget<TonaSvgIcon>(
        find.descendant(
          of: find.byKey(const Key('scene_morph_btn_0')),
          matching: find.byType(TonaSvgIcon),
        ),
      );
      expect(activeMorph0Icon.color, equals(AppConstants.accentLavender));
      final inactiveMorph1Deco = _decorationOfKey(
        tester,
        const Key('scene_morph_btn_1'),
      );
      expect(inactiveMorph1Deco.color, equals(theme.card));
      expect(inactiveMorph1Deco.border, isNull);

      // Double-tapping `live_scene_launch_btn_1` immediately launches `#drop` (~beat 16.0),
      // never resetting back to scene 0, and double-tapping `live_scene_launch_btn_0` jumps to `#intro` (~beat 0.0).
      expect(controller.transport.playheadBeat, closeTo(16.0, 0.25));
      await _doubleTapZeroLatency(
        tester,
        find.byKey(const Key('live_scene_launch_btn_1')),
      );
      expect(controller.transport.playheadBeat, closeTo(16.0, 0.25));
      expect(
        controller.telemetry.activeSection?.replaceFirst('#', ''),
        equals('drop'),
      );
      await _doubleTapZeroLatency(
        tester,
        find.byKey(const Key('live_scene_launch_btn_0')),
      );
      expect(controller.transport.playheadBeat, closeTo(0.0, 0.25));
      expect(
        controller.telemetry.activeSection?.replaceFirst('#', ''),
        equals('intro'),
      );

      // Clicking `+ Add Scene` adds a 3rd section via controller.
      expect(controller.lens.sections.length, equals(2));
      await tester.tap(addSceneBtn);
      await tester.pump();
      expect(controller.lens.sections.length, equals(3));
    },
  );

  testWidgets(
    'M24.7 (2): LiveCommandBar renders concise hintText, project-derived track-play chip, monochrome idle [Morph 4b], and 0ms single-tap actions',
    (WidgetTester tester) async {
      await _configureViewport(tester, const Size(1440, 900));
      final controller = TonaStudioController(
        bridge: _openIsolatedBridge('command_bar'),
      );
      addTearDown(controller.dispose);
      await controller.initialize(
        startTelemetryLoop: false,
        restoreFromDisk: false,
      );
      controller.loadScript(kCompactSixTrackGrooveScript, quantized: false);

      const theme = StudioThemeData.abletonLight;
      controller.themeManager.setTheme(StudioThemeMode.abletonLight);

      await tester.pumpWidget(
        MaterialApp(
          home: StudioThemeScope(
            theme: theme,
            themeManager: controller.themeManager,
            child: Scaffold(
              body: Column(
                children: <Widget>[
                  Expanded(
                    child: LiveSceneClipLauncherGrid(
                      controller: controller,
                      studioTheme: theme,
                    ),
                  ),
                  LiveCommandBar(controller: controller, studioTheme: theme),
                ],
              ),
            ),
          ),
        ),
      );
      await tester.pumpAndSettle();

      // 1. Concise non-duplicative hintText.
      final cmdField = tester.widget<TextField>(
        find.byKey(const Key('live_command_input')),
      );
      expect(
        cmdField.decoration?.hintText,
        equals('Enter live command (e.g. play #drop, loop 1..9)...'),
      );

      // 2. Dynamic project track/section chip (`play kick #drop` on starter project, never hardcoded `play bass #acid`).
      expect(
        find.byKey(const Key('live_quick_chip_play kick #drop')),
        findsOneWidget,
      );
      expect(
        find.byKey(const Key('live_quick_chip_play bass #acid')),
        findsNothing,
      );

      // 3. Unselected `[Morph 4b]` is monochrome (`secondaryText`, borderless in M41.5), coloring only when morph is active.
      final idleMorphDeco = _decorationOfKey(
        tester,
        const Key('live_morph_badge'),
      );
      expect(idleMorphDeco.color, equals(theme.interactiveSurface));
      if (idleMorphDeco.border != null) {
        expect(
          (idleMorphDeco.border! as Border).top.color,
          equals(theme.divider),
        );
      }
      expect(
        _firstTextInside(tester, const Key('live_morph_badge')).style?.color,
        equals(theme.secondaryText),
      );

      // Single-tapping `live_morph_button` fires immediately at 0ms and highlights active morph.
      await tester.tap(find.byKey(const Key('live_morph_button')));
      await tester.pump();
      expect(
        (_decorationOfKey(tester, const Key('live_morph_badge')).border!
                as Border)
            .top
            .color,
        equals(const Color(0xFF6D28D9)),
      );

      // Double-tapping `live_morph_button` executes `back` and returns `[Morph 4b]` to monochrome.
      await _doubleTapZeroLatency(
        tester,
        find.byKey(const Key('live_morph_button')),
      );
      expect(find.text('Executed: back'), findsOneWidget);
      expect(
        (_decorationOfKey(tester, const Key('live_morph_badge')).border!
                as Border)
            .top
            .color,
        equals(theme.divider),
      );

      // 4. Custom project updates the track-play quick chip dynamically.
      controller.loadScript('''
bpm: 124
arp_lead = PolySynth(waveform: #saw, cutoff: 900hz, res: 0.25)

#verse_a 4bars {
    arp_lead [C4 E4 G4 B4]
}

#chorus_b 4bars {
    arp_lead [F4 A4 C5 E5]
}
''', quantized: false);
      await tester.pump();
      expect(
        find.byKey(const Key('live_quick_chip_play arp_lead #chorus_b')),
        findsOneWidget,
      );
    },
  );

  testWidgets(
    'M24.7 (3): LiveSectionArrangerPanel, ModuleLibraryBrowserPanel, & WebEmbedPlayerCard monochrome idle pills, stripped module boilerplate, and 0ms single-tap latency',
    (WidgetTester tester) async {
      await _configureViewport(tester, const Size(1440, 900));
      final controller = TonaStudioController(
        bridge: _openIsolatedBridge('sections_lib_embed'),
      );
      addTearDown(controller.dispose);
      await controller.initialize(
        startTelemetryLoop: false,
        restoreFromDisk: false,
      );
      controller.loadScript(kCompactSixTrackGrooveScript, quantized: false);
      controller.jumpToSection('#intro');
      await tester.pump();

      const theme = StudioThemeData.abletonLight;
      controller.themeManager.setTheme(StudioThemeMode.abletonLight);

      await tester.pumpWidget(
        MaterialApp(
          home: StudioThemeScope(
            theme: theme,
            themeManager: controller.themeManager,
            child: Scaffold(
              body: SizedBox(
                width: 1440.0,
                height: 900.0,
                child: Column(
                  children: <Widget>[
                    SizedBox(
                      height: 240.0,
                      child: LiveSectionArrangerPanel(controller: controller),
                    ),
                    SizedBox(
                      height: 340.0,
                      child: ModuleLibraryBrowserPanel(controller: controller),
                    ),
                    Expanded(child: WebEmbedPlayerCard(controller: controller)),
                  ],
                ),
              ),
            ),
          ),
        ),
      );
      await tester.pumpAndSettle();

      // 1. LiveSectionArrangerPanel: active `#intro` Jump is accented; inactive `#drop` Jump & action pills are monochrome.
      final activeJumpDeco = _decorationOfKey(
        tester,
        const Key('section_jump_btn_0'),
      );
      expect(activeJumpDeco.color, equals(const Color(0xFF6D28D9)));

      final inactiveJumpDeco = _decorationOfKey(
        tester,
        const Key('section_jump_btn_1'),
      );
      expect(inactiveJumpDeco.color, equals(theme.card));
      expect(
        (inactiveJumpDeco.border! as Border).top.color,
        equals(theme.divider),
      );
      expect(
        _firstTextInside(tester, const Key('section_jump_btn_1')).style?.color,
        equals(theme.secondaryText),
      );

      for (final actionKey in const <Key>[
        Key('section_dur_minus_0'),
        Key('section_dur_plus_0'),
        Key('section_move_down_0'),
        Key('section_duplicate_0'),
        Key('section_export_wav_0'),
      ]) {
        final deco = _decorationOfKey(tester, actionKey);
        expect(deco.color, equals(theme.card), reason: '$actionKey fill');
        expect(
          (deco.border! as Border).top.color,
          equals(theme.divider),
          reason: '$actionKey border',
        );
        expect(
          _firstTextInside(tester, actionKey).style?.color,
          equals(theme.secondaryText),
          reason: '$actionKey text',
        );
      }

      // 0ms single-tap on `section_jump_btn_1` & `section_dur_plus_0` (zero pump duration!).
      await tester.tap(find.byKey(const Key('section_jump_btn_1')));
      await tester.pump();
      expect(
        controller.telemetry.activeSection?.replaceFirst('#', ''),
        equals('drop'),
      );

      await tester.tap(find.byKey(const Key('section_dur_plus_0')));
      await tester.pump();
      expect(controller.lens.sections.first.durationBeats, closeTo(20.0, 1e-3));

      // 2. ModuleLibraryBrowserPanel: stripped `"The <Name> module/node "` boilerplate & monochrome idle Spawn/Insert buttons + 0ms category tap.
      final synthCatPill = find.byKey(const Key('module_category_pill_Synth'));
      await tester.tap(synthCatPill);
      await tester.pump();

      final polySynthDescFinder = find.byKey(
        const Key('module_row_desc_badge_PolySynth'),
      );
      if (polySynthDescFinder.evaluate().isNotEmpty) {
        final descText =
            _firstTextInside(
              tester,
              const Key('module_row_desc_badge_PolySynth'),
            ).data ??
            '';
        expect(descText.toLowerCase().startsWith('the polysynth '), isFalse);
      }
      final allDescTexts = tester.widgetList<Text>(
        find.descendant(
          of: find.byKey(AppConstants.moduleLibraryBrowserKey),
          matching: find.byType(Text),
        ),
      );
      for (final t in allDescTexts) {
        final s = (t.data ?? '').toLowerCase();
        if (s.startsWith('the ')) {
          final modPos = s.indexOf(' module ');
          final nodePos = s.indexOf(' node ');
          expect(
            (modPos > 4 && modPos <= 48) || (nodePos > 4 && nodePos <= 48),
            isFalse,
            reason:
                'Module description still has boilerplate prefix: ${t.data}',
          );
        }
      }

      final spawnFinder = find.byWidgetPredicate(
        (Widget w) =>
            w.key is ValueKey<String> &&
            (w.key! as ValueKey<String>).value.startsWith('spawn_module_'),
      );
      expect(spawnFinder, findsWidgets);
      final firstSpawnKey = spawnFinder.evaluate().first.widget.key!;
      final spawnDeco = _decorationOfKey(tester, firstSpawnKey);
      expect(spawnDeco.color, equals(theme.card));
      expect((spawnDeco.border! as Border).top.color, equals(theme.divider));
      expect(
        _firstTextInside(tester, firstSpawnKey).style?.color,
        equals(theme.secondaryText),
      );

      // 3. WebEmbedPlayerCard: 0ms single-tap on play/inspect/stem mute & solo + double-tap reset.
      final wasPlaying = controller.isPlaying;
      await tester.tap(find.byKey(const Key('embed_play_pause_btn')));
      await tester.pump();
      expect(controller.isPlaying, equals(!wasPlaying));

      await tester.tap(find.byKey(const Key('embed_inspect_code_btn')));
      await tester.pump();
      expect(find.byKey(const Key('embed_code_preview_box')), findsOneWidget);
      await _doubleTapZeroLatency(
        tester,
        find.byKey(const Key('embed_inspect_code_btn')),
      );
      expect(find.byKey(const Key('embed_code_preview_box')), findsNothing);

      bool isTrackMuted(String id) =>
          controller.arrangementTrackStrips
              .firstWhere((s) => s.trackId == id)
              .isMuted;
      bool isTrackSoloed(String id) =>
          controller.arrangementTrackStrips
              .firstWhere((s) => s.trackId == id)
              .isSoloed;

      expect(isTrackMuted('kick'), isFalse);
      await tester.tap(find.byKey(const Key('embed_stem_mute_kick')));
      await tester.pump();
      expect(isTrackMuted('kick'), isTrue);

      expect(isTrackSoloed('snare'), isFalse);
      await tester.tap(find.byKey(const Key('embed_stem_solo_snare')));
      await tester.pump();
      expect(isTrackSoloed('snare'), isTrue);

      await _doubleTapZeroLatency(
        tester,
        find.byKey(const Key('embed_stem_mute_kick')),
      );
      expect(isTrackMuted('kick'), isFalse);
      expect(isTrackSoloed('snare'), isFalse);
    },
  );
}
