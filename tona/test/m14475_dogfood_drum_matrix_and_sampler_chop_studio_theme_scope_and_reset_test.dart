import 'dart:io';
import 'dart:ui' as ui;

import 'package:flutter/gestures.dart';
import 'package:flutter/material.dart';
import 'package:flutter/rendering.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:tona/src/core/bridge/tona_rust_bridge.dart';
import 'package:tona/src/core/bridge/web_audio/web_audio_driver.dart';
import 'package:tona/src/core/constants/app_constants.dart';
import 'package:tona/src/core/models/studio_models.dart';
import 'package:tona/src/core/store/studio_preferences_store.dart';
import 'package:tona/src/features/preferences/theme_manager.dart';
import 'package:tona/src/features/sequencer/drum_and_euclidean_matrix_panel.dart';
import 'package:tona/src/features/sequencer/sampler_chop_panel.dart';
import 'package:tona/src/features/sequencer/sampler_chop_widgets.dart';

import 'test_font_loader.dart';

class _SilentWebAudioDriver extends WebAudioDriver {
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
  void playDrum(String drumType, {double velocity = 0.85}) {}
  @override
  void setPlaying(bool playing, double bpm) {}
  @override
  void setBpm(double bpm) {}
  @override
  void setFilterCutoff(double hz) {}
  @override
  void setResonance(double q) {}
  @override
  void setMasterVolumeDb(double db) {}
  @override
  void setNodeParameter(String nodeName, String paramName, double value) {}
}

Future<TonaStudioController> _createTestController(
  WidgetTester tester,
  String tag,
  String script, {
  Size surfaceSize = const Size(1280, 720),
}) async {
  await loadRealTestFonts();
  await tester.binding.setSurfaceSize(surfaceSize);
  tester.view.physicalSize = surfaceSize;
  tester.view.devicePixelRatio = 1.0;
  addTearDown(() async {
    await tester.binding.setSurfaceSize(null);
    tester.view.resetPhysicalSize();
    tester.view.resetDevicePixelRatio();
  });

  final dir = Directory(
    '../target/m14475_test_storage/tona_m14475_${tag}_${DateTime.now().microsecondsSinceEpoch}',
  )..createSync(recursive: true);
  addTearDown(() {
    if (dir.existsSync()) {
      dir.deleteSync(recursive: true);
    }
  });

  final prefsStore = StudioPreferencesStore(
    storage: DefaultPreferencesStorage(storageDir: '${dir.path}/prefs'),
  );
  await prefsStore.initialize();

  final controller = TonaStudioController(
    bridge: TonaRustBridge.open(storageDirPath: dir.path),
    webAudioDriver: _SilentWebAudioDriver(),
    localPeerId: 'peer_local_host',
    localDisplayName: 'Maya',
    localColorHex: '#38BDF8',
    initialIsPlaying: false,
    initialScript: script,
    preferencesStore: prefsStore,
  );
  addTearDown(controller.dispose);
  await controller.initialize(
    startTelemetryLoop: false,
    restoreFromDisk: false,
  );
  controller.loadScript(script, quantized: false);
  return controller;
}

Future<void> _tapFinder(WidgetTester tester, Finder finder) async {
  await tester.tap(finder);
  await tester.pump(kDoubleTapTimeout + const Duration(milliseconds: 50));
  await tester.pumpAndSettle();
}

Future<void> _doubleTapFinder(WidgetTester tester, Finder finder) async {
  await tester.tap(finder);
  await tester.pump(const Duration(milliseconds: 50));
  await tester.tap(finder);
  await tester.pump(kDoubleTapTimeout + const Duration(milliseconds: 50));
  await tester.pumpAndSettle();
}

Future<void> _captureGoldenPng({
  required WidgetTester tester,
  required GlobalKey boundaryKey,
  required String fileName,
}) async {
  await tester.pump();
  final boundary =
      boundaryKey.currentContext!.findRenderObject()! as RenderRepaintBoundary;
  await tester.runAsync(() async {
    final image = await boundary.toImage(pixelRatio: 1.0);
    final byteData = await image.toByteData(format: ui.ImageByteFormat.png);
    image.dispose();
    expect(byteData, isNotNull);
    final pngBytes = byteData!.buffer.asUint8List();
    expect(pngBytes.length, greaterThan(1024));
    final explicitDir = Platform.environment['TONA_SCREENSHOT_DIR'];
    if (explicitDir != null) {
      final outFile = File('$explicitDir/$fileName');
      await outFile.parent.create(recursive: true);
      final sink = outFile.openWrite()..add(pngBytes);
      await sink.flush();
      await sink.close();
    }
  });
}

