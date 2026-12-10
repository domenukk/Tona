import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:tona/src/core/bridge/tona_rust_bridge.dart';
import 'package:tona/src/core/bridge/web_audio/web_audio_driver.dart';
import 'package:tona/src/core/constants/app_constants.dart';
import 'package:tona/src/features/preferences/theme_manager.dart';
import 'package:tona/src/features/studio/bottom_detail_tray.dart';

import 'test_font_loader.dart';

class _TestWebAudioDriver extends WebAudioDriver {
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
}

void _configureViewport(WidgetTester tester, Size size) {
  tester.view.physicalSize = size;
  tester.view.devicePixelRatio = 1.0;
  addTearDown(() {
    tester.view.resetPhysicalSize();
    tester.view.resetDevicePixelRatio();
  });
}

Widget _buildFrame({
  required TonaStudioController controller,
  BottomDetailTrayController? trayController,
  GlobalKey<BottomDetailTrayState>? key,
  double height = 240.0,
  BottomDetailTab initialTab = BottomDetailTab.devices,
  bool initialExpanded = true,
}) {
  return MaterialApp(
    home: Scaffold(
      body: StudioThemeScope(
        theme: StudioThemeData.nordicObsidian,
        child: Column(
          children: <Widget>[
            const Expanded(child: SizedBox()),
            BottomDetailTray(
              key: key,
              controller: controller,
              trayController: trayController,
              defaultHeight: height,
              initialTab: initialTab,
              initialExpanded: initialExpanded,
            ),
          ],
        ),
      ),
    ),
  );
}

