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
import 'package:tona/src/features/studio/timeline_ruler_and_markers.dart';
import 'package:tona/src/features/visualizers_and_collab/inline_element_comment_popover.dart';
import 'package:tona/src/features/visualizers_and_collab/visualizers_collab_and_agent_panel.dart';

import 'test_font_loader.dart';

final bool _kHasExplicitScreenshotDir =
    Platform.environment['TONA_SCREENSHOT_DIR'] != null;

String get _kScreenshotDir =>
    Platform.environment['TONA_SCREENSHOT_DIR'] ??
    '../target/m17_227_screenshots';

String get _kScreenshot01 =>
    '$_kScreenshotDir/iter493_01_ai_co_producer_inline_agent_and_comment_popover_static_ableton_light.png';

String get _kScreenshot02 =>
    '$_kScreenshotDir/iter493_02_video_stage_deck_and_collab_agent_panel_static_ableton_light.png';

const String _kStudioScript = '''
bpm: 126
meter: 4/4
scale: #dorian

lead = Saw(cutoff: 2400hz, res: 0.55, drive: 0.35, wave: #square).lpf(cutoff: 2600hz, res: 0.38).reverb(mix: 0.28)
sub = Sub(cutoff: 320hz, drive: 0.32).lpf(cutoff: 640hz)
kick = Drum(kit: #808)
snare = Drum(kit: #808)

#intro 4bars {
    lead [C4 E4 G4 B4 C5 B4 G4 E4]
    sub [C2 _ C2 _ G1 _ A1 _]
    kick.euclid(5, 16, 2)
    snare [_ _ _ _ x _ _ _ _ _ _ _ x _ _ _]
}

#drop 4bars {
    lead [G4 A4 B4 C5 D5 E5 F5 G5]
    sub [C1 C1 G1 G1 A1 A1 F1 F1]
    kick [x _ x _ x _ x _ x _ x _ x _ x _]
    snare [_ _ x _ _ _ x _ _ _ x _ _ _ x _]
}
''';

