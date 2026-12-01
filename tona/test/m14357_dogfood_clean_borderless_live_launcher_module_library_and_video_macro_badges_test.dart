import 'dart:io';
import 'dart:ui' as ui;

import 'package:flutter/material.dart';
import 'package:flutter/rendering.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:tona/main.dart';
import 'package:tona/src/features/live_arranger/live_scene_clip_launcher_grid.dart';
import 'package:tona/src/features/studio/video_stage_panel.dart';

import 'test_font_loader.dart';

final String? _kExplicitScreenshotsDir =
    Platform.environment['TONA_SCREENSHOT_DIR'];

Future<void> _verifyOrMatchGolden(
  WidgetTester tester,
  Key rootKey,
  String fileName,
) async {
  if (_kExplicitScreenshotsDir != null) {
    Directory(_kExplicitScreenshotsDir!).createSync(recursive: true);
    await expectLater(
      find.byKey(rootKey),
      matchesGoldenFile('$_kExplicitScreenshotsDir/$fileName'),
    );
    return;
  }
  final boundary = tester.renderObject<RenderRepaintBoundary>(
    find.byKey(rootKey),
  );
  await tester.runAsync(() async {
    final ui.Image image = await boundary.toImage(pixelRatio: 1.0);
    expect(image.width, equals(1280));
    expect(image.height, equals(800));
    image.dispose();
  });
}

const List<String> _kOwnedFiles = <String>[
  'lib/src/features/live_arranger/live_scene_clip_launcher_grid.dart',
  'lib/src/features/live_arranger/live_scene_clip_launcher_cells_part.dart',
  'lib/src/features/live_performance/live_arranger_fx_and_library_panel.dart',
  'lib/src/features/live_performance/live_arranger_module_library_part.dart',
  'lib/src/features/studio/video_stage_panel_controls_part.dart',
  'test/m14357_dogfood_clean_borderless_live_launcher_module_library_and_video_macro_badges_test.dart',
];

const String _kLivePerformScript = '''
bpm: 128
root: C3
scale: #minor
automix: off

kick = Drum(#kick, punch: 0.82, decay: 210.ms)
snare = Drum(#snare, snappy: 0.72, decay: 180.ms)
bass_02 = PolySynth(waveform: #saw, cutoff: 640.hz, res: 0.38).chorus(mix: 0.25)
lead_03 = PolySynth(waveform: #saw, cutoff: 1850.hz).reverb(room: 0.75, mix: 0.25)

#intro_01 4.bars {
    kick    [X _ _ _  X _ _ _  X _ _ _  X _ _ _]
    bass_02 [C2 _ C2 Eb2  _ F2 _ G2  _ Bb1 _ C2  _ Eb2 F2 G2]@0.25
}

#drop_02 4.bars {
    kick    [X _ _ _  X _ _ _  X _ _ _  X _ _ _]
    snare   [_ _ _ _  X _ _ _  _ _ _ _  X _ _ _]
    bass_02 [C2 _ C2 Eb2  _ F2 _ G2  _ Bb1 _ C2  _ Eb2 F2 G2]@0.25
    lead_03 [C4 _ Eb4 _  G4 _ Bb4 _  C5 _ Bb4 _  G4 _ Eb4 _]@0.25
}
''';

const String _kNoSectionsScript = '''
bpm: 124
root: C3
scale: #minor
automix: off

pad_01 = PolySynth(waveform: #saw, cutoff: 1400.hz, res: 0.30)
''';

Future<TonaStudioController> _initController(
  WidgetTester tester,
  String tag, {
  String? customScript,
}) async {
  await tester.binding.setSurfaceSize(const Size(1280, 800));
  tester.view.physicalSize = const Size(1280, 800);
  tester.view.devicePixelRatio = 1.0;
  addTearDown(() async {
    await tester.binding.setSurfaceSize(null);
    tester.view.resetPhysicalSize();
    tester.view.resetDevicePixelRatio();
  });
  final dir = Directory(
    '../target/m14357_test_storage/tona_m14357_${tag}_${DateTime.now().microsecondsSinceEpoch}',
  )..createSync(recursive: true);
  addTearDown(() {
    if (dir.existsSync()) dir.deleteSync(recursive: true);
  });
  final controller = TonaStudioController(
    bridge: TonaRustBridge.open(storageDirPath: dir.path),
    initialIsPlaying: false,
  );
  addTearDown(controller.dispose);
  await controller.initialize(
    startTelemetryLoop: false,
    restoreFromDisk: false,
  );
  controller.loadScript(customScript ?? _kLivePerformScript, quantized: false);
  return controller;
}

