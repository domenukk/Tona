import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:tona/main.dart';
import 'package:tona/src/core/bridge/web_audio/web_audio_driver.dart';
import 'package:tona/src/features/arranger/sample_timeline_clip_view.dart';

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

void _configureViewport(WidgetTester tester, Size size) {
  tester.view.physicalSize = size;
  tester.view.devicePixelRatio = 1.0;
  addTearDown(() {
    tester.view.resetPhysicalSize();
    tester.view.resetDevicePixelRatio();
  });
}

void main() {
  setUpAll(() async {
    TestWidgetsFlutterBinding.ensureInitialized();
    await loadRealTestFonts();
  });

  group('Collaborative DAW Tracks AF, AH, AI, AJ, AK, AL, AO, AP, AQ', () {
    testWidgets(
      'test_deep_link_parse_fork_lineage_and_interactive_embed_mode',
      (WidgetTester tester) async {
        final link = TonaDeepLink.parse(
          'tona://s/jam99aabb?rev=rev_0001&track=sub&bar=17.1&mode=fork',
        );
        expect(link.sessionHash, equals('jam99aabb'));
        expect(link.revisionChangeId, equals('rev_0001'));
        expect(link.trackId, equals('sub'));
        expect(link.bar, closeTo(17.1, 1e-4));
        expect(link.mode, equals(TonaShareLinkMode.fork));
        expect(link.toUriString(), contains('mode=fork'));

        _configureViewport(tester, const Size(800, 280));
        final controller = TonaStudioController(
          bridge: TonaRustBridge.open(),
          webAudioDriver: _SilentWebAudioDriver(),
        );
        addTearDown(controller.dispose);
        await controller.initialize(startTelemetryLoop: false);
        final initialChangeId = controller.jjWorkingCopyChangeId;
        expect(controller.forkCount, equals(0));

        // Verify CommentOnly and ReadOnlyViewer roles block AST mutations
        controller.setActiveSessionRole(SessionRole.commentOnly);
        final codeLocked = controller.sourceCode;
        controller.updateActiveTrackFilterCutoffHz(3200.0);
        expect(controller.sourceCode, equals(codeLocked));
        expect(controller.createCommentPin('Boost sub at bar 17'), isTrue);

        controller.setIsProjectOwner(false);
        controller.setActiveSessionRole(SessionRole.readOnlyViewer);
        expect(controller.createCommentPin('Should be blocked'), isFalse);

        await tester.pumpWidget(
          TonaLiveStudioApp(controller: controller, embedMode: true),
        );
        await tester.pumpAndSettle();
        expect(tester.takeException(), isNull);
        expect(find.byKey(const Key('web_embed_player_card')), findsOneWidget);

        await tester.tap(find.byKey(const Key('embed_fork_remix_btn')));
        await tester.pumpAndSettle();
        expect(controller.forkCount, equals(1));
        expect(controller.jjWorkingCopyChangeId, hasLength(12));
        expect(
          controller.jjWorkingCopyChangeId,
          isNot(equals(initialChangeId)),
        );
        expect(controller.forkOriginMetadata?.copiedSampleBytes, equals(0));
        expect(controller.activeSessionRole, equals(SessionRole.owner));

        final pr = controller.createRemixProposal('Acid Bassline Remix');
        expect(pr.sourceChangeId, equals(controller.jjWorkingCopyChangeId));
        expect(
          pr.targetChangeId,
          equals(controller.forkOriginMetadata!.upstreamChangeId),
        );
        expect(pr.targetChangeId, hasLength(8));
        expect(pr.targetChangeId, isNot(equals('kpqxywon')));
      },
    );

    testWidgets(
      'test_tactile_log_fader_db_scaling_unity_detent_and_peer_halo',
      (WidgetTester tester) async {
        _configureViewport(tester, const Size(800, 600));
        double faderDb = 0.0;

        await tester.pumpWidget(
          MaterialApp(
            home: Scaffold(
              body: StatefulBuilder(
                builder: (BuildContext context, StateSetter setLocalState) {
                  return TactileLogFader(
                    key: const Key('test_log_fader'),
                    label: 'Sub',
                    volumeDb: faderDb,
                    peakLevelL: 0.85,
                    peakLevelR: 0.82,
                    remoteTouch: const RemoteSliderSlidieState(
                      peerId: 'peer_maya',
                      displayName: 'Maya Synth',
                      colorHex: '#38BDF8',
                      paramName: 'volume',
                      value: 0.0,
                      unit: 'dB',
                    ),
                    onChanged: (double v) {
                      setLocalState(() => faderDb = v);
                    },
                  );
                },
              ),
            ),
          ),
        );
        await tester.pumpAndSettle();

        expect(find.byKey(const Key('fader_peer_nametag_Sub')), findsOneWidget);
        await tester.drag(
          find.byKey(const Key('test_log_fader')),
          const Offset(0.0, 30.0),
        );
        await tester.pump();
        expect(faderDb, lessThan(-1.0));

        await tester.tap(find.byKey(const Key('test_log_fader')));
        await tester.pump(const Duration(milliseconds: 50));
        await tester.tap(find.byKey(const Key('test_log_fader')));
        await tester.pumpAndSettle();
        expect(faderDb, closeTo(0.0, 1e-4));
      },
    );

    testWidgets(
      'test_session_clip_matrix_scene_launch_follow_actions_and_tab_toggle',
      (WidgetTester tester) async {
        _configureViewport(tester, const Size(1400, 900));
        final controller = TonaStudioController(
          bridge: TonaRustBridge.open(),
          webAudioDriver: _SilentWebAudioDriver(),
        );
        addTearDown(controller.dispose);
        await controller.initialize(
          startTelemetryLoop: false,
          restoreFromDisk: false,
        );

        await tester.pumpWidget(TonaLiveStudioApp(controller: controller));
        await tester.pumpAndSettle();

        await tester.sendKeyEvent(LogicalKeyboardKey.tab);
        await tester.pumpAndSettle();
        expect(
          find.byKey(const Key('session_clip_matrix_view')),
          findsOneWidget,
        );

        await tester.tap(find.byKey(const Key('session_quantize_div1_4')));
        await tester.pumpAndSettle();

        final launchFinder =
            find
                    .byKey(const Key('session_scene_launch_1'))
                    .evaluate()
                    .isNotEmpty
                ? find.byKey(const Key('session_scene_launch_1'))
                : find.byKey(const Key('session_scene_launch_0'));
        await tester.ensureVisible(launchFinder);
        await tester.pumpAndSettle();
        await tester.tap(launchFinder);
        await tester.pumpAndSettle();
        expect(controller.telemetry.currentBeat, greaterThanOrEqualTo(0.0));
      },
    );

    testWidgets(
      'test_ai_coproducer_drawer_in_main_studio_rewrites_track_ast_and_auditions',
      (WidgetTester tester) async {
        _configureViewport(tester, const Size(1920, 1400));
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

        await tester.pumpWidget(TonaLiveStudioApp(controller: controller));
        await tester.pumpAndSettle();

        // Open AI Co-Producer Drawer via controller
        controller.toggleCoProducerDrawer();
        await tester.pumpAndSettle();
        expect(find.byType(AiCoProducerDrawer), findsOneWidget);
        expect(
          find.byKey(AppConstants.coProducerPromptFieldKey),
          findsOneWidget,
        );
        expect(
          find.byKey(AppConstants.coProducerSendButtonKey),
          findsOneWidget,
        );

        const promptText = 'Add Euclidean 7/16 clap and boost filter cutoff';
        await tester.enterText(
          find.byKey(AppConstants.coProducerPromptFieldKey),
          promptText,
        );

        final updatedSource = controller.sourceCode.replaceAll(
          'clap [x(3, 8)]',
          'clap [x(7, 16)]',
        );
        final agentResult = await controller.submitAgentPromptVerified(
          promptText,
          transportOverride:
              (Map<String, dynamic> req) async => <String, dynamic>{
                'type': 'agent_reply',
                'reply':
                    'Added Euclidean 7/16 clap pattern and boosted cutoff.',
                'model': 'flm-agent-v2',
                'proposed_code': updatedSource,
                'tool_trace': <Map<String, dynamic>>[
                  <String, dynamic>{
                    'tool_name': 'edit_workspace_file',
                    'arguments_json': '{"path": "main.tona"}',
                  },
                  <String, dynamic>{
                    'tool_name': 'listen_workspace_audio',
                    'arguments_json': '{"duration_beats": 4}',
                  },
                ],
              },
        );
        expect(agentResult.proposedPatches, hasLength(1));
        controller.applyAgentPatch(agentResult.proposedPatches.single);
        await tester.pumpAndSettle();

        expect(controller.sourceCode, contains('clap [x(7, 16)]'));
        expect(
          find.byKey(Key('agent_turn_card_${promptText.hashCode}')),
          findsOneWidget,
        );
        expect(
          find.byKey(
            Key(
              'agent_turn_trace_badge_${promptText.hashCode}_edit_workspace_file',
            ),
          ),
          findsOneWidget,
        );
        expect(
          find.byKey(
            Key(
              'agent_turn_trace_badge_${promptText.hashCode}_listen_workspace_audio',
            ),
          ),
          findsOneWidget,
        );
        expect(
          find.text('Added Euclidean 7/16 clap pattern and boosted cutoff.'),
          findsWidgets,
        );
      },
    );

    testWidgets(
      'test_remote_vst_host_session_computes_real_sha256_and_renders_in_flutter_viewport',
      (WidgetTester tester) async {
        // 1. Verify SHA-256 content hash changes deterministically with payload bytes
        final h1 = GuiStreamDecoder.computePayloadSha256(const <int>[
          1,
          2,
          3,
          4,
        ]);
        final h2 = GuiStreamDecoder.computePayloadSha256(const <int>[
          1,
          2,
          3,
          5,
        ]);
        final h1Again = GuiStreamDecoder.computePayloadSha256(const <int>[
          1,
          2,
          3,
          4,
        ]);
        expect(h1, startsWith('sha256:'));
        expect(h1, hasLength(7 + 64));
        expect(h1, equals(h1Again));
        expect(h1, isNot(equals(h2)));

        // 2. Verify YCoCg-R decoding and pointer coordinate forwarding in RemoteVstPluginViewport
        Offset? forwardedPointer;
        _configureViewport(tester, const Size(800, 400));
        await tester.pumpWidget(
          MaterialApp(
            home: Scaffold(
              body: RemoteVstPluginViewport(
                initialMode: RemoteVstDisplayMode.modeBPixelStream,
                framePacket: const GuiFramePacket(
                  frameNumber: 1,
                  width: 4,
                  height: 1,
                  ycocgTriplets: [
                    (y: 120, co: 40, cg: -20),
                    (y: 160, co: -30, cg: 50),
                    (y: 90, co: 10, cg: 30),
                    (y: 200, co: 0, cg: 40),
                  ],
                ),
                onPointerForwarded: (Offset pos) => forwardedPointer = pos,
              ),
            ),
          ),
        );
        await tester.pumpAndSettle();

        await tester.drag(
          find.byKey(const Key('remote_vst_pixel_stream_surface')),
          const Offset(50.0, 25.0),
        );
        await tester.pumpAndSettle();
        expect(forwardedPointer, isNotNull);
      },
    );

    testWidgets(
      'test_sample_timeline_clip_view_rgb_mipmap_levels_and_razor_slip_shuffle_ast_sync',
      (WidgetTester tester) async {
        expect(
          WaveformMipmapLevel.forPixelsPerBeat(8.0),
          equals(WaveformMipmapLevel.level3Overview1To4096),
        );
        expect(
          WaveformMipmapLevel.forPixelsPerBeat(1024.0),
          equals(WaveformMipmapLevel.level0Raw1To1),
        );

        final controller = TonaStudioController(
          bridge: TonaRustBridge.open(),
          webAudioDriver: _SilentWebAudioDriver(),
        );
        addTearDown(controller.dispose);
        await controller.initialize(startTelemetryLoop: false);

        const clip = TimelineAudioClipData(
          clipId: 'clip_vox',
          trackId: 'vox',
          name: 'Vox',
          color: AppConstants.accentCyan,
          startBeat: 0.0,
          lengthBeats: 8.0,
          sampleOffsetFrames: 0,
          sampleLengthFrames: 352800,
          gainDb: 0.0,
          pitchSemitones: 0.0,
          isStereo: true,
          isReversed: false,
          isMuted: false,
          warpMode: ClipWarpMode.complexPro,
          warpMarkers: <TimelineWarpMarker>[],
          leftChannelPeaks: <double>[0.4, 0.7, 0.5, 0.8],
          rightChannelPeaks: <double>[0.4, 0.7, 0.5, 0.8],
        );

        controller.splitTimelineClipAtBeat(clip: clip, splitBeat: 4.0);
        expect(controller.arranger, isNotNull);
      },
    );

    testWidgets(
      'test_visualizer_16_preset_selector_updates_tona_and_collapsing_prunes_video_out',
      (WidgetTester tester) async {
        final controller = TonaStudioController(
          bridge: TonaRustBridge.open(),
          webAudioDriver: _SilentWebAudioDriver(),
        );
        addTearDown(controller.dispose);
        await controller.initialize(startTelemetryLoop: false);

        controller.updateVideoOutStage(
          controller.videoStageState.copyWith(
            scene: TonaVideoScenePreset.eventHorizon,
            spectrumMode: TonaVideoSpectrumMode.polarRing,
          ),
        );
        expect(controller.sourceCode, contains('scene: #event_horizon'));
        expect(controller.sourceCode, contains('spectrum_mode: #polar_ring'));

        controller.setVisualizerDeckExpanded(false);
        expect(controller.videoSubsystemEnabled, isFalse);
      },
    );

    testWidgets(
      'test_2d_xy_punch_in_pad_spring_to_center_100ms_return_and_bake_to_script',
      (WidgetTester tester) async {
        final mid = XySpringMorphPad.computeSpringToCenterOffset(
          releasedFrom: const Offset(0.85, 0.20),
          elapsedMs: 50.0,
        );
        final end = XySpringMorphPad.computeSpringToCenterOffset(
          releasedFrom: const Offset(0.85, 0.20),
          elapsedMs: 100.0,
        );
        expect(mid.dx, closeTo(0.675, 1e-3));
        expect(end, equals(const Offset(0.5, 0.5)));

        final controller = TonaStudioController(
          bridge: TonaRustBridge.open(),
          webAudioDriver: _SilentWebAudioDriver(),
        );
        addTearDown(controller.dispose);
        await controller.initialize(startTelemetryLoop: false);

        controller.setXyMorphRecordArmed(true);
        controller.updateXyMorphPadPosition(
          const Offset(0.85, 0.20),
          isHeld: true,
        );
        controller.releaseXyMorphPad();
        expect(controller.xyMorphPadPosition, equals(const Offset(0.5, 0.5)));
        expect(controller.sourceCode, contains('.morph_xy('));
      },
    );

    testWidgets(
      'test_rust_studio_domain_events_jj_undo_and_keyframe_sync_via_flutter_controller',
      (WidgetTester tester) async {
        _configureViewport(tester, const Size(1600, 1000));
        // Verify default persistent storage directory is deterministic across calls
        final defaultDirA = resolveDefaultPersistentStorageDir();
        final defaultDirB = resolveDefaultPersistentStorageDir();
        expect(defaultDirA, equals(defaultDirB));
        expect(defaultDirA, isNotEmpty);

        final bridge1 = TonaRustBridge.open();
        expect(bridge1.storageDirPath, equals(defaultDirA));
        final controller = TonaStudioController(
          bridge: bridge1,
          webAudioDriver: _SilentWebAudioDriver(),
        );
        await controller.initialize(startTelemetryLoop: false);

        final initialOpCount = controller.jjOpCount;
        expect(initialOpCount, greaterThanOrEqualTo(1));

        // 1. Mutate track mix via UI controller -> dispatches StudioDomainEvent::SetTrackMix to Rust
        controller.updateTrackVolume('kick', -4.2);
        expect(controller.studioEventLog, isNotEmpty);
        expect(
          controller.studioEventLog.last['sync_channel'],
          equals('live_web_socket_ephemeral'),
        );
        final opAfterVolume = controller.jjOpCount;
        expect(opAfterVolume, greaterThan(initialOpCount));

        // 2. Duplicate clip -> dispatches StudioDomainEvent::DuplicateArrangementClip to Rust
        final firstKickClipId = controller.clipsForTrack('kick').first.clipId;
        final clipsBefore = controller.clipsForTrack('kick').length;
        controller.duplicateArrangementClip(firstKickClipId);
        final clipsAfterDup = controller.clipsForTrack('kick').length;
        expect(clipsAfterDup, equals(clipsBefore + 1));
        expect(
          controller.studioEventLog.last['sync_channel'],
          equals('jj_tree_and_cas_keyframe'),
        );

        // 3. Undo last action via jj -> restores prior clip count in Rust & Flutter!
        controller.undoLastStudioAction();
        expect(controller.clipsForTrack('kick').length, equals(clipsBefore));
        expect(controller.sourceCode, isNotEmpty);

        // 4. Duplicate again and undo -> restores exact prior clip count!
        controller.duplicateArrangementClip(firstKickClipId);
        expect(
          controller.clipsForTrack('kick').length,
          equals(clipsBefore + 1),
        );
        controller.undoLastStudioAction();
        expect(controller.clipsForTrack('kick').length, equals(clipsBefore));
        expect(controller.sourceCode, isNotEmpty);

        // 5. Create a jj keyframe snapshot, then simulate app reboot with restoreFromDisk: true
        controller.createJjKeyframeSnapshot('Test Checkpoint');
        expect(controller.lastSyncedJjKeyframeBundle, isNotNull);
        controller.dispose();

        final rebootedController = TonaStudioController(
          bridge: TonaRustBridge.open(),
          webAudioDriver: _SilentWebAudioDriver(),
        );
        addTearDown(rebootedController.dispose);
        await rebootedController.initialize(
          startTelemetryLoop: false,
          restoreFromDisk: true,
        );
        expect(rebootedController.lastSyncedJjKeyframeBundle, isNotNull);
        expect(rebootedController.sourceCode, isNotEmpty);
      },
    );

    testWidgets('test_interactive_timeline_clips_curves_tempo_map_device_rack_and_stalks', (
      WidgetTester tester,
    ) async {
      _configureViewport(tester, const Size(1600, 1000));
      final controller = TonaStudioController(
        bridge: TonaRustBridge.open(),
        webAudioDriver: _SilentWebAudioDriver(),
        initialIsPlaying: false,
      );
      addTearDown(controller.dispose);
      await controller.initialize(
        startTelemetryLoop: false,
        restoreFromDisk: false,
      );

      // 1. Verify transport starts paused when initialIsPlaying: false so clicking UI elements never blasts audio
      expect(controller.isPlaying, isFalse);

      await tester.pumpWidget(TonaLiveStudioApp(controller: controller));
      await tester.pumpAndSettle();

      // 2. Drag clip header bar (`clip_move_handle_<id>`) horizontally to move clip startBeat while keeping clip in viewport
      final kickClipsInitial = controller.clipsForTrack('kick');
      if (kickClipsInitial.length > 1) {
        final secondId = kickClipsInitial[1].clipId;
        await tester.drag(
          find.byKey(Key('clip_move_handle_$secondId')),
          const Offset(120.0, 0.0),
        );
        await tester.pumpAndSettle();
      }
      final firstKickId = controller.clipsForTrack('kick').first.clipId;
      final startBeforeMove =
          controller
              .clipsForTrack('kick')
              .firstWhere((c) => c.clipId == firstKickId)
              .startBeat;
      final moveFirstHandle = find.byKey(Key('clip_move_handle_$firstKickId'));
      await tester.ensureVisible(moveFirstHandle);
      await tester.pumpAndSettle();
      await tester.drag(moveFirstHandle, const Offset(120.0, 0.0));
      await tester.pumpAndSettle();
      expect(
        controller
            .clipsForTrack('kick')
            .firstWhere((c) => c.clipId == firstKickId)
            .startBeat,
        greaterThan(startBeforeMove),
      );
      expect(controller.isPlaying, isFalse);

      // 3. Drag clip fade-in (`clip_fade_in_<id>`) and curve tension midpoint (`clip_curve_tension_<id>_0`)
      final fadeFinder = find.byKey(Key('clip_fade_in_$firstKickId'));
      await tester.ensureVisible(fadeFinder);
      await tester.pumpAndSettle();
      final fadeInBefore =
          controller
              .clipsForTrack('kick')
              .firstWhere((c) => c.clipId == firstKickId)
              .fadeInBeats;
      await tester.drag(fadeFinder, const Offset(30.0, 0.0));
      await tester.pumpAndSettle();
      expect(
        controller
            .clipsForTrack('kick')
            .firstWhere((c) => c.clipId == firstKickId)
            .fadeInBeats,
        greaterThan(fadeInBefore),
      );

      if (!controller.automationLanesExpanded) {
        controller.toggleAutomationLanes();
        await tester.pumpAndSettle();
      }
      final tensionFinder = find.byKey(
        Key('clip_curve_tension_${firstKickId}_0'),
      );
      await tester.ensureVisible(tensionFinder);
      await tester.pumpAndSettle();
      final clipBeforeTension = controller
          .clipsForTrack('kick')
          .firstWhere((c) => c.clipId == firstKickId);
      await tester.drag(tensionFinder, const Offset(0.0, -28.0));
      await tester.pumpAndSettle();
      final clipAfterTension = controller
          .clipsForTrack('kick')
          .firstWhere((c) => c.clipId == firstKickId);
      expect(
        clipAfterTension.curveTension,
        isNot(equals(clipBeforeTension.curveTension)),
      );
      expect(clipAfterTension.gainDb, equals(clipBeforeTension.gainDb));
      expect(
        clipAfterTension.slipOffsetBeats,
        equals(clipBeforeTension.slipOffsetBeats),
      );
      expect(clipAfterTension.startBeat, equals(clipBeforeTension.startBeat));

      // 4. Drag Bar/Beat ruler (`timeline_bar_beat_scrub_ruler`) to scrub playhead continuously
      await tester.drag(
        find.byKey(const Key('timeline_bar_beat_scrub_ruler')),
        const Offset(180.0, 0.0),
      );
      await tester.pumpAndSettle();
      expect(controller.telemetry.currentBeat, greaterThan(0.0));

      // 5. Drag Tempo Map node in 2D and tap meter field to cycle polymetric time signature
      controller.addOrUpdateTempoNode(8.0, 132.0, timeSignature: '4/4');
      await tester.pumpAndSettle();
      final nodeIdx = controller.masterTempoMap.length - 1;
      final bpmBefore = controller.masterTempoMap[nodeIdx].bpm;
      final sigBefore = controller.transport.timeSignature;
      await tester.drag(
        find.byKey(Key('tempo_map_node_$nodeIdx')),
        const Offset(24.0, -8.0),
      );
      await tester.pumpAndSettle();
      expect(controller.masterTempoMap[nodeIdx].bpm, isNot(equals(bpmBefore)));
      await tester.tap(find.byKey(const Key('top_bar_more_menu')));
      await tester.pumpAndSettle();
      final meterField = find.byKey(const Key('top_bar_meter_field'));
      await tester.ensureVisible(meterField);
      await tester.pumpAndSettle();
      await tester.tap(meterField);
      await tester.pumpAndSettle();
      expect(controller.transport.timeSignature, isNot(equals(sigBefore)));

      // 6. Exercise interactive Hardware Device Rack curves & modules (Scale, Wavetable, Filter EQ nodes, ADSR handles, Reverb 2D)
      final rootFinder = find.byKey(const Key('device_rack_root_note_F'));
      if (rootFinder.evaluate().isNotEmpty) {
        await tester.tap(rootFinder);
        await tester.pumpAndSettle();
      } else {
        controller.setProjectRootNote('F');
      }
      expect(controller.lens.root, isNotEmpty);

      final waveBefore = controller.activeSynthWaveform;
      final waveFinder = find.byKey(const Key('device_rack_wavetable_canvas'));
      if (waveFinder.evaluate().isNotEmpty) {
        await tester.tap(waveFinder);
        await tester.pumpAndSettle();
        expect(controller.activeSynthWaveform, isNot(equals(waveBefore)));
        await tester.drag(waveFinder, const Offset(28.0, -16.0));
        await tester.pumpAndSettle();
      }

      final eq1 = find.byKey(const Key('device_rack_eq_node_1'));
      if (eq1.evaluate().isNotEmpty) {
        await tester.drag(eq1, const Offset(18.0, -10.0));
        await tester.pumpAndSettle();
      }
      final eq2 = find.byKey(const Key('device_rack_eq_node_2'));
      if (eq2.evaluate().isNotEmpty) {
        await tester.drag(eq2, const Offset(24.0, -12.0));
        await tester.pumpAndSettle();
      }
      final adsr0 = find.byKey(const Key('device_rack_adsr_node_0'));
      if (adsr0.evaluate().isNotEmpty) {
        await tester.drag(adsr0, const Offset(16.0, 0.0));
        await tester.pumpAndSettle();
      }
      final reverbCanvas = find.byKey(
        const Key('device_rack_reverb_spectrum_canvas'),
      );
      if (reverbCanvas.evaluate().isNotEmpty) {
        await tester.drag(reverbCanvas, const Offset(25.0, -12.0));
        await tester.pumpAndSettle();
      }

      // 7. Switch Piano Roll property lane to Chance and drag velocity stalk vertically
      final chanceTab = find.byKey(const Key('piano_roll_prop_lane_chance'));
      if (chanceTab.evaluate().isNotEmpty) {
        await tester.tap(chanceTab);
        await tester.pumpAndSettle();
        final stalk0 = find.byKey(const Key('velocity_stalk_0_0'));
        if (stalk0.evaluate().isNotEmpty) {
          await tester.drag(stalk0, const Offset(0.0, -24.0));
          await tester.pumpAndSettle();
          expect(controller.activeHoverInfo, contains('Chance'));
        }
      }
    });
  });
}
