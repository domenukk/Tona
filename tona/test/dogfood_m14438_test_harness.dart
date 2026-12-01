import 'dart:io';
import 'dart:math' as math;
import 'dart:ui' as ui;

import 'package:flutter/material.dart';
import 'package:flutter/rendering.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:tona/main.dart';
import 'package:tona/src/core/bridge/web_audio/web_audio_driver.dart';
import 'package:tona/src/core/protocol/studio_protocol.g.dart';
import 'package:tona/src/core/store/studio_preferences_store.dart';

final bool kM14438HasExplicitScreenshotDir =
    Platform.environment['TONA_SCREENSHOT_DIR'] != null;

final String kM14438ScreenshotsDir =
    Platform.environment['TONA_SCREENSHOT_DIR'] ??
    Directory('../target/m14438_screenshots').path;

const List<String> kM14438OwnedSourceFiles = <String>[
  'lib/src/features/studio/device_card_visualizers.dart',
  'lib/src/features/studio/device_card_visualizer_painters.dart',
  'lib/src/features/studio/device_modulator_slot_bar.dart',
  'test/dogfood_m14438_test_harness.dart',
  'test/m14438_dogfood_device_curves_bpf_reset_eq_type_and_mod_route_depth_test.dart',
  'test/m14438_dogfood_eq_sampler_and_mod_route_depth_part2_test.dart',
];

const String kM14438StudioScript = '''
bpm: 126
meter: 4/4
root: C3
scale: #minor

lead = PolySynth(waveform: #saw, cutoff: 1200hz, res: 0.50) |> ParametricEq(low_gain: 2.5db, mid_freq: 1400hz)
breaks = Sampler(path: "amen_break_168bpm.wav", slices: 16)

#main 4bars {
    lead [C4 Eb4 G4 Bb4]
    breaks [C3 C3 Eb3 G3]
}
''';

class NoopM14438WebAudioDriver extends WebAudioDriver {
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

DeviceCardParam m14438Param(
  int id,
  String name,
  double value,
  double min,
  double max, {
  double? defaultValue,
  String unit = '',
  String fmt = '',
}) => DeviceCardParam(
  id: ParamId(id),
  name: name,
  value: value,
  min: min,
  max: max,
  defaultValue: defaultValue ?? value,
  unit: unit,
  formattedValue: fmt,
);

double m14438CurveY(String type, double ratio, [double res = 0.5]) {
  const cutoffHz = 1200.0;
  final freqHz = (cutoffHz * ratio).clamp(20.0, 20000.0);
  final xNorm = (math.log(freqHz / 40.0) / math.log(18000.0 / 40.0)).clamp(
    0.0,
    1.0,
  );
  return EqEightFrequencyResponsePainter.computeCurveY(
    xNorm,
    const Size(200.0, 100.0),
    cutoffHz: cutoffHz,
    resonance: res,
    filterMode: type,
  );
}

Future<TonaStudioController> initM14438Controller(
  WidgetTester tester,
  String tag, {
  String script = kM14438StudioScript,
}) async {
  await tester.binding.setSurfaceSize(const Size(1280, 800));
  tester.view.physicalSize = const Size(1280, 800);
  tester.view.devicePixelRatio = 1.0;
  addTearDown(() async {
    await tester.binding.setSurfaceSize(null);
    tester.view.resetPhysicalSize();
    tester.view.resetDevicePixelRatio();
  });
  final dir = Directory('../target/m14438_test_storage/tona_m14438_$tag');
  if (dir.existsSync()) dir.deleteSync(recursive: true);
  dir.createSync(recursive: true);
  addTearDown(() {
    if (dir.existsSync()) dir.deleteSync(recursive: true);
  });
  final prefsStore = StudioPreferencesStore(
    storage: DefaultPreferencesStorage(storageDir: '${dir.path}/prefs'),
  );
  await prefsStore.initialize();
  final controller = TonaStudioController(
    bridge: TonaRustBridge.open(storageDirPath: dir.path),
    webAudioDriver: NoopM14438WebAudioDriver(),
    initialIsPlaying: false,
    initialScript: script,
    preferencesStore: prefsStore,
  );
  addTearDown(controller.dispose);
  await controller.initialize(
    startTelemetryLoop: false,
    restoreFromDisk: false,
  );
  if (script.trim().isNotEmpty) {
    controller.loadScript(script, quantized: false);
  }
  return controller;
}

Finder m14438ByKey(String key) => find.byKey(Key(key), skipOffstage: false);

Future<void> m14438DoubleTapWidget(WidgetTester tester, Finder finder) async {
  await tester.tap(finder);
  await tester.pump(const Duration(milliseconds: 50));
  await tester.tap(finder);
  await tester.pumpAndSettle();
}

void m14438AssertZeroTextTruncation(
  WidgetTester tester,
  Finder finder, {
  required String label,
}) {
  final textFinder =
      finder.evaluate().every((Element el) => el.widget is Text)
          ? finder
          : find.descendant(
            of: finder,
            matching: find.byType(Text, skipOffstage: false),
            skipOffstage: false,
          );
  expect(textFinder, findsWidgets, reason: 'Expected $label Text');
  for (final Element element in textFinder.evaluate()) {
    final instanceFinder = find.byElementPredicate(
      (Element cand) => identical(cand, element),
      skipOffstage: false,
    );
    final renderParagraph = tester.renderObject<RenderParagraph>(
      instanceFinder,
    );
    expect(renderParagraph.didExceedMaxLines, isFalse, reason: label);
  }
}

Widget buildM14438Surface({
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
      home: ListenableBuilder(
        listenable: controller.themeManager,
        builder: (BuildContext context, _) {
          return StudioThemeScope(
            theme: controller.themeManager.theme,
            themeManager: controller.themeManager,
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
                          fontFeatures: <FontFeature>[
                            FontFeature.tabularFigures(),
                          ],
                        ),
                      ),
                    ),
                    const SizedBox(height: 8.0),
                    Expanded(child: child),
                  ],
                ),
              ),
            ),
          );
        },
      ),
    ),
  ),
);