Finder _byPrefix(String prefix) => find.byWidgetPredicate((Widget w) {
  final k = w.key;
  return k is ValueKey<String> && k.value.startsWith(prefix);
}, skipOffstage: false);

Finder _byKey(String key) => find.byKey(Key(key), skipOffstage: false);

void _assertCleanBorderlessBadge(
  WidgetTester tester,
  Finder finder, {
  required String label,
  bool requireText = true,
}) {
  expect(finder, findsWidgets, reason: 'Expected $label to be mounted');
  for (final Element element in finder.evaluate()) {
    final instanceFinder = find.byElementPredicate(
      (Element cand) => identical(cand, element),
      skipOffstage: false,
    );
    final containerFinder =
        element.widget is Container
            ? instanceFinder
            : find.descendant(
              of: instanceFinder,
              matching: find.byType(Container, skipOffstage: false),
              skipOffstage: false,
            );
    expect(containerFinder, findsWidgets, reason: '$label Container');
    final container = tester.widget<Container>(containerFinder.first);
    final box = container.decoration! as BoxDecoration;
    expect(box.color, equals(Colors.transparent), reason: '$label color');
    expect(
      box.borderRadius,
      equals(BorderRadius.circular(5.0)),
      reason: '$label borderRadius',
    );
    if (box.border != null) {
      final border = box.border! as Border;
      expect(
        border.top.color,
        equals(Colors.transparent),
        reason: '$label top border color',
      );
      expect(
        border.bottom.color,
        equals(Colors.transparent),
        reason: '$label bottom border color',
      );
      expect(
        border.left.color,
        equals(Colors.transparent),
        reason: '$label left border color',
      );
      expect(
        border.right.color,
        equals(Colors.transparent),
        reason: '$label right border color',
      );
      expect(
        border.top.width,
        closeTo(0.8, 1e-3),
        reason: '$label top border width',
      );
    }
    if (requireText) {
      final textFinder = find.descendant(
        of: containerFinder.first,
        matching: find.byType(Text, skipOffstage: false),
        skipOffstage: false,
      );
      expect(textFinder, findsWidgets, reason: '$label must contain Text');
      final features =
          tester.widget<Text>(textFinder.first).style?.fontFeatures ??
          const <FontFeature>[];
      expect(
        features.contains(const FontFeature.tabularFigures()),
        isTrue,
        reason: '$label text style must include FontFeature.tabularFigures()',
      );
    }
  }
}

void _assertZeroTextTruncation(
  WidgetTester tester,
  Finder textFinder, {
  required String label,
}) {
  expect(
    textFinder,
    findsWidgets,
    reason: 'Expected $label Text to be mounted',
  );
  for (final Element element in textFinder.evaluate()) {
    final instanceFinder = find.byElementPredicate(
      (Element cand) => identical(cand, element),
    );
    final renderParagraph = tester.renderObject<RenderParagraph>(
      instanceFinder,
    );
    expect(
      renderParagraph.didExceedMaxLines,
      isFalse,
      reason: '$label must render in full without ellipsis truncation',
    );
  }
}