StudioThemeData _buildCustomDaylightPreset() =>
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

  final Directory dir = Directory(
    '../target/m17_227_test_storage/tona_m17_227_$tag',
  );
  if (dir.existsSync()) {
    dir.deleteSync(recursive: true);
  }
  dir.createSync(recursive: true);
  addTearDown(() {
    if (dir.existsSync()) {
      dir.deleteSync(recursive: true);
    }
  });

  final StudioPreferencesStore prefsStore = StudioPreferencesStore(
    storage: DefaultPreferencesStorage(storageDir: '${dir.path}/prefs'),
  );
  await prefsStore.initialize();

  final TonaStudioController controller = TonaStudioController(
    bridge: TonaRustBridge.open(storageDirPath: dir.path),
    webAudioDriver: _SilentWebAudioDriver(),
    localPeerId: 'peer_local_host',
    localDisplayName: 'Maya',
    localColorHex: '#38BDF8',
    initialIsPlaying: false,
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

BoxDecoration _boxDecorationOf(WidgetTester tester, Finder finder) {
  final Container container = tester.widget<Container>(finder);
  expect(container.decoration, isA<BoxDecoration>());
  return container.decoration as BoxDecoration;
}

Color? _topBorderColor(BoxDecoration deco) {
  final BoxBorder? boxBorder = deco.border;
  if (boxBorder is Border) {
    return boxBorder.top.color;
  }
  return null;
}

Text _descendantText(WidgetTester tester, Key parentKey) => tester.widget<Text>(
  find.descendant(of: find.byKey(parentKey), matching: find.byType(Text)).first,
);

SliderThemeData _sliderThemeFor(WidgetTester tester, Key sliderKey) =>
    tester
        .widget<SliderTheme>(
          find
              .ancestor(
                of: find.byKey(sliderKey),
                matching: find.byType(SliderTheme),
              )
              .first,
        )
        .data;

Future<void> _doubleTapFinder(WidgetTester tester, Finder finder) async {
  await tester.ensureVisible(finder);
  await tester.pumpAndSettle();
  await tester.tap(finder);
  await tester.pump(const Duration(milliseconds: 50));
  await tester.tap(finder);
  await tester.pump(kDoubleTapTimeout + const Duration(milliseconds: 50));
  await tester.pumpAndSettle();
}

Future<void> _captureGoldenPng({
  required WidgetTester tester,
  required GlobalKey boundaryKey,
  required String outputPath,
}) async {
  await tester.pump();
  final BuildContext? ctx = boundaryKey.currentContext;
  expect(ctx, isNotNull);
  final RenderObject? renderObj = ctx?.findRenderObject();
  expect(renderObj, isA<RenderRepaintBoundary>());
  final RenderRepaintBoundary boundary = renderObj as RenderRepaintBoundary;
  await tester.runAsync(() async {
    final ui.Image image = await boundary.toImage(pixelRatio: 1.0);
    final byteData = await image.toByteData(format: ui.ImageByteFormat.png);
    image.dispose();
    expect(byteData, isNotNull);
    if (byteData != null) {
      final pngBytes = byteData.buffer.asUint8List();
      expect(pngBytes.length, greaterThan(1024));
      final File outFile = File(outputPath);
      await outFile.parent.create(recursive: true);
      final IOSink sink = outFile.openWrite();
      sink.add(pngBytes);
      await sink.flush();
      await sink.close();
    }
  });
}

void main() {
  tearDownAll(() {
    final storageRoot = Directory('../target/m17_227_test_storage');
    if (storageRoot.existsSync()) {
      storageRoot.deleteSync(recursive: true);
    }
    if (!_kHasExplicitScreenshotDir) {
      final screenshotDir = Directory(_kScreenshotDir);
      if (screenshotDir.existsSync()) {
        screenshotDir.deleteSync(recursive: true);
      }
    }
  });

  testWidgets(
    'M17.227 (1): AiCoProducerDrawer (_AgentTurnCard), InlineAgentPromptModal, and InlineElementCommentBadge / InlineElementCommentDialog honor static StudioThemeData.abletonLight over dark themeManager and update reactively on daylight preset',
    (WidgetTester tester) async {
      final TonaStudioController controller = await _createTestController(
        tester,
        'co_producer_inline_agent_and_comment_static_ableton_light',
        surfaceSize: const Size(1640.0, 940.0),
      );
      controller.selectInstrument('lead');

      const String turnPrompt = 'Add warm offbeat ghost notes on snare';
      final String turnKeyId = '${turnPrompt.hashCode}';
      controller.recordAgentTurn(
        const AgentChatTurn(
          prompt: turnPrompt,
          mode: AgentTaskMode.compose,
          reply: 'Added ghost hits on steps 4 and 12 in #intro.',
          proposedCode: null,
          toolTrace: <AgentToolTraceEntry>[
            AgentToolTraceEntry(
              toolName: 'edit_workspace_file',
              argumentsJson: '{"path":"tracks/snare.tona"}',
              outputSummary: 'ok',
            ),
          ],
          model: 'co-producer-local',
          isError: false,
        ),
      );
      controller.pinElementComment(
        elementKind: 'device_card',
        elementId: 'lead_saw',
        message: 'Brighten filter resonance slightly on #drop.',
        line: 6,
        filePath: 'main.tona',
        trackId: 'lead',
        deviceId: 'Saw',
      );

      final StudioThemeManager darkManager = StudioThemeManager(
        initialMode: StudioThemeMode.nordicObsidian,
      );
      addTearDown(darkManager.dispose);
      expect(darkManager.theme, equals(StudioThemeData.nordicObsidian));
      expect(
        controller.themeManager.theme.mode,
        equals(StudioThemeMode.nordicObsidian),
      );
      expect(
        controller.themeManager.theme.background.computeLuminance(),
        lessThanOrEqualTo(0.45),
      );

      int outerTreeBuildCount = 0;
      final GlobalKey boundaryKey = GlobalKey();

      await tester.pumpWidget(
        MaterialApp(
          debugShowCheckedModeBanner: false,
          home: RepaintBoundary(
            key: boundaryKey,
            child: StudioThemeScope(
              theme: StudioThemeData.abletonLight,
              themeManager: darkManager,
              child: Builder(
                builder: (BuildContext context) {
                  outerTreeBuildCount++;
                  return ListenableBuilder(
                    listenable: darkManager,
                    builder: (BuildContext context, Widget? staticChild) {
                      final StudioThemeData mgrTheme = darkManager.theme;
                      final StudioThemeData bgTheme =
                          (mgrTheme.mode == StudioThemeMode.abletonLight ||
                                  mgrTheme.background.computeLuminance() > 0.45)
                              ? mgrTheme
                              : StudioThemeData.abletonLight;
                      return Scaffold(
                        backgroundColor: bgTheme.background,
                        body: Padding(
                          padding: const EdgeInsets.all(10.0),
                          child: staticChild,
                        ),
                      );
                    },
                    child: Row(
                      crossAxisAlignment: CrossAxisAlignment.stretch,
                      children: <Widget>[
                        AiCoProducerDrawer(controller: controller),
                        const SizedBox(width: 12.0),
                        Expanded(
                          flex: 6,
                          child: InlineAgentPromptModal(
                            controller: controller,
                            scope: const InlineAgentSelectionScope(
                              trackId: 'lead',
                              sectionName: '#intro',
                              startLine: 6,
                              endLine: 6,
                            ),
                            initialPrompt: 'Tighten sub release on #drop',
                            initialStatusMessage:
                                'Scoped to track "lead" · #intro · ln 6',
                          ),
                        ),
                        const SizedBox(width: 12.0),
                        Expanded(
                          flex: 5,
                          child: Column(
                            crossAxisAlignment: CrossAxisAlignment.stretch,
                            children: <Widget>[
                              Align(
                                alignment: Alignment.centerLeft,
                                child: InlineElementCommentBadge(
                                  controller: controller,
                                  elementKind: 'device_card',
                                  elementId: 'lead_saw',
                                  trackId: 'lead',
                                  deviceId: 'Saw',
                                  explicitLine: 6,
                                ),
                              ),
                              const SizedBox(height: 8.0),
                              Expanded(
                                child: InlineElementCommentDialog(
                                  controller: controller,
                                  elementKind: 'device_card',
                                  elementId: 'lead_saw',
                                  trackId: 'lead',
                                  deviceId: 'Saw',
                                  explicitLine: 6,
                                ),
                              ),
                            ],
                          ),
                        ),
                      ],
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
      expect(tester.takeException(), isNull);

      // 1. Verify AiCoProducerDrawer and _AgentTurnCard immediately render in StudioThemeData.abletonLight.
      final Container drawerInitial = tester.widget<Container>(
        find.byKey(AppConstants.coProducerDrawerKey),
      );
      expect(drawerInitial.color, equals(StudioThemeData.abletonLight.surface));
      expect(
        tester
            .widget<Text>(find.byKey(const Key('co_producer_drawer_title')))
            .style
            ?.color,
        equals(StudioThemeData.abletonLight.primaryText),
      );
      expect(find.byKey(Key('agent_turn_card_$turnKeyId')), findsOneWidget);
      expect(
        _descendantText(
          tester,
          Key('agent_turn_prompt_badge_$turnKeyId'),
        ).style?.color,
        equals(const Color(0xFF92400E)),
      );
      expect(
        _descendantText(
          tester,
          Key('agent_turn_model_badge_$turnKeyId'),
        ).style?.color,
        equals(StudioThemeData.abletonLight.mutedText),
      );
      expect(
        _descendantText(
          tester,
          Key('agent_turn_reply_badge_$turnKeyId'),
        ).style?.color,
        equals(StudioThemeData.abletonLight.primaryText),
      );
      expect(
        _descendantText(
          tester,
          Key('agent_turn_trace_badge_${turnKeyId}_edit_workspace_file'),
        ).style?.color,
        equals(StudioThemeData.abletonLight.secondaryText),
      );

      // 2. Verify InlineAgentPromptModal immediately renders in StudioThemeData.abletonLight.
      final Dialog inlineModalInitial = tester.widget<Dialog>(
        find.byKey(const Key('inline_agent_prompt_modal')),
      );
      expect(
        inlineModalInitial.backgroundColor,
        equals(StudioThemeData.abletonLight.surface),
      );
      final BoxDecoration inlineHeaderDecoInitial = _boxDecorationOf(
        tester,
        find.byKey(const Key('inline_agent_header_container')),
      );
      expect(
        inlineHeaderDecoInitial.color,
        equals(StudioThemeData.abletonLight.card),
      );
      expect(
        _descendantText(
          tester,
          const Key('inline_agent_scope_badge'),
        ).style?.color,
        equals(const Color(0xFF6D28D9)),
      );
      final TextField inlineInputInitial = tester.widget<TextField>(
        find.byKey(const Key('inline_agent_prompt_input')),
      );
      expect(
        inlineInputInitial.decoration?.fillColor,
        equals(StudioThemeData.abletonLight.background),
      );

      // 3. Verify InlineElementCommentBadge and InlineElementCommentDialog immediately render in StudioThemeData.abletonLight.
      const Key commentBadgeKey = Key(
        'inline_comment_badge_device_card_lead_saw',
      );
      const Key commentDialogKey = Key(
        'inline_comment_dialog_device_card_lead_saw',
      );
      final BoxDecoration badgeContainerDecoInitial = _boxDecorationOf(
        tester,
        find
            .descendant(
              of: find.byKey(commentBadgeKey),
              matching: find.byType(Container),
            )
            .first,
      );
      expect(
        _topBorderColor(badgeContainerDecoInitial),
        equals(const Color(0xFF92400E)),
      );
      final Text badgeLineTextInitial = tester.widget<Text>(
        find
            .descendant(
              of: find.byKey(commentBadgeKey),
              matching: find.text('Ln 6'),
            )
            .first,
      );
      expect(
        badgeLineTextInitial.style?.color,
        equals(StudioThemeData.abletonLight.secondaryText),
      );
      final Dialog commentDialogInitial = tester.widget<Dialog>(
        find.byKey(commentDialogKey),
      );
      expect(
        commentDialogInitial.backgroundColor,
        equals(StudioThemeData.abletonLight.surface),
      );
      expect(
        _descendantText(
          tester,
          const Key('inline_comment_line_badge'),
        ).style?.color,
        equals(const Color(0xFF0369A1)),
      );
      final BoxDecoration commentCloseDecoInitial = _boxDecorationOf(
        tester,
        find
            .descendant(
              of: find.byKey(const Key('inline_comment_close_button')),
              matching: find.byType(Container),
            )
            .first,
      );
      expect(
        commentCloseDecoInitial.color,
        equals(StudioThemeData.abletonLight.interactiveSurface),
      );

      // 4. Apply custom daylight preset on darkManager and verify all 3 update reactively with outerTreeBuildCount == 1.
      final StudioThemeData customDaylight = _buildCustomDaylightPreset();
      darkManager.applyPreset(customDaylight);
      await tester.pumpAndSettle();
      expect(outerTreeBuildCount, equals(1));
      expect(tester.takeException(), isNull);

      expect(
        tester
            .widget<Container>(find.byKey(AppConstants.coProducerDrawerKey))
            .color,
        equals(customDaylight.surface),
      );
      expect(
        _descendantText(
          tester,
          Key('agent_turn_model_badge_$turnKeyId'),
        ).style?.color,
        equals(customDaylight.mutedText),
      );
      expect(
        _descendantText(
          tester,
          Key('agent_turn_reply_badge_$turnKeyId'),
        ).style?.color,
        equals(customDaylight.primaryText),
      );

      expect(
        tester
            .widget<Dialog>(find.byKey(const Key('inline_agent_prompt_modal')))
            .backgroundColor,
        equals(customDaylight.surface),
      );
      expect(
        _boxDecorationOf(
          tester,
          find.byKey(const Key('inline_agent_header_container')),
        ).color,
        equals(customDaylight.card),
      );
      expect(
        tester
            .widget<TextField>(
              find.byKey(const Key('inline_agent_prompt_input')),
            )
            .decoration
            ?.fillColor,
        equals(customDaylight.background),
      );

      expect(
        tester
            .widget<Text>(
              find
                  .descendant(
                    of: find.byKey(commentBadgeKey),
                    matching: find.text('Ln 6'),
                  )
                  .first,
            )
            .style
            ?.color,
        equals(customDaylight.secondaryText),
      );
      expect(
        tester.widget<Dialog>(find.byKey(commentDialogKey)).backgroundColor,
        equals(customDaylight.surface),
      );
      expect(
        _boxDecorationOf(
          tester,
          find
              .descendant(
                of: find.byKey(const Key('inline_comment_close_button')),
                matching: find.byType(Container),
              )
              .first,
        ).color,
        equals(customDaylight.interactiveSurface),
      );

      // 5. Capture golden screenshot iter493_01.
      await _captureGoldenPng(
        tester: tester,
        boundaryKey: boundaryKey,
        outputPath: _kScreenshot01,
      );
    },
  );

  testWidgets(
    'M17.227 (2): TonaVideoStageDeckPanel and VisualizersCollabAndAgentPanel (CollabSessionDialog) honor static StudioThemeData.abletonLight over dark themeManager and update reactively on daylight preset',
    (WidgetTester tester) async {
      final TonaStudioController controller = await _createTestController(
        tester,
        'video_stage_deck_and_collab_agent_panel_static_ableton_light',
        surfaceSize: const Size(1600.0, 940.0),
      );
      controller.setVisualizerDeckExpanded(true);
      controller.createSnapshot('Initial Arrangement');

      final StudioThemeManager darkManager = StudioThemeManager(
        initialMode: StudioThemeMode.nordicObsidian,
      );
      addTearDown(darkManager.dispose);
      expect(darkManager.theme, equals(StudioThemeData.nordicObsidian));
      expect(
        controller.themeManager.theme.mode,
        equals(StudioThemeMode.nordicObsidian),
      );
      expect(
        controller.themeManager.theme.background.computeLuminance(),
        lessThanOrEqualTo(0.45),
      );

      int outerTreeBuildCount = 0;
      final GlobalKey boundaryKey = GlobalKey();

      await tester.pumpWidget(
        MaterialApp(
          debugShowCheckedModeBanner: false,
          home: RepaintBoundary(
            key: boundaryKey,
            child: StudioThemeScope(
              theme: StudioThemeData.abletonLight,
              themeManager: darkManager,
              child: Builder(
                builder: (BuildContext context) {
                  outerTreeBuildCount++;
                  return ListenableBuilder(
                    listenable: darkManager,
                    builder: (BuildContext context, Widget? staticChild) {
                      final StudioThemeData mgrTheme = darkManager.theme;
                      final StudioThemeData bgTheme =
                          (mgrTheme.mode == StudioThemeMode.abletonLight ||
                                  mgrTheme.background.computeLuminance() > 0.45)
                              ? mgrTheme
                              : StudioThemeData.abletonLight;
                      return Scaffold(
                        backgroundColor: bgTheme.background,
                        body: Padding(
                          padding: const EdgeInsets.all(10.0),
                          child: staticChild,
                        ),
                      );
                    },
                    child: Row(
                      crossAxisAlignment: CrossAxisAlignment.stretch,
                      children: <Widget>[
                        Expanded(
                          flex: 6,
                          child: TonaVideoStageDeckPanel(
                            controller: controller,
                          ),
                        ),
                        const SizedBox(width: 12.0),
                        Expanded(
                          flex: 5,
                          child: CollabSessionDialog(controller: controller),
                        ),
                      ],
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
      expect(tester.takeException(), isNull);

      // 1. Verify TonaVideoStageDeckPanel immediately renders in StudioThemeData.abletonLight.
      final BoxDecoration deckDecoInitial = _boxDecorationOf(
        tester,
        find.byKey(const Key('tona_video_stage_deck_panel')),
      );
      expect(
        deckDecoInitial.color,
        equals(StudioThemeData.abletonLight.surface),
      );
      expect(deckDecoInitial.border, isNull);
      final BoxDecoration collapseDecoInitial = _boxDecorationOf(
        tester,
        find.byKey(const Key('visualizer_deck_collapse_badge')),
      );
      expect(
        collapseDecoInitial.color,
        equals(StudioThemeData.abletonLight.interactiveSurface),
      );
      expect(
        _descendantText(
          tester,
          const Key('visualizer_deck_collapse_badge'),
        ).style?.color,
        equals(StudioThemeData.abletonLight.secondaryText),
      );
      expect(
        _descendantText(
          tester,
          const Key('video_preset_badge_cyberpunk_default'),
        ).style?.color,
        equals(const Color(0xFF0369A1)),
      );
      expect(
        _descendantText(
          tester,
          const Key('video_macro_value_badge_bloom'),
        ).style?.color,
        equals(const Color(0xFF0369A1)),
      );
      final SliderThemeData bloomSliderInitial = _sliderThemeFor(
        tester,
        const Key('video_macro_slider_bloom'),
      );
      expect(
        bloomSliderInitial.activeTrackColor,
        equals(const Color(0xFF0369A1)),
      );
      expect(
        bloomSliderInitial.inactiveTrackColor,
        equals(StudioThemeData.abletonLight.divider),
      );

      // 2. Verify CollabSessionDialog (visualizers_collab_and_agent_panel.dart) immediately renders in StudioThemeData.abletonLight.
      final Dialog collabDialogInitial = tester.widget<Dialog>(
        find.descendant(
          of: find.byType(CollabSessionDialog),
          matching: find.byType(Dialog),
        ),
      );
      expect(
        collabDialogInitial.backgroundColor,
        equals(StudioThemeData.abletonLight.surface),
      );
      expect(collabDialogInitial.shape, isA<RoundedRectangleBorder>());
      final RoundedRectangleBorder collabShapeInitial =
          collabDialogInitial.shape as RoundedRectangleBorder;
      expect(collabShapeInitial.side, equals(BorderSide.none));
      expect(
        _descendantText(
          tester,
          const Key('collab_dialog_title_badge'),
        ).style?.color,
        equals(StudioThemeData.abletonLight.primaryText),
      );
      final BoxDecoration collabCloseDecoInitial = _boxDecorationOf(
        tester,
        find
            .descendant(
              of: find.byKey(const Key('collab_dialog_close_button')),
              matching: find.byType(Container),
            )
            .first,
      );
      expect(
        collabCloseDecoInitial.color,
        equals(StudioThemeData.abletonLight.card),
      );
      final Color? deeplinkColorInitial =
          tester
              .widget<Text>(
                find.byKey(const Key('collab_current_deeplink_text')),
              )
              .style
              ?.color;
      expect(
        deeplinkColorInitial,
        equals(StudioThemeData.abletonLight.accentCyan),
      );

      // 3. Apply custom daylight preset on darkManager and verify live reactivity (outerTreeBuildCount == 1).
      final StudioThemeData customDaylight = _buildCustomDaylightPreset();
      darkManager.applyPreset(customDaylight);
      await tester.pumpAndSettle();
      expect(outerTreeBuildCount, equals(1));
      expect(tester.takeException(), isNull);

      final BoxDecoration deckDecoCustom = _boxDecorationOf(
        tester,
        find.byKey(const Key('tona_video_stage_deck_panel')),
      );
      expect(deckDecoCustom.color, equals(customDaylight.surface));
      expect(deckDecoCustom.border, isNull);
      expect(
        _boxDecorationOf(
          tester,
          find.byKey(const Key('visualizer_deck_collapse_badge')),
        ).color,
        equals(customDaylight.interactiveSurface),
      );
      expect(
        _descendantText(
          tester,
          const Key('visualizer_deck_collapse_badge'),
        ).style?.color,
        equals(customDaylight.secondaryText),
      );
      expect(
        _sliderThemeFor(
          tester,
          const Key('video_macro_slider_bloom'),
        ).inactiveTrackColor,
        equals(customDaylight.divider),
      );

      final Dialog collabDialogCustom = tester.widget<Dialog>(
        find.descendant(
          of: find.byType(CollabSessionDialog),
          matching: find.byType(Dialog),
        ),
      );
      expect(
        collabDialogCustom.backgroundColor,
        equals(customDaylight.surface),
      );
      final RoundedRectangleBorder collabShapeCustom =
          collabDialogCustom.shape as RoundedRectangleBorder;
      expect(collabShapeCustom.side, equals(BorderSide.none));
      expect(
        _boxDecorationOf(
          tester,
          find
              .descendant(
                of: find.byKey(const Key('collab_dialog_close_button')),
                matching: find.byType(Container),
              )
              .first,
        ).color,
        equals(customDaylight.card),
      );
      expect(
        tester
            .widget<Text>(find.byKey(const Key('collab_current_deeplink_text')))
            .style
            ?.color,
        equals(const Color(0xFF0369A1)),
      );

      // 4. Verify double-tap reset on video_macro_pill_bloom.
      controller.updateVideoOutStage(
        controller.videoStageState.copyWith(bloom: 0.85),
      );
      await tester.pumpAndSettle();
      expect(controller.videoStageState.bloom, closeTo(0.85, 0.01));
      await _doubleTapFinder(
        tester,
        find.byKey(const Key('video_macro_pill_bloom')),
      );
      expect(
        controller.videoStageState.bloom,
        closeTo(TonaVideoStageState.initial.bloom, 0.01),
      );

      // 5. Capture golden screenshot iter493_02.
      await _captureGoldenPng(
        tester: tester,
        boundaryKey: boundaryKey,
        outputPath: _kScreenshot02,
      );
    },
  );
}
