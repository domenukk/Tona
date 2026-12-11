import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:tona/main.dart';
import 'package:tona/src/core/bridge/web_audio/web_audio_driver.dart';
import 'package:tona/src/features/arranger/sample_timeline_clip_view.dart';
import 'package:tona/src/features/sync/live_sync_transport_panel.dart';

import 'test_font_loader.dart';
import 'test_starter_fixtures.dart';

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
}

void _configureTestViewport(WidgetTester tester, Size size) {
  tester.view.physicalSize = size;
  tester.view.devicePixelRatio = 1.0;
  addTearDown(() {
    tester.view.resetPhysicalSize();
    tester.view.resetDevicePixelRatio();
  });
}

TimelineAudioClipData _buildTestClip() {
  return TimelineAudioClipData(
    clipId: 'clip_vox',
    trackId: 'vox',
    name: 'Vocal Hook',
    color: const Color(0xFF00E5FF),
    startBeat: 0.0,
    lengthBeats: 4.0,
    sampleOffsetFrames: 0,
    sampleLengthFrames: 176400,
    gainDb: 0.0,
    pitchSemitones: 0.0,
    isStereo: true,
    isReversed: false,
    isMuted: false,
    warpMode: ClipWarpMode.complexPro,
    warpMarkers: const <TimelineWarpMarker>[
      TimelineWarpMarker(id: 'm1', sampleFrame: 0, timelineBeat: 0.0),
      TimelineWarpMarker(
        id: 'm2',
        sampleFrame: 44100,
        timelineBeat: 2.0,
        isFixedPin: false,
      ),
    ],
    leftChannelPeaks: List<double>.generate(
      64,
      (int i) => 0.25 + 0.65 * ((i % 7) / 6.0),
    ),
    rightChannelPeaks: List<double>.generate(
      64,
      (int i) => 0.20 + 0.60 * (((i + 3) % 7) / 6.0),
    ),
  );
}