Widget _buildSurface({
  required Key rootKey,
  required TonaStudioController controller,
  required String banner,
  required Widget child,
}) => RepaintBoundary(
  key: rootKey,
  child: SizedBox(
    width: 1280.0,
    height: 800.0,
    child: MaterialApp(
      debugShowCheckedModeBanner: false,
      theme: ThemeData.dark(useMaterial3: true),
      home: StudioThemeScope(
        theme: controller.themeManager.theme,
        child: Scaffold(
          backgroundColor: AppConstants.workbenchBackground,
          body: Container(
            width: 1280.0,
            height: 800.0,
            color: AppConstants.workbenchBackground,
            padding: const EdgeInsets.all(10.0),
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.stretch,
              children: <Widget>[
                Container(
                  padding: const EdgeInsets.symmetric(
                    horizontal: 12.0,
                    vertical: 6.0,
                  ),
                  decoration: BoxDecoration(
                    color: AppConstants.toolbarSurface,
                    borderRadius: BorderRadius.circular(5.0),
                    border: Border.all(
                      color: AppConstants.subtleDivider,
                      width: 0.8,
                    ),
                  ),
                  child: Text(
                    banner,
                    style: const TextStyle(
                      fontFamily: AppConstants.monoFontFamily,
                      fontSize: 11.0,
                      height: 1.0,
                      fontWeight: FontWeight.w700,
                      color: AppConstants.accentCyan,
                      fontFeatures: <FontFeature>[FontFeature.tabularFigures()],
                    ),
                  ),
                ),
                const SizedBox(height: 8.0),
                Expanded(child: child),
              ],
            ),
          ),
        ),
      ),
    ),
  ),
);

Widget _framedPanel({required Widget child}) => Container(
  clipBehavior: Clip.antiAlias,
  decoration: BoxDecoration(
    color: AppConstants.canvasSurface,
    borderRadius: BorderRadius.circular(5.0),
    border: Border.all(color: AppConstants.subtleDivider, width: 0.8),
  ),
  child: child,
);

