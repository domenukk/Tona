import 'dart:io';

import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:tona/main.dart';
import 'package:tona/src/core/bridge/web_audio/web_audio_driver.dart';
import 'package:tona/src/core/protocol/studio_protocol.g.dart';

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
}

TonaRustBridge _openIsolatedBridge() {
  final dir = Directory.systemTemp.createTempSync('tona_ui_stability_');
  addTearDown(() {
    if (dir.existsSync()) dir.deleteSync(recursive: true);
  });
  return TonaRustBridge.open(storageDirPath: dir.path);
}

void main() {
  setUpAll(() async {
    TestWidgetsFlutterBinding.ensureInitialized();
    await loadRealTestFonts();
  });

  testWidgets(
    'UI stability: locked readout widths across dynamic values and concise labels',
    (WidgetTester tester) async {
      tester.view.physicalSize = const Size(1600, 900);
      tester.view.devicePixelRatio = 1.0;
      addTearDown(() {
        tester.view.resetPhysicalSize();
        tester.view.resetDevicePixelRatio();
      });

      final controller = TonaStudioController(
        bridge: _openIsolatedBridge(),
        webAudioDriver: _SilentWebAudioDriver(),
        initialIsPlaying: true,
      );
      addTearDown(controller.dispose);
      await controller.initialize(
        startTelemetryLoop: false,
        restoreFromDisk: false,
      );

      controller.spawnSampleChopInstrument(
        varName: 'amen',
        samplePath: 'drum_break_120bpm.wav',
      );

      await tester.pumpWidget(TonaLiveStudioApp(controller: controller));
      await tester.pumpAndSettle();

      final meterFinder = find.byKey(AppConstants.topBarMasterMeterKey);
      final posFinder = find.byKey(const Key('top_bar_position_readout'));
      final bpmFinder = find.byKey(const Key('top_bar_bpm_field'));
      final scrubFinder = find.byKey(
        const Key('timeline_scrub_ruler_header_badge'),
      );

      expect(meterFinder, findsOneWidget);
      expect(posFinder, findsOneWidget);
      expect(bpmFinder, findsOneWidget);
      expect(scrubFinder, findsOneWidget);

      RuntimeTelemetryFrame makeFrame({
        required double beat,
        required double lufs,
        required double cpu,
        required double bpm,
        required double peak,
      }) {
        return RuntimeTelemetryFrame(
          currentBeat: beat,
          bpm: bpm,
          isRunning: true,
          loopLengthBeats: 16.0,
          activeSection: 'verse',
          peakL: peak,
          peakR: peak,
          rmsL: peak > 0 ? 0.2 : 0.0,
          rmsR: peak > 0 ? 0.2 : 0.0,
          phaseCorrelation: 1.0,
          scopeSamples: const <double>[],
          spectrumBins: const <double>[],
          cpuLoadPercent: cpu,
          integratedLufs: lufs,
        );
      }

      // Frame A: beat 0.0, -70.0 (-inf LUFS), cpu: 5.0 (5%), bpm: 85.0
      controller.setBpm(85.0);
      controller.telemetryNotifier.value = makeFrame(
        beat: 0.0,
        lufs: -70.0,
        cpu: 5.0,
        bpm: 85.0,
        peak: 0.0,
      );
      await tester.pump();

      final meterWidthA = tester.getSize(meterFinder).width;
      final posWidthA = tester.getSize(posFinder).width;
      final bpmWidthA = tester.getSize(bpmFinder).width;
      final scrubWidthA = tester.getSize(scrubFinder).width;

      // Frame B: beat 35.75 (9.4.4), -9.8 LUFS, cpu: 72.0 (72%), bpm: 132.0
      controller.setBpm(132.0);
      controller.telemetryNotifier.value = makeFrame(
        beat: 35.75,
        lufs: -9.8,
        cpu: 72.0,
        bpm: 132.0,
        peak: 0.8,
      );
      await tester.pump();

      final meterWidthB = tester.getSize(meterFinder).width;
      final posWidthB = tester.getSize(posFinder).width;
      final bpmWidthB = tester.getSize(bpmFinder).width;
      final scrubWidthB = tester.getSize(scrubFinder).width;

      expect(meterWidthB, closeTo(meterWidthA, 0.01));
      expect(posWidthB, closeTo(posWidthA, 0.01));
      expect(bpmWidthB, closeTo(bpmWidthA, 0.01));
      expect(scrubWidthB, closeTo(scrubWidthA, 0.01));

      // Frame C: beat 36.0 (10.1.1), -14.2 LUFS, cpu: 100.0 (100%), bpm: 132.0
      controller.telemetryNotifier.value = makeFrame(
        beat: 36.0,
        lufs: -14.2,
        cpu: 100.0,
        bpm: 132.0,
        peak: 0.8,
      );
      await tester.pump();

      final meterWidthC = tester.getSize(meterFinder).width;
      final posWidthC = tester.getSize(posFinder).width;
      final bpmWidthC = tester.getSize(bpmFinder).width;
      final scrubWidthC = tester.getSize(scrubFinder).width;

      expect(meterWidthC, closeTo(meterWidthA, 0.01));
      expect(posWidthC, closeTo(posWidthA, 0.01));
      expect(bpmWidthC, closeTo(bpmWidthA, 0.01));
      expect(scrubWidthC, closeTo(scrubWidthA, 0.01));

      // Verify CPU badge inside More menu also maintains locked width across 5%..100%
      await tester.tap(find.byKey(const Key('top_bar_more_menu')));
      await tester.pumpAndSettle();
      final cpuFinder = find.byKey(const Key('top_bar_cpu_badge'));
      expect(cpuFinder, findsOneWidget);
      controller.telemetryNotifier.value = makeFrame(
        beat: 0.0,
        lufs: -70.0,
        cpu: 5.0,
        bpm: 120.0,
        peak: 0.0,
      );
      await tester.pump();
      final cpuWidthA = tester.getSize(cpuFinder).width;
      controller.telemetryNotifier.value = makeFrame(
        beat: 1.0,
        lufs: -9.8,
        cpu: 100.0,
        bpm: 120.0,
        peak: 0.8,
      );
      await tester.pump();
      final cpuWidthB = tester.getSize(cpuFinder).width;
      expect(cpuWidthB, greaterThanOrEqualTo(46.0));
      expect(cpuWidthA, greaterThanOrEqualTo(46.0));
      await tester.tapAt(const Offset(4.0, 4.0));
      await tester.pumpAndSettle();

      // b) Mix View: duplicate subheader mixer_console_lufs_badge removed; single canonical top_bar_master_meter stays width-locked
      controller.setViewMode(StudioViewMode.mix);
      await tester.pumpAndSettle();

      expect(find.byKey(const Key('mixer_console_lufs_badge')), findsNothing);
      expect(meterFinder, findsOneWidget);

      controller.telemetryNotifier.value = makeFrame(
        beat: 0.0,
        lufs: -70.0,
        cpu: 5.0,
        bpm: 120.0,
        peak: 0.0,
      );
      await tester.pump();
      final mixMeterWidthA = tester.getSize(meterFinder).width;

      controller.telemetryNotifier.value = makeFrame(
        beat: 1.0,
        lufs: -9.8,
        cpu: 20.0,
        bpm: 120.0,
        peak: 0.8,
      );
      await tester.pump();
      final mixMeterWidthB = tester.getSize(meterFinder).width;

      controller.telemetryNotifier.value = makeFrame(
        beat: 2.0,
        lufs: -14.2,
        cpu: 30.0,
        bpm: 120.0,
        peak: 0.8,
      );
      await tester.pump();
      final mixMeterWidthC = tester.getSize(meterFinder).width;

      expect(mixMeterWidthB, closeTo(mixMeterWidthA, 0.01));
      expect(mixMeterWidthC, closeTo(mixMeterWidthA, 0.01));

      // c) WebEmbedPlayerCard: embed_metering_readout_badge stable width
      await tester.pumpWidget(
        MaterialApp(
          home: Scaffold(
            body: SizedBox(
              width: 800.0,
              height: 300.0,
              child: WebEmbedPlayerCard(controller: controller),
            ),
          ),
        ),
      );
      await tester.pumpAndSettle();

      final embedMeteringFinder = find.byKey(
        const Key('embed_metering_readout_badge'),
      );
      expect(embedMeteringFinder, findsOneWidget);

      controller.telemetryNotifier.value = RuntimeTelemetryFrame.idle;
      await tester.pump();
      expect(find.textContaining('--.-'), findsNothing);
      expect(find.textContaining('LUFS'), findsNothing);
      expect(find.textContaining('tracks · '), findsOneWidget);
      final embedWidthIdle = tester.getSize(embedMeteringFinder).width;

      controller.telemetryNotifier.value = makeFrame(
        beat: 4.0,
        lufs: -9.8,
        cpu: 15.0,
        bpm: 120.0,
        peak: 0.8414,
      );
      await tester.pump();
      expect(find.text('-9.8 LUFS · -1.5 dBTP'), findsOneWidget);
      final embedWidthActive1 = tester.getSize(embedMeteringFinder).width;

      controller.telemetryNotifier.value = makeFrame(
        beat: 5.0,
        lufs: -14.2,
        cpu: 15.0,
        bpm: 120.0,
        peak: 0.912,
      );
      await tester.pump();
      expect(find.text('-14.2 LUFS · -0.8 dBTP'), findsOneWidget);
      final embedWidthActive2 = tester.getSize(embedMeteringFinder).width;

      expect(embedWidthActive1, closeTo(embedWidthIdle, 0.01));
      expect(embedWidthActive2, closeTo(embedWidthIdle, 0.01));

      // d) Assert concise labels in Audio & Video tabs
      controller.setViewMode(StudioViewMode.arrange);
      await tester.pumpWidget(TonaLiveStudioApp(controller: controller));
      await tester.pumpAndSettle();

      await tester.tap(find.byKey(BottomDetailTrayKeys.tabAudio));
      await tester.pumpAndSettle();

      expect(find.text('Zoom: 100%'), findsOneWidget);
      expect(find.text('Waveform Zoom: 100%'), findsNothing);
      expect(
        find.descendant(
          of: find.byType(BottomDetailTray),
          matching: find.text('LPF'),
        ),
        findsWidgets,
      );
      expect(
        find.descendant(
          of: find.byType(BottomDetailTray),
          matching: find.text('HPF'),
        ),
        findsOneWidget,
      );
      expect(
        find.descendant(
          of: find.byType(BottomDetailTray),
          matching: find.text('BPF'),
        ),
        findsOneWidget,
      );
      expect(find.text('LPF (LowPass)'), findsNothing);
      final samplerPill = find.byKey(const Key('sampler_instrument_pill_0'));
      expect(samplerPill, findsOneWidget);
      expect(
        find.descendant(of: samplerPill, matching: find.text('amen')),
        findsOneWidget,
      );
      expect(find.text('amen (drum_break_120bpm.wav)'), findsNothing);

      await tester.tap(find.byKey(const Key('bottom_detail_more_menu')));
      await tester.pumpAndSettle();
      await tester.tap(find.byKey(BottomDetailTrayKeys.tabVideo));
      await tester.pumpAndSettle();

      final videoShaderBadge = find.byKey(
        const Key('video_shader_params_header_badge'),
      );
      expect(videoShaderBadge, findsOneWidget);
      expect(
        find.descendant(of: videoShaderBadge, matching: find.text('Shaders')),
        findsOneWidget,
      );
      expect(find.text('Shader Parameters (p0 .. p19):'), findsNothing);

      await tester.tap(find.byKey(const Key('video_scene_selector')));
      await tester.pumpAndSettle();
      for (final preset in TonaVideoScenePreset.values) {
        expect(find.byKey(Key('video_scene_${preset.id}')), findsOneWidget);
      }
      await tester.tapAt(const Offset(4.0, 4.0));
      await tester.pumpAndSettle();

      // e) Mix mode: Wavetable dense slot badge displays 'Wave' (not truncated 'Wavetab')
      const wavetableMixScript = '''
bpm: 128
lead = Wavetable().chorus(depth: 0.5, mix: 0.4)
sub = PolySynth(waveform: #sine)
kick = Drum(#kick)
snare = Drum(#snare)
hat = Drum(#hat_closed)
clap = Drum(#clap)
pad = PolySynth()
bass = PolySynth()
mix {
    lead 0db
    sub 0db
    kick 0db
    snare 0db
    hat 0db
    clap 0db
    pad 0db
    bass 0db
    master 0db
}
''';
      tester.view.physicalSize = const Size(1180, 900);
      controller.loadScript(wavetableMixScript, quantized: false);
      controller.setViewMode(StudioViewMode.mix);
      await tester.pumpWidget(TonaLiveStudioApp(controller: controller));
      await tester.pumpAndSettle();

      final leadSlotBadge = find.byKey(
        const Key('mixer_device_slot_badge_lead_0'),
      );
      expect(leadSlotBadge, findsOneWidget);
      expect(
        find.descendant(of: leadSlotBadge, matching: find.text('Wave')),
        findsOneWidget,
      );
      expect(find.text('Wavetab'), findsNothing);

      // f) Live mode on 1920x1080 with 11 tracks: scene_follow_action_badge_0..2 fit unclipped
      tester.view.physicalSize = const Size(1920, 1080);
      const elevenTrackLiveScript = '''
bpm: 128
t01 = PolySynth()
t02 = PolySynth()
t03 = PolySynth()
t04 = PolySynth()
t05 = PolySynth()
t06 = PolySynth()
t07 = PolySynth()
t08 = PolySynth()
t09 = PolySynth()
t10 = PolySynth()
t11 = PolySynth()

#intro 4bars {
    t01 [C3 ~ ~ ~]
}

#groove 8bars {
    t01 [C3 ~ ~ ~]
}

#drop 8bars {
    t01 [C3 ~ ~ ~]
}

live {
    #intro x1 then #groove
    #groove x2 then #drop
    #drop then stop
}
''';
      controller.loadScript(elevenTrackLiveScript, quantized: false);
      controller.setViewMode(StudioViewMode.live);
      await tester.pumpWidget(TonaLiveStudioApp(controller: controller));
      await tester.pumpAndSettle();

      final followBadge0 = find.byKey(const Key('scene_follow_action_badge_0'));
      final followBadge1 = find.byKey(const Key('scene_follow_action_badge_1'));
      final followBadge2 = find.byKey(const Key('scene_follow_action_badge_2'));

      expect(followBadge0, findsOneWidget);
      expect(followBadge1, findsOneWidget);
      expect(followBadge2, findsOneWidget);

      expect(
        find.descendant(of: followBadge0, matching: find.text('then #groove')),
        findsOneWidget,
      );
      expect(
        find.descendant(of: followBadge1, matching: find.text('x2 then #drop')),
        findsOneWidget,
      );
      expect(
        find.descendant(of: followBadge2, matching: find.text('then stop')),
        findsOneWidget,
      );

      expect(find.textContaining('then ...'), findsNothing);
      expect(find.textContaining('x2 the...'), findsNothing);

      // g) Live mode -> Code view transition clears sessionMatrixMode and opens code drawer
      controller.setViewMode(StudioViewMode.arrange);
      await tester.pumpAndSettle();
      await tester.tap(find.byKey(const Key('view_switcher_live')));
      await tester.pumpAndSettle();
      expect(controller.sessionMatrixMode, isTrue);

      await tester.tap(find.byKey(const Key('view_switcher_code')));
      await tester.pumpAndSettle();
      expect(controller.sessionMatrixMode, isFalse);
      expect(controller.codeDrawerVisible, isTrue);
    },
  );

  test(
    'Modulator lowering mutates source code immediately and CLAP/VST3 parameter specs are exposed',
    () async {
      final controller = TonaStudioController(
        bridge: _openIsolatedBridge(),
        webAudioDriver: _SilentWebAudioDriver(),
      );
      addTearDown(controller.dispose);
      await controller.initialize(
        startTelemetryLoop: false,
        restoreFromDisk: false,
      );

      const testScript = '''
bpm: 120
lead = Vst3()
mix {
    lead 0db
    master 0db
}
''';
      controller.loadScript(testScript, quantized: false);
      expect(controller.sourceCode.contains('-> lead.drive'), isFalse);

      // Apply StudioIntentAddModulator locally with targetParamId 4 (drive in Vst3 catalog)
      controller.applyStudioIntentLocally(
        const StudioIntentAddModulator(
          trackId: TrackId(1),
          modulatorType: 'Lfo',
          targetDeviceId: DeviceId(101),
          targetParamId: ParamId(4),
        ),
      );

      expect(controller.sourceCode, contains('-> lead.drive'));
      expect(
        controller.trackFileSource('main.tona'),
        contains('-> lead.drive'),
      );

      // Verify roundtrip into DevicesSlice
      final trackEntry =
          controller.store.devicesSlice?.trackDevices
              .where((t) => t.trackId == const TrackId(1))
              .firstOrNull;
      expect(trackEntry, isNotNull);
      final mod =
          trackEntry!.modulators
              .where((m) => m.targetDeviceId == const DeviceId(101))
              .firstOrNull;
      expect(mod, isNotNull);
      expect(mod!.targetParamId, const ParamId(4));

      // Verify chained effect parameter qualification and roundtrip into DevicesSlice
      const chainedScript = '''
bpm: 120
lead = PolySynth(waveform: #saw).chorus(rate: 0.8hz, depth: 0.82, mix: 0.72)
mix {
    lead 0db
    master 0db
}
''';
      controller.loadScript(chainedScript, quantized: false);
      expect(controller.sourceCode.contains('-> lead.chorus.rate'), isFalse);

      controller.applyStudioIntentLocally(
        const StudioIntentAddModulator(
          trackId: TrackId(1),
          modulatorType: 'Lfo',
          targetDeviceId: DeviceId(102),
          targetParamId: ParamId(1),
        ),
      );

      expect(controller.sourceCode, contains('-> lead.chorus.rate'));
      expect(
        controller.trackFileSource('main.tona'),
        contains('-> lead.chorus.rate'),
      );

      final chainedTrackEntry =
          controller.store.devicesSlice?.trackDevices
              .where((t) => t.trackId == const TrackId(1))
              .firstOrNull;
      expect(chainedTrackEntry, isNotNull);
      final chorusMod =
          chainedTrackEntry!.modulators
              .where((m) => m.targetDeviceId == const DeviceId(102))
              .firstOrNull;
      expect(chorusMod, isNotNull);
      expect(chorusMod!.targetDeviceId, const DeviceId(102));

      // Test CLAP and VST3 specs in lookupDeviceParamSpecs from catalog (length >= 6)
      final clapSpecs = lookupDeviceParamSpecs(
        'Clap',
        controller.moduleCatalog,
      );
      expect(clapSpecs.length, greaterThanOrEqualTo(6));
      expect(clapSpecs[0].id, 1);
      expect(clapSpecs[0].name.toLowerCase(), 'cutoff');
      expect(clapSpecs[1].id, 2);
      expect(clapSpecs[1].name.toLowerCase(), 'resonance');

      final vstSpecs = lookupDeviceParamSpecs('Vst3', controller.moduleCatalog);
      expect(vstSpecs.length, greaterThanOrEqualTo(6));
      expect(vstSpecs[0].name.toLowerCase(), 'cutoff');
      expect(vstSpecs[1].name.toLowerCase(), 'resonance');

      // Test concise scene presets ordering and labels
      expect(TonaVideoScenePreset.values[5], TonaVideoScenePreset.liquidPlasma);
      expect(
        TonaVideoScenePreset.values[8],
        TonaVideoScenePreset.synthwaveCanyon,
      );
      expect(TonaVideoScenePreset.cyberpunkDefault.label, 'Cyberpunk');
      expect(TonaVideoScenePreset.studioAnalyzer.label, 'Analyzer');
      expect(TonaVideoScenePreset.minimalScope.label, 'Minimal');
      expect(TonaVideoScenePreset.kaleidoMandala.label, 'Kaleido');
      expect(TonaVideoScenePreset.neonTunnel.label, 'Neon Tunnel');
      expect(TonaVideoScenePreset.synthwaveCanyon.label, 'Synthwave');
      expect(TonaVideoSpectrumMode.presetDefault.label, 'Default');
      expect(TonaVideoScopeMode.presetDefault.label, 'Default');
      expect(TonaVideoColorTheme.presetDefault.label, 'Default');
    },
  );
}
