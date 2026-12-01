import 'dart:io';
import 'dart:ui' as ui;

import 'package:flutter/material.dart';
import 'package:flutter/rendering.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:tona/main.dart';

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
  'lib/src/features/sequencer/piano_roll_and_drums_panel.dart',
  'lib/src/features/sequencer/piano_roll_synth_deck_part.dart',
  'lib/src/features/sequencer/piano_roll_matrix_part.dart',
  'lib/src/features/sequencer/piano_roll_widgets.dart',
  'lib/src/features/preferences/preferences_modal_display_part.dart',
  'test/m14347_dogfood_clean_borderless_piano_roll_and_preferences_slider_readouts_test.dart',
];

const String _kMelodicStudioScript = '''
bpm: 126
root: D3
scale: #dorian
automix: off

lead = PolySynth(waveform: #saw, cutoff: 2400.hz, res: 0.35)
bass = PolySynth(waveform: #square, cutoff: 900.hz, res: 0.25)

#main 4.bars {
    lead [D3:2 F3 A3 C4?0.80 D4 F4 A3 C4]
    bass [D2 _ A2 D3 F2 _ C3 A2]
}
''';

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
    '../target/m14347_test_storage/tona_m14347_${tag}_${DateTime.now().microsecondsSinceEpoch}',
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