void main() {
  setUpAll(() async {
    TestWidgetsFlutterBinding.ensureInitialized();
    await loadRealTestFonts();
  });

  testWidgets(
    'Golden 01: LiveSceneClipLauncherGrid column headers & follow action badges and VideoStagePanel macro badges render clean borderless static badges',
    (WidgetTester tester) async {
      for (final relPath in _kOwnedFiles) {
        final file = File(relPath);
        expect(file.existsSync(), isTrue, reason: '$relPath must exist');
        final lineCount = file.readAsLinesSync().length;
        expect(
          lineCount,
          lessThan(1199),
          reason: '$relPath ($lineCount lines) must stay < 1,199 lines',
        );
      }

      final controller = await _initController(tester, 'g01_launcher_video');
      controller.live.setSceneFollowAction(0, 'x2 then #drop_02');
      controller.live.setSceneFollowAction(1, 'x4 -> #intro_01');
      const rootKey = Key('m14357_golden_01_root');

      await tester.pumpWidget(
        _buildSurface(
          rootKey: rootKey,
          controller: controller,
          banner:
              'M14.357 (M17.21) · CLEAN BORDERLESS LIVE LAUNCHER HEADERS, FOLLOW ACTION & VIDEO MACRO BADGES (1280x800)',
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: <Widget>[
              Expanded(
                flex: 48,
                child: _framedPanel(
                  child: LiveSceneClipLauncherGrid(controller: controller),
                ),
              ),
              const SizedBox(height: 8.0),
              Expanded(
                flex: 52,
                child: _framedPanel(
                  child: VideoStagePanel(controller: controller),
                ),
              ),
            ],
          ),
        ),
      );
      await tester.pumpAndSettle();

      expect(tester.takeException(), isNull);

      for (final (Finder finder, String label) in <(Finder, String)>[
        (
          _byKey('live_launcher_scene_col_header'),
          'live_launcher_scene_col_header',
        ),
        (
          _byKey('live_launcher_right_col_header'),
          'live_launcher_right_col_header',
        ),
        (
          _byKey('live_launcher_scene_title_badge'),
          'live_launcher_scene_title_badge',
        ),
        (
          _byKey('live_launcher_right_title_badge'),
          'live_launcher_right_title_badge',
        ),
        (
          _byKey('live_launcher_header_title_badge'),
          'live_launcher_header_title_badge',
        ),
        (
          _byKey('live_launcher_quantize_label_badge'),
          'live_launcher_quantize_label_badge',
        ),
        (
          _byPrefix('live_launcher_track_title_badge_'),
          'live_launcher_track_title_badge_*',
        ),
        (_byKey('scene_follow_action_badge_0'), 'scene_follow_action_badge_0'),
        (_byKey('scene_follow_action_badge_1'), 'scene_follow_action_badge_1'),
        (_byKey('video_macro_badge_bloom'), 'video_macro_badge_bloom'),
        (_byKey('video_macro_badge_strobe'), 'video_macro_badge_strobe'),
        (_byPrefix('video_macro_label_badge_'), 'video_macro_label_badge_*'),
        (_byPrefix('video_row_label_badge_'), 'video_row_label_badge_*'),
        (
          _byKey('video_stage_shader_params_card'),
          'video_stage_shader_params_card',
        ),
        (
          _byKey('video_shader_params_header_badge'),
          'video_shader_params_header_badge',
        ),
        (
          _byPrefix('shader_param_label_badge_p'),
          'shader_param_label_badge_p*',
        ),
      ]) {
        _assertCleanBorderlessBadge(tester, finder, label: label);
        _assertZeroTextTruncation(
          tester,
          find.descendant(of: finder, matching: find.byType(Text)),
          label: label,
        );
      }

      // 1. LiveSceneClipLauncherGrid interactive controls
      await tester.tap(_byKey('session_quantize_div1_4'));
      await tester.pumpAndSettle();
      expect(controller.live.quantizeDivision, equals('1/4'));

      await tester.tap(_byKey('session_quantize_bar1'));
      await tester.pumpAndSettle();
      expect(controller.live.quantizeDivision, equals('1 Bar'));

      await tester.tap(_byKey('live_scene_launch_btn_1'));
      await tester.pumpAndSettle();
      expect(
        controller.telemetry.activeSection?.replaceFirst('#', ''),
        equals('drop_02'),
      );

      await tester.tap(_byKey('matrix_clip_launch_0_kick'));
      await tester.pumpAndSettle();

      await tester.tap(_byKey('session_scene_morph_0'));
      await tester.pumpAndSettle();
      expect(
        controller.telemetry.activeSection?.replaceFirst('#', ''),
        equals('intro_01'),
      );

      // 2. VideoStagePanel interactive dropdown controls
      for (final (Key selectorKey, String itemKey, VoidCallback verify)
          in <(Key, String, VoidCallback)>[
            (
              const Key('video_scene_selector'),
              'video_scene_synthwave_canyon',
              () => expect(
                controller.videoStageState.scene,
                equals(TonaVideoScenePreset.synthwaveCanyon),
              ),
            ),
            (
              const Key('video_scene_selector'),
              'video_scene_kaleido_mandala',
              () => expect(
                controller.videoStageState.scene,
                equals(TonaVideoScenePreset.kaleidoMandala),
              ),
            ),
            (
              BottomDetailTrayKeys.videoThemeSelector,
              'video_theme_outrun',
              () => expect(
                controller.videoStageState.colorTheme,
                equals(TonaVideoColorTheme.outrun),
              ),
            ),
            (
              const Key('video_spectrum_selector'),
              'video_spectrum_polar_ring',
              () => expect(
                controller.videoStageState.spectrumMode,
                equals(TonaVideoSpectrumMode.polarRing),
              ),
            ),
            (
              const Key('video_scope_selector'),
              'video_scope_octagon_portal',
              () => expect(
                controller.videoStageState.scopeMode,
                equals(TonaVideoScopeMode.octagonPortal),
              ),
            ),
            (
              const Key('video_mirror_selector'),
              'video_mirror_quad',
              () => expect(
                controller.videoStageState.mirrorMode,
                equals(TonaVideoMirrorMode.quad),
              ),
            ),
          ]) {
        final dropdownFinder = find.byKey(selectorKey);
        expect(dropdownFinder, findsOneWidget);
        await tester.ensureVisible(dropdownFinder);
        await tester.pumpAndSettle();
        await tester.tap(dropdownFinder);
        await tester.pumpAndSettle();
        final itemFinder = _byKey(itemKey);
        await tester.ensureVisible(itemFinder);
        await tester.pumpAndSettle();
        await tester.tap(itemFinder);
        await tester.pumpAndSettle();
        verify();
      }

      final prevBloom = controller.videoStageState.bloom;
      await tester.drag(
        find.byKey(BottomDetailTrayKeys.videoBloomSlider),
        const Offset(42.0, 0.0),
      );
      await tester.pumpAndSettle();
      expect(controller.videoStageState.bloom, isNot(equals(prevBloom)));

      final prevStrobe = controller.videoStageState.strobe;
      await tester.drag(
        find.byKey(BottomDetailTrayKeys.videoStrobeSlider),
        const Offset(36.0, 0.0),
      );
      await tester.pumpAndSettle();
      expect(controller.videoStageState.strobe, isNot(equals(prevStrobe)));

      await tester.drag(_byKey('shader_param_p2'), const Offset(18.0, 0.0));
      await tester.pumpAndSettle();

      _assertCleanBorderlessBadge(
        tester,
        _byKey('video_macro_badge_bloom'),
        label: 'video_macro_badge_bloom after drag',
      );
      _assertCleanBorderlessBadge(
        tester,
        _byKey('video_macro_badge_strobe'),
        label: 'video_macro_badge_strobe after drag',
      );

      await _verifyOrMatchGolden(
        tester,
        rootKey,
        'iter287_01_clean_borderless_live_launcher_headers_follow_action_and_video_macros.png',
      );
    },
  );

  testWidgets(
    'Golden 02: ModuleLibraryBrowserPanel category badges, LiveSectionArrangerPanel empty state badge, and LiveFxChainAndPunchInPanel +FX choice badges render clean borderless static badges',
    (WidgetTester tester) async {
      final controller = await _initController(tester, 'g02_lib_fx_pop');
      final emptyController = await _initController(
        tester,
        'g02_lib_fx_empty',
        customScript: _kNoSectionsScript,
      );
      const rootKey = Key('m14357_golden_02_root');

      await tester.pumpWidget(
        _buildSurface(
          rootKey: rootKey,
          controller: controller,
          banner:
              'M14.357 (M17.21) · CLEAN BORDERLESS MODULE LIBRARY CATEGORY, SECTIONS EMPTY STATE & +FX MENU BADGES (1280x800)',
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: <Widget>[
              Expanded(
                flex: 48,
                child: Row(
                  crossAxisAlignment: CrossAxisAlignment.stretch,
                  children: <Widget>[
                    Expanded(
                      flex: 6,
                      child: Column(
                        crossAxisAlignment: CrossAxisAlignment.stretch,
                        children: <Widget>[
                          Expanded(
                            flex: 6,
                            child: _framedPanel(
                              child: LiveSectionArrangerPanel(
                                controller: controller,
                              ),
                            ),
                          ),
                          const SizedBox(height: 6.0),
                          Expanded(
                            flex: 4,
                            child: _framedPanel(
                              child: LiveSectionArrangerPanel(
                                controller: emptyController,
                              ),
                            ),
                          ),
                        ],
                      ),
                    ),
                    const SizedBox(width: 8.0),
                    Expanded(
                      flex: 6,
                      child: _framedPanel(
                        child: LiveFxChainAndPunchInPanel(
                          controller: controller,
                        ),
                      ),
                    ),
                  ],
                ),
              ),
              const SizedBox(height: 8.0),
              Expanded(
                flex: 52,
                child: _framedPanel(
                  child: ModuleLibraryBrowserPanel(controller: controller),
                ),
              ),
            ],
          ),
        ),
      );
      await tester.pumpAndSettle();

      expect(tester.takeException(), isNull);

      for (final (Finder finder, String label) in <(Finder, String)>[
        (_byKey('sections_empty_state_badge'), 'sections_empty_state_badge'),
        (_byKey('sections_header_title_badge'), 'sections_header_title_badge'),
        (_byPrefix('section_row_bars_badge_'), 'section_row_bars_badge_*'),
        (_byPrefix('section_row_tracks_badge_'), 'section_row_tracks_badge_*'),
        (
          _byPrefix('module_row_category_badge_'),
          'module_row_category_badge_*',
        ),
        (_byPrefix('module_row_name_badge_'), 'module_row_name_badge_*'),
        (_byPrefix('module_row_desc_badge_'), 'module_row_desc_badge_*'),
        (_byPrefix('module_row_params_badge_'), 'module_row_params_badge_*'),
        (_byKey('module_library_title_badge'), 'module_library_title_badge'),
        (_byKey('punch_in_fx_title_badge'), 'punch_in_fx_title_badge'),
        (_byKey('punch_in_intensity_badge'), 'punch_in_intensity_badge'),
        (_byPrefix('punch_in_pad_label_badge_'), 'punch_in_pad_label_badge_*'),
        (
          _byPrefix('routing_source_name_badge_'),
          'routing_source_name_badge_*',
        ),
        (
          _byPrefix('routing_source_type_badge_'),
          'routing_source_type_badge_*',
        ),
      ]) {
        _assertCleanBorderlessBadge(tester, finder, label: label);
      }

      _assertZeroTextTruncation(
        tester,
        find.descendant(
          of: _byKey('sections_empty_state_badge'),
          matching: find.byType(Text),
        ),
        label: 'sections_empty_state_badge',
      );
      _assertZeroTextTruncation(
        tester,
        find.descendant(
          of: _byPrefix('module_row_category_badge_'),
          matching: find.byType(Text),
        ),
        label: 'module_row_category_badge_*',
      );

      // 1. Open +FX menu on track 0, verify punch_in_fx_choice_badge_* are clean borderless, and select Delay
      final initialTrack0FxCount =
          controller.lens.instruments[0].effects.length;
      await tester.tap(_byKey('fx_chain_add_button_0'));
      await tester.pumpAndSettle();

      _assertCleanBorderlessBadge(
        tester,
        _byPrefix('punch_in_fx_choice_badge_'),
        label: 'punch_in_fx_choice_badge_*',
      );
      _assertZeroTextTruncation(
        tester,
        find.descendant(
          of: _byPrefix('punch_in_fx_choice_badge_'),
          matching: find.byType(Text),
        ),
        label: 'punch_in_fx_choice_badge_*',
      );

      await tester.tap(_byKey('punch_in_fx_choice_Delay').last);
      await tester.pumpAndSettle();
      expect(
        controller.lens.instruments[0].effects.length,
        equals(initialTrack0FxCount + 1),
      );

      // 2. ModuleLibraryBrowserPanel category filter & module spawn
      await tester.tap(_byKey('module_category_pill_Synth'));
      await tester.pumpAndSettle();
      _assertCleanBorderlessBadge(
        tester,
        _byPrefix('module_row_category_badge_'),
        label: 'module_row_category_badge_* (Synth)',
      );

      final beforeSpawnCount = controller.lens.instruments.length;
      await tester.tap(_byPrefix('spawn_module_').first);
      await tester.pumpAndSettle();
      expect(
        controller.lens.instruments.length,
        greaterThanOrEqualTo(beforeSpawnCount + 1),
      );

      await tester.tap(_byKey('module_category_pill_All'));
      await tester.pumpAndSettle();

      // 3. Hold/release punch_in_pad_stutter16 and tap bake_punch_in_stutter16
      final stutterPadFinder = _byKey(
        'punch_in_pad_${PunchInFxKind.stutter16.wireValue}',
      );
      expect(
        controller.activePunchInPads.contains(PunchInFxKind.stutter16),
        isFalse,
      );
      final padGesture = await tester.startGesture(
        tester.getCenter(stutterPadFinder),
      );
      await tester.pump();
      expect(
        controller.activePunchInPads.contains(PunchInFxKind.stutter16),
        isTrue,
      );
      await padGesture.up();
      await tester.pumpAndSettle();
      expect(
        controller.activePunchInPads.contains(PunchInFxKind.stutter16),
        isFalse,
      );

      await tester.tap(
        _byKey('bake_punch_in_${PunchInFxKind.stutter16.wireValue}'),
      );
      await tester.pumpAndSettle();

      // Re-open fx_chain_add_button_0 so punch_in_fx_choice_badge_* are also visible in the golden capture
      await tester.tap(_byKey('fx_chain_add_button_0'));
      await tester.pumpAndSettle();
      _assertCleanBorderlessBadge(
        tester,
        _byPrefix('punch_in_fx_choice_badge_'),
        label: 'punch_in_fx_choice_badge_* in golden',
      );

      await _verifyOrMatchGolden(
        tester,
        rootKey,
        'iter287_02_clean_borderless_module_library_category_sections_empty_and_fx_menu.png',
      );
    },
  );
}
