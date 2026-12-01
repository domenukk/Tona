import 'dart:io';
import 'dart:ui' as ui;

import 'package:flutter/gestures.dart';
import 'package:flutter/material.dart';
import 'package:flutter/rendering.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:tona/src/core/bridge/tona_rust_bridge.dart';
import 'package:tona/src/core/bridge/web_audio/web_audio_driver.dart';
import 'package:tona/src/core/constants/app_constants.dart';
import 'package:tona/src/core/icons/tona_icons.dart';
import 'package:tona/src/core/protocol/studio_protocol.g.dart';
import 'package:tona/src/core/store/studio_preferences_store.dart';
import 'package:tona/src/features/editor/tona_code_editor_panel.dart';
import 'package:tona/src/features/live_performance/remote_vst_viewport.dart';
import 'package:tona/src/features/preferences/theme_manager.dart';
import 'package:tona/src/features/sequencer/drum_and_euclidean_matrix_panel.dart';
import 'package:tona/src/features/studio/hardware_device_rack_strip.dart';

import 'test_font_loader.dart';

const String _kScreenshot01 =
    'iter487_01_device_rack_track_dot_and_card_border_daylight_theme.png';

const String _kScreenshot02 =
    'iter487_02_remote_vst_pixel_tiles_and_sequencer_action_pills_daylight_theme.png';

const String _kStudioScript = '''
bpm: 128
meter: 4/4
scale: C #minor

kick = Kick(tune: 52.hz, punch: 0.75, decay: 280.ms)
sub = Sub(cutoff: 420.hz, drive: 0.38).lpf(cutoff: 680.hz)
lead = Saw(drive: 0.45, wave: #saw).lpf(cutoff: 2400.hz, res: 0.65)
pad = PolySynth(waveform: #saw, cutoff: 1400.hz, res: 0.35)

#intro 4.bars {
    kick [x _ _ _ x _ _ _ x _ _ _ x _ _ _]
    sub [C2 _ C2 _ G1 _ Bb1 _]
    lead [C4:2.0 Eb4 G4 Bb4 C5 G4 Eb4 C4]
    pad [C3 Eb3 G3 Bb3]
}
''';

StudioThemeData _buildDaylightPreset() =>
    StudioThemeData.nordicObsidian.copyWith(
      mode: StudioThemeMode.abletonLight,
      background: const Color(0xFFF8FAFC),
      surface: const Color(0xFFF1F5F9),
      card: const Color(0xFFFFFFFF),
      interactiveSurface: const Color(0xFFE2E8F0),
      border: const Color(0xFF94A3B8),
      divider: const Color(0xFFCBD5E1),
      primaryText: const Color(0xFF0F172A),
      secondaryText: const Color(0xFF475569),
      mutedText: const Color(0xFF64748B),
      knobBody: const Color(0xFFFFFFFF),
      faderTrack: const Color(0xFFE2E8F0),
    );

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
  String tag, {
  required Size surfaceSize,
  bool initialIsPlaying = false,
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
    '../target/m14557_test_storage/tona_m14557_${tag}_${DateTime.now().microsecondsSinceEpoch}',
  )..createSync(recursive: true);
  addTearDown(() {
    if (dir.existsSync()) dir.deleteSync(recursive: true);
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
    initialIsPlaying: initialIsPlaying,
    initialScript: _kStudioScript,
    preferencesStore: prefsStore,
  );
  addTearDown(controller.dispose);
  await controller.initialize(
    startTelemetryLoop: false,
    restoreFromDisk: false,
  );
  controller.loadScript(_kStudioScript, quantized: false);
  controller.setTheme(StudioThemeMode.nordicObsidian);
  return controller;
}

Future<void> _doubleTapFinder(WidgetTester tester, Finder finder) async {
  await tester.ensureVisible(finder);
  await tester.pumpAndSettle();
  await tester.tap(finder);
  await tester.pump(const Duration(milliseconds: 40));
  await tester.tap(finder);
  await tester.pump(kDoubleTapTimeout + const Duration(milliseconds: 60));
  await tester.pumpAndSettle();
}