void main() {
  testWidgets(
    'M14.475 (1): DrumMatrixTouchStudio & _DrumPatternRow StudioThemeScope fallback, daylight contrast & double-tap resets',
    (WidgetTester tester) async {
      const drumScript = '''
bpm: 128
meter: 4/4

kick = Drum(#kick)
snare = Drum(#snare)
hats = Drum(#hat_closed)

#intro 4.bars {
    kick [x _ _ _ x _ _ _ x _ _ _ x _ _ _]
    snare [_ _ _ _ x _ _ _ _ _ _ _ x _ _ _]
    hats [x(5, 16)]
}

#drop 4.bars {
    kick [x _ x _ x _ x _ x _ x _ x _ x _]
    snare [_ _ _ _ x _ _ _ _ _ _ _ x _ _ _]
    hats [x(7, 16)]
}
''';
      final controller = await _createTestController(
        tester,
        'drum_matrix',
        drumScript,
        surfaceSize: const Size(1280.0, 520.0),
      );

      // Keep themeManager on default dark (nordicObsidian) while wrapping in StudioThemeScope(abletonLight)
      expect(
        controller.themeManager.theme.mode,
        equals(StudioThemeMode.nordicObsidian),
      );
      final boundaryKey = GlobalKey();

      await tester.pumpWidget(
        MaterialApp(
          debugShowCheckedModeBanner: false,
          home: Scaffold(
            backgroundColor: StudioThemeData.abletonLight.background,
            body: RepaintBoundary(
              key: boundaryKey,
              child: StudioThemeScope(
                theme: StudioThemeData.abletonLight,
                themeManager: controller.themeManager,
                child: SizedBox(
                  width: 1280.0,
                  height: 520.0,
                  child: DrumMatrixTouchStudio(controller: controller),
                ),
              ),
            ),
          ),
        ),
      );
      await tester.pumpAndSettle();

      // Verify root container uses StudioThemeData.abletonLight.background
      final rootContainer = tester.widget<Container>(
        find.byKey(AppConstants.drumMatrixGridKey),
      );
      expect(
        rootContainer.color,
        equals(StudioThemeData.abletonLight.background),
      );

      // Verify drum_matrix_title_badge section icon renders monochrome in Daylight
      final titleIcon = tester.widget<TonaSvgIcon>(
        find.descendant(
          of: find.byKey(const Key('drum_matrix_title_badge')),
          matching: find.byType(TonaSvgIcon),
        ),
      );
      expect(
        titleIcon.color,
        equals(StudioThemeData.abletonLight.secondaryText),
      );

      // Verify active section badge (#intro) uses #0369A1 border & text
      final introBadge = tester.widget<Container>(
        find.byKey(const Key('drum_matrix_section_badge_intro')),
      );
      final introDec = introBadge.decoration! as BoxDecoration;
      expect(
        (introDec.border! as Border).top.color,
        equals(const Color(0xFF0369A1)),
      );

      // Verify Euclidean mode badge on hats uses darkened daylight teal (#0F766E)
      final hatsModeText = tester.widget<Text>(
        find.descendant(
          of: find.byKey(const Key('drum_voice_mode_badge_hats')),
          matching: find.byType(Text),
        ),
      );
      expect(hatsModeText.style?.color, equals(const Color(0xFF0F766E)));

      // Verify Euclidean sliders on Euclidean row 2 (hats) use darkened daylight colors (#0369A1, #0F766E, #B45309)
      final hitsSlider = tester.widget<Slider>(
        find.byKey(const Key('drum_euclid_hits_slider_2')),
      );
      final stepsSlider = tester.widget<Slider>(
        find.byKey(const Key('drum_euclid_steps_slider_2')),
      );
      final rotSlider = tester.widget<Slider>(
        find.byKey(const Key('drum_euclid_rotation_slider_2')),
      );
      expect(hitsSlider.activeColor, equals(const Color(0xFF0369A1)));
      expect(stepsSlider.activeColor, equals(const Color(0xFF0F766E)));
      expect(rotSlider.activeColor, equals(const Color(0xFFB45309)));

      // Tap #drop section to switch active section, then double-tap #drop to reset to #intro
      await _tapFinder(
        tester,
        find.byKey(const Key('drum_matrix_section_drop')),
      );
      expect(
        controller.telemetry.activeSection?.replaceAll('#', ''),
        equals('drop'),
      );

      await _doubleTapFinder(
        tester,
        find.byKey(const Key('drum_matrix_section_drop')),
      );
      expect(
        controller.telemetry.activeSection?.replaceAll('#', ''),
        equals('intro'),
      );

      // Tap voice pattern 1 (snare), then double-tap to reset selection to pattern 0
      await _tapFinder(tester, find.byKey(const Key('drum_pattern_select_1')));
      expect(controller.activeDrumPattern?.patternIndex, equals(1));

      await _doubleTapFinder(
        tester,
        find.byKey(const Key('drum_pattern_select_1')),
      );
      expect(controller.activeDrumPattern?.patternIndex, equals(0));

      // Tap Euclid 5/16 pill on hats to convert back to canonical steps mode
      await _tapFinder(tester, find.byKey(const Key('drum_convert_mode_2')));
      expect(controller.lens.drumPatterns[2].euclideanHits, isNull);
      expect(find.byKey(const Key('drum_euclid_sliders_bar_2')), findsNothing);

      await _captureGoldenPng(
        tester: tester,
        boundaryKey: boundaryKey,
        fileName:
            'iter405_01_drum_matrix_touch_studio_theme_scope_and_reset_daylight_theme.png',
      );
    },
  );

  testWidgets(
    'M14.475 (2): SamplerChopStudioPanel, Toolbar, Waveform, DiskBrowser, Pads & Trim/Filter StudioThemeScope fallback, daylight contrast & double-tap resets',
    (WidgetTester tester) async {
      const samplerScript = '''
bpm: 128
meter: 4/4

amen_chop = Sample("drum_break_120bpm.wav").slice(16)
vocal_chop = Sample("soul_vocal_phrase.wav").slice(8)

#intro 4.bars {
    amen_chop [0 1 2 3 4*2 5 6 7 8 9 10 11 12*2 13 14 15.rev]
    vocal_chop [0 1 2 3 4 5 6 7]
}
''';
      final controller = await _createTestController(
        tester,
        'sampler_chop',
        samplerScript,
        surfaceSize: const Size(1280.0, 820.0),
      );

      expect(
        controller.themeManager.theme.mode,
        equals(StudioThemeMode.nordicObsidian),
      );
      final boundaryKey = GlobalKey();

      await tester.pumpWidget(
        MaterialApp(
          debugShowCheckedModeBanner: false,
          home: Scaffold(
            backgroundColor: StudioThemeData.abletonLight.background,
            body: RepaintBoundary(
              key: boundaryKey,
              child: StudioThemeScope(
                theme: StudioThemeData.abletonLight,
                themeManager: controller.themeManager,
                child: SizedBox(
                  width: 1280.0,
                  height: 820.0,
                  child: SamplerChopStudioPanel(controller: controller),
                ),
              ),
            ),
          ),
        ),
      );
      await tester.pumpAndSettle();

      // Verify root panel inherits StudioThemeData.abletonLight.background
      final rootPanel = tester.widget<Container>(
        find.byKey(const Key('sampler_chop_studio_panel')),
      );
      expect(rootPanel.color, equals(StudioThemeData.abletonLight.background));

      // Verify toolbar section icon renders monochrome in Daylight
      final toolbarIcon = tester.widget<TonaSvgIcon>(
        find.descendant(
          of: find.byKey(const Key('sampler_toolbar_title_badge')),
          matching: find.byType(TonaSvgIcon),
        ),
      );
      expect(
        toolbarIcon.color,
        equals(StudioThemeData.abletonLight.secondaryText),
      );

      final newBtnText = tester.widget<Text>(
        find.descendant(
          of: find.byKey(const Key('sampler_new_btn')),
          matching: find.text('New'),
        ),
      );
      expect(
        newBtnText.style?.color,
        equals(StudioThemeData.abletonLight.secondaryText),
      );

      final uploadBtnText = tester.widget<Text>(
        find.descendant(
          of: find.byKey(const Key('sampler_load_wav_btn')),
          matching: find.text('Upload'),
        ),
      );
      expect(
        uploadBtnText.style?.color,
        equals(StudioThemeData.abletonLight.secondaryText),
      );

      // Verify waveform painter uses light background and darkened slice label colors
      final customPaint = tester.widget<CustomPaint>(
        find.descendant(
          of: find.byKey(const Key('sampler_waveform_canvas')),
          matching: find.byType(CustomPaint),
        ),
      );
      final waveformPainter =
          customPaint.painter! as SamplerWaveformSlicePainter;
      expect(
        waveformPainter.backgroundColor,
        equals(StudioThemeData.abletonLight.surface),
      );
      expect(
        waveformPainter.buildSliceLabelTextStyle(0).color,
        equals(const Color(0xFFB45309)),
      );
      expect(
        waveformPainter.buildSliceLabelTextStyle(1).color,
        equals(const Color(0xFF0F766E)),
      );

      // Verify SamplerCompactParameterSlider darkens accent color in daylight mode
      final startTrimValueText = tester.widget<Text>(
        find.descendant(
          of: find.byKey(const Key('sampler_param_badge_Start Trim')),
          matching: find.byType(Text),
        ),
      );
      expect(
        startTrimValueText.style!.color!.computeLuminance(),
        lessThan(0.25),
      );

      // Select instrument 1, then double-tap to reset to instrument 0
      await _tapFinder(
        tester,
        find.byKey(const Key('sampler_instrument_pill_1')),
      );
      expect(controller.selectedSampleChopIndex, equals(1));

      await _doubleTapFinder(
        tester,
        find.byKey(const Key('sampler_instrument_pill_1')),
      );
      expect(controller.selectedSampleChopIndex, equals(0));

      // Tap 8 slices button, then double-tap to reset to 16 slices
      await _tapFinder(
        tester,
        find.byKey(const Key('sampler_slice_count_btn_8')),
      );
      expect(controller.activeSampleChop?.sliceCount, equals(8));

      await _doubleTapFinder(
        tester,
        find.byKey(const Key('sampler_slice_count_btn_8')),
      );
      expect(controller.activeSampleChop?.sliceCount, equals(16));

      // Cycle warp mode to Tones, then double-tap to reset to Beats
      await _tapFinder(tester, find.byKey(const Key('sampler_warp_mode_btn')));
      expect(controller.sampleWarpModeForTrack('amen_chop'), equals('Tones'));

      await _doubleTapFinder(
        tester,
        find.byKey(const Key('sampler_warp_mode_btn')),
      );
      expect(controller.sampleWarpModeForTrack('amen_chop'), equals('Beats'));

      // Switch filter mode to HPF, then double-tap to reset to LPF
      await _tapFinder(
        tester,
        find.byKey(const Key('sampler_filter_mode_highPass')),
      );
      expect(
        controller.activeSampleChop?.filterMode,
        equals(SampleFilterMode.highPass),
      );

      await _doubleTapFinder(
        tester,
        find.byKey(const Key('sampler_filter_mode_highPass')),
      );
      expect(
        controller.activeSampleChop?.filterMode,
        equals(SampleFilterMode.lowPass),
      );

      BoxDecoration slicePadDecoration(int idx) =>
          tester
                  .widget<Container>(
                    find
                        .descendant(
                          of: find.byKey(Key('sampler_slice_pad_$idx')),
                          matching: find.byType(Container),
                        )
                        .first,
                  )
                  .decoration!
              as BoxDecoration;

      // Tap slice pad 5, then double-tap to reset active brush slice to #0
      Color padTitleColor(int idx) =>
          tester
              .widget<Text>(
                find.descendant(
                  of: find.byKey(Key('sampler_slice_pad_title_badge_$idx')),
                  matching: find.byType(Text),
                ),
              )
              .style!
              .color!;
      await _tapFinder(tester, find.byKey(const Key('sampler_slice_pad_5')));
      expect(slicePadDecoration(5).border, isNotNull);
      expect(slicePadDecoration(0).border, isNull);
      expect(
        padTitleColor(5),
        isNot(equals(StudioThemeData.abletonLight.primaryText)),
      );
      expect(
        padTitleColor(0),
        equals(StudioThemeData.abletonLight.primaryText),
      );

      await _doubleTapFinder(
        tester,
        find.byKey(const Key('sampler_slice_pad_5')),
      );
      expect(slicePadDecoration(0).border, isNotNull);
      expect(slicePadDecoration(5).border, isNull);
      expect(
        padTitleColor(0),
        isNot(equals(StudioThemeData.abletonLight.primaryText)),
      );
      expect(
        padTitleColor(5),
        equals(StudioThemeData.abletonLight.primaryText),
      );

      // Step 4 starts with x2 repeat; double-tap sampler_step_mod_4 to reset to 1x
      expect(
        find.descendant(
          of: find.byKey(const Key('sampler_step_mod_badge_4')),
          matching: find.text('x2'),
        ),
        findsOneWidget,
      );
      await _doubleTapFinder(
        tester,
        find.byKey(const Key('sampler_step_mod_4')),
      );
      expect(
        find.descendant(
          of: find.byKey(const Key('sampler_step_mod_badge_4')),
          matching: find.text('1x'),
        ),
        findsOneWidget,
      );

      // Open Disk Sample Browser, select 'Breaks' category, then double-tap to reset to 'All'
      await _tapFinder(
        tester,
        find.byKey(const Key('sampler_toggle_disk_browser_btn')),
      );

      await _tapFinder(
        tester,
        find.byKey(const Key('sampler_cat_chip_Breaks')),
      );
      await _doubleTapFinder(
        tester,
        find.byKey(const Key('sampler_cat_chip_Breaks')),
      );

      final allChipText = tester.widget<Text>(
        find.descendant(
          of: find.byKey(const Key('sampler_cat_chip_All')),
          matching: find.byType(Text),
        ),
      );
      expect(allChipText.style?.color, equals(const Color(0xFF0369A1)));

      await _captureGoldenPng(
        tester: tester,
        boundaryKey: boundaryKey,
        fileName:
            'iter405_02_sampler_chop_studio_panel_theme_scope_and_reset_daylight_theme.png',
      );
    },
  );
}
