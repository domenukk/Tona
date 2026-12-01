import 'dart:io';
import 'dart:ui' as ui;

import 'package:flutter/material.dart';
import 'package:flutter/rendering.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:tona/main.dart';
import 'package:tona/src/core/bridge/web_audio/web_audio_driver.dart';
import 'package:tona/src/features/arranger/sample_timeline_clip_view.dart'
    hide AutomationCurveShape;
import 'package:tona/src/features/midi/midi.dart';

import 'test_font_loader.dart';

final String? _kArtifactDir = Platform.environment['TONA_SCREENSHOT_DIR'];

class _RecordingWebAudioDriver extends WebAudioDriver {
  final Map<String, double> lastNodeParams = <String, double>{};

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
  void setNodeParameter(String nodeName, String paramName, double value) {
    lastNodeParams['$nodeName.$paramName'] = value;
  }
}

Future<void> _saveScreenshot(
  WidgetTester tester,
  Key repaintKey,
  String fileName,
) async {
  final dirPath = _kArtifactDir;
  if (dirPath == null || dirPath.isEmpty) return;
  final dir = Directory(dirPath);
  if (!dir.existsSync()) return;
  final outPath = '$dirPath/$fileName';
  await tester.runAsync(() async {
    final boundary = tester.renderObject<RenderRepaintBoundary>(
      find.byKey(repaintKey),
    );
    final image = await boundary.toImage(pixelRatio: 1.0);
    final byteData = await image.toByteData(format: ui.ImageByteFormat.png);
    await File(
      outPath,
    ).writeAsBytes(byteData!.buffer.asUint8List(), flush: true);
  });
}

void _assertTabularTextInside(
  WidgetTester tester,
  Finder containerFinder, {
  required String badgeLabel,
}) {
  expect(containerFinder, findsWidgets, reason: 'Missing $badgeLabel');
  final textFinder = find.descendant(
    of: containerFinder.first,
    matching: find.byType(Text),
  );
  expect(textFinder, findsWidgets, reason: 'Missing Text inside $badgeLabel');
  final textWidget = tester.widget<Text>(textFinder.first);
  final style = textWidget.style;
  expect(style, isNotNull, reason: '$badgeLabel TextStyle must not be null');
  expect(
    style!.fontFeatures?.contains(const FontFeature.tabularFigures()) ?? false,
    isTrue,
    reason: '$badgeLabel TextStyle must include FontFeature.tabularFigures()',
  );
  expect(
    style.height,
    equals(1.0),
    reason: '$badgeLabel TextStyle must have height: 1.0',
  );
}