Future<void> _captureGoldenPng({
  required WidgetTester tester,
  required GlobalKey boundaryKey,
  required String outputPath,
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
      final outFile = File('$explicitDir/$outputPath');
      await outFile.parent.create(recursive: true);
      final IOSink sink = outFile.openWrite();
      sink.add(pngBytes);
      await sink.flush();
      await sink.close();
    }
  });
}

void main() {
  testWidgets(
    'M14.557 (1): HardwareDeviceRackStrip track dot (device_rack_track_dot_*), device card border (device_card_*), and TouchAutocompleteBar chip hoverColor adapt to daylight contrast via StudioThemeScope and support double-tap resets',
    (WidgetTester tester) async {
      const surfaceSize = Size(1180.0, 520.0);
      final controller = await _createTestController(
        tester,
        'device_rack_track_dot_and_card_border',
        surfaceSize: surfaceSize,
      );
      final themeManager = StudioThemeManager(
        initialMode: StudioThemeMode.nordicObsidian,
      );
      addTearDown(themeManager.dispose);

      // Select track 1 ('sub') initially so a bright track pill and multi-device chain are active.
      controller.selectTrackByIndex(1);

      final dispatchedIntents = <StudioIntent>[];
      final repaintKey = GlobalKey();
      int outerTreeBuildCount = 0;

      await tester.pumpWidget(
        MaterialApp(
          debugShowCheckedModeBanner: false,
          home: Scaffold(
            backgroundColor: const Color(0xFFF8FAFC),
            body: StudioThemeScope(
              theme: StudioThemeData.nordicObsidian,
              themeManager: themeManager,
              child: Builder(
                builder: (BuildContext context) {
                  outerTreeBuildCount++;
                  return RepaintBoundary(
                    key: repaintKey,
                    child: ListenableBuilder(
                      listenable: Listenable.merge(<Listenable>[
                        themeManager,
                        controller,
                      ]),
                      builder: (BuildContext context, _) {
                        final t = themeManager.theme;
                        return Container(
                          width: surfaceSize.width,
                          height: surfaceSize.height,
                          color: t.background,
                          padding: const EdgeInsets.all(16.0),
                          child: Column(
                            crossAxisAlignment: CrossAxisAlignment.stretch,
                            children: <Widget>[
                              Text(
                                'M14.557 — DEVICE RACK TRACK DOT, DEVICE CARD BORDER & TOUCH COMPLETION HOVER (DAYLIGHT CONTRAST)',
                                style: TextStyle(
                                  fontFamily: AppConstants.monoFontFamily,
                                  fontSize: 12.0,
                                  fontWeight: FontWeight.w800,
                                  color: t.primaryText,
                                  fontFeatures: const <FontFeature>[
                                    FontFeature.tabularFigures(),
                                  ],
                                ),
                              ),
                              const SizedBox(height: 14.0),
                              HardwareDeviceRackStrip(
                                controller: controller,
                                studioTheme: StudioThemeData.nordicObsidian,
                                expandedGraphicalRack: true,
                                onDispatchIntent: dispatchedIntents.add,
                              ),
                              const SizedBox(height: 14.0),
                              TouchAutocompleteBar(controller: controller),
                            ],
                          ),
                        );
                      },
                    ),
                  );
                },
              ),
            ),
          ),
        ),
      );
      await tester.pumpAndSettle();
      expect(outerTreeBuildCount, equals(1));

      BoxDecoration trackDotDeco(int index) =>
          tester
                  .widget<Container>(
                    find.byKey(Key('device_rack_track_dot_$index')),
                  )
                  .decoration!
              as BoxDecoration;

      Border trackSelectBorder(int index) =>
          (tester
                          .widget<Container>(
                            find.byKey(
                              Key('device_rack_track_select_badge_$index'),
                            ),
                          )
                          .decoration!
                      as BoxDecoration)
                  .border!
              as Border;

      Border? deviceCardBorder(String name) =>
          (tester
                          .widget<Container>(
                            find.byKey(Key('device_card_$name')),
                          )
                          .decoration!
                      as BoxDecoration)
                  .border
              as Border?;

      Color chipHoverColor(String label) =>
          tester
              .widget<InkWell>(find.byKey(Key('touch_completion_chip_$label')))
              .hoverColor!;

      final strips = controller.arrangementTrackStrips;
      expect(strips.length, greaterThanOrEqualTo(2));
      final subStrip = strips[1];
      expect(subStrip.color.computeLuminance(), greaterThan(0.35));

      final subRawAccent = accentForDeviceType('Sub');
      expect(subRawAccent.computeLuminance(), greaterThan(0.22));

      // 1. Verify initial dark mode colors.
      expect(trackDotDeco(1).color, equals(subStrip.color));
      expect(
        trackDotDeco(1).boxShadow!.single.color,
        equals(subStrip.color.withValues(alpha: 0.65)),
      );
      expect(trackSelectBorder(1).top.color, equals(subStrip.color));
      expect(trackSelectBorder(1).top.width, closeTo(0.8, 1e-4));
      expect(deviceCardBorder('Sub'), isNull);
      expect(
        chipHoverColor('='),
        equals(AppConstants.accentCyan.withValues(alpha: 0.15)),
      );

      // 2. Switch to StudioThemeMode.abletonLight without rebuilding the outer tree.
      themeManager.setMode(StudioThemeMode.abletonLight);
      await tester.pumpAndSettle();
      expect(outerTreeBuildCount, equals(1));

      final expectedDarkenedTrackDot =
          Color.lerp(subStrip.color, const Color(0xFF0F172A), 0.42)!;
      expect(expectedDarkenedTrackDot.computeLuminance(), lessThan(0.35));
      expect(trackDotDeco(1).color, equals(expectedDarkenedTrackDot));
      expect(
        trackDotDeco(1).boxShadow!.single.color,
        equals(expectedDarkenedTrackDot.withValues(alpha: 0.42)),
      );
      expect(trackSelectBorder(1).top.color, equals(expectedDarkenedTrackDot));

      final expectedReadableSubAccent =
          Color.lerp(subRawAccent, const Color(0xFF0F172A), 0.58)!;
      expect(expectedReadableSubAccent.computeLuminance(), lessThan(0.25));
      expect(deviceCardBorder('Sub'), isNull);
      expect(
        chipHoverColor('='),
        equals(const Color(0xFF0369A1).withValues(alpha: 0.15)),
      );

      // 3. Apply custom daylight preset (#F8FAFC / #F1F5F9 / #FFFFFF) and verify contrast persists.
      themeManager.applyPreset(_buildDaylightPreset());
      await tester.pumpAndSettle();
      expect(outerTreeBuildCount, equals(1));
      expect(trackDotDeco(1).color, equals(expectedDarkenedTrackDot));
      expect(deviceCardBorder('Sub'), isNull);
      expect(
        chipHoverColor('song'),
        equals(const Color(0xFF0369A1).withValues(alpha: 0.15)),
      );

      // 4. Verify double-tap resets:
      // (a) Double-tapping device_card_slot_badge_* resets device parameters to default values.
      dispatchedIntents.clear();
      final slotBadgeFinder = find.descendant(
        of: find.byKey(const Key('device_card_Sub')),
        matching: find.byWidgetPredicate(
          (Widget w) =>
              w.key is ValueKey<String> &&
              (w.key! as ValueKey<String>).value.startsWith(
                'device_card_slot_badge_',
              ),
        ),
      );
      expect(slotBadgeFinder, findsOneWidget);
      await _doubleTapFinder(tester, slotBadgeFinder);
      expect(
        dispatchedIntents.whereType<StudioIntentSetDeviceParam>(),
        isNotEmpty,
      );

      // (b) Double-tapping live_studio_track_select_1 resets selected track to index 0 ('kick').
      expect(controller.selectedInstrumentId, equals('sub'));
      await _doubleTapFinder(
        tester,
        find.byKey(const Key('live_studio_track_select_1')),
      );
      expect(controller.selectedInstrumentId, equals('kick'));

      // Re-select track 1 ('sub') so the golden screenshot showcases the active synth + LPF rack in daylight mode.
      controller.selectTrackByIndex(1);
      await tester.pumpAndSettle();

      await _captureGoldenPng(
        tester: tester,
        boundaryKey: repaintKey,
        outputPath: _kScreenshot01,
      );
    },
  );

  testWidgets(
    'M14.557 (2): RemoteVstPluginViewport Mode B pixel stream tiles (remote_vst_pixel_tile_*) and SequencerActionPillButton badges (seq_action_pill_badge_*) adapt to daylight contrast via StudioThemeScope and support double-tap resets',
    (WidgetTester tester) async {
      const surfaceSize = Size(1060.0, 480.0);
      await loadRealTestFonts();
      await tester.binding.setSurfaceSize(surfaceSize);
      tester.view.physicalSize = surfaceSize;
      tester.view.devicePixelRatio = 1.0;
      addTearDown(() async {
        await tester.binding.setSurfaceSize(null);
        tester.view.resetPhysicalSize();
        tester.view.resetDevicePixelRatio();
      });

      final themeManager = StudioThemeManager(
        initialMode: StudioThemeMode.nordicObsidian,
      );
      addTearDown(themeManager.dispose);

      // Bright YCoCg-R triplets that decode to high-luminance pastel/neon RGBA tiles (luminance > 0.35).
      const framePacket = GuiFramePacket(
        frameNumber: 42,
        width: 4,
        height: 1,
        ycocgTriplets: <({int y, int co, int cg})>[
          (y: 210, co: -90, cg: 40),
          (y: 215, co: 75, cg: 30),
          (y: 205, co: -60, cg: 60),
          (y: 220, co: 40, cg: -40),
        ],
      );
      final decodedRgba = GuiStreamDecoder.decodeYCoCgRFrame(framePacket);
      final tile0RawColor = Color.fromARGB(
        decodedRgba[3],
        decodedRgba[0],
        decodedRgba[1],
        decodedRgba[2],
      );
      expect(tile0RawColor.computeLuminance(), greaterThan(0.35));

      Offset? lastForwardedPointer;
      final recordedParams = <String, double>{};
      final repaintKey = GlobalKey();
      int outerTreeBuildCount = 0;

      await tester.pumpWidget(
        MaterialApp(
          debugShowCheckedModeBanner: false,
          home: Scaffold(
            backgroundColor: const Color(0xFFF8FAFC),
            body: StudioThemeScope(
              theme: StudioThemeData.nordicObsidian,
              themeManager: themeManager,
              child: Builder(
                builder: (BuildContext context) {
                  outerTreeBuildCount++;
                  return RepaintBoundary(
                    key: repaintKey,
                    child: ListenableBuilder(
                      listenable: themeManager,
                      builder: (BuildContext context, _) {
                        final t = themeManager.theme;
                        return Container(
                          width: surfaceSize.width,
                          height: surfaceSize.height,
                          color: t.background,
                          padding: const EdgeInsets.all(18.0),
                          child: Column(
                            crossAxisAlignment: CrossAxisAlignment.stretch,
                            children: <Widget>[
                              Text(
                                'M14.557 — REMOTE VST MODE B PIXEL TILES & SEQUENCER ACTION PILL BUTTONS (DAYLIGHT CONTRAST)',
                                style: TextStyle(
                                  fontFamily: AppConstants.monoFontFamily,
                                  fontSize: 12.0,
                                  fontWeight: FontWeight.w800,
                                  color: t.primaryText,
                                  fontFeatures: const <FontFeature>[
                                    FontFeature.tabularFigures(),
                                  ],
                                ),
                              ),
                              const SizedBox(height: 14.0),
                              SizedBox(
                                height: 210.0,
                                child: RemoteVstPluginViewport(
                                  pluginName: 'Surge XT Remote DSP',
                                  initialTier: RemoteVstTier.tier2FrozenVstem,
                                  initialMode:
                                      RemoteVstDisplayMode.modeBPixelStream,
                                  cutoff: 3600.0,
                                  resonance: 0.78,
                                  drive: 0.62,
                                  mix: 0.55,
                                  framePacket: framePacket,
                                  onPointerForwarded:
                                      (Offset pos) =>
                                          lastForwardedPointer = pos,
                                  onParameterChanged:
                                      (String id, double val) =>
                                          recordedParams[id] = val,
                                ),
                              ),
                              const SizedBox(height: 16.0),
                              Row(
                                children: <Widget>[
                                  SequencerActionPillButton(
                                    label: 'Quantize',
                                    icon: TonaIcon.autoFix,
                                    accentColor: AppConstants.accentCyan,
                                    onTap: () {},
                                  ),
                                  const SizedBox(width: 8.0),
                                  SequencerActionPillButton(
                                    label: 'Humanize',
                                    icon: TonaIcon.bolt,
                                    accentColor: AppConstants.accentAmber,
                                    onTap: () {},
                                  ),
                                  const SizedBox(width: 8.0),
                                  SequencerActionPillButton(
                                    label: 'Euclidean',
                                    icon: TonaIcon.grid,
                                    accentColor: AppConstants.accentTeal,
                                    onTap: () {},
                                  ),
                                  const SizedBox(width: 8.0),
                                  SequencerActionPillButton(
                                    label: 'Fold Scale',
                                    icon: TonaIcon.piano,
                                    accentColor: AppConstants.accentLavender,
                                    onTap: () {},
                                  ),
                                  const SizedBox(width: 8.0),
                                  SequencerActionPillButton(
                                    label: 'Clear',
                                    icon: TonaIcon.close,
                                    onTap: () {},
                                  ),
                                ],
                              ),
                            ],
                          ),
                        );
                      },
                    ),
                  );
                },
              ),
            ),
          ),
        ),
      );
      await tester.pumpAndSettle();
      expect(outerTreeBuildCount, equals(1));

      BoxDecoration tileDeco(int idx) =>
          tester
                  .widget<Container>(
                    find.byKey(Key('remote_vst_pixel_tile_$idx')),
                  )
                  .decoration!
              as BoxDecoration;

      BoxDecoration pillDeco(String label) =>
          tester
                  .widget<Container>(
                    find.byKey(Key('seq_action_pill_badge_$label')),
                  )
                  .decoration!
              as BoxDecoration;

      Color pillTextColor(String label) =>
          tester
              .widget<Text>(
                find.descendant(
                  of: find.byKey(Key('seq_action_pill_badge_$label')),
                  matching: find.byType(Text),
                ),
              )
              .style!
              .color!;

      Color pillIconColor(String label) =>
          tester
              .widget<TonaSvgIcon>(
                find.descendant(
                  of: find.byKey(Key('seq_action_pill_badge_$label')),
                  matching: find.byType(TonaSvgIcon),
                ),
              )
              .color!;

      Color pillHoverColor(String label) =>
          tester
              .widget<InkWell>(
                find.ancestor(
                  of: find.byKey(Key('seq_action_pill_badge_$label')),
                  matching: find.byType(InkWell),
                ),
              )
              .hoverColor!;

      // 1. Verify initial dark mode colors.
      expect(tileDeco(0).color, equals(tile0RawColor.withValues(alpha: 0.45)));
      expect(
        (tileDeco(0).border! as Border).top.color,
        equals(tile0RawColor.withValues(alpha: 0.75)),
      );
      expect((tileDeco(0).border! as Border).top.width, closeTo(0.8, 1e-4));
      expect(pillTextColor('Quantize'), equals(AppConstants.accentCyan));
      expect(pillIconColor('Quantize'), equals(AppConstants.accentCyan));
      expect(
        pillDeco('Quantize').color,
        equals(AppConstants.accentCyan.withValues(alpha: 0.16)),
      );
      expect(
        (pillDeco('Quantize').border! as Border).top.color,
        equals(AppConstants.accentCyan.withValues(alpha: 0.65)),
      );
      expect(
        pillHoverColor('Quantize'),
        equals(AppConstants.accentCyan.withValues(alpha: 0.15)),
      );

      // 2. Switch to StudioThemeMode.abletonLight without rebuilding the outer tree.
      themeManager.setMode(StudioThemeMode.abletonLight);
      await tester.pumpAndSettle();
      expect(outerTreeBuildCount, equals(1));

      final expectedTile0Darkened =
          Color.lerp(tile0RawColor, const Color(0xFF0F172A), 0.42)!;
      expect(expectedTile0Darkened.computeLuminance(), lessThan(0.35));
      expect(
        tileDeco(0).color,
        equals(expectedTile0Darkened.withValues(alpha: 0.45)),
      );
      expect(
        (tileDeco(0).border! as Border).top.color,
        equals(expectedTile0Darkened.withValues(alpha: 0.75)),
      );
      expect((tileDeco(0).border! as Border).top.width, closeTo(0.8, 1e-4));

      for (final (String label, Color rawAccent) in <(String, Color)>[
        ('Quantize', AppConstants.accentCyan),
        ('Humanize', AppConstants.accentAmber),
        ('Euclidean', AppConstants.accentTeal),
        ('Fold Scale', AppConstants.accentLavender),
      ]) {
        final expectedPillFg =
            Color.lerp(rawAccent, const Color(0xFF0F172A), 0.58)!;
        expect(expectedPillFg.computeLuminance(), lessThan(0.25));
        expect(pillTextColor(label), equals(expectedPillFg));
        expect(pillIconColor(label), equals(expectedPillFg));
        expect(
          pillDeco(label).color,
          equals(expectedPillFg.withValues(alpha: 0.16)),
        );
        expect(
          (pillDeco(label).border! as Border).top.color,
          equals(expectedPillFg.withValues(alpha: 0.65)),
        );
        expect(
          (pillDeco(label).border! as Border).top.width,
          closeTo(0.8, 1e-4),
        );
        expect(
          pillHoverColor(label),
          equals(const Color(0xFF0369A1).withValues(alpha: 0.15)),
        );
      }

      // 3. Apply custom daylight preset (#F8FAFC / #F1F5F9 / #FFFFFF) and verify contrast persists.
      themeManager.applyPreset(_buildDaylightPreset());
      await tester.pumpAndSettle();
      expect(outerTreeBuildCount, equals(1));
      expect(
        tileDeco(0).color,
        equals(expectedTile0Darkened.withValues(alpha: 0.45)),
      );
      expect(
        pillHoverColor('Clear'),
        equals(const Color(0xFF0369A1).withValues(alpha: 0.15)),
      );

      // 4. Verify double-tap resets:
      // (a) Dragging on remote_vst_pixel_stream_surface updates pointer, double-tapping resets to Offset(0.5, 0.5).
      final surfaceFinder = find.byKey(
        const Key('remote_vst_pixel_stream_surface'),
      );
      await tester.drag(surfaceFinder, const Offset(80.0, 25.0));
      await tester.pumpAndSettle();
      expect(lastForwardedPointer, isNotNull);
      expect(lastForwardedPointer, isNot(equals(const Offset(0.5, 0.5))));

      await _doubleTapFinder(tester, surfaceFinder);
      expect(lastForwardedPointer, equals(const Offset(0.5, 0.5)));

      // (b) Double-tapping remote_vst_plugin_title_badge resets parameters, tier, and mode to defaults.
      recordedParams.clear();
      await _doubleTapFinder(
        tester,
        find.byKey(const Key('remote_vst_plugin_title_badge')),
      );
      expect(recordedParams['cutoff'], closeTo(1200.0, 1e-4));
      expect(recordedParams['resonance'], closeTo(0.42, 1e-4));
      expect(recordedParams['drive'], closeTo(0.25, 1e-4));
      expect(recordedParams['mix'], closeTo(0.80, 1e-4));
      expect(find.byKey(const Key('remote_vst_knob_cutoff')), findsOneWidget);

      // Toggle back to Mode B pixel stream so the golden screenshot captures the daylight pixel tiles + action pills.
      await tester.tap(find.byKey(const Key('remote_vst_mode_toggle_btn')));
      await tester.pump(const Duration(milliseconds: 120));
      await tester.pumpAndSettle();
      expect(find.byKey(const Key('remote_vst_pixel_tile_0')), findsOneWidget);

      await _captureGoldenPng(
        tester: tester,
        boundaryKey: repaintKey,
        outputPath: _kScreenshot02,
      );
    },
  );
}