void main() {
  setUpAll(() async {
    TestWidgetsFlutterBinding.ensureInitialized();
    await loadRealTestFonts();
  });

  group('M2.4 Bottom Detail Tray Tests', () {
    testWidgets(
      '1. Mounts at 1280x800 with zero RenderFlex overflow across all heights',
      (WidgetTester tester) async {
        _configureViewport(tester, const Size(1280, 800));

        final controller = TonaStudioController(
          bridge: TonaRustBridge.open(),
          webAudioDriver: _TestWebAudioDriver(),
          initialIsPlaying: false,
        );
        addTearDown(controller.dispose);
        await controller.initialize(
          startTelemetryLoop: false,
          restoreFromDisk: false,
        );

        // Verify mounting at default height (240 px)
        await tester.pumpWidget(
          _buildFrame(controller: controller, height: 240.0),
        );
        await tester.pumpAndSettle();

        expect(find.byKey(BottomDetailTrayKeys.root), findsOneWidget);
        expect(tester.takeException(), isNull);
        final size240 = tester.getSize(find.byKey(BottomDetailTrayKeys.root));
        expect(size240.height, equals(240.0));
        expect(size240.width, equals(1280.0));

        // Verify mounting at min height (180 px) with zero overflow
        await tester.pumpWidget(
          _buildFrame(controller: controller, height: 180.0),
        );
        await tester.pumpAndSettle();
        expect(tester.takeException(), isNull);
        final size180 = tester.getSize(find.byKey(BottomDetailTrayKeys.root));
        expect(size180.height, equals(180.0));

        // Verify mounting at max height (420 px) with zero overflow
        await tester.pumpWidget(
          _buildFrame(controller: controller, height: 420.0),
        );
        await tester.pumpAndSettle();
        expect(tester.takeException(), isNull);
        final size420 = tester.getSize(find.byKey(BottomDetailTrayKeys.root));
        expect(size420.height, equals(420.0));
      },
    );

    testWidgets(
      '2. Tab switching across all 5 tabs mounts corresponding views cleanly',
      (WidgetTester tester) async {
        _configureViewport(tester, const Size(1280, 800));

        final controller = TonaStudioController(
          bridge: TonaRustBridge.open(),
          webAudioDriver: _TestWebAudioDriver(),
          initialIsPlaying: false,
        );
        addTearDown(controller.dispose);
        await controller.initialize(
          startTelemetryLoop: false,
          restoreFromDisk: false,
        );

        await tester.pumpWidget(_buildFrame(controller: controller));
        await tester.pumpAndSettle();

        // Tab 1: Devices (initially active)
        expect(find.byKey(BottomDetailTrayKeys.tabDevices), findsOneWidget);
        expect(
          find.byKey(const Key('hardware_device_cards_strip')),
          findsOneWidget,
        );

        // Tab 2: Pattern (Pattern sequencer)
        await tester.tap(find.byKey(BottomDetailTrayKeys.tabPattern));
        await tester.pump(const Duration(milliseconds: 350));
        await tester.pumpAndSettle();
        expect(tester.takeException(), isNull);
        expect(
          find.byKey(BottomDetailTrayKeys.patternSubModePianoRoll),
          findsOneWidget,
        );
        expect(
          find.byKey(BottomDetailTrayKeys.patternSubModeDrumMatrix),
          findsOneWidget,
        );

        // Switch to Drum Matrix inside Pattern tab
        await tester.tap(
          find.byKey(BottomDetailTrayKeys.patternSubModeDrumMatrix),
        );
        await tester.pump(const Duration(milliseconds: 350));
        await tester.pumpAndSettle();
        expect(
          find.byWidgetPredicate(
            (Widget w) =>
                w.key is ValueKey<String> &&
                (w.key! as ValueKey<String>).value.startsWith(
                  'drum_pattern_row_card_',
                ),
          ),
          findsWidgets,
        );

        // Switch back to Piano Roll inside Pattern tab
        await tester.tap(
          find.byKey(BottomDetailTrayKeys.patternSubModePianoRoll),
        );
        await tester.pump(const Duration(milliseconds: 350));
        await tester.pumpAndSettle();
        expect(
          find.byKey(BottomDetailTrayKeys.patternSubModePianoRoll),
          findsOneWidget,
        );

        // Tab 3: Audio (Waveform and chop editor)
        await tester.tap(find.byKey(BottomDetailTrayKeys.tabAudio));
        await tester.pump(const Duration(milliseconds: 350));
        await tester.pumpAndSettle();
        expect(tester.takeException(), isNull);
        expect(
          find.byKey(BottomDetailTrayKeys.audioWaveformEditor),
          findsOneWidget,
        );
        expect(find.byKey(BottomDetailTrayKeys.audioZoomInBtn), findsOneWidget);
        expect(
          find.byKey(BottomDetailTrayKeys.audioZoomOutBtn),
          findsOneWidget,
        );
        expect(
          find.byKey(BottomDetailTrayKeys.audioTransientToggle),
          findsOneWidget,
        );

        // Tab 4: Video (Shader stage preview and parameters)
        await tester.tap(find.byKey(BottomDetailTrayKeys.tabVideo));
        await tester.pump(const Duration(milliseconds: 350));
        await tester.pumpAndSettle();
        expect(tester.takeException(), isNull);
        expect(
          find.byKey(BottomDetailTrayKeys.videoStagePreview),
          findsOneWidget,
        );
        expect(
          find.byKey(BottomDetailTrayKeys.videoBloomSlider),
          findsOneWidget,
        );
        expect(
          find.byKey(BottomDetailTrayKeys.videoStrobeSlider),
          findsOneWidget,
        );
        expect(find.byKey(const Key('shader_param_p0')), findsOneWidget);
        expect(find.byKey(const Key('shader_param_p19')), findsOneWidget);

        // Tab 5: Automation (Multi-lane curve editor)
        await tester.tap(find.byKey(BottomDetailTrayKeys.tabAutomation));
        await tester.pump(const Duration(milliseconds: 350));
        await tester.pumpAndSettle();
        expect(tester.takeException(), isNull);
        expect(
          find.byKey(BottomDetailTrayKeys.automationLaneSelector),
          findsOneWidget,
        );
        expect(
          find.byKey(BottomDetailTrayKeys.automationCurveCanvas),
          findsOneWidget,
        );
        expect(
          find.byKey(BottomDetailTrayKeys.automationAddPointBtn),
          findsOneWidget,
        );
        expect(
          find.byKey(BottomDetailTrayKeys.automationDeletePointBtn),
          findsOneWidget,
        );

        // Return to Devices
        await tester.tap(find.byKey(BottomDetailTrayKeys.tabDevices));
        await tester.pump(const Duration(milliseconds: 350));
        await tester.pumpAndSettle();
        expect(
          find.byKey(const Key('hardware_device_cards_strip')),
          findsOneWidget,
        );
      },
    );

    testWidgets(
      '3. Selection auto-follow routes context to the appropriate tab',
      (WidgetTester tester) async {
        _configureViewport(tester, const Size(1280, 800));

        final controller = TonaStudioController(
          bridge: TonaRustBridge.open(),
          webAudioDriver: _TestWebAudioDriver(),
          initialIsPlaying: false,
        );
        addTearDown(controller.dispose);
        await controller.initialize(
          startTelemetryLoop: false,
          restoreFromDisk: false,
        );

        final trayKey = GlobalKey<BottomDetailTrayState>();
        final trayController = BottomDetailTrayController();

        await tester.pumpWidget(
          _buildFrame(
            controller: controller,
            trayController: trayController,
            key: trayKey,
          ),
        );
        await tester.pumpAndSettle();

        // Initially on Devices
        expect(
          trayKey.currentState?.activeTab,
          equals(BottomDetailTab.devices),
        );

        // A) Double-clicking a drum clip focuses Pattern (Drum Matrix)
        trayKey.currentState?.openClip(
          'break_amen_clip',
          type: ClipDetailType.drum,
        );
        await tester.pumpAndSettle();
        expect(
          trayKey.currentState?.activeTab,
          equals(BottomDetailTab.pattern),
        );
        expect(
          trayKey.currentState?.patternSubMode,
          equals(PatternSubMode.drumMatrix),
        );
        expect(
          find.byWidgetPredicate(
            (Widget w) =>
                w.key is ValueKey<String> &&
                (w.key! as ValueKey<String>).value.startsWith(
                  'drum_pattern_row_card_',
                ),
          ),
          findsWidgets,
        );

        // B) Double-clicking a melodic/synth clip focuses Pattern (Piano Roll)
        trayKey.currentState?.openClip(
          'lead_synth_melody',
          type: ClipDetailType.melodic,
        );
        await tester.pumpAndSettle();
        expect(
          trayKey.currentState?.activeTab,
          equals(BottomDetailTab.pattern),
        );
        expect(
          trayKey.currentState?.patternSubMode,
          equals(PatternSubMode.pianoRoll),
        );

        // C) Double-clicking an audio clip focuses Audio
        trayKey.currentState?.openClip(
          'vocal_verse_take.wav',
          type: ClipDetailType.audio,
        );
        await tester.pumpAndSettle();
        expect(trayKey.currentState?.activeTab, equals(BottomDetailTab.audio));
        expect(
          find.byKey(BottomDetailTrayKeys.audioWaveformEditor),
          findsOneWidget,
        );

        // D) Selecting a video clip focuses Video
        trayKey.currentState?.selectVideoClip('intro_visual_stage');
        await tester.pumpAndSettle();
        expect(trayKey.currentState?.activeTab, equals(BottomDetailTab.video));
        expect(
          find.byKey(BottomDetailTrayKeys.videoStagePreview),
          findsOneWidget,
        );

        // E) Selecting a track header or device automatically focuses Devices
        trayKey.currentState?.selectTrack('lead');
        await tester.pumpAndSettle();
        expect(
          trayKey.currentState?.activeTab,
          equals(BottomDetailTab.devices),
        );
        expect(
          find.byKey(const Key('hardware_device_cards_strip')),
          findsOneWidget,
        );

        trayKey.currentState?.selectDevice('delay_fx');
        await tester.pumpAndSettle();
        expect(
          trayKey.currentState?.activeTab,
          equals(BottomDetailTab.devices),
        );
      },
    );

    testWidgets(
      '4. Resize handle dragging updates tray height within bounds (180–420 px)',
      (WidgetTester tester) async {
        _configureViewport(tester, const Size(1280, 800));

        final controller = TonaStudioController(
          bridge: TonaRustBridge.open(),
          webAudioDriver: _TestWebAudioDriver(),
          initialIsPlaying: false,
        );
        addTearDown(controller.dispose);
        await controller.initialize(
          startTelemetryLoop: false,
          restoreFromDisk: false,
        );

        final trayKey = GlobalKey<BottomDetailTrayState>();

        await tester.pumpWidget(
          _buildFrame(controller: controller, key: trayKey, height: 240.0),
        );
        await tester.pumpAndSettle();

        final resizeFinder = find.byKey(BottomDetailTrayKeys.resizeHandle);
        expect(resizeFinder, findsOneWidget);

        // A) Drag handle upward by 60 px -> height increases from 240 to 300 px
        await tester.drag(resizeFinder, const Offset(0.0, -60.0));
        await tester.pumpAndSettle();
        expect(tester.takeException(), isNull, reason: 'Failed at Step A');
        expect(trayKey.currentState?.currentHeight, equals(300.0));
        expect(
          tester.getSize(find.byKey(BottomDetailTrayKeys.root)).height,
          equals(300.0),
        );

        // B) Drag handle upward by 500 px -> clamped to maxHeight (420 px)
        await tester.drag(resizeFinder, const Offset(0.0, -500.0));
        await tester.pumpAndSettle();
        expect(tester.takeException(), isNull, reason: 'Failed at Step B');
        expect(trayKey.currentState?.currentHeight, equals(420.0));
        expect(
          tester.getSize(find.byKey(BottomDetailTrayKeys.root)).height,
          equals(420.0),
        );

        // C) Drag handle downward by 600 px -> clamped to minHeight (180 px)
        await tester.drag(resizeFinder, const Offset(0.0, 600.0));
        await tester.pumpAndSettle();
        expect(tester.takeException(), isNull, reason: 'Failed at Step C');
        expect(trayKey.currentState?.currentHeight, equals(180.0));
        expect(
          tester.getSize(find.byKey(BottomDetailTrayKeys.root)).height,
          equals(180.0),
        );

        // D) Double-tap resize handle -> resets to default height (240 px)
        await tester.tap(resizeFinder);
        await tester.pump(const Duration(milliseconds: 50));
        await tester.tap(resizeFinder);
        await tester.pump(const Duration(milliseconds: 350));
        await tester.pumpAndSettle();
        expect(tester.takeException(), isNull, reason: 'Failed at Step D');
        expect(trayKey.currentState?.currentHeight, equals(240.0));
        expect(
          tester.getSize(find.byKey(BottomDetailTrayKeys.root)).height,
          equals(240.0),
        );

        // E) Collapse button toggles collapsed state (28 px)
        final collapseFinder = find.byKey(BottomDetailTrayKeys.collapseBtn);
        await tester.tap(collapseFinder);
        await tester.pump(const Duration(milliseconds: 350));
        await tester.pumpAndSettle();
        expect(
          tester.takeException(),
          isNull,
          reason: 'Failed at Step E collapse',
        );
        expect(trayKey.currentState?.isExpanded, isFalse);
        expect(
          tester.getSize(find.byKey(BottomDetailTrayKeys.root)).height,
          equals(28.0),
        );

        // Expand back
        await tester.tap(collapseFinder);
        await tester.pump(const Duration(milliseconds: 350));
        await tester.pumpAndSettle();
        expect(
          tester.takeException(),
          isNull,
          reason: 'Failed at Step E expand',
        );
        expect(trayKey.currentState?.isExpanded, isTrue);
        expect(
          tester.getSize(find.byKey(BottomDetailTrayKeys.root)).height,
          equals(240.0),
        );

        // F) Global 'D' key shortcut toggles collapse
        await tester.sendKeyEvent(LogicalKeyboardKey.keyD);
        await tester.pumpAndSettle();
        expect(
          tester.takeException(),
          isNull,
          reason: 'Failed at Step F collapse',
        );
        expect(trayKey.currentState?.isExpanded, isFalse);
        expect(
          tester.getSize(find.byKey(BottomDetailTrayKeys.root)).height,
          equals(28.0),
        );

        await tester.sendKeyEvent(LogicalKeyboardKey.keyD);
        await tester.pumpAndSettle();
        expect(
          tester.takeException(),
          isNull,
          reason: 'Failed at Step F expand',
        );
        expect(trayKey.currentState?.isExpanded, isTrue);
        expect(
          tester.getSize(find.byKey(BottomDetailTrayKeys.root)).height,
          equals(240.0),
        );
      },
    );

    testWidgets(
      '5. Interactive controls on Audio, Video, and Automation tabs mutate state cleanly',
      (WidgetTester tester) async {
        _configureViewport(tester, const Size(1280, 800));

        final controller = TonaStudioController(
          bridge: TonaRustBridge.open(),
          webAudioDriver: _TestWebAudioDriver(),
          initialIsPlaying: false,
        );
        addTearDown(controller.dispose);
        await controller.initialize(
          startTelemetryLoop: false,
          restoreFromDisk: false,
        );

        final trayKey = GlobalKey<BottomDetailTrayState>();
        await tester.pumpWidget(
          _buildFrame(controller: controller, key: trayKey),
        );
        await tester.pumpAndSettle();

        // Audio tab zoom & transient controls
        trayKey.currentState?.setTab(BottomDetailTab.audio);
        await tester.pumpAndSettle();

        expect(
          find.descendant(
            of: find.byKey(const Key('audio_toolbar_zoom_badge')),
            matching: find.text('Zoom: 100%'),
          ),
          findsOneWidget,
        );
        await tester.tap(find.byKey(BottomDetailTrayKeys.audioZoomInBtn));
        await tester.pump(const Duration(milliseconds: 350));
        await tester.pumpAndSettle();
        expect(
          find.descendant(
            of: find.byKey(const Key('audio_toolbar_zoom_badge')),
            matching: find.text('Zoom: 125%'),
          ),
          findsOneWidget,
        );

        await tester.tap(find.byKey(BottomDetailTrayKeys.audioZoomOutBtn));
        await tester.pump(const Duration(milliseconds: 350));
        await tester.pumpAndSettle();
        expect(
          find.descendant(
            of: find.byKey(const Key('audio_toolbar_zoom_badge')),
            matching: find.text('Zoom: 100%'),
          ),
          findsOneWidget,
        );

        final transientToggle = find.byKey(
          BottomDetailTrayKeys.audioTransientToggle,
        );
        expect(
          find.descendant(
            of: transientToggle,
            matching: find.text('Transients: ON'),
          ),
          findsOneWidget,
        );
        final onColor =
            tester
                .widget<Text>(
                  find.descendant(
                    of: transientToggle,
                    matching: find.text('Transients: ON'),
                  ),
                )
                .style
                ?.color;
        expect(onColor, equals(StudioThemeData.nordicObsidian.primaryText));
        await tester.tap(transientToggle);
        await tester.pump(const Duration(milliseconds: 350));
        await tester.pumpAndSettle();
        final offColor =
            tester
                .widget<Text>(
                  find.descendant(
                    of: transientToggle,
                    matching: find.text('Transients: OFF'),
                  ),
                )
                .style
                ?.color;
        expect(offColor, equals(StudioThemeData.nordicObsidian.mutedText));

        // Video tab bloom & strobe macro sliders
        trayKey.currentState?.setTab(BottomDetailTab.video);
        await tester.pumpAndSettle();

        final bloomFinder = find.byKey(BottomDetailTrayKeys.videoBloomSlider);
        expect(bloomFinder, findsOneWidget);
        final initialBloom = controller.videoStageState.bloom;

        // Drag bloom slider (scroll into view inside VideoStagePanel's SingleChildScrollView first)
        await tester.ensureVisible(bloomFinder);
        await tester.pumpAndSettle();
        await tester.drag(bloomFinder, const Offset(30.0, 0.0));
        await tester.pumpAndSettle();
        expect(controller.videoStageState.bloom, isNot(equals(initialBloom)));

        // Automation tab add/delete points & lane selection
        trayKey.currentState?.setTab(BottomDetailTab.automation);
        await tester.pumpAndSettle();

        expect(
          find.byKey(BottomDetailTrayKeys.automationCurveCanvas),
          findsOneWidget,
        );
        await tester.tap(
          find.byKey(BottomDetailTrayKeys.automationAddPointBtn),
        );
        await tester.pump(const Duration(milliseconds: 350));
        await tester.pumpAndSettle();

        await tester.tap(
          find.byKey(BottomDetailTrayKeys.automationDeletePointBtn),
        );
        await tester.pump(const Duration(milliseconds: 350));
        await tester.pumpAndSettle();

        expect(tester.takeException(), isNull);
      },
    );

    testWidgets(
      '6. Embedded mode unifies 5-tab header, never mounts LiveFxChainAndPunchInPanel, and mounts real AutomationLanesView',
      (WidgetTester tester) async {
        _configureViewport(tester, const Size(1280, 800));

        final controller = TonaStudioController(
          bridge: TonaRustBridge.open(),
          webAudioDriver: _TestWebAudioDriver(),
          initialIsPlaying: false,
        );
        addTearDown(controller.dispose);
        await controller.initialize(
          startTelemetryLoop: false,
          restoreFromDisk: false,
        );

        await tester.pumpWidget(
          MaterialApp(
            home: Scaffold(
              body: StudioThemeScope(
                theme: StudioThemeData.nordicObsidian,
                child: SizedBox(
                  height: 240.0,
                  child: BottomDetailTray(
                    controller: controller,
                    isShellEmbedded: true,
                  ),
                ),
              ),
            ),
          ),
        );
        await tester.pumpAndSettle();

        // Primary decluttered tabs (Devices, Piano Roll, Drum Step) + More menu are visible in shell-embedded mode
        expect(find.byKey(BottomDetailTrayKeys.tabDevices), findsOneWidget);
        expect(
          find.byKey(BottomDetailTrayKeys.patternSubModePianoRoll),
          findsOneWidget,
        );
        expect(
          find.byKey(BottomDetailTrayKeys.patternSubModeDrumMatrix),
          findsOneWidget,
        );
        expect(
          find.byKey(const Key('bottom_detail_more_menu')),
          findsOneWidget,
        );

        // Selecting Devices tab mounts HardwareDeviceRackStrip, never LiveFxChainAndPunchInPanel
        await tester.tap(find.byKey(BottomDetailTrayKeys.tabDevices));
        await tester.pump(const Duration(milliseconds: 350));
        await tester.pumpAndSettle();
        expect(
          find.byKey(const Key('hardware_device_cards_strip')),
          findsOneWidget,
        );
        expect(
          find.byKey(AppConstants.fxChainAndPunchInPanelKey),
          findsNothing,
        );

        // Selecting Automation tab via bottom detail More menu mounts real AutomationLanesView
        await tester.tap(find.byKey(const Key('bottom_detail_more_menu')));
        await tester.pumpAndSettle();
        await tester.tap(find.byKey(BottomDetailTrayKeys.tabAutomation));
        await tester.pump(const Duration(milliseconds: 350));
        await tester.pumpAndSettle();
        expect(
          find.byKey(const ValueKey<String>('automation_canvas_0')),
          findsOneWidget,
        );

        // M12.5: Adding or dragging an automation point dispatches a single postIntent update without conflicting commit_touch_automation_envelope double-writes
        final envelopeBefore =
            controller.studioEventLog
                .where(
                  (e) => e['event_kind'] == 'commit_touch_automation_envelope',
                )
                .length;
        final upsertBefore =
            controller.studioEventLog
                .where((e) => e['event_kind'] == 'upsert_automation_point')
                .length;

        await tester.tap(
          find.byKey(BottomDetailTrayKeys.automationAddPointBtn),
        );
        await tester.pump(const Duration(milliseconds: 350));
        await tester.pumpAndSettle();

        final envelopeAfter =
            controller.studioEventLog
                .where(
                  (e) => e['event_kind'] == 'commit_touch_automation_envelope',
                )
                .length;
        final upsertAfter =
            controller.studioEventLog
                .where((e) => e['event_kind'] == 'upsert_automation_point')
                .length;

        expect(
          (upsertAfter - upsertBefore) + (envelopeAfter - envelopeBefore),
          equals(1),
        );
      },
    );
  });
}