void main() {
  setUpAll(() async {
    TestWidgetsFlutterBinding.ensureInitialized();
    await loadRealTestFonts();
  });

  testWidgets(
    'M14.302: InPlaceArrangementMixer, SessionClipMatrixView, LiveSceneClipLauncherGrid & SampleTimelineClipView tabular badges, 4-way reflection, and multi-surface screenshots',
    (WidgetTester tester) async {
      tester.view.physicalSize = const Size(1440, 900);
      tester.view.devicePixelRatio = 1.0;
      addTearDown(() {
        tester.view.resetPhysicalSize();
        tester.view.resetDevicePixelRatio();
      });

      final tempDir = Directory.systemTemp.createTempSync('tona_m14302_');
      addTearDown(() {
        if (tempDir.existsSync()) tempDir.deleteSync(recursive: true);
      });

      final audioDriver = _RecordingWebAudioDriver();
      final bridge = TonaRustBridge.open(storageDirPath: tempDir.path);
      final controller = TonaStudioController(
        bridge: bridge,
        webAudioDriver: audioDriver,
        initialIsPlaying: false,
      );
      addTearDown(controller.dispose);
      await controller.initialize(
        startTelemetryLoop: false,
        restoreFromDisk: false,
      );

      final learnMgr = controller.preferencesViewModel.midiLearnManager;
      for (final (int cc, String id, String label)
          in const <(int, String, String)>[
            (119, 'sub.clip_triplet_grid', 'Clip Triplet Grid'),
            (120, 'sub.clip_takes_visible', 'Clip Takes Visible'),
            (121, 'sub.clip_automation_visible', 'Clip Automation Visible'),
            (122, 'sub.clip_macro_rack_visible', 'Clip Macro Rack Visible'),
          ]) {
        learnMgr.bindManually(
          channel: 0,
          cc: cc,
          target: MidiLearnTarget(
            id: id,
            label: label,
            category: 'Studio',
            minValue: 0.0,
            maxValue: 1.0,
            defaultValue: 0.0,
            currentValueGetter: () => 0.0,
            onValueChanged: (_) {},
          ),
        );
      }

      const repaintKey = Key('m14302_repaint_boundary');
      await tester.pumpWidget(
        RepaintBoundary(
          key: repaintKey,
          child: TonaLiveStudioApp(
            controller: controller,
            initialShowCodeEditor: false,
          ),
        ),
      );
      await tester.pumpAndSettle();
      expect(tester.takeException(), isNull);

      // 1. Switch to Mix Console & capture screenshot 01
      controller.setViewMode(StudioViewMode.mix);
      await tester.pumpAndSettle();
      await _saveScreenshot(
        tester,
        repaintKey,
        'iter232_01_arrange_in_place_mixer.png',
      );

      // 2. Switch to Live Scene & Clip Launcher & verify M14.302 badges + capture screenshot 02
      controller.setViewMode(StudioViewMode.live);
      await tester.pumpAndSettle();

      for (final Key k in const <Key>[
        Key('live_launcher_header_title_badge'),
        Key('live_launcher_quantize_label_badge'),
        Key('live_launcher_scene_title_badge'),
        Key('live_launcher_right_title_badge'),
      ]) {
        _assertTabularTextInside(
          tester,
          find.byKey(k),
          badgeLabel: k.toString(),
        );
      }
      await _saveScreenshot(
        tester,
        repaintKey,
        'iter232_02_live_scene_clip_launcher.png',
      );

      // 3. Open Code Editor + Inspector History for multi-peer / per-lane sync screenshot 04
      controller.setViewMode(StudioViewMode.arrange);
      controller.setCodeDrawerVisible(true);
      controller.dockingEngine.openRightDock(RightDockTab.history);
      controller.createJjKeyframeSnapshot('m14302-snap');
      await tester.pumpAndSettle();
      await _saveScreenshot(
        tester,
        repaintKey,
        'iter232_04_code_and_collab_sync.png',
      );

      // 4. Mount InPlaceArrangementMixer (vertical + horizontal), SessionClipMatrixView & SampleTimelineClipView & capture screenshot 03
      final demoClip = TimelineAudioClipData(
        clipId: 'clip_m14302',
        trackId: 'sub',
        name: 'Amen Break',
        color: const Color(0xFF00E5FF),
        startBeat: 0.0,
        lengthBeats: 8.0,
        sampleOffsetFrames: 0,
        sampleLengthFrames: 176400,
        gainDb: -1.5,
        pitchSemitones: 0.0,
        isStereo: true,
        isReversed: false,
        isMuted: false,
        warpMode: ClipWarpMode.complexPro,
        warpMarkers: const <TimelineWarpMarker>[],
        leftChannelPeaks: List<double>.filled(32, 0.8),
        rightChannelPeaks: List<double>.filled(32, 0.75),
      );

      const matrixRepaintKey = Key('m14302_matrix_repaint_boundary');
      await tester.pumpWidget(
        RepaintBoundary(
          key: matrixRepaintKey,
          child: MaterialApp(
            debugShowCheckedModeBanner: false,
            theme: ThemeData.dark(),
            home: Scaffold(
              backgroundColor: const Color(0xFF0B0E14),
              body: SingleChildScrollView(
                child: Column(
                  children: <Widget>[
                    SizedBox(
                      width: 1400,
                      height: 220,
                      child: Row(
                        children: <Widget>[
                          SizedBox(
                            width: 360,
                            height: 220,
                            child: InPlaceArrangementMixer(
                              tracks: controller.arrangementTrackStrips,
                              isVisible: true,
                              matchTimelineRulerSubheaders: true,
                              onVolumeChanged: controller.updateTrackVolumeLive,
                              onPanChanged: controller.updateTrackPan,
                              onToggleMute: controller.toggleTrackMute,
                              onToggleSolo: controller.toggleTrackSolo,
                              onToggleArm: controller.toggleTrackArm,
                            ),
                          ),
                          Expanded(
                            child: InPlaceArrangementMixer(
                              tracks: controller.arrangementTrackStrips,
                              isVisible: true,
                              horizontalDockMode: true,
                              onVolumeChanged: controller.updateTrackVolumeLive,
                              onPanChanged: controller.updateTrackPan,
                              onToggleMute: controller.toggleTrackMute,
                              onToggleSolo: controller.toggleTrackSolo,
                              onToggleArm: controller.toggleTrackArm,
                            ),
                          ),
                        ],
                      ),
                    ),
                    SizedBox(
                      width: 1400,
                      height: 320,
                      child: SessionClipMatrixView(controller: controller),
                    ),
                    SizedBox(
                      width: 1400,
                      height: 200,
                      child: Stack(
                        children: <Widget>[
                          SampleTimelineClipView(
                            clip: demoClip,
                            controller: controller,
                            pixelsPerBeat: 110.0,
                            height: 90.0,
                            isSelected: true,
                            isRazorToolActive: false,
                            initialShowTakeLanes: false,
                            initialShowAutomationLane: false,
                            initialShowMacroRack: true,
                            onClipMoved: (_) {},
                            onClipTrimmed: (_, _) {},
                            onClipSplit: (_) {},
                            onWarpMarkerMoved: (_, _) {},
                            onSelectClip: () {},
                          ),
                        ],
                      ),
                    ),
                  ],
                ),
              ),
            ),
          ),
        ),
      );
      await tester.pumpAndSettle();

      final firstTrackId = controller.arrangementTrackStrips.first.trackId;
      for (final Key k in <Key>[
        const Key('in_place_mixer_header_badge'),
        const Key('in_place_subheader_track_badge'),
        const Key('in_place_subheader_gain_badge'),
        const Key('in_place_subheader_sync_badge'),
        const Key('in_place_master_title_badge'),
        const Key('in_place_master_output_bus_badge'),
        const Key('session_matrix_title_badge'),
        const Key('session_quantize_label_badge'),
        const Key('session_follow_label_badge'),
        const Key('session_follow_action_next'),
        const Key('session_scenes_col_header'),
        Key('session_track_col_title_badge_$firstTrackId'),
        const Key('session_scene_name_badge_0'),
        const Key('session_scene_morph_0'),
        const Key('sample_timeline_clip_name_badge_clip_m14302'),
      ]) {
        _assertTabularTextInside(
          tester,
          find.byKey(k),
          badgeLabel: k.toString(),
        );
      }

      audioDriver.lastNodeParams.clear();
      await tester.tap(find.byKey(const Key('timeline_triplet_grid_toggle')));
      await tester.pumpAndSettle();
      expect(
        audioDriver.lastNodeParams.containsKey('sub.clip_triplet_grid'),
        isFalse,
        reason: 'UI triplet grid toggle must not emit fake DSP node params',
      );
      expect(
        find.byKey(const Key('timeline_triplet_grid_toggle')),
        findsOneWidget,
      );

      await _saveScreenshot(
        tester,
        matrixRepaintKey,
        'iter232_03_session_matrix_and_sample_clip.png',
      );
    },
  );
}
