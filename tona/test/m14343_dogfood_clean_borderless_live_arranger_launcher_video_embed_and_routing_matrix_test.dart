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

const List<String> _kOwnedProductionFiles = <String>[
  'lib/src/features/preferences/preferences_modal_audio_tabs_part.dart',
  'lib/src/features/preferences/preferences_modal_collab_tabs_part.dart',
  'lib/src/features/live_performance/live_arranger_fx_and_library_panel.dart',
  'lib/src/features/live_performance/live_arranger_module_library_part.dart',
  'lib/src/features/live_arranger/live_scene_clip_launcher_grid.dart',
  'lib/src/features/live_arranger/live_scene_clip_launcher_cells_part.dart',
  'lib/src/features/studio/video_stage_panel.dart',
  'lib/src/features/studio/video_stage_panel_controls_part.dart',
  'lib/src/features/studio/web_embed_player_card.dart',
];

Future<TonaStudioController> _initController(
  WidgetTester tester,
  String tag,
  String script,
) async {
  await tester.binding.setSurfaceSize(const Size(1280, 800));
  tester.view.physicalSize = const Size(1280, 800);
  tester.view.devicePixelRatio = 1.0;
  addTearDown(() async {
    await tester.binding.setSurfaceSize(null);
    tester.view.resetPhysicalSize();
    tester.view.resetDevicePixelRatio();
  });
  final dir = Directory(
    '../target/m14343_test_storage/tona_m14343_${tag}_${DateTime.now().microsecondsSinceEpoch}',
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
  controller.loadScript(script, quantized: false);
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
      for (final side in <BorderSide>[
        border.top,
        border.bottom,
        border.left,
        border.right,
      ]) {
        expect(side.color, equals(Colors.transparent), reason: '$label border');
        expect(side.width, closeTo(0.8, 1e-3), reason: '$label border width');
      }
    }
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

Widget _buildSurface({
  required Key rootKey,
  required TonaStudioController controller,
  required String banner,
  required Widget child,
}) => MaterialApp(
  debugShowCheckedModeBanner: false,
  theme: ThemeData.dark(useMaterial3: true),
  home: StudioThemeScope(
    theme: controller.themeManager.theme,
    child: Scaffold(
      backgroundColor: AppConstants.workbenchBackground,
      body: RepaintBoundary(
        key: rootKey,
        child: Container(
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
);

Widget _framedPanel({required Widget child, Size? virtualSize}) => Container(
  clipBehavior: Clip.antiAlias,
  decoration: BoxDecoration(
    color: AppConstants.canvasSurface,
    borderRadius: BorderRadius.circular(5.0),
    border: Border.all(color: AppConstants.subtleDivider, width: 0.8),
  ),
  child:
      virtualSize != null
          ? MediaQuery(data: MediaQueryData(size: virtualSize), child: child)
          : child,
);

void main() {
  setUpAll(() async {
    TestWidgetsFlutterBinding.ensureInitialized();
    await loadRealTestFonts();
  });

  testWidgets(
    'Golden 01: LiveSectionArrangerPanel, LiveFxChainAndPunchInPanel, ModuleLibraryBrowserPanel & LiveSceneClipLauncherGrid clean borderless badges + functional interactive buttons',
    (WidgetTester tester) async {
      final controller = await _initController(tester, 'g01', '''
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
''');

      await tester.pumpWidget(
        _buildSurface(
          rootKey: const Key('m14343_golden_01_root'),
          controller: controller,
          banner:
              'M14.343 (M17.6) · Clean Borderless LiveSectionArrangerPanel, LiveFxChainAndPunchInPanel, ModuleLibraryBrowserPanel & LiveSceneClipLauncherGrid',
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: <Widget>[
              Expanded(
                flex: 34,
                child: Row(
                  crossAxisAlignment: CrossAxisAlignment.stretch,
                  children: <Widget>[
                    Expanded(
                      flex: 6,
                      child: _framedPanel(
                        child: LiveSectionArrangerPanel(controller: controller),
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
                flex: 30,
                child: _framedPanel(
                  child: ModuleLibraryBrowserPanel(controller: controller),
                ),
              ),
              const SizedBox(height: 8.0),
              Expanded(
                flex: 36,
                child: _framedPanel(
                  child: LiveSceneClipLauncherGrid(controller: controller),
                ),
              ),
            ],
          ),
        ),
      );
      await tester.pumpAndSettle();

      expect(tester.takeException(), isNull);
      expect(find.byType(LiveSectionArrangerPanel), findsOneWidget);
      expect(find.byType(LiveFxChainAndPunchInPanel), findsOneWidget);
      expect(find.byType(ModuleLibraryBrowserPanel), findsOneWidget);
      expect(find.byType(LiveSceneClipLauncherGrid), findsOneWidget);

      for (final (Finder finder, String label) in <(Finder, String)>[
        (_byKey('sections_header_title_badge'), 'sections_header_title_badge'),
        (_byPrefix('section_row_bars_badge_'), 'section_row_bars_badge_*'),
        (_byPrefix('section_row_tracks_badge_'), 'section_row_tracks_badge_*'),
        (_byKey('punch_in_fx_title_badge'), 'punch_in_fx_title_badge'),
        (_byPrefix('punch_in_pad_label_badge_'), 'punch_in_pad_label_badge_*'),
        (_byPrefix('routing_row_container_'), 'routing_row_container_*'),
        (
          _byPrefix('routing_source_name_badge_'),
          'routing_source_name_badge_*',
        ),
        (
          _byPrefix('routing_source_type_badge_'),
          'routing_source_type_badge_*',
        ),
        (_byPrefix('routing_fx_name_badge_'), 'routing_fx_name_badge_*'),
        (_byKey('module_library_title_badge'), 'module_library_title_badge'),
        (_byPrefix('module_row_name_badge_'), 'module_row_name_badge_*'),
        (_byPrefix('module_row_desc_badge_'), 'module_row_desc_badge_*'),
        (_byPrefix('module_row_params_badge_'), 'module_row_params_badge_*'),
        (
          _byKey('live_launcher_header_title_badge'),
          'live_launcher_header_title_badge',
        ),
        (
          _byKey('live_launcher_quantize_label_badge'),
          'live_launcher_quantize_label_badge',
        ),
        (
          _byKey('live_launcher_scene_title_badge'),
          'live_launcher_scene_title_badge',
        ),
        (
          _byPrefix('live_launcher_track_title_badge_'),
          'live_launcher_track_title_badge_*',
        ),
        (
          _byKey('live_launcher_right_title_badge'),
          'live_launcher_right_title_badge',
        ),
        (_byPrefix('live_scene_name_badge_'), 'live_scene_name_badge_*'),
        (_byPrefix('live_scene_bars_badge_'), 'live_scene_bars_badge_*'),
        (_byPrefix('live_scene_launch_badge_'), 'live_scene_launch_badge_*'),
        (
          _byPrefix('live_clip_slot_label_badge_'),
          'live_clip_slot_label_badge_*',
        ),
      ]) {
        _assertCleanBorderlessBadge(tester, finder, label: label);
      }

      // 1. LiveSectionArrangerPanel interactive buttons: Jump, + 4b, Dup
      expect(controller.lens.sections.length, equals(2));
      expect(controller.lens.sections[0].durationBeats, closeTo(16.0, 1e-3));

      await tester.tap(find.byKey(const Key('section_jump_btn_1')));
      await tester.pumpAndSettle();
      expect(
        controller.telemetry.activeSection?.replaceFirst('#', ''),
        equals('drop_02'),
      );

      await tester.tap(find.byKey(const Key('section_dur_plus_0')));
      await tester.pumpAndSettle();
      expect(controller.lens.sections[0].durationBeats, closeTo(20.0, 1e-3));

      await tester.tap(find.byKey(const Key('section_duplicate_0')));
      await tester.pumpAndSettle();
      expect(controller.lens.sections.length, equals(3));

      // 2. LiveFxChainAndPunchInPanel interactive pad press/release
      final tapeStopPadFinder = find.byKey(
        Key('punch_in_pad_${PunchInFxKind.tapeStop.wireValue}'),
      );
      expect(
        controller.activePunchInPads.contains(PunchInFxKind.tapeStop),
        isFalse,
      );
      final padGesture = await tester.startGesture(
        tester.getCenter(tapeStopPadFinder),
      );
      await tester.pump();
      expect(
        controller.activePunchInPads.contains(PunchInFxKind.tapeStop),
        isTrue,
      );
      await padGesture.up();
      await tester.pumpAndSettle();
      expect(
        controller.activePunchInPads.contains(PunchInFxKind.tapeStop),
        isFalse,
      );

      // 3. ModuleLibraryBrowserPanel interactive button: + Spawn Synth
      final initialInstCount = controller.lens.instruments.length;
      final synthCatPill = find.byKey(const Key('module_category_pill_Synth'));
      if (synthCatPill.evaluate().isNotEmpty) {
        await tester.tap(synthCatPill);
        await tester.pumpAndSettle();
      }
      final spawnSynthBtn = find.text('Spawn Synth');
      expect(spawnSynthBtn, findsWidgets);
      await tester.tap(spawnSynthBtn.first);
      await tester.pumpAndSettle();
      expect(controller.lens.instruments.length, equals(initialInstCount + 1));

      // 4. LiveSceneClipLauncherGrid interactive buttons: quantize pill + scene launch
      await tester.tap(find.byKey(const Key('session_quantize_bar2')));
      await tester.pumpAndSettle();
      expect(controller.live.quantizeDivision, equals('2 Bars'));

      await tester.tap(find.byKey(const Key('live_scene_launch_btn_0')));
      await tester.pumpAndSettle();
      expect(
        controller.telemetry.activeSection?.replaceFirst('#', ''),
        equals('intro_01'),
      );

      await _verifyOrMatchGolden(
        tester,
        const Key('m14343_golden_01_root'),
        'iter273_01_clean_borderless_live_arranger_fx_library_and_scene_launcher.png',
      );
    },
  );

  testWidgets(
    'Golden 02: VideoStagePanel, WebEmbedPlayerCard, MusicalConflictAuditionCard & PreferencesModal Channel Routing Matrix + Conflict Banner clean borderless badges + functional interactive buttons',
    (WidgetTester tester) async {
      final controller = await _initController(tester, 'g02', '''
bpm: 128
root: C3
scale: #minor
automix: off

kick = Drum(#kick, punch: 0.80, decay: 210.ms)
snare = Drum(#snare, snappy: 0.72, decay: 180.ms)
bass_02 = PolySynth(waveform: #saw, cutoff: 640.hz, res: 0.38)

#groove_01 4.bars {
    kick    [X _ _ _  X _ _ _  X _ _ _  X _ _ _]
    snare   [_ _ _ _  X _ _ _  _ _ _ _  X _ _ _]
    bass_02 [C2 _ C2 Eb2  _ F2 _ G2  _ Bb1 _ C2  _ Eb2 F2 G2]@0.25
}
''');

      final conflictingPrefs = controller.preferences.copyWith(
        user: controller.preferences.user.copyWith(
          customKeyBindings: <String, String>{
            StudioShortcutAction.splitAtPlayhead.actionId: 'Space',
          },
        ),
      );
      int conflictAuditionSideACount = 0;

      await tester.pumpWidget(
        _buildSurface(
          rootKey: const Key('m14343_golden_02_root'),
          controller: controller,
          banner:
              'M14.343 (M17.6) · Clean Borderless VideoStagePanel, WebEmbedPlayerCard, MusicalConflictAuditionCard & Preferences Routing Matrix / Conflict Banner',
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: <Widget>[
              SizedBox(
                height: 224.0,
                child: Row(
                  crossAxisAlignment: CrossAxisAlignment.stretch,
                  children: <Widget>[
                    Expanded(
                      flex: 57,
                      child: _framedPanel(
                        child: VideoStagePanel(controller: controller),
                      ),
                    ),
                    const SizedBox(width: 8.0),
                    Expanded(
                      flex: 63,
                      child: _framedPanel(
                        child: WebEmbedPlayerCard(controller: controller),
                      ),
                    ),
                  ],
                ),
              ),
              const SizedBox(height: 8.0),
              Expanded(
                child: Row(
                  crossAxisAlignment: CrossAxisAlignment.stretch,
                  children: <Widget>[
                    Expanded(
                      flex: 6,
                      child: Column(
                        crossAxisAlignment: CrossAxisAlignment.stretch,
                        children: <Widget>[
                          MusicalConflictAuditionCard(
                            filePath: 'tracks/02_bass.tona',
                            sideASummary: 'cutoff: 640Hz',
                            sideBSummary: 'cutoff: 920Hz',
                            onAuditionSideA: () {
                              conflictAuditionSideACount++;
                            },
                            onAuditionSideB: () {},
                            onKeepSideA: () {},
                            onKeepSideB: () {},
                          ),
                          const SizedBox(height: 6.0),
                          Expanded(
                            child: _framedPanel(
                              virtualSize: const Size(620.0, 416.0),
                              child: PreferencesModal(
                                key: const Key('m14343_prefs_keymap'),
                                initialPreferences: conflictingPrefs,
                                onSavePreferences: (_) {},
                                controller: controller,
                                initialTabName: 'keymap',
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
                        virtualSize: const Size(620.0, 504.0),
                        child: PreferencesModal(
                          key: const Key('m14343_prefs_audio'),
                          initialPreferences: controller.preferences,
                          onSavePreferences: (_) {},
                          controller: controller,
                          initialTabName: 'audio',
                        ),
                      ),
                    ),
                  ],
                ),
              ),
            ],
          ),
        ),
      );
      await tester.pumpAndSettle();

      await tester.drag(
        find
            .descendant(
              of: find.byKey(const Key('m14343_prefs_keymap')),
              matching: find.byType(ListView),
            )
            .last,
        const Offset(0.0, -96.0),
      );
      await tester.drag(
        find
            .descendant(
              of: find.byKey(const Key('m14343_prefs_audio')),
              matching: find.byType(ListView),
            )
            .last,
        const Offset(0.0, -144.0),
      );
      await tester.pumpAndSettle();

      expect(tester.takeException(), isNull);
      expect(find.byType(VideoStagePanel), findsOneWidget);
      expect(find.byType(WebEmbedPlayerCard), findsOneWidget);
      expect(find.byType(MusicalConflictAuditionCard), findsOneWidget);
      expect(find.byType(PreferencesModal), findsNWidgets(2));

      for (final (Finder finder, String label) in <(Finder, String)>[
        (_byKey('video_stage_title_badge'), 'video_stage_title_badge'),
        (
          _byKey('video_shader_params_header_badge'),
          'video_shader_params_header_badge',
        ),
        (_byPrefix('video_row_label_badge_'), 'video_row_label_badge_*'),
        (_byPrefix('video_macro_label_badge_'), 'video_macro_label_badge_*'),
        (_byKey('shader_param_label_badge_p0'), 'shader_param_label_badge_p0'),
        (
          _byPrefix('shader_param_label_badge_p'),
          'shader_param_label_badge_p*',
        ),
        (_byKey('embed_session_title_badge'), 'embed_session_title_badge'),
        (
          _byKey('embed_session_subtitle_badge'),
          'embed_session_subtitle_badge',
        ),
        (_byKey('embed_visualizer_box'), 'embed_visualizer_box'),
        (_byPrefix('embed_stem_pill_'), 'embed_stem_pill_*'),
        (_byPrefix('embed_stem_name_badge_'), 'embed_stem_name_badge_*'),
        (
          _byKey('musical_conflict_header_badge'),
          'musical_conflict_header_badge',
        ),
        (
          _byKey('pref_routing_header_output_badge'),
          'pref_routing_header_output_badge',
        ),
        (
          _byPrefix('pref_routing_header_input_badge_'),
          'pref_routing_header_input_badge_*',
        ),
        (
          _byPrefix('pref_routing_row_label_badge_'),
          'pref_routing_row_label_badge_*',
        ),
        (
          _byPrefix('pref_keymap_conflict_msg_badge_'),
          'pref_keymap_conflict_msg_badge_*',
        ),
        (
          _byKey('video_stage_shader_params_card'),
          'video_stage_shader_params_card',
        ),
        (_byKey('pref_routing_matrix_card'), 'pref_routing_matrix_card'),
      ]) {
        _assertCleanBorderlessBadge(tester, finder, label: label);
      }

      // 1. VideoStagePanel interactive dropdown: open Scene selector and choose Kaleido Mandala
      final sceneSelectorFinder = find.byKey(const Key('video_scene_selector'));
      expect(sceneSelectorFinder, findsOneWidget);
      expect(
        controller.videoStageState.scene,
        isNot(equals(TonaVideoScenePreset.kaleidoMandala)),
      );
      await tester.ensureVisible(sceneSelectorFinder);
      await tester.pumpAndSettle();
      await tester.tap(sceneSelectorFinder);
      await tester.pumpAndSettle();
      final sceneItemFinder = find.byKey(
        Key('video_scene_${TonaVideoScenePreset.kaleidoMandala.id}'),
      );
      await tester.ensureVisible(sceneItemFinder);
      await tester.pumpAndSettle();
      expect(sceneItemFinder, findsOneWidget);
      await tester.tap(sceneItemFinder);
      await tester.pumpAndSettle();
      expect(
        controller.videoStageState.scene,
        equals(TonaVideoScenePreset.kaleidoMandala),
      );

      // 2. WebEmbedPlayerCard interactive buttons: stem Mute (M) & Solo (S)
      ArrangementTrackStrip stripById(String id) =>
          controller.arrangementTrackStrips.firstWhere((s) => s.trackId == id);
      expect(stripById('kick').isMuted, isFalse);
      await tester.tap(find.byKey(const Key('embed_stem_mute_kick')));
      await tester.pumpAndSettle();
      expect(stripById('kick').isMuted, isTrue);

      expect(stripById('snare').isSoloed, isFalse);
      await tester.tap(find.byKey(const Key('embed_stem_solo_snare')));
      await tester.pumpAndSettle();
      expect(stripById('snare').isSoloed, isTrue);

      await tester.tap(
        find.byKey(const Key('jj_conflict_audition_side_a_btn')),
      );
      await tester.pumpAndSettle();
      expect(conflictAuditionSideACount, equals(1));

      // 3. PreferencesModal interactive buttons: Calibration Test Tone & Channel Routing Matrix checkbox
      expect(controller.preferencesVm.calibrationTestToneActive, isFalse);
      await tester.tap(find.byKey(const Key('pref_audio_test_tone_btn')));
      await tester.pumpAndSettle();
      expect(controller.preferencesVm.calibrationTestToneActive, isTrue);
      expect(find.text('Calibration Test Tone: ACTIVE'), findsOneWidget);

      final checkboxFinder = find.byKey(const Key('pref_routing_matrix_0_1'));
      expect(tester.widget<Checkbox>(checkboxFinder).value, isFalse);
      await tester.tap(checkboxFinder);
      await tester.pumpAndSettle();
      expect(tester.widget<Checkbox>(checkboxFinder).value, isTrue);

      for (final relPath in _kOwnedProductionFiles) {
        final file = File(relPath);
        expect(file.existsSync(), isTrue, reason: 'Missing $relPath');
        final lineCount = file.readAsStringSync().split('\n').length - 1;
        expect(lineCount, lessThan(1199), reason: '$relPath >= 1,199 lines');
      }

      await _verifyOrMatchGolden(
        tester,
        const Key('m14343_golden_02_root'),
        'iter273_02_clean_borderless_video_stage_web_embed_and_routing_matrix.png',
      );
    },
  );
}