Widget m14438SectionFrame({
  required Key frameKey,
  required String headerLabel,
  required Widget child,
}) => Container(
  key: frameKey,
  padding: const EdgeInsets.all(8.0),
  decoration: BoxDecoration(
    color: AppConstants.canvasSurface,
    borderRadius: BorderRadius.circular(5.0),
    border: Border.all(color: AppConstants.subtleDivider, width: 0.8),
  ),
  child: Column(
    crossAxisAlignment: CrossAxisAlignment.stretch,
    children: <Widget>[
      Text(
        headerLabel,
        style: const TextStyle(
          fontFamily: AppConstants.monoFontFamily,
          fontSize: 10.0,
          height: 1.0,
          fontWeight: FontWeight.w700,
          color: AppConstants.secondaryText,
          fontFeatures: <FontFeature>[FontFeature.tabularFigures()],
        ),
      ),
      const SizedBox(height: 6.0),
      Expanded(child: child),
    ],
  ),
);

Widget m14438DiagnosticRow({
  required String rowKey,
  required String metric,
  required String expectedValue,
  required String actualValue,
  required Color accent,
}) => Container(
  key: Key(rowKey),
  padding: const EdgeInsets.symmetric(horizontal: 10.0, vertical: 3.0),
  decoration: BoxDecoration(
    color: AppConstants.toolbarSurface,
    borderRadius: BorderRadius.circular(5.0),
    border: Border.all(color: accent.withValues(alpha: 0.55), width: 0.8),
  ),
  child: Row(
    children: <Widget>[
      Container(
        width: 7.0,
        height: 7.0,
        decoration: BoxDecoration(color: accent, shape: BoxShape.circle),
      ),
      const SizedBox(width: 8.0),
      Expanded(
        flex: 40,
        child: Text(
          metric,
          maxLines: 1,
          overflow: TextOverflow.ellipsis,
          style: const TextStyle(
            fontFamily: AppConstants.monoFontFamily,
            fontSize: 10.0,
            height: 1.0,
            fontWeight: FontWeight.w700,
            color: AppConstants.primaryText,
            fontFeatures: <FontFeature>[FontFeature.tabularFigures()],
          ),
        ),
      ),
      Expanded(
        flex: 30,
        child: Text(
          'Expected: $expectedValue',
          maxLines: 1,
          overflow: TextOverflow.ellipsis,
          style: const TextStyle(
            fontFamily: AppConstants.monoFontFamily,
            fontSize: 9.5,
            height: 1.0,
            fontWeight: FontWeight.w600,
            color: AppConstants.secondaryText,
            fontFeatures: <FontFeature>[FontFeature.tabularFigures()],
          ),
        ),
      ),
      Expanded(
        flex: 30,
        child: Text(
          'Actual: $actualValue',
          textAlign: TextAlign.end,
          maxLines: 1,
          overflow: TextOverflow.ellipsis,
          style: TextStyle(
            fontFamily: AppConstants.monoFontFamily,
            fontSize: 9.5,
            height: 1.0,
            fontWeight: FontWeight.w700,
            color: accent,
            fontFeatures: const <FontFeature>[FontFeature.tabularFigures()],
          ),
        ),
      ),
    ],
  ),
);

Future<void> m14438VerifyOrMatchGolden(
  WidgetTester tester,
  Key rootKey,
  String goldenFileName,
) async {
  if (kM14438HasExplicitScreenshotDir) {
    await expectLater(
      find.byKey(rootKey),
      matchesGoldenFile('$kM14438ScreenshotsDir/$goldenFileName'),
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
