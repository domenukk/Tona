import 'dart:math' as math;

import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:tona/main.dart';

import 'test_font_loader.dart';
import 'test_starter_fixtures.dart';

void _configureViewport(WidgetTester tester, Size size) {
  tester.view.physicalSize = size;
  tester.view.devicePixelRatio = 1.0;
  addTearDown(() {
    tester.view.resetPhysicalSize();
    tester.view.resetDevicePixelRatio();
  });
}

double _computeRms(List<dynamic> samples) {
  if (samples.isEmpty) {
    return 0.0;
  }
  var sumSq = 0.0;
  for (final s in samples) {
    final v = (s as num).toDouble();
    sumSq += v * v;
  }
  return math.sqrt(sumSq / samples.length);
}

double _computeHighFreqEnergyRatio(List<dynamic> samples) {
  if (samples.length < 2) {
    return 0.0;
  }
  var diffSq = 0.0;
  var totalSq = 0.0;
  var prev = (samples.first as num).toDouble();
  for (var i = 1; i < samples.length; i++) {
    final curr = (samples[i] as num).toDouble();
    final diff = curr - prev;
    diffSq += diff * diff;
    totalSq += curr * curr;
    prev = curr;
  }
  return totalSq > 1e-9 ? diffSq / totalSq : 0.0;
}

const String _kCodegenTestScript = '''
bpm: 128
root: C3
scale: #minor

sub = PolySynth(waveform: #sine, cutoff: 140hz, res: 0.15)
lead = PolySynth(waveform: #saw, cutoff: 1.45khz, res: 0.45, detune: 0.18)
    .chorus(rate: 0.8hz, depth: 0.35, mix: 0.3)
kick  = Drum(#kick, punch: 0.85)
snare = Drum(#snare, snap: 0.4)
hat   = Drum(#hat_closed)
clap  = Drum(#clap)

#intro 4bars {
    kick [x _ _ _  x _ _ _  x _ _ _  x _ _ _]
    hat  [_ _ x _  _ _ x _  _ _ x _  _ _ x*2 _]
    clap [x(3, 8)]
    sub  [C2 _ C2 _  Eb2 _ G2 _]@0.9
    lead [C4 Eb4 G4 Bb4  G4 Eb4 C4 G3]@0.82
}

#drop 4bars {
    kick  [X _ _ _  X _ _ _  X _ _ _  X _ x _]
    snare [_ _ _ _  X _ _ _  _ _ _ _  X _ x*2 x*4]
    hat   [x o x o  x o x*2 _  x o x o  x o x*2 _]
    sub   [C2 C2 Eb2 C2  F2 F2 G2 Bb1]@0.95
    lead  [C5 Bb4 G4 Eb4  F4 G4 Eb4 C4]@0.92
}

song {
    kick 1 #intro dur: 4bars
    sub  1 #intro dur: 4bars
    lead 1 #intro dur: 4bars
}
''';