void main() {
  setUpAll(() async {
    TestWidgetsFlutterBinding.ensureInitialized();
    await loadRealTestFonts();
  });

  testWidgets(
    'Golden 01: PianoRollTouchStudio matrix, beat ruler, keyboard degree badges, active note pills, and live synth deck are clean & borderless and interactive controls work end-to-end',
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

      final controller = await _initController(
        tester,
        'piano_roll_live_deck',
        _kMelodicStudioScript,
      );
      const rootKey = Key('m14347_golden_01_root');

      await tester.pumpWidget(
        _buildSurface(
          rootKey: rootKey,
          controller: controller,
          banner:
              'M14.347 (M17.10) · CLEAN BORDERLESS PIANO ROLL MATRIX, RULER, KEYBOARD DEGREES, ACTIVE NOTE PILLS & LIVE SYNTH DECK',
          child: PianoRollTouchStudio(controller: controller),
        ),
      );
      await tester.pump(const Duration(milliseconds: 250));
      expect(tester.takeException(), isNull);

      // Open Live Keys & Synth Deck via interactive header button.
      if (_byKey('piano_roll_live_keys_mode_btn').evaluate().isEmpty) {
        await tester.tap(_byKey('piano_roll_tools_drawer_toggle_btn'));
        await tester.pump(const Duration(milliseconds: 200));
      }
      await tester.tap(_byKey('piano_roll_live_keys_mode_btn'));
      await tester.pump(const Duration(milliseconds: 200));
      expect(tester.takeException(), isNull);
      expect(_byKey('piano_roll_live_synth_config_strip'), findsOneWidget);
      expect(_byKey('piano_roll_live_keys_strip'), findsOneWidget);

      // Verify clean borderless static badges across PianoRollTouchStudio,
      // _PianoRollMatrixPart, DawPianoKeyboardKey, DawActiveNotePill, and
      // PianoRollLiveKeyboardAndSynthDeck.
      _assertCleanBorderlessBadge(
        tester,
        _byKey('piano_roll_header_icon_badge'),
        label: 'piano_roll_header_icon_badge',
        requireText: false,
      );
      _assertCleanBorderlessBadge(
        tester,
        _byKey('piano_roll_grid_badge'),
        label: 'piano_roll_grid_badge',
      );
      _assertCleanBorderlessBadge(
        tester,
        _byKey('piano_roll_seq_steps_badge_0'),
        label: 'piano_roll_seq_steps_badge_0',
      );
      _assertCleanBorderlessBadge(
        tester,
        _byKey('piano_roll_beat_ruler_step_0'),
        label: 'piano_roll_beat_ruler_step_0',
      );
      _assertCleanBorderlessBadge(
        tester,
        _byKey('piano_roll_ruler_step_badge_0'),
        label: 'piano_roll_ruler_step_badge_0',
      );
      _assertCleanBorderlessBadge(
        tester,
        _byPrefix('piano_roll_degree_badge_'),
        label: 'piano_roll_degree_badge_*',
      );
      _assertZeroTextTruncation(
        tester,
        find.descendant(
          of: _byPrefix('piano_roll_degree_badge_'),
          matching: find.byType(Text),
        ),
        label: 'piano_roll_degree_badge_* text',
      );
      _assertCleanBorderlessBadge(
        tester,
        _byPrefix('piano_roll_note_pitch_badge_'),
        label: 'piano_roll_note_pitch_badge_*',
      );
      _assertCleanBorderlessBadge(
        tester,
        _byPrefix('piano_roll_note_detail_badge_'),
        label: 'piano_roll_note_detail_badge_*',
      );
      _assertCleanBorderlessBadge(
        tester,
        _byKey('piano_roll_live_octave_badge'),
        label: 'piano_roll_live_octave_badge',
      );
      _assertCleanBorderlessBadge(
        tester,
        _byKey('piano_roll_live_step_cursor_badge'),
        label: 'piano_roll_live_step_cursor_badge',
      );
      _assertCleanBorderlessBadge(
        tester,
        _byKey('piano_roll_midi_in_badge'),
        label: 'piano_roll_midi_in_badge',
      );
      _assertCleanBorderlessBadge(
        tester,
        _byPrefix('piano_roll_live_key_note_badge_'),
        label: 'piano_roll_live_key_note_badge_*',
      );

      // Functionally exercise interactive Piano Roll & Live Synth Deck controls:
      // 1) Transpose Up (+1 semitone)
      final initialStep0Pitch =
          controller.activeMelodicSequence!.steps.first.pitches.first.midi;
      await tester.tap(_byKey('piano_roll_transpose_up_btn'));
      await tester.pump(const Duration(milliseconds: 120));
      expect(
        controller.activeMelodicSequence!.steps.first.pitches.first.midi,
        equals(initialStep0Pitch + 1),
      );
      // Transpose Down (-1 semitone) back to D3
      await tester.tap(_byKey('piano_roll_transpose_down_btn'));
      await tester.pump(const Duration(milliseconds: 120));
      expect(
        controller.activeMelodicSequence!.steps.first.pitches.first.midi,
        equals(initialStep0Pitch),
      );

      // 2) Live Octave Up (`C3` -> `C4`) and Down (`C4` -> `C3`)
      expect(
        tester.widget<Text>(_byKey('piano_roll_live_octave_label')).data,
        equals('C3'),
      );
      await tester.tap(_byKey('piano_roll_live_octave_up_btn'));
      await tester.pump(const Duration(milliseconds: 100));
      expect(
        tester.widget<Text>(_byKey('piano_roll_live_octave_label')).data,
        equals('C4'),
      );
      await tester.tap(_byKey('piano_roll_live_octave_down_btn'));
      await tester.pump(const Duration(milliseconds: 100));
      expect(
        tester.widget<Text>(_byKey('piano_roll_live_octave_label')).data,
        equals('C3'),
      );

      // 3) Synth Waveform selector pill (`square`)
      await tester.tap(_byKey('piano_roll_synth_wave_square'));
      await tester.pump(const Duration(milliseconds: 120));
      expect(controller.sourceCode, contains('#square'));

      // 4) Record Arm toggle & Step Rest (`_`) button
      await tester.tap(_byKey('piano_roll_deck_record_toggle_btn'));
      await tester.pump(const Duration(milliseconds: 100));
      await tester.tap(_byKey('piano_roll_live_step_rest_btn'));
      await tester.pump(const Duration(milliseconds: 120));

      // 5) Chord Stamp (`m9`) on step 0 & Append Note step
      await tester.tap(_byKey('piano_roll_chord_stamp_m9'));
      await tester.pump(const Duration(milliseconds: 120));
      expect(
        controller.activeMelodicSequence!.steps.first.pitches.length,
        greaterThanOrEqualTo(4),
      );
      final stepsBeforeAppend = controller.activeMelodicSequence!.steps.length;
      await tester.tap(_byKey('piano_roll_append_step_btn'));
      await tester.pump(const Duration(milliseconds: 120));
      expect(
        controller.activeMelodicSequence!.steps.length,
        equals(stepsBeforeAppend + 1),
      );
      expect(tester.takeException(), isNull);

      await _verifyOrMatchGolden(
        tester,
        rootKey,
        'iter277_01_clean_borderless_piano_roll_matrix_ruler_and_live_synth_deck.png',
      );
    },
  );

  testWidgets(
    'Golden 02: PreferencesModal slider readout badge (pref_slider_badge_Buffer Size), Display & Input labels, piano_roll_seq_steps_badge_*, and piano_roll_empty_state_badge are clean & borderless',
    (WidgetTester tester) async {
      final controller = await _initController(
        tester,
        'prefs_and_seq_steps',
        _kMelodicStudioScript,
      );
      final emptyController = await _initController(
        tester,
        'empty_piano_roll',
        'bpm: 120\nroot: C3\nscale: #minor\nautomix: off\n',
      );
      const rootKey = Key('m14347_golden_02_root');

      await tester.pumpWidget(
        _buildSurface(
          rootKey: rootKey,
          controller: controller,
          banner:
              'M14.347 (M17.10) · CLEAN BORDERLESS PREFERENCES SLIDER READOUTS, SEQ STEPS BADGES & EMPTY STATE',
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: <Widget>[
              // Wide 1600px virtual viewport strip so all sequence pills render
              // piano_roll_seq_steps_badge_$idx alongside empty-state verification.
              SizedBox(
                height: 92.0,
                child: Row(
                  children: <Widget>[
                    Expanded(
                      flex: 3,
                      child: SingleChildScrollView(
                        scrollDirection: Axis.horizontal,
                        child: SizedBox(
                          width: 1600.0,
                          height: 92.0,
                          child: PianoRollTouchStudio(controller: controller),
                        ),
                      ),
                    ),
                    const SizedBox(width: 8.0),
                    Expanded(
                      flex: 2,
                      child: PianoRollTouchStudio(controller: emptyController),
                    ),
                  ],
                ),
              ),
              const SizedBox(height: 8.0),
              Expanded(
                child: Center(
                  child: PreferencesModal(
                    initialPreferences: controller.preferences,
                    controller: controller,
                    onSavePreferences: controller.updatePreferences,
                  ),
                ),
              ),
            ],
          ),
        ),
      );
      await tester.pump(const Duration(milliseconds: 250));
      expect(tester.takeException(), isNull);

      // Verify clean borderless piano_roll_seq_steps_badge_0 & _1 and empty state badge.
      _assertCleanBorderlessBadge(
        tester,
        _byKey('piano_roll_seq_steps_badge_0'),
        label: 'piano_roll_seq_steps_badge_0',
      );
      _assertCleanBorderlessBadge(
        tester,
        _byKey('piano_roll_seq_steps_badge_1'),
        label: 'piano_roll_seq_steps_badge_1',
      );
      _assertCleanBorderlessBadge(
        tester,
        _byKey('piano_roll_empty_state_badge'),
        label: 'piano_roll_empty_state_badge',
      );

      // Verify PreferencesModal Audio Engine slider readout badge (`pref_slider_badge_Buffer Size`).
      _assertCleanBorderlessBadge(
        tester,
        _byKey('pref_slider_label_badge_Buffer Size'),
        label: 'pref_slider_label_badge_Buffer Size',
      );
      _assertCleanBorderlessBadge(
        tester,
        _byKey('pref_slider_badge_Buffer Size'),
        label: 'pref_slider_badge_Buffer Size',
      );
      _assertZeroTextTruncation(
        tester,
        find.descendant(
          of: _byKey('pref_slider_badge_Buffer Size'),
          matching: find.byType(Text),
        ),
        label: 'pref_slider_badge_Buffer Size text',
      );

      // Exercise the interactive Buffer Size Slider and sequence selector pill 1.
      final sliderFinder = find.descendant(
        of: find.byType(PreferencesModal),
        matching: find.byType(Slider),
      );
      expect(sliderFinder, findsOneWidget);
      await tester.drag(sliderFinder, const Offset(120.0, 0.0));
      await tester.pump(const Duration(milliseconds: 120));
      _assertCleanBorderlessBadge(
        tester,
        _byKey('pref_slider_badge_Buffer Size'),
        label: 'pref_slider_badge_Buffer Size after drag',
      );

      await tester.tap(_byKey('piano_roll_seq_pill_1').first);
      await tester.pump(const Duration(milliseconds: 120));
      expect(controller.selectedMelodicSequenceIndex, equals(1));

      // Switch to Display & Input tab to verify UI Scale Factor label badge, then back to Audio Engine for golden capture.
      await tester.tap(_byKey('pref_tab_display'));
      await tester.pump(const Duration(milliseconds: 150));
      _assertCleanBorderlessBadge(
        tester,
        _byKey('pref_dropdown_label_badge_UI Scale Factor'),
        label: 'pref_dropdown_label_badge_UI Scale Factor',
      );
      await tester.tap(_byKey('pref_tab_audio'));
      await tester.pump(const Duration(milliseconds: 150));
      expect(tester.takeException(), isNull);

      await _verifyOrMatchGolden(
        tester,
        rootKey,
        'iter277_02_clean_borderless_preferences_slider_readouts_and_piano_roll_seq_steps.png',
      );
    },
  );
}
