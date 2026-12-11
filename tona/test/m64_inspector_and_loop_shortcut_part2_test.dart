import 'dart:math' as math;

import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:tona/main.dart';
import 'package:tona/src/core/bridge/studio_bridge_web.dart';

import 'headless_message_pipe_transport.dart';
import 'test_font_loader.dart';
import 'test_starter_fixtures.dart';
import 'm64_inspector_and_loop_shortcut_test_harness.dart';

void main() {
  setUpAll(() async {
    TestWidgetsFlutterBinding.ensureInitialized();
    await loadRealTestFonts();
  });

  group('M64 DAW Fixes: Loop Toggle & Header Inspector & Web State Retention', () {
    test(
      'updateTrackVolumeLive modifies volume without calling notifyListeners() or dispatching backend AST events, while updateTrackVolume commits set_track_mix and notifies listeners',
      () async {
        final controller = TonaStudioController(
          bridge: TonaRustBridge.open(),
          webAudioDriver: SilentWebAudioDriver(),
          initialScript: kCompactSixTrackGrooveScript,
          initialIsPlaying: false,
        );
        addTearDown(controller.dispose);
        await controller.initialize(
          startTelemetryLoop: false,
          restoreFromDisk: false,
        );

        final mixer = controller.mixer;
        int mixerNotifyCount = 0;
        int controllerNotifyCount = 0;
        mixer.addListener(() {
          mixerNotifyCount++;
        });
        controller.addListener(() {
          controllerNotifyCount++;
        });

        final codeBeforeDrag = controller.sourceCode;

        // 1. Live volume drag update via controller.updateTrackVolumeLive
        controller.updateTrackVolumeLive('lead', -6.0);

        expect(mixer.trackMixOverrides['lead']?.volumeDb, equals(-6.0));
        expect(
          controller.sequencer.trackMixStates['lead']?.volumeDb,
          equals(-6.0),
        );
        expect(
          mixerNotifyCount,
          equals(0),
          reason: 'updateTrackVolumeLive must not call mixer.notifyListeners()',
        );
        expect(
          controllerNotifyCount,
          equals(0),
          reason:
              'updateTrackVolumeLive must not call controller.notifyListeners() or trigger document_updated',
        );
        expect(
          controller.sourceCode,
          equals(codeBeforeDrag),
          reason:
              'updateTrackVolumeLive must not rewrite .tona AST during live drag',
        );

        // 2. Commit volume update on drag end via controller.updateTrackVolume
        controller.updateTrackVolume('lead', -4.0);

        expect(mixer.trackMixOverrides['lead']?.volumeDb, equals(-4.0));
        expect(
          controller.sequencer.trackMixStates['lead']?.volumeDb,
          equals(-4.0),
        );
        expect(
          mixerNotifyCount,
          greaterThanOrEqualTo(1),
          reason: 'updateTrackVolume must call mixer.notifyListeners()',
        );
        expect(
          controllerNotifyCount,
          greaterThanOrEqualTo(1),
          reason: 'updateTrackVolume must notify controller listeners',
        );
        expect(
          controller.sourceCode,
          contains('mix'),
          reason:
              'updateTrackVolume must persist mix {} block to .tona AST on drag end',
        );
        expect(
          controller.sourceCode,
          contains('-4db'),
          reason:
              'updateTrackVolume must persist -4 dB to .tona AST on drag end',
        );

        // 3. Verify setHoverInfo updates hoverInfoNotifier without notifying controller listeners
        controllerNotifyCount = 0;
        controller.setHoverInfo('Fader: -6.0 dB');
        expect(
          controller.preferencesVm.hoverInfoNotifier.value,
          equals('Fader: -6.0 dB'),
        );
        expect(
          controllerNotifyCount,
          equals(0),
          reason:
              'setHoverInfo must not trigger controller or MaterialApp rebuilds',
        );

        // 4. Verify scrollToBeat updates viewportScrollNotifier without notifying controller listeners
        final prevScrollTick = controller.arranger.viewportScrollNotifier.value;
        controller.arranger.scrollToBeat(8.0);
        expect(controller.arranger.scrollStartBeat, equals(8.0));
        expect(
          controller.arranger.viewportScrollNotifier.value,
          greaterThan(prevScrollTick),
        );
        expect(
          controllerNotifyCount,
          equals(0),
          reason: 'scrollToBeat must not trigger full-app controller rebuilds',
        );
      },
    );

    test(
      'stepAudioAndCaptureTelemetry parses and adopts real telemetry when _webAudio.getLatestTelemetryJson() is supplied',
      () {
        const sampleTelemetry =
            '{"current_beat":8.5,"peak_l":0.92,"peak_r":0.78,"cpu_load_percent":14.2,"dsp_time_ms":0.45,"underrun_count":0,"is_running":true,"loop_length_beats":16.0}';
        final mockDriver = TelemetryMockWebAudioDriver(sampleTelemetry);

        final bridge = TonaRustBridge.open(
          explicitLibraryPath: '/tmp/nonexistent_libtonalang_web_mode.so',
        );
        expect(bridge.isNativeFfiBound, isFalse);

        final controller = TonaStudioController(
          bridge: bridge,
          webAudioDriver: mockDriver,
          initialIsPlaying: true,
        );
        addTearDown(controller.dispose);

        controller.stepAudioAndCaptureTelemetry();

        expect(controller.telemetry.currentBeat, equals(8.5));
        expect(controller.telemetry.peakL, closeTo(0.92, 0.001));
        expect(controller.telemetry.peakR, closeTo(0.78, 0.001));
        expect(controller.telemetry.cpuLoadPercent, closeTo(14.2, 0.001));
        expect(controller.telemetry.isRunning, isTrue);
      },
    );

    test(
      'MixerViewModel resolves distinct semantic track colors and supports updateTrackColor override',
      () async {
        final controller = TonaStudioController(
          bridge: TonaRustBridge.open(),
          webAudioDriver: SilentWebAudioDriver(),
          initialScript: kCompactSixTrackGrooveScript,
          initialIsPlaying: false,
        );
        addTearDown(controller.dispose);
        await controller.initialize(
          startTelemetryLoop: false,
          restoreFromDisk: false,
        );

        final strips = controller.arrangementTrackStrips;
        expect(strips, isNotEmpty);
        final subColor = strips.firstWhere((s) => s.trackId == 'sub').color;
        final leadColor = strips.firstWhere((s) => s.trackId == 'lead').color;
        final kickColor = strips.firstWhere((s) => s.trackId == 'kick').color;
        final snareColor = strips.firstWhere((s) => s.trackId == 'snare').color;
        final hatColor = strips.firstWhere((s) => s.trackId == 'hat').color;
        final clapColor = strips.firstWhere((s) => s.trackId == 'clap').color;

        expect(subColor, equals(const Color(0xFF22D3EE)));
        expect(leadColor, equals(const Color(0xFFFF8A5B)));
        expect(kickColor, equals(const Color(0xFFFB7185)));
        expect(snareColor, equals(const Color(0xFFA78BFA)));
        expect(hatColor, equals(const Color(0xFF34D399)));
        expect(clapColor, equals(const Color(0xFFF472B6)));

        // Custom color override via updateTrackColor
        controller.updateTrackColor('sub', const Color(0xFFFFD740));
        expect(
          controller.arrangementTrackStrips
              .firstWhere((s) => s.trackId == 'sub')
              .color,
          equals(const Color(0xFFFFD740)),
        );
      },
    );

    test(
      'Playhead loop region enforcement wraps beats strictly inside [loopStartBeat, loopEndBeat)',
      () async {
        const sampleTelemetry =
            '{"current_beat":19.6,"peak_l":0.5,"peak_r":0.5,"cpu_load_percent":8.0,"dsp_time_ms":0.2,"underrun_count":0,"is_running":true,"loop_length_beats":32.0}';
        final mockDriver = TelemetryMockWebAudioDriver(sampleTelemetry);
        final webBridge = StudioBridgeWeb(
          transport: HeadlessMessagePipeTransport(),
        );
        addTearDown(webBridge.dispose);
        final bridge = TonaRustBridge.open(
          explicitLibraryPath: '/tmp/nonexistent_libtonalang_web_mode.so',
        );
        addTearDown(bridge.dispose);
        final controller = TonaStudioController(
          bridge: bridge,
          webBridge: webBridge,
          webAudioDriver: mockDriver,
          initialIsPlaying: true,
        );
        addTearDown(controller.dispose);

        controller.setLoopRegion(0.0, 16.0);
        controller.toggleLoop();
        expect(controller.transport.loopEnabled, isTrue);

        controller.stepAudioAndCaptureTelemetry();
        expect(controller.telemetry.currentBeat, closeTo(3.6, 0.001));
        expect(controller.transport.playheadBeat, closeTo(3.6, 0.001));

        controller.seekToBeat(20.5);
        expect(controller.transport.playheadBeat, closeTo(4.5, 0.001));
        await Future<void>.delayed(Duration.zero);
      },
    );

    test(
      'applyRemoteCollabSessionSource Syncs webBridge StudioCore with remote code and revision',
      () async {
        final webBridge = StudioBridgeWeb(
          transport: HeadlessMessagePipeTransport(),
        );
        addTearDown(webBridge.dispose);
        final bridge = TonaRustBridge.open(
          explicitLibraryPath: '/tmp/nonexistent_libtonalang_web_mode.so',
        );
        addTearDown(bridge.dispose);
        final controller = TonaStudioController(
          bridge: bridge,
          webBridge: webBridge,
          webAudioDriver: SilentWebAudioDriver(),
          initialIsPlaying: false,
        );
        addTearDown(controller.dispose);

        const remoteCode = 'bpm: 136\nroot: D3\nscale: #dorian\n';
        controller.applyRemoteCollabSessionSource(
          CollabSessionView.fromJson(<String, dynamic>{
            'session_hash': 'room_sync_test',
            'revision': 9,
            'sha256_hex': 'sha_9',
            'source': remoteCode,
            'peers': const <dynamic>[],
            'history': const <dynamic>[],
          }),
        );

        expect(controller.sourceCode, equals(remoteCode));
        expect(controller.revision, equals(9));
        expect(webBridge.persistedCode, equals(remoteCode));
        expect(webBridge.persistedRev, equals(9));
        await Future<void>.delayed(Duration.zero);
      },
    );

    test(
      'Continuous drag updates across all control families (*Live) route per-node setNodeParameter and produce 0 controller notifyListeners and 0 AST rewrites during drag, then commit once on release',
      () async {
        final driver = SilentWebAudioDriver();
        final controller = TonaStudioController(
          bridge: TonaRustBridge.open(),
          webAudioDriver: driver,
          initialScript: kCompactSixTrackGrooveScript,
          initialIsPlaying: false,
        );
        addTearDown(controller.dispose);
        await controller.initialize(
          startTelemetryLoop: false,
          restoreFromDisk: false,
        );
        controller.selectInstrument('sub'); // sub track with cutoff lens
        driver.recordedNodeParamUpdates.clear();

        int controllerNotifyCount = 0;
        int deviceChainNotifyCount = 0;
        int transportNotifyCount = 0;
        controller.addListener(() => controllerNotifyCount++);
        controller.deviceChain.addListener(() => deviceChainNotifyCount++);
        controller.transport.addListener(() => transportNotifyCount++);

        final codeBeforeDrag = controller.sourceCode;
        final cutoffLens = controller.activeCutoffLens;
        expect(cutoffLens, isNotNull);

        // 1. Live drag updates across ALL continuous control families targeting specific nodes
        controller.updateActiveTrackFilterCutoffHzLive(2400.0, trackId: 'lead');
        expect(controller.activeTrackFilterCutoffHz, closeTo(2400.0, 0.01));

        controller.updateActiveDeviceResonanceLive(0.65, trackId: 'lead');
        expect(controller.activeDeviceResonance, closeTo(0.65, 0.001));

        controller.updateActiveDeviceDriveLive(0.45, trackId: 'lead');
        expect(controller.activeDeviceDrive, closeTo(0.45, 0.001));

        controller.updateActiveDeviceReverbMixLive(0.50, trackId: 'chorus');
        expect(controller.activeDeviceReverbMix, closeTo(0.50, 0.001));

        controller.setBpmLive(135.0);
        expect(controller.bpm, closeTo(135.0, 0.01));
        expect(controller.transport.bpm, closeTo(135.0, 0.01));

        controller.scrubInCodeValueLive(cutoffLens!, 1800.0);
        expect(controller.activeTrackFilterCutoffHz, closeTo(1800.0, 0.01));

        // Verify per-node setNodeParameter routing (never master_filter)
        expect(
          driver.recordedNodeParamUpdates,
          equals(<(String, String, double)>[
            ('lead', 'cutoff', 2400.0),
            ('lead', 'resonance', 0.65),
            ('lead', 'drive', 0.45),
            ('chorus', 'mix', 0.50),
            (cutoffLens.ownerId, cutoffLens.paramName, 1800.0),
          ]),
        );
        expect(
          driver.recordedNodeParamUpdates.any((u) => u.$1 == 'master_filter'),
          isFalse,
          reason:
              '*Live updates must target the track/device node, never master_filter',
        );

        // Verify ZERO notifyListeners() and ZERO .tona AST rewrites occurred during live drag
        expect(
          controllerNotifyCount,
          equals(0),
          reason:
              '*Live drag methods must never call controller.notifyListeners()',
        );
        expect(
          deviceChainNotifyCount,
          equals(0),
          reason:
              '*Live drag methods must never call deviceChain.notifyListeners()',
        );
        expect(
          transportNotifyCount,
          equals(0),
          reason: 'setBpmLive must never call transport.notifyListeners()',
        );
        expect(
          controller.sourceCode,
          equals(codeBeforeDrag),
          reason: '*Live drag methods must never rewrite .tona AST during drag',
        );

        // 2. Commit on drag release
        controller.updateActiveTrackFilterCutoffHz(1800.0);
        expect(controllerNotifyCount, greaterThan(0));
        expect(deviceChainNotifyCount, greaterThan(0));
        expect(controller.sourceCode, contains('1.8khz'));

        controllerNotifyCount = 0;
        controller.setBpm(135.0);
        expect(controllerNotifyCount, greaterThan(0));
        expect(transportNotifyCount, greaterThan(0));
        expect(controller.sourceCode, contains('bpm: 135'));

        controllerNotifyCount = 0;
        final updatedCutoffLens = controller.activeCutoffLens!;
        controller.scrubInCodeValue(updatedCutoffLens, 1500.0);
        expect(controllerNotifyCount, greaterThan(0));
        expect(controller.sourceCode, contains('1.5khz'));
      },
    );

    testWidgets(
      'Dragging mobile_drawer_cutoff_knob or mobile_device_rack_bode_curve in AdaptiveStudioViewport does not mark AdaptiveStudioViewport dirty during drag',
      (WidgetTester tester) async {
        tester.view.physicalSize = const Size(390, 844);
        tester.view.devicePixelRatio = 1.0;
        addTearDown(() {
          tester.view.resetPhysicalSize();
          tester.view.resetDevicePixelRatio();
        });

        final driver = SilentWebAudioDriver();
        final controller = TonaStudioController(
          bridge: TonaRustBridge.open(),
          webAudioDriver: driver,
          initialScript: kCompactSixTrackGrooveScript,
          initialIsPlaying: false,
        );
        addTearDown(controller.dispose);
        await controller.initialize(
          startTelemetryLoop: false,
          restoreFromDisk: false,
        );

        await tester.pumpWidget(
          MaterialApp(home: AdaptiveStudioViewport(controller: controller)),
        );
        await tester.pumpAndSettle();

        // Switch to Mix/FX tab and open Rack Sheet
        await tester.tap(find.byKey(const Key('compact_thumb_tab_mixFx')));
        await tester.pumpAndSettle();
        await tester.tap(find.text('Rack Sheet'));
        await tester.pumpAndSettle();

        final viewportElement = tester.element(
          find.byType(AdaptiveStudioViewport),
        );
        expect(viewportElement.dirty, isFalse);

        // 1. Start dragging mobile_device_rack_bode_curve without releasing
        final bodeFinder = find.byKey(
          const Key('mobile_device_rack_bode_curve'),
        );
        expect(bodeFinder, findsOneWidget);
        final bodeGesture = await tester.startGesture(
          tester.getCenter(bodeFinder),
        );
        await bodeGesture.moveBy(const Offset(24.0, -12.0));
        expect(
          viewportElement.dirty,
          isFalse,
          reason:
              'Dragging bode curve must repaint only its RepaintBoundary without marking AdaptiveStudioViewport dirty',
        );
        await tester.pump();
        await bodeGesture.up();
        await tester.pumpAndSettle();

        // 2. Start dragging mobile_drawer_cutoff_knob without releasing
        final knobFinder = find.byKey(const Key('mobile_drawer_cutoff_knob'));
        expect(knobFinder, findsOneWidget);
        expect(viewportElement.dirty, isFalse);
        final knobGesture = await tester.startGesture(
          tester.getCenter(knobFinder),
        );
        await knobGesture.moveBy(const Offset(0.0, -20.0));
        expect(
          viewportElement.dirty,
          isFalse,
          reason:
              'Dragging mobile_drawer_cutoff_knob must not mark AdaptiveStudioViewport dirty',
        );
        await tester.pump();
        await knobGesture.up();
        await tester.pumpAndSettle();
      },
    );

    testWidgets(
      'update_clip_properties writes both fade_in: and fade_out: into song block and _VelocityStalkCell reads back cutoff/pan/bend expressions',
      (WidgetTester tester) async {
        final controller = TonaStudioController(
          bridge: TonaRustBridge.open(),
          webAudioDriver: SilentWebAudioDriver(),
          initialScript: kCompactSixTrackGrooveScript,
          initialIsPlaying: false,
        );
        addTearDown(controller.dispose);
        await controller.initialize();

        // 1. Verify update_clip_properties writes both fade_in: and fade_out: when creating a new song block
        const baseScript =
            'bpm: 128\nlead = Saw()\n\n#intro 4bars {\n    lead [C4 _ E4 G4]\n}\n';
        controller.loadScript(baseScript, quantized: false);
        controller.dispatchStudioEvent(const <String, dynamic>{
          'event_kind': 'update_clip_properties',
          'track_id': 'lead',
          'clip_id': 'lead_0',
          'clip_label': '#intro',
          'start_beat': 0.0,
          'gain_db': -1.5,
          'fade_in_beats': 2.0,
          'fade_out_beats': 4.0,
          'fade_curve': 'smooth',
        });
        expect(controller.sourceCode, contains('song {'));
        expect(controller.sourceCode, contains('fade_in: 2beats'));
        expect(controller.sourceCode, contains('fade_out: 4beats'));

        // Verify updating an existing row in song { ... } replaces both fade_in: and fade_out:
        controller.dispatchStudioEvent(const <String, dynamic>{
          'event_kind': 'update_clip_properties',
          'track_id': 'lead',
          'clip_id': 'lead_0',
          'clip_label': '#intro',
          'start_beat': 0.0,
          'fade_in_beats': 1.5,
          'fade_out_beats': 3.5,
          'fade_curve': 'lin',
        });
        expect(controller.sourceCode, contains('fade_in: 1.5beats'));
        expect(controller.sourceCode, contains('fade_out: 3.5beats'));

        // 2. Verify _VelocityStalkCell reads back Rust SSOT expressionCurves for
        // (cutoff: 2.7khz) / (pan: +0.6) / (bend: +6semitones)
        controller.loadScript(
          'bpm: 120\n'
          'lead = PolySynth(waveform: #saw)\n'
          '#intro 1bar {\n'
          '    lead [C4(cutoff: 2.7khz) E4(pan: +0.6) G4(bend: 6.0) C5]@0.8\n'
          '}\n',
          quantized: false,
        );
        final seq = controller.lens.melodicSequences.first;

        await tester.pumpWidget(
          MaterialApp(
            home: Scaffold(
              body: SizedBox(
                width: 800,
                height: 120,
                child: DawVelocityAndArticulationLane(
                  seq: seq,
                  controller: controller,
                ),
              ),
            ),
          ),
        );
        await tester.pumpAndSettle();

        double stalkHeightForStep(int stepIdx) {
          final stalkFinder = find.descendant(
            of: find.byKey(Key('velocity_stalk_0_$stepIdx')),
            matching: find.byType(SizedBox),
          );
          return tester.widget<SizedBox>(stalkFinder.first).height!;
        }

        // Switch to Cutoff lane -> step 0 uses M39.2 perceptual log-Hz scaling
        // log(2700 / 20) / log(1000) (~0.7101) vs step 3 default (0.50)
        await tester.tap(find.byKey(const Key('piano_roll_prop_lane_cutoff')));
        await tester.pump(const Duration(milliseconds: 350));
        await tester.pumpAndSettle();
        final cutoffDefaultH = stalkHeightForStep(3);
        final expectedCutoffNorm = math.log(2700.0 / 20.0) / math.log(1000.0);
        expect(
          stalkHeightForStep(0),
          closeTo(cutoffDefaultH * (expectedCutoffNorm / 0.5), 0.5),
        );

        // Switch to Pan lane -> step 1 ((+0.6 + 1.0) / 2.0 = 0.80) vs step 3 default (0.50)
        await tester.tap(find.byKey(const Key('piano_roll_prop_lane_pan')));
        await tester.pump(const Duration(milliseconds: 350));
        await tester.pumpAndSettle();
        final panDefaultH = stalkHeightForStep(3);
        expect(stalkHeightForStep(1), closeTo(panDefaultH * 1.6, 0.5));

        // Switch to MPE Pitch lane -> step 2 ((+6 / 24.0) + 0.5 = 0.75) vs step 3 default (0.50)
        await tester.tap(
          find.byKey(const Key('piano_roll_prop_lane_mpePitch')),
        );
        await tester.pump(const Duration(milliseconds: 350));
        await tester.pumpAndSettle();
        final bendDefaultH = stalkHeightForStep(3);
        expect(stalkHeightForStep(2), closeTo(bendDefaultH * 1.5, 0.5));
      },
    );
  });
}