void main() {
  setUpAll(() async {
    TestWidgetsFlutterBinding.ensureInitialized();
    await loadRealTestFonts();
  });

  group('Collaborative DAW Tracks AE.2, AH.1, AH.2, AK.1, AK.2, AL.2 Verification', () {
    testWidgets(
      'test_flutter_ae2_free_cue_solo_transport_panel_and_cue_bus_routing',
      (WidgetTester tester) async {
        _configureTestViewport(tester, const Size(1400, 900));

        final controller = TonaStudioController(
          bridge: TonaRustBridge.open(),
          webAudioDriver: _SilentWebAudioDriver(),
        );
        addTearDown(controller.dispose);
        await controller.initialize(startTelemetryLoop: false);

        await tester.pumpWidget(
          MaterialApp(
            home: Scaffold(
              body: ListenableBuilder(
                listenable: controller,
                builder:
                    (BuildContext context, _) =>
                        LiveSyncTransportPanel(controller: controller),
              ),
            ),
          ),
        );
        await tester.pumpAndSettle();

        // 1. Lock shared master lockstep beat at 8.0 in GlobalLockstep
        expect(
          controller.syncParticipationMode,
          equals(SyncParticipationMode.globalLockstep),
        );
        expect(controller.cueBusEnabled, isFalse);
        expect(controller.cueOutputBusLabel, equals('Outputs 1/2'));
        controller.seekToBeat(8.0);
        await tester.pumpAndSettle();
        expect(controller.masterLockstepBeat, closeTo(8.0, 1e-4));

        // 2. Switch to QuantizedBarSync and verify Outputs 1/2
        await tester.tap(
          find.byKey(const Key('sync_mode_pill_quantizedBarSync')),
        );
        await tester.pumpAndSettle();
        expect(
          controller.syncParticipationMode,
          equals(SyncParticipationMode.quantizedBarSync),
        );
        expect(controller.cueOutputBusLabel, equals('Outputs 1/2'));

        // 3. Switch to FreeCueSolo (Cue Solo 🎧) and verify private Cue Monitor Bus (Outputs 3/4)
        await tester.tap(find.byKey(const Key('sync_mode_pill_freeCueSolo')));
        await tester.pumpAndSettle();
        expect(
          controller.syncParticipationMode,
          equals(SyncParticipationMode.freeCueSolo),
        );
        expect(controller.cueBusEnabled, isTrue);
        expect(controller.cueOutputBusLabel, equals('Outputs 3/4'));
        expect(find.textContaining('Outputs 3/4'), findsOneWidget);

        // 4. Seek locally in FreeCueSolo and verify masterLockstepBeat stays strictly at 8.0
        controller.seekCueSolo(24.0);
        await tester.pumpAndSettle();
        expect(controller.cueSoloBeat, closeTo(24.0, 1e-4));
        expect(controller.masterLockstepBeat, closeTo(8.0, 1e-4));

        controller.seekToBeat(32.0);
        await tester.pumpAndSettle();
        expect(controller.cueSoloBeat, closeTo(32.0, 1e-4));
        expect(controller.masterLockstepBeat, closeTo(8.0, 1e-4));

        await tester.tap(find.byKey(const Key('sync_cue_seek_bar5_btn')));
        await tester.pumpAndSettle();
        expect(controller.cueSoloBeat, closeTo(16.0, 1e-4));
        expect(controller.masterLockstepBeat, closeTo(8.0, 1e-4));
      },
    );

    testWidgets('test_flutter_ah1_rgb_mipmap_waveform_and_multitake_comp_lanes', (
      WidgetTester tester,
    ) async {
      _configureTestViewport(tester, const Size(1400, 900));

      final controller = TonaStudioController(
        bridge: TonaRustBridge.open(),
        webAudioDriver: _SilentWebAudioDriver(),
      );
      addTearDown(controller.dispose);
      await controller.initialize(startTelemetryLoop: false);

      final clip = _buildTestClip();

      // 1. Verify 4-level RGB spectral mipmap pyramid decimation (1:1, 1:16, 1:256, 1:4096)
      expect(
        WaveformMipmapLevel.forPixelsPerBeat(1024.0),
        equals(WaveformMipmapLevel.level0Raw1To1),
      );
      expect(
        WaveformMipmapLevel.forPixelsPerBeat(256.0),
        equals(WaveformMipmapLevel.level1Transient1To16),
      );
      expect(
        WaveformMipmapLevel.forPixelsPerBeat(64.0),
        equals(WaveformMipmapLevel.level2Arrangement1To256),
      );
      expect(
        WaveformMipmapLevel.forPixelsPerBeat(8.0),
        equals(WaveformMipmapLevel.level3Overview1To4096),
      );
      final pyramid = clip.resolvedPyramid;
      expect(
        pyramid.leftForLevel(WaveformMipmapLevel.level0Raw1To1).length,
        greaterThan(
          pyramid
              .leftForLevel(WaveformMipmapLevel.level3Overview1To4096)
              .length,
        ),
      );

      // Verify 4 ms equal-power crossfade energy conservation (w_out^2 + w_in^2 == 1.0)
      final xfade = SampleTimelineClipView.computeEqualPowerCrossfadeWeights(
        0.37,
      );
      expect(
        xfade.weightOut * xfade.weightOut + xfade.weightIn * xfade.weightIn,
        closeTo(1.0, 1e-6),
      );

      ActiveCompSegment? promotedSeg;
      await tester.pumpWidget(
        MaterialApp(
          home: Scaffold(
            body: Stack(
              children: <Widget>[
                SampleTimelineClipView(
                  clip: clip,
                  pixelsPerBeat: 100.0,
                  height: 90.0,
                  isSelected: true,
                  isRazorToolActive: false,
                  controller: controller,
                  initialShowTakeLanes: true,
                  onClipMoved: (_) {},
                  onClipTrimmed: (_, _) {},
                  onClipSplit: (_) {},
                  onWarpMarkerMoved: (_, _) {},
                  onSelectClip: () {},
                  onTakeCompPromoted:
                      (ActiveCompSegment seg) => promotedSeg = seg,
                ),
              ],
            ),
          ),
        ),
      );
      await tester.pumpAndSettle();

      expect(find.text('Take 1'), findsOneWidget);
      expect(find.text('Take 2'), findsOneWidget);
      expect(find.text('Take 3'), findsOneWidget);

      // 2. Promote Take 2 into active comp and verify 4 ms crossfade
      await tester.tap(find.byKey(const Key('comp_take_promote_take_2')));
      await tester.pumpAndSettle();
      expect(promotedSeg, isNotNull);
      expect(promotedSeg!.takeId, equals('take_2'));
      expect(promotedSeg!.crossfadeMs, closeTo(4.0, 1e-6));
    });

    testWidgets('test_flutter_ah2_clip_razor_split_slip_fade_and_adaptive_grid', (
      WidgetTester tester,
    ) async {
      _configureTestViewport(tester, const Size(1400, 900));

      final controller = TonaStudioController(
        bridge: TonaRustBridge.open(),
        webAudioDriver: _SilentWebAudioDriver(),
      );
      addTearDown(controller.dispose);
      await controller.initialize(startTelemetryLoop: false);

      // 1. Verify Adaptive Grid keeps pixelSpacing strictly in [16.0, 96.0] across zoom levels
      for (final ppb in const <double>[
        4.0,
        16.0,
        64.0,
        256.0,
        1024.0,
        2048.0,
      ]) {
        final binaryGrid = SampleTimelineClipView.computeAdaptiveGridSpacing(
          pixelsPerBeat: ppb,
        );
        expect(binaryGrid.pixelSpacing, inInclusiveRange(16.0, 96.0));
        final tripletGrid = SampleTimelineClipView.computeAdaptiveGridSpacing(
          pixelsPerBeat: ppb,
          tripletMode: true,
        );
        expect(tripletGrid.pixelSpacing, inInclusiveRange(16.0, 96.0));
        expect(tripletGrid.isTriplet, isTrue);
      }

      // 2. Verify 8 px magnetic snap and Alt bypass
      final snapped = SampleTimelineClipView.snapBeatToGrid(
        rawBeat: 1.96,
        pixelsPerBeat: 100.0,
        gridStepBeats: 1.0,
      );
      expect(snapped.didSnap, isTrue);
      expect(snapped.snappedBeat, closeTo(2.0, 1e-6));

      final bypassed = SampleTimelineClipView.snapBeatToGrid(
        rawBeat: 1.96,
        pixelsPerBeat: 100.0,
        gridStepBeats: 1.0,
        altBypassSnap: true,
      );
      expect(bypassed.didSnap, isFalse);
      expect(bypassed.snappedBeat, closeTo(1.96, 1e-6));

      // 3. Verify Slip Edit and Shuffle Swap helpers
      final clip = _buildTestClip();
      final slipped = SampleTimelineClipView.slipClipOffset(clip, 22050);
      expect(slipped.startBeat, equals(clip.startBeat));
      expect(slipped.lengthBeats, equals(clip.lengthBeats));
      expect(slipped.sampleOffsetFrames, equals(22050));

      final (leftSplit, rightSplit) = SampleTimelineClipView.splitClipAtBeat(
        clip,
        2.0,
      );
      final (shuffledA, shuffledB) = SampleTimelineClipView.shuffleSwapClips(
        leftSplit,
        rightSplit,
      );
      expect(shuffledA.clipId, equals('clip_vox_R'));
      expect(shuffledA.startBeat, closeTo(0.0, 1e-6));
      expect(shuffledB.startBeat, closeTo(2.0, 1e-6));

      // 4. Mount SampleTimelineClipView and exercise Razor Split, Fade handles, Gain slider & Triplet toggle
      double? splitBeatObserved;
      await tester.pumpWidget(
        MaterialApp(
          home: Scaffold(
            body: Stack(
              children: <Widget>[
                SampleTimelineClipView(
                  clip: clip,
                  pixelsPerBeat: 100.0,
                  height: 90.0,
                  isSelected: true,
                  isRazorToolActive: true,
                  controller: controller,
                  onClipMoved: (_) {},
                  onClipTrimmed: (_, _) {},
                  onClipSplit: (double b) => splitBeatObserved = b,
                  onWarpMarkerMoved: (_, _) {},
                  onSelectClip: () {},
                ),
              ],
            ),
          ),
        ),
      );
      await tester.pumpAndSettle();

      await tester.tap(find.byKey(const Key('timeline_triplet_grid_toggle')));
      await tester.pumpAndSettle();

      await tester.drag(
        find.byKey(const Key('clip_fade_in_handle_clip_vox')),
        const Offset(25.0, 0.0),
      );
      await tester.pumpAndSettle();

      await tester.drag(
        find.byKey(const Key('clip_gain_slider_clip_vox')),
        const Offset(0.0, -12.0),
      );
      await tester.pumpAndSettle();

      await tester.tap(find.byType(SampleTimelineClipView));
      await tester.pumpAndSettle();
      expect(splitBeatObserved, closeTo(2.0, 1e-4));
    });

    testWidgets(
      'test_flutter_al2_bezier_automation_lanes_touch_release_and_macro_rack_modes',
      (WidgetTester tester) async {
        _configureTestViewport(tester, const Size(1400, 900));

        final controller = TonaStudioController(
          bridge: TonaRustBridge.open(),
          webAudioDriver: _SilentWebAudioDriver(),
        );
        addTearDown(controller.dispose);
        await controller.initialize(
          startTelemetryLoop: false,
          restoreFromDisk: false,
        );
        controller.loadScript('''
bpm: 128
root: C3
scale: #minor

vox = PolySynth(waveform: #saw, cutoff: 420hz, res: 0.35)

#intro 4bars {
    vox [C4 _ E4 G4]
}

song {
    #intro
}
''', quantized: false);

        await tester.pumpWidget(
          MaterialApp(
            home: Scaffold(
              body: Stack(
                children: <Widget>[
                  SampleTimelineClipView(
                    clip: _buildTestClip(),
                    pixelsPerBeat: 120.0,
                    height: 90.0,
                    isSelected: true,
                    isRazorToolActive: false,
                    controller: controller,
                    initialShowAutomationLane: true,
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
          ),
        );
        await tester.pumpAndSettle();

        // 1. Verify AutomationRecordMode pills and 100 ms Touch release ramp back to baseline
        expect(find.byKey(const Key('automation_mode_touch')), findsOneWidget);
        expect(find.byKey(const Key('automation_mode_latch')), findsOneWidget);
        expect(find.byKey(const Key('automation_mode_write')), findsOneWidget);
        expect(find.byKey(const Key('automation_mode_read')), findsOneWidget);

        await tester.tap(find.byKey(const Key('automation_touch_release_btn')));
        await tester.pumpAndSettle();
        expect(controller.sourceCode, contains('vox.cutoff'));
        expect(controller.sourceCode, contains('1: 420hz'));
        expect(controller.sourceCode, contains('1.3: 2.4khz'));
        expect(controller.lens.diagnostics, isEmpty);

        // 2. Verify 16-Macro Parallel Rack modes and inverted macro target indicator
        expect(
          find.byKey(const Key('macro_target_inverted_badge_reverb.mix')),
          findsOneWidget,
        );
        for (final mode in MacroRackRoutingMode.values) {
          final modePill = find.byKey(Key('macro_rack_mode_${mode.wireValue}'));
          await tester.ensureVisible(modePill);
          await tester.tap(modePill);
          await tester.pumpAndSettle();
          expect(controller.activeMacroRackMode, equals(mode));
          expect(
            controller.studioEventLog.any(
              (Map<String, dynamic> e) =>
                  e['event_kind'] == 'set_track_macro_rack_mode' &&
                  e['mode'] == mode.wireValue,
            ),
            isTrue,
          );
        }
      },
    );

    testWidgets(
      'test_flutter_ak1_visualizer_16_presets_ast_sync_and_subsystem_pruning',
      (WidgetTester tester) async {
        _configureTestViewport(tester, const Size(1400, 900));

        final controller = TonaStudioController(
          bridge: TonaRustBridge.open(),
          webAudioDriver: _SilentWebAudioDriver(),
        );
        addTearDown(controller.dispose);
        await controller.initialize(
          startTelemetryLoop: false,
          restoreFromDisk: false,
        );

        await tester.pumpWidget(
          MaterialApp(
            home: Scaffold(
              body: ListenableBuilder(
                listenable: controller,
                builder:
                    (BuildContext context, _) =>
                        TonaVideoStageDeckPanel(controller: controller),
              ),
            ),
          ),
        );
        await tester.pumpAndSettle();

        // 1. Verify all 16 GPU scene presets exist and select #event_horizon + #polar_ring + #lissajous_xy
        expect(TonaVideoScenePreset.values, hasLength(16));
        expect(controller.videoSubsystemEnabled, isTrue);

        await tester.tap(
          find.byKey(const Key('video_preset_pill_event_horizon')),
        );
        await tester.pumpAndSettle();
        expect(
          controller.videoStageState.scene,
          equals(TonaVideoScenePreset.eventHorizon),
        );
        expect(controller.sourceCode, contains('scene: #event_horizon'));

        await tester.tap(
          find.byKey(const Key('video_spectrum_mode_polar_ring')),
        );
        await tester.pumpAndSettle();
        await tester.tap(
          find.byKey(const Key('video_scope_mode_lissajous_xy')),
        );
        await tester.pumpAndSettle();
        await tester.tap(find.byKey(const Key('video_color_theme_solar_gold')));
        await tester.pumpAndSettle();
        await tester.tap(find.byKey(const Key('video_mirror_mode_quad')));
        await tester.pumpAndSettle();

        expect(controller.sourceCode, contains('spectrum_mode: #polar_ring'));
        expect(controller.sourceCode, contains('scope_mode: #lissajous_xy'));
        expect(controller.sourceCode, contains('color_theme: #solar_gold'));
        expect(controller.sourceCode, contains('mirror_mode: #quad'));

        // 2. Collapse the Visualizer Deck and verify RenderSubsystemMask auto-pruning
        await tester.tap(
          find.byKey(const Key('visualizer_deck_collapse_toggle')),
        );
        await tester.pumpAndSettle();
        expect(controller.visualizerDeckExpanded, isFalse);
        expect(controller.videoSubsystemEnabled, isFalse);
      },
    );

    testWidgets(
      'test_flutter_ak2_multichannel_output_selector_and_xy_spring_morph_pad',
      (WidgetTester tester) async {
        _configureTestViewport(tester, const Size(1400, 900));

        final controller = TonaStudioController(
          bridge: TonaRustBridge.open(),
          webAudioDriver: _SilentWebAudioDriver(),
          initialScript: kCompactSixTrackGrooveScript,
        );
        addTearDown(controller.dispose);
        await controller.initialize(
          startTelemetryLoop: false,
          restoreFromDisk: false,
        );
        controller.toggleInPlaceMixer();

        await tester.pumpWidget(
          MaterialApp(
            home: Scaffold(
              body: ListenableBuilder(
                listenable: controller,
                builder:
                    (BuildContext context, _) => Row(
                      children: <Widget>[
                        InPlaceArrangementMixer(
                          tracks: controller.arrangementTrackStrips,
                          isVisible: controller.inPlaceMixerVisible,
                          onVolumeChanged: controller.updateTrackVolume,
                          onPanChanged: controller.updateTrackPan,
                          onToggleMute: controller.toggleTrackMute,
                          onToggleSolo: controller.toggleTrackSolo,
                          onToggleArm: controller.toggleTrackArm,
                          onOutputBusChanged: controller.updateTrackOutputBus,
                        ),
                        Expanded(
                          child: LiveFxChainAndPunchInPanel(
                            controller: controller,
                          ),
                        ),
                      ],
                    ),
              ),
            ),
          ),
        );
        await tester.pumpAndSettle();

        // 1. Cycle per-track Hardware Output Bus selector on 'sub' across all 5 buses
        final busSelector = find.byKey(const Key('in_place_output_bus_sub'));
        expect(busSelector, findsOneWidget);
        for (final expectedNext in const <HardwareOutputBus>[
          HardwareOutputBus.cue3_4,
          HardwareOutputBus.stem5_6,
          HardwareOutputBus.surround5_1,
          HardwareOutputBus.cvOut1,
          HardwareOutputBus.master1_2,
        ]) {
          await tester.tap(busSelector);
          await tester.pumpAndSettle();
          final subStrip = controller.arrangementTrackStrips.firstWhere(
            (ArrangementTrackStrip s) => s.trackId == 'sub',
          );
          expect(subStrip.outputBus, equals(expectedNext));
        }

        // 2. Arm Record on 2D XY Spring-to-Center Morph Pad, drag away from center, and release
        await tester.tap(find.byKey(const Key('xy_morph_record_arm_toggle')));
        await tester.pumpAndSettle();
        expect(controller.xyMorphRecordArmed, isTrue);

        final xyPad = find.byKey(const Key('xy_spring_morph_pad'));
        expect(xyPad, findsOneWidget);
        await tester.drag(xyPad, const Offset(35.0, -25.0));
        await tester.pumpAndSettle();

        // Verify spring-to-center return to (0.5, 0.5) and baked gesture in .tona
        expect(controller.xyMorphPadPosition.dx, closeTo(0.5, 1e-4));
        expect(controller.xyMorphPadPosition.dy, closeTo(0.5, 1e-4));
        expect(controller.sourceCode, contains('.morph_xy('));
        expect(controller.sourceCode, contains('return: 100ms'));
      },
    );

    testWidgets(
      'test_flutter_ar1_to_ar6_end_to_end_wiring_sequencer_mix_clips_statement_dedup_and_coproducer',
      (WidgetTester tester) async {
        _configureTestViewport(tester, const Size(1400, 900));

        final driver = _SilentWebAudioDriver();
        final sequencer = WebAudioStepSequencer();

        // 1. Verify WebAudioStepSequencer track mix, solo exclusivity, and arrangement clip windows (AR.2 & AR.6)
        sequencer.updateTrackMixStates(<String, SequencerTrackMixState>{
          'drums': const SequencerTrackMixState(
            volumeDb: -6.0,
            pan: -0.5,
            isMuted: false,
            isSoloed: false,
            clipWindows: <SequencerClipWindow>[
              SequencerClipWindow(
                startBeat: 0.0,
                endBeat: 4.0,
                gainDb: 0.0,
                isMuted: false,
              ),
              SequencerClipWindow(
                startBeat: 4.0,
                endBeat: 8.0,
                gainDb: -6.0,
                isMuted: true,
              ),
            ],
          ),
          'sub': const SequencerTrackMixState(
            volumeDb: 0.0,
            pan: 0.25,
            isMuted: false,
            isSoloed: true,
          ),
        });

        // Because 'sub' is soloed, non-soloed 'drums' is silenced
        final (drumsGainWhileSolo, _, drumsMutedWhileSolo) = sequencer
            .resolveInstrumentMix('drums', atBeat: 1.0);
        expect(drumsGainWhileSolo, equals(0.0));
        expect(drumsMutedWhileSolo, isTrue);
        final (subSoloGain, subSoloPan, subSoloMuted) = sequencer
            .resolveInstrumentMix('sub', atBeat: 1.0);
        expect(subSoloGain, closeTo(1.0, 1e-3));
        expect(subSoloPan, closeTo(0.25, 1e-4));
        expect(subSoloMuted, isFalse);

        // Un-solo 'sub' and verify 'drums' clip window at beat 1.0 (unmuted, -6dB) vs beat 5.0 (muted clip)
        sequencer.updateTrackMixStates(<String, SequencerTrackMixState>{
          'drums': sequencer.trackMixStates['drums']!,
          'sub': const SequencerTrackMixState(
            volumeDb: 0.0,
            pan: 0.25,
            isMuted: false,
            isSoloed: false,
          ),
        });
        final (drumsUnmutedGain, drumsUnmutedPan, drumsUnmutedFlag) = sequencer
            .resolveInstrumentMix('drums', atBeat: 1.0);
        expect(drumsUnmutedGain, closeTo(0.501187, 1e-3));
        expect(drumsUnmutedPan, closeTo(-0.5, 1e-4));
        expect(drumsUnmutedFlag, isFalse);

        final (drumsMutedClipGain, _, drumsMutedClipFlag) = sequencer
            .resolveInstrumentMix('drums', atBeat: 5.0);
        expect(drumsMutedClipGain, equals(0.0));
        expect(drumsMutedClipFlag, isTrue);

        // 2. Verify TonaStudioController in-place statement replacement (AR.4), clip mute/gain (AR.6), and module bypass (AR.5)
        final controller = TonaStudioController(
          bridge: TonaRustBridge.open(),
          webAudioDriver: driver,
          initialScript: kCompactSixTrackGrooveScript,
        );
        addTearDown(controller.dispose);
        await controller.initialize(
          startTelemetryLoop: false,
          restoreFromDisk: false,
        );

        // Consecutive parameter updates must update in-place without appending duplicate .set(drive: ...) lines
        controller.selectInstrument('sub');
        controller.updateActiveDeviceDrive(0.35);
        controller.updateActiveDeviceDrive(0.55);
        controller.updateActiveDeviceDrive(0.75);
        expect(controller.activeDeviceDrive, closeTo(0.75, 1e-4));
        final duplicateDriveMatches =
            '.set(drive:'.allMatches(controller.sourceCode).length;
        expect(duplicateDriveMatches, lessThanOrEqualTo(1));

        controller.updateActiveTrackFilterCutoffHz(520.0);
        controller.updateActiveTrackFilterCutoffHz(980.0);
        expect(controller.sourceCode, contains('980hz'));

        // Toggle arrangement clip mute -> unmute & gain -> reset to 0.0 dB unity gain
        final subClips = controller.clipsForTrack('sub');
        expect(subClips, isNotEmpty);
        final firstClipId = subClips.first.clipId;
        controller.toggleArrangementClipMute(firstClipId);
        expect(
          controller
              .clipsForTrack('sub')
              .firstWhere((ArrangementClipBlock c) => c.clipId == firstClipId)
              .isMuted,
          isTrue,
        );
        controller.toggleArrangementClipMute(firstClipId);
        expect(
          controller
              .clipsForTrack('sub')
              .firstWhere((ArrangementClipBlock c) => c.clipId == firstClipId)
              .isMuted,
          isFalse,
        );
        controller.updateArrangementClipGainDb(firstClipId, -4.5);
        expect(
          controller.arranger.findClipBlock(firstClipId)!.gainDb,
          closeTo(-4.5, 1e-4),
        );
        // Resetting back to 0.0 dB (unity gain) must synchronize 0.0 dB from Rust
        // rather than retaining the previous -4.5 dB local value.
        controller.updateArrangementClipGainDb(firstClipId, 0.0);
        expect(
          controller.arranger.findClipBlock(firstClipId)!.gainDb,
          closeTo(0.0, 1e-4),
        );

        // Toggle hardware module bypass
        expect(controller.isModuleBypassed('sub'), isFalse);
        controller.toggleModuleBypass('sub');
        expect(controller.isModuleBypassed('sub'), isTrue);
        controller.toggleModuleBypass('sub');
        expect(controller.isModuleBypassed('sub'), isFalse);

        // Conflict resolution
        controller.resolveConflictKeepA(
          trackId: 'lead',
          takeACode: 'lead.set(cutoff: 420hz)',
        );
        expect(controller.sourceCode, contains('420hz'));
        controller.resolveConflictKeepB(
          trackId: 'lead',
          takeBCode: 'lead.set(cutoff: 1680hz)',
        );
        expect(controller.sourceCode, contains('1680hz'));
      },
    );
  });
}