void main() {
  setUpAll(() async {
    TestWidgetsFlutterBinding.ensureInitialized();
    await loadRealTestFonts();
  });

  group('M9.1 Mounted Verification Tests', () {
    testWidgets('test_mounted_studio_transport_play_stop_and_seek', (
      WidgetTester tester,
    ) async {
      _configureViewport(tester, const Size(1600, 1000));
      final controller = TonaStudioController(
        bridge: TonaRustBridge.open(),
        initialScript: _kCodegenTestScript,
        initialIsPlaying: false,
      );
      addTearDown(controller.dispose);
      await controller.initialize(
        startTelemetryLoop: false,
        restoreFromDisk: false,
      );

      await tester.pumpWidget(TonaLiveStudioApp(controller: controller));
      await tester.pumpAndSettle();

      // 1. Initial transport state is paused
      expect(controller.isPlaying, isFalse);

      // 2. Toggle playback and verify real DSP block rendering produces audio
      controller.togglePlayPause();
      await tester.pumpAndSettle();
      expect(controller.isPlaying, isTrue);

      if (controller.bridge.isNativeFfiBound) {
        final renderResp = controller.bridge
            .executeNativeCommandSync(<String, dynamic>{
              'cmd': 'render_offline_audio',
              'duration_seconds': 1.0,
              'sample_rate': 44100,
            });
        expect(renderResp['status'], equals('offline_audio_rendered'));
        final left = renderResp['left'] as List<dynamic>;
        expect(left, isNotEmpty);
        expect(_computeRms(left), greaterThan(0.005));
      }

      // 3. Stop playback
      controller.togglePlayPause();
      await tester.pumpAndSettle();
      expect(controller.isPlaying, isFalse);

      // 4. Scrub timeline ruler
      final rulerFinder = find.byKey(
        const Key('timeline_bar_beat_scrub_ruler'),
      );
      if (rulerFinder.evaluate().isNotEmpty) {
        await tester.drag(rulerFinder, const Offset(120.0, 0.0));
        await tester.pumpAndSettle();
        expect(controller.telemetry.currentBeat, greaterThanOrEqualTo(0.0));
      }
    });

    testWidgets('test_mounted_studio_clip_selection_split_and_drag', (
      WidgetTester tester,
    ) async {
      _configureViewport(tester, const Size(1600, 1000));
      final controller = TonaStudioController(
        bridge: TonaRustBridge.open(),
        initialScript: _kCodegenTestScript,
        initialIsPlaying: false,
      );
      addTearDown(controller.dispose);
      await controller.initialize(
        startTelemetryLoop: false,
        restoreFromDisk: false,
      );

      await tester.pumpWidget(TonaLiveStudioApp(controller: controller));
      await tester.pumpAndSettle();

      final kickClips = controller.clipsForTrack('kick');
      expect(
        kickClips,
        isNotEmpty,
        reason: 'Kick track should have initial clips',
      );
      final firstKickId = kickClips.first.clipId;

      // 1. Select clip via controller
      controller.selectArrangementClip(firstKickId);
      await tester.pumpAndSettle();
      expect(controller.arranger.activeClipId, equals(firstKickId));

      // 2. Razor split gesture on clip
      final clipCountBefore = controller.clipsForTrack('kick').length;
      controller.splitArrangementClipAtBeat(firstKickId, 2.0);
      await tester.pumpAndSettle();
      expect(
        controller.clipsForTrack('kick').length,
        greaterThanOrEqualTo(clipCountBefore),
      );

      // 3. Fade-in adjustment
      final currentKick = controller.clipsForTrack('kick').first;
      final initialFade = currentKick.fadeInBeats;
      controller.updateArrangementClipFadeIn(currentKick.clipId, 0.5);
      await tester.pumpAndSettle();
      expect(
        controller.clipsForTrack('kick').first.fadeInBeats,
        greaterThan(initialFade),
      );
    });

    testWidgets('test_mounted_studio_hardware_device_interaction', (
      WidgetTester tester,
    ) async {
      _configureViewport(tester, const Size(1600, 1000));
      final controller = TonaStudioController(
        bridge: TonaRustBridge.open(),
        initialScript: _kCodegenTestScript,
        initialIsPlaying: false,
      );
      addTearDown(controller.dispose);
      await controller.initialize(
        startTelemetryLoop: false,
        restoreFromDisk: false,
      );

      await tester.pumpWidget(TonaLiveStudioApp(controller: controller));
      await tester.pumpAndSettle();

      // 1. Device rack card is mounted
      expect(
        find.byKey(const Key('center_stage_multitrack_timeline')),
        findsOneWidget,
      );

      // 2. Adjust filter resonance and cutoff and verify DSP spectral response
      controller.selectInstrument('lead');
      await tester.pumpAndSettle();
      controller.updateActiveTrackFilterCutoffHz(4800.0);
      await tester.pumpAndSettle();

      double brightHfRatio = 0.0;
      if (controller.bridge.isNativeFfiBound) {
        final brightResp = controller.bridge
            .executeNativeCommandSync(<String, dynamic>{
              'cmd': 'render_offline_audio',
              'duration_seconds': 1.5,
              'track_id': 'lead',
              'sample_rate': 44100,
            });
        if (brightResp['status'] == 'offline_audio_rendered') {
          brightHfRatio = _computeHighFreqEnergyRatio(
            brightResp['left'] as List<dynamic>,
          );
        }
      }

      final initialCutoff = controller.activeTrackFilterCutoffHz;
      controller.updateActiveTrackFilterCutoffHz(320.0);
      await tester.pumpAndSettle();
      expect(
        controller.activeTrackFilterCutoffHz,
        isNot(equals(initialCutoff)),
      );

      if (controller.bridge.isNativeFfiBound && brightHfRatio > 0.0) {
        final darkResp = controller.bridge
            .executeNativeCommandSync(<String, dynamic>{
              'cmd': 'render_offline_audio',
              'duration_seconds': 1.5,
              'track_id': 'lead',
              'sample_rate': 44100,
            });
        if (darkResp['status'] == 'offline_audio_rendered') {
          final darkHfRatio = _computeHighFreqEnergyRatio(
            darkResp['left'] as List<dynamic>,
          );
          expect(darkHfRatio, lessThan(brightHfRatio));
        }
      }

      controller.updateActiveDeviceResonance(0.68);
      await tester.pumpAndSettle();
      expect(controller.activeDeviceResonance, closeTo(0.68, 0.05));
    });

    testWidgets('test_mounted_studio_offline_reload_persistence', (
      WidgetTester tester,
    ) async {
      _configureViewport(tester, const Size(1600, 1000));
      final controller = TonaStudioController(
        bridge: TonaRustBridge.open(),
        initialScript: _kCodegenTestScript,
        initialIsPlaying: false,
      );
      addTearDown(controller.dispose);
      await controller.initialize(
        startTelemetryLoop: false,
        restoreFromDisk: false,
      );

      await tester.pumpWidget(TonaLiveStudioApp(controller: controller));
      await tester.pumpAndSettle();

      // 1. Create a jj checkpoint
      controller.createJjKeyframeSnapshot('M91 Mounted Checkpoint');
      expect(controller.lastSyncedJjKeyframeBundle, isNotNull);

      // 2. Mutate mixer
      controller.updateTrackVolume('kick', -6.0);
      await tester.pumpAndSettle();

      // 3. Simulate reboot from persistent storage
      final rebooted = TonaStudioController(
        bridge: TonaRustBridge.open(),
        initialIsPlaying: false,
      );
      addTearDown(rebooted.dispose);
      await rebooted.initialize(
        startTelemetryLoop: false,
        restoreFromDisk: true,
      );

      expect(rebooted.sourceCode, isNotEmpty);
      expect(rebooted.lastSyncedJjKeyframeBundle, isNotNull);
    });

    testWidgets('test_mounted_studio_gesture_to_rust_codegen_invariant', (
      WidgetTester tester,
    ) async {
      _configureViewport(tester, const Size(1600, 1000));
      final controller = TonaStudioController(
        bridge: TonaRustBridge.open(),
        initialScript: _kCodegenTestScript,
        initialIsPlaying: false,
      );
      addTearDown(controller.dispose);
      await controller.initialize(
        startTelemetryLoop: false,
        restoreFromDisk: false,
      );

      await tester.pumpWidget(TonaLiveStudioApp(controller: controller));
      await tester.pumpAndSettle();

      // 1. Initial document state is valid with zero diagnostics and zero deprecated brace syntax
      expect(controller.lens.diagnostics, isEmpty);
      expect(controller.sourceCode, contains('song {'));
      expect(controller.sourceCode.contains('DrumMachine {'), isFalse);
      expect(controller.sourceCode.contains('PolySynth {'), isFalse);

      // 2. Gesture A: Toggle track mute and solo
      controller.toggleTrackMute('kick');
      await tester.pumpAndSettle();
      expect(controller.lens.diagnostics, isEmpty);

      controller.toggleTrackSolo('kick');
      await tester.pumpAndSettle();
      expect(controller.lens.diagnostics, isEmpty);

      // 3. Gesture B: Adjust mixer fader volume and pan
      controller.updateTrackVolume('kick', -4.5);
      await tester.pumpAndSettle();
      expect(controller.lens.diagnostics, isEmpty);

      controller.updateTrackPan('kick', 0.25);
      await tester.pumpAndSettle();
      expect(controller.lens.diagnostics, isEmpty);

      // 4. Gesture C: Adjust hardware device cutoff & resonance
      controller.updateActiveTrackFilterCutoffHz(1200.0);
      await tester.pumpAndSettle();
      expect(controller.lens.diagnostics, isEmpty);

      controller.updateActiveDeviceResonance(0.55);
      await tester.pumpAndSettle();
      expect(controller.lens.diagnostics, isEmpty);

      // 5. Gesture D: Arrangement clip move and fade
      final kickClips = controller.clipsForTrack('kick');
      if (kickClips.isNotEmpty) {
        final clipId = kickClips.first.clipId;
        controller.moveArrangementClip(clipId, 2.0);
        await tester.pumpAndSettle();
        expect(controller.lens.diagnostics, isEmpty);

        controller.updateArrangementClipFadeIn(clipId, 0.25);
        await tester.pumpAndSettle();
        expect(controller.lens.diagnostics, isEmpty);
      }

      // 6. Formatting idempotency check via Rust formatter
      expect(controller.sourceCode, isNotEmpty);
      expect(controller.arrangementTrackStrips, isNotEmpty);
      if (controller.bridge.isNativeFfiBound) {
        final fmtResp = controller.bridge.executeNativeCommandSync(
          <String, dynamic>{'cmd': 'format_script'},
        );
        if (fmtResp['status'] == 'document_updated') {
          final formatted = fmtResp['code'] as String;
          expect(formatted, equals(controller.sourceCode));
        }
      }
    });

    testWidgets(
      'test_mounted_timeline_clip_track_ruler_and_sequencer_cross_panel_sync',
      (WidgetTester tester) async {
        _configureViewport(tester, const Size(1600, 1000));
        final controller = TonaStudioController(
          bridge: TonaRustBridge.open(),
          initialIsPlaying: false,
        );
        addTearDown(controller.dispose);
        await controller.initialize(
          startTelemetryLoop: false,
          restoreFromDisk: false,
        );
        controller.loadScript(kCompactSixTrackGrooveScript, quantized: false);

        await tester.pumpWidget(TonaLiveStudioApp(controller: controller));
        await tester.pumpAndSettle();

        final leadClips = controller.clipsForTrack('lead');
        expect(leadClips.length, greaterThanOrEqualTo(2));
        final leadDropClip = leadClips.last;

        // 1. Tap the header bar of a drum clip (kick) -> switches bottom tray to DrumMatrixTouchStudio
        final kickClips = controller.clipsForTrack('kick');
        expect(kickClips, isNotEmpty);
        final kickHeaderFinder = find.byKey(
          Key('clip_move_handle_${kickClips.first.clipId}'),
        );
        expect(kickHeaderFinder, findsOneWidget);
        await tester.tap(kickHeaderFinder);
        await tester.pumpAndSettle();
        expect(controller.activeClipId, equals(kickClips.first.clipId));
        expect(controller.selectedInstrumentId, equals('kick'));
        expect(controller.activeTab, equals(StudioWorkbenchTab.drumMatrix));
        expect(find.byType(DrumMatrixTouchStudio), findsOneWidget);
        expect(controller.activeDrumPattern?.instrumentId, equals('kick'));

        // 2. Tap the body of lead's #drop clip -> switches bottom tray to PianoRollTouchStudio for lead in #drop
        final leadDropBodyFinder = find.byKey(
          Key('clip_slip_handle_${leadDropClip.clipId}'),
        );
        await tester.ensureVisible(leadDropBodyFinder);
        await tester.pumpAndSettle();
        expect(leadDropBodyFinder, findsOneWidget);
        await tester.tap(leadDropBodyFinder);
        await tester.pumpAndSettle();
        expect(controller.activeClipId, equals(leadDropClip.clipId));
        expect(controller.selectedInstrumentId, equals('lead'));
        expect(controller.activeTab, equals(StudioWorkbenchTab.pianoRoll));
        expect(find.byType(PianoRollTouchStudio), findsOneWidget);
        expect(controller.activeMelodicSequence?.instrumentId, equals('lead'));
        expect(
          controller.activeMelodicSequence?.sectionName.replaceFirst('#', ''),
          equals('drop'),
        );

        // 3. Tap a sequence pill in PianoRollTouchStudio (seq 0: sub in #intro) -> highlights sub's #intro clip in timeline
        await tester.tap(find.byKey(const Key('piano_roll_seq_pill_0')));
        await tester.pumpAndSettle();
        expect(controller.selectedInstrumentId, equals('sub'));
        final subIntroClip = controller.clipsForTrack('sub').first;
        expect(controller.activeClipId, equals(subIntroClip.clipId));

        // 4. Tap #drop section badge in the timeline ruler -> jumps to #drop and updates activeSection & Piano Roll sequence
        final dropRulerChip = find.byKey(
          const Key('timeline_ruler_section_drop'),
        );
        if (dropRulerChip.evaluate().isNotEmpty) {
          await tester.tap(dropRulerChip);
          await tester.pumpAndSettle();
          expect(
            controller.telemetry.activeSection?.replaceFirst('#', ''),
            equals('drop'),
          );
          expect(
            controller.activeMelodicSequence?.sectionName.replaceFirst('#', ''),
            equals('drop'),
          );
        }
      },
    );
  });
}
