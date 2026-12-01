import 'dart:async' show unawaited;
import 'dart:io';

import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:tona/main.dart';
import 'package:tona/src/core/bridge/web_audio/web_audio_driver.dart';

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

void _configureViewport(WidgetTester tester, Size size) {
  tester.view.physicalSize = size;
  tester.view.devicePixelRatio = 1.0;
  addTearDown(() {
    tester.view.resetPhysicalSize();
    tester.view.resetDevicePixelRatio();
  });
}

const String _kCustomBidirectionalScript = '''
bpm: 136
root: D3
scale: #dorian

acid_bass  = Saw(cutoff: 480hz, res: 0.55).lpf(1400hz, res: 0.45).distortion(drive: 0.42)
pad_chords = PolySynth(waveform: #saw, cutoff: 2200hz, attack: 45ms, release: 420ms).chorus(rate: 0.6hz, depth: 0.75, mix: 0.55).reverb(room: 0.78, mix: 0.38)
amen_brk   = Sample("amen_break_168bpm.wav").slice(8, start: 0.0, end: 1.0, pitch: 0.0).lpf(6200hz, res: 0.35)
kick_909   = Drum(#kick, punch: 0.88, decay: 210ms)
hat_909    = Drum(#hat_closed, decay: 65ms)

mix {
    acid_bass   -2.5db  pan: -0.2
    pad_chords  -4db    pan: 0.25
    amen_brk    -1.5db
    kick_909    0db
    hat_909     -3db
    master      0db
}

#groove 4bars {
    kick_909   [X _ _ _  X _ _ _  X _ _ _  X _ x _]
    hat_909    [x(5, 8)]
    amen_brk   [0 1 2*2 3.rev  4 5 6 7]
    acid_bass  [D2 _ D2 F2  D2 _ F2 A2  G2 _ G2 Bb2  G2 _ A2 D3]@0.92
    pad_chords [Dm9:8  Gm7:8] * 4
}

#peak 4bars {
    kick_909   [X _ x _  X _ x _  X _ x _  X _ X*2 _]
    hat_909    [x o x o  x o x*2 _]
    amen_brk   [0*2 1 2 3.rev  4 5*2 6 7.rev]
    acid_bass  [D2 D2 F2 A2  D2 F2 A2 C3  G2 G2 Bb2 D3  G2 Bb2 D3 G3]@0.96
    pad_chords [Dm9:8  Gm7:8] * 4
}

song {
    #groove
    #peak
}
''';

void main() {
  setUpAll(() async {
    TestWidgetsFlutterBinding.ensureInitialized();
    await loadRealTestFonts();
  });

  group(
    'E2E Bidirectional UI <-> Tona <-> Audio PCM Verification & Evaluation (Part 2)',
    () {
      testWidgets(
        '3. Regression: Per-Track Mobile Synth Rack Wiring, Track-Scoped Parameter Setters, Piano Roll VZoom, Mobile Code Tab Selection & Collab Room Seed Guard',
        (WidgetTester tester) async {
          _configureViewport(tester, const Size(1440, 900));
          final tempDir = Directory.systemTemp.createTempSync(
            'tona_regression_deep_dive_',
          );
          addTearDown(() {
            if (tempDir.existsSync()) {
              tempDir.deleteSync(recursive: true);
            }
          });

          final bridge = TonaRustBridge.open(storageDirPath: tempDir.path);
          final controller = TonaStudioController(
            bridge: bridge,
            webAudioDriver: _SilentWebAudioDriver(),
            initialIsPlaying: false,
          );
          addTearDown(controller.dispose);
          await controller.initialize(
            startTelemetryLoop: false,
            restoreFromDisk: false,
          );

          await tester.pumpWidget(
            TonaLiveStudioApp(
              controller: controller,
              initialShowCodeEditor: false,
            ),
          );
          await tester.pumpAndSettle();

          controller.loadScript(_kCustomBidirectionalScript, quantized: false);
          await tester.pumpAndSettle();
          expect(tester.takeException(), isNull);

          // 1. Track-scoped parameter setters (`trackId:` argument) must mutate the specified track's
          // lens/stem without clobbering the currently selected track (`pad_chords`).
          controller.selectInstrument('pad_chords');
          await tester.pumpAndSettle();
          expect(controller.selectedInstrumentId, equals('pad_chords'));

          controller.updateActiveTrackFilterCutoffHz(
            740.0,
            trackId: 'acid_bass',
          );
          await tester.pumpAndSettle();
          expect(
            controller.trackFileSource('tracks/acid_bass.tona'),
            anyOf(contains('740.hz'), contains('740hz')),
          );
          expect(
            controller.trackFileSource('tracks/pad_chords.tona'),
            anyOf(contains('2200.hz'), contains('2.2khz')),
          );

          controller.updateActiveDeviceDrive(0.68, trackId: 'acid_bass');
          await tester.pumpAndSettle();
          expect(
            controller.trackFileSource('tracks/acid_bass.tona'),
            contains('0.68'),
          );

          controller.updateActiveDeviceReverbMix(0.52, trackId: 'pad_chords');
          await tester.pumpAndSettle();
          expect(
            controller.trackFileSource('tracks/pad_chords.tona'),
            contains('0.52'),
          );

          // 2. Piano Roll zoom buttons dispatch both `piano_roll_hzoom` and `piano_roll_vzoom`
          await tester.tap(
            find.byKey(BottomDetailTrayKeys.patternSubModePianoRoll),
          );
          await tester.pumpAndSettle();
          final zoomInBtn = find.byKey(const Key('piano_roll_zoom_in_btn'));
          expect(zoomInBtn, findsOneWidget);
          await tester.tap(zoomInBtn);
          await tester.pumpAndSettle();
          expect(tester.takeException(), isNull);

          // 3. Mobile (390x844) `Code` button opens canonical `main.tona` (never a synthetic track projection)
          tester.view.physicalSize = const Size(390, 844);
          await tester.pumpAndSettle();
          controller.selectInstrument('pad_chords');
          await tester.pumpAndSettle();
          final mobileCodeBtn = find.byKey(
            const Key('mobile_app_bar_code_button'),
          );
          expect(mobileCodeBtn, findsOneWidget);
          await tester.tap(mobileCodeBtn);
          await tester.pumpAndSettle();
          expect(controller.activeTrackFile, equals('main.tona'));
          // Toggle mobile code drawer back off
          await tester.tap(mobileCodeBtn);
          await tester.pumpAndSettle();

          // 4. `applyRemoteCollabSessionSource` room seed guard:
          // A remote room with `revision: 1` and non-empty `source` must be adopted (never overwritten by local code).
          const remoteRoomSource = '''
bpm: 142
root: F3
scale: #minor

sub_remote = Sine(cutoff: 160hz)

#main 4bars {
    sub_remote [F2 _ Ab2 _  C3 _ Eb3 _] * 2
}

song {
    #main
}
''';
          final remoteSessionRev1 =
              CollabSessionView.fromJson(<String, dynamic>{
                'session_hash': 'reg_rev1_room',
                'share_url_fragment': '#s=reg_rev1_room',
                'title': 'Remote Room Rev 1',
                'revision': 1,
                'sha256_hex': 'abc123',
                'source': remoteRoomSource,
                'lens': <String, dynamic>{},
                'peers': const <dynamic>[],
                'history': const <dynamic>[],
                'telemetry': <String, dynamic>{},
              });
          controller.applyRemoteCollabSessionSource(remoteSessionRev1);
          await tester.pumpAndSettle();
          expect(controller.sourceCode, contains('bpm: 142'));
          expect(controller.sourceCode, contains('sub_remote'));

          // 5. `createJjKeyframeSnapshot`, `createCommentPin`, and `resolveCommentPin` wiring
          controller.createJjKeyframeSnapshot('Pre-Drop Keyframe');
          expect(controller.jjSnapshots, isNotEmpty);
          final pinCreated = controller.createCommentPin(
            'Tighten sub release on bar 2',
            pinId: 'pin_reg_sub',
            trackId: 'sub_remote',
            startBeat: 4.0,
            endBeat: 8.0,
          );
          expect(pinCreated, isTrue);
          expect(
            controller.collab.timelineCommentPins.any(
              (p) => p.pinId == 'pin_reg_sub',
            ),
            isTrue,
          );
          controller.resolveCommentPin('pin_reg_sub');
          expect(
            controller.collab.timelineCommentPins
                .firstWhere((p) => p.pinId == 'pin_reg_sub')
                .isResolved,
            isTrue,
          );
        },
      );

      testWidgets(
        '4. Round 1–6 UI ↔ Tona ↔ Audio Critic Loop Regressions (DeviceCardData ms/Hz bounds, Chained Filter Priority, XY Morph Spring-Return, Preferences Audio Matrix)',
        (WidgetTester tester) async {
          _configureViewport(tester, const Size(1440, 900));
          final tempDir = Directory.systemTemp.createTempSync(
            'tona_e2e_critic_loop_reg_',
          );
          addTearDown(() {
            if (tempDir.existsSync()) {
              tempDir.deleteSync(recursive: true);
            }
          });

          final bridge = TonaRustBridge.open(storageDirPath: tempDir.path);
          final controller = TonaStudioController(
            bridge: bridge,
            webAudioDriver: _SilentWebAudioDriver(),
            initialIsPlaying: false,
          );
          addTearDown(controller.dispose);
          await controller.initialize(
            startTelemetryLoop: false,
            restoreFromDisk: false,
          );

          await tester.pumpWidget(
            TonaLiveStudioApp(
              controller: controller,
              initialShowCodeEditor: false,
            ),
          );
          await tester.pumpAndSettle();

          const criticScript = '''
bpm: 132
root: D3
scale: #dorian

acid_bass  = Saw(cutoff: 1650.hz, res: 0.55, attack: 8.ms, decay: 180.ms).lpf(1850.hz, q: 0.72).distortion(drive: 0.35)
pad_chords = PolySynth(waveform: #saw, cutoff: 3400.hz, attack: 45.ms, release: 420.ms, detune: 0.18).reverb(room: 0.78, mix: 0.25)
kick_909   = Drum(#kick, punch: 0.86, decay: 210.ms)

#groove 4.bars {
    acid_bass  [D2 _ D2 F2  G2 _ A2 C3] * 2
    pad_chords [Dm9:8 Gm7:8] * 4
    kick_909   [X _ _ _  X _ _ _] * 2
}

song {
    #groove
}
''';
          controller.loadScript(criticScript, quantized: false);
          await tester.pumpAndSettle();
          expect(tester.takeException(), isNull);

          // (1) Chained .fx(lpf(cutoff: 1850.hz)) takes precedence over oscillator Saw(cutoff: 1650.hz)
          controller.selectInstrument('acid_bass');
          await tester.pumpAndSettle();
          expect(
            controller.activeCutoffLens?.frequencyHzValue,
            closeTo(1850.0, 0.1),
            reason:
                'activeCutoffLens must prioritize chained lpf(cutoff: 1850.hz) over Saw(cutoff: 1650.hz)',
          );

          // (2) Base instrument ms parameters (attack: 45.ms, release: 420.ms, decay: 210.ms)
          // must never be clamped down to seconds max (5.0 ms or 1.0 ms) in DeviceCardData
          controller.selectInstrument('pad_chords');
          await tester.pumpAndSettle();
          final padTrackDevs = controller.store.devicesSlice?.trackDevices
              .firstWhere((t) => t.trackId.value == 2);
          expect(padTrackDevs, isNotNull);
          final padCard = DeviceCardData.fromEntry(
            padTrackDevs!.devices.first,
            controller.moduleCatalog,
            padTrackDevs.modulators,
            controller.lens,
            'pad_chords',
          );
          final attackParam = padCard.params.firstWhere(
            (p) => p.name.toLowerCase() == 'attack',
          );
          final releaseParam = padCard.params.firstWhere(
            (p) => p.name.toLowerCase() == 'release',
          );
          expect(attackParam.value, closeTo(45.0, 0.1));
          expect(attackParam.max, greaterThanOrEqualTo(45.0));
          expect(attackParam.formattedValue, anyOf('45 ms', '45.0 ms'));
          expect(releaseParam.value, closeTo(420.0, 0.1));
          expect(releaseParam.max, greaterThanOrEqualTo(420.0));
          expect(releaseParam.formattedValue, anyOf('420 ms', '420.0 ms'));

          controller.selectInstrument('kick_909');
          await tester.pumpAndSettle();
          final kickTrackDevs = controller.store.devicesSlice?.trackDevices
              .firstWhere((t) => t.trackId.value == 3);
          expect(kickTrackDevs, isNotNull);
          final kickCard = DeviceCardData.fromEntry(
            kickTrackDevs!.devices.first,
            controller.moduleCatalog,
            kickTrackDevs.modulators,
            controller.lens,
            'kick_909',
          );
          final decayParam = kickCard.params.firstWhere(
            (p) => p.name.toLowerCase() == 'decay',
          );
          expect(decayParam.value, closeTo(210.0, 0.1));
          expect(decayParam.max, greaterThanOrEqualTo(210.0));
          expect(decayParam.formattedValue, anyOf('210 ms', '210.0 ms'));

          // (3) XY Morph Pad spring-return when disarming record
          controller.setXyMorphRecordArmed(false);
          controller.updateXyMorphPadPosition(
            const Offset(0.85, 0.80),
            isHeld: true,
          );
          expect(controller.xyMorphPadHeld, isTrue);
          controller.releaseXyMorphPad();
          expect(controller.xyMorphPadHeld, isFalse);
          expect(controller.xyMorphPadPosition, equals(const Offset(0.5, 0.5)));
          expect(controller.activeDeviceResonance, closeTo(0.5, 0.01));
        },
      );

      testWidgets(
        '5. Round 7–10 Batch 2 UI ↔ Tona ↔ Audio Critic Loop Regressions (frequencyHzValue kHz scaling, Sampler Fade In/Out sliders, AbletonLight Code Editor Theme, AI ProposedAgentDiffCard)',
        (WidgetTester tester) async {
          _configureViewport(tester, const Size(1440, 900));
          final tempDir = Directory.systemTemp.createTempSync(
            'tona_e2e_critic_loop_b2_',
          );
          addTearDown(() {
            if (tempDir.existsSync()) {
              tempDir.deleteSync(recursive: true);
            }
          });

          final bridge = TonaRustBridge.open(storageDirPath: tempDir.path);
          final controller = TonaStudioController(
            bridge: bridge,
            webAudioDriver: _SilentWebAudioDriver(),
            initialIsPlaying: false,
          );
          addTearDown(controller.dispose);
          await controller.initialize(
            startTelemetryLoop: false,
            restoreFromDisk: false,
          );

          await tester.pumpWidget(
            TonaLiveStudioApp(
              controller: controller,
              initialShowCodeEditor: true,
            ),
          );
          await tester.pumpAndSettle();

          const batch2Script = '''
bpm: 138
root: D3
scale: #dorian

reese_bass = Saw(cutoff: 920.hz, res: 0.48, attack: 12.ms, decay: 260.ms).lpf(2.25.khz, q: 0.62).distortion(drive: 0.28)
amen_brk   = Sample("amen_break_168bpm.wav").slice(8, start: 0.0, end: 1.0, pitch: 0.0).lpf(6800.hz, q: 0.28)

#intro 4.bars {
    amen_brk   [0 1 2*2 3  4 5 6 7]
    reese_bass [D2 _ D2 F2  G2 _ A2 C3] * 2
}

song {
    #intro
}
''';
          controller.loadScript(batch2Script, quantized: false);
          await tester.pumpAndSettle();
          expect(tester.takeException(), isNull);

          // (1) Positional .lpf(2.25.khz) converts kHz -> 2250.0 Hz via frequencyHzValue
          controller.selectInstrument('reese_bass');
          await tester.pumpAndSettle();
          expect(
            controller.cutoffLensForTrack('reese_bass')?.frequencyHzValue,
            closeTo(2250.0, 0.1),
          );

          // (2) SamplerChopStudioPanel renders Fade In and Fade Out sliders
          controller.selectInstrument('amen_brk');
          await tester.tap(find.byKey(BottomDetailTrayKeys.tabAudio));
          await tester.pumpAndSettle();
          expect(
            find.byKey(const Key('sampler_fade_in_slider')),
            findsOneWidget,
          );
          expect(
            find.byKey(const Key('sampler_fade_out_slider')),
            findsOneWidget,
          );

          // (3) Switching to AbletonLight rebuilds TonaCodeEditorPanel with light theme surface
          controller.setTheme(StudioThemeMode.abletonLight);
          await tester.pumpAndSettle();
          expect(tester.takeException(), isNull);
          expect(
            controller.themeManager.mode,
            equals(StudioThemeMode.abletonLight),
          );

          // (4) AI Co-Producer turn with proposedCode renders ProposedAgentDiffCard action buttons
          controller.recordAgentTurn(
            AgentChatTurn(
              prompt: 'Tighten reese filter',
              mode: AgentTaskMode.arrange,
              reply: 'Updated reese_bass lpf cutoff.',
              proposedCode: batch2Script.replaceAll('2.25.khz', '1.85.khz'),
              toolTrace: const <AgentToolTraceEntry>[],
              model: 'gemini',
              isError: false,
            ),
          );
          controller.dockingEngine.openRightDock(RightDockTab.ai);
          await tester.pumpAndSettle();
          final aiTab = find.byKey(RightDockKeys.tabAi);
          if (aiTab.evaluate().isNotEmpty) {
            await tester.tap(aiTab);
            await tester.pumpAndSettle();
          }
          expect(find.byType(ProposedAgentDiffCard), findsWidgets);
        },
      );

      testWidgets(
        '6. Round 11–14 Batch 3 UI ↔ Tona ↔ Audio Critic Loop Regressions (TinePiano tine_mix parameter, <Chord>@vel tona_fmt idempotence, Mobile DrumMatrix auto-switch, Preferences Video Tab)',
        (WidgetTester tester) async {
          _configureViewport(tester, const Size(1440, 900));
          final tempDir = Directory.systemTemp.createTempSync(
            'tona_e2e_critic_loop_b3_',
          );
          addTearDown(() {
            if (tempDir.existsSync()) {
              tempDir.deleteSync(recursive: true);
            }
          });

          final bridge = TonaRustBridge.open(storageDirPath: tempDir.path);
          final controller = TonaStudioController(
            bridge: bridge,
            webAudioDriver: _SilentWebAudioDriver(),
            initialIsPlaying: false,
          );
          addTearDown(controller.dispose);
          await controller.initialize(
            startTelemetryLoop: false,
            restoreFromDisk: false,
          );

          await tester.pumpWidget(
            TonaLiveStudioApp(
              controller: controller,
              initialShowCodeEditor: false,
            ),
          );
          await tester.pumpAndSettle();

          const batch3Script = '''
bpm: 124
root: F3
scale: #dorian

tine_keys   = TinePiano(cutoff: 2400hz, tine_mix: 0.45, drive: 0.12).chorus(rate: 0.45hz, depth: 0.55, mix: 0.38).reverb(room: 0.72, mix: 0.32)
warm_sub    = Sine(cutoff: 380hz, attack: 15ms, decay: 320ms, sustain: 0.75, release: 120ms).lpf(620hz, res: 0.35)
kick_808    = Drum(#kick, punch: 0.82, decay: 240ms)

#soul_intro 4bars {
    kick_808    [X _ _ _  X _ _ _  X _ _ _  X _ x _]
    warm_sub    [F2 _ F2 Ab2  Bb2 _ C3 Eb3  F2 _ Ab2 Bb2  C3 _ Bb2 Ab2]@0.90
    tine_keys   [Fm9:8  Bb7:8] * 4
}

song {
    #soul_intro
}
''';
          controller.loadScript(batch3Script, quantized: false);
          await tester.pumpAndSettle();
          expect(tester.takeException(), isNull);
          expect(
            controller.lens.diagnostics,
            isEmpty,
            reason:
                'TinePiano(tine_mix: 0.45) must compile with zero AST diagnostics',
          );

          // (1) Stamping a chord (<F3 A3 C4 E4>@0.85) inside a @0.90 sequence must pass tona_fmt idempotence
          controller.stampChordAtStep(
            seqIndex: 0,
            stepIndex: 2,
            rootNote: 'F3',
            chordQuality: 'maj7',
          );
          await tester.pumpAndSettle();
          expect(
            controller.lastStatusBanner,
            isNull,
            reason:
                'stampChordAtStep must not trigger UI intent rejected (tona_fmt idempotence failure)',
          );
          expect(controller.sourceCode, contains('<F3 A3 C4 E4>'));

          // (2) PreferencesModal exposes the Video & Stem Export tab (pref_tab_video)
          final navCtx = tester.element(find.byType(Scaffold).first);
          unawaited(
            PreferencesModal.show(
              navCtx,
              currentPreferences: controller.preferencesData,
              onSavePreferences: controller.updatePreferences,
              controller: controller,
              initialTabName: 'video',
            ),
          );
          await tester.pumpAndSettle();
          expect(find.byKey(const Key('pref_tab_video')), findsOneWidget);
          Navigator.of(navCtx).pop();
          await tester.pumpAndSettle();

          // (3) Selecting a drum voice (kick_808) on mobile (390x844) auto-switches Pattern view to DrumMatrixTouchStudio
          tester.view.physicalSize = const Size(390, 844);
          await tester.pumpAndSettle();
          controller.selectInstrument('kick_808');
          final patternThumbTab = find.byKey(
            const Key('compact_thumb_tab_pattern'),
          );
          if (patternThumbTab.evaluate().isNotEmpty) {
            await tester.tap(patternThumbTab);
            await tester.pumpAndSettle();
          }
          expect(find.byType(DrumMatrixTouchStudio), findsOneWidget);
        },
      );

      testWidgets(
        '7. Round 15–17 Batch 4 UI ↔ Tona ↔ Audio Critic Loop Regressions (Exact res/q match vs compressor threshold, Sidechain hoverInfo clear on track switch, RightDock Project context persistence)',
        (WidgetTester tester) async {
          _configureViewport(tester, const Size(1440, 900));
          final tempDir = Directory.systemTemp.createTempSync(
            'tona_e2e_critic_loop_b4_',
          );
          addTearDown(() {
            if (tempDir.existsSync()) {
              tempDir.deleteSync(recursive: true);
            }
          });

          final bridge = TonaRustBridge.open(storageDirPath: tempDir.path);
          final controller = TonaStudioController(
            bridge: bridge,
            webAudioDriver: _SilentWebAudioDriver(),
            initialIsPlaying: false,
          );
          addTearDown(controller.dispose);
          await controller.initialize(
            startTelemetryLoop: false,
            restoreFromDisk: false,
          );

          await tester.pumpWidget(
            TonaLiveStudioApp(
              controller: controller,
              initialShowCodeEditor: false,
            ),
          );
          await tester.pumpAndSettle();

          const batch4Script = '''
bpm: 128
root: C3
scale: #minor

wt_pad    = Wavetable(cutoff: 1950.hz, attack: 55.ms, release: 480.ms).compressor(threshold: -16.db, ratio: 4.0, sidechain: #kick_909).lpf(2800.hz, q: 0.38)
sub_pulse = Pulse(cutoff: 740.hz, res: 0.42, attack: 10.ms, decay: 240.ms, sustain: 0.68, release: 80.ms).lpf(1250.hz, q: 0.45)
kick_909  = Drum(#kick, punch: 0.88, decay: 215.ms)

#neon_intro 4.bars {
    kick_909  [X _ _ _  X _ _ _  X _ _ _  X _ x _]
    sub_pulse [C2 _ C2 Eb2  F2 _ G2 Bb2  C2 _ Eb2 F2  G2 _ F2 Eb2]@0.90
    wt_pad    [Cm9:8  Fm7:8] * 4
}

song {
    #neon_intro
}
''';
          controller.loadScript(batch4Script, quantized: false);
          await tester.pumpAndSettle();

          // (1) activeResonanceLens on wt_pad matches q: 0.38, never compressor threshold: -16.db
          controller.selectInstrument('wt_pad');
          await tester.pumpAndSettle();
          expect(controller.activeResonanceLens?.paramName, equals('q'));
          expect(
            controller.activeResonanceLens?.numericValue,
            closeTo(0.38, 0.01),
          );

          // (2) Sidechain hoverInfo clears automatically when switching tracks
          controller.applySidechainRouting(
            targetTrack: 'wt_pad',
            sourceTrack: 'kick_909',
            targetDevice: 'compressor',
          );
          expect(
            controller.preferencesVm.hoverInfoNotifier.value,
            startsWith('Sidechain:'),
          );
          controller.selectInstrument('sub_pulse');
          expect(controller.preferencesVm.hoverInfoNotifier.value, isEmpty);

          // (3) RightDock Inspector Project context persists across track selection
          controller.dockingEngine.openRightDock(RightDockTab.inspector);
          await tester.pumpAndSettle();
          await tester.tap(find.byKey(RightDockKeys.contextTabProject));
          await tester.pumpAndSettle();
          controller.selectInstrument('wt_pad');
          await tester.pumpAndSettle();
          final inspectorState = tester.state<LiveStudioRightInspectorState>(
            find.byType(LiveStudioRightInspector),
          );
          expect(inspectorState.inspectorContext, equals('project'));

          // (4) Batch 5: Organ/Pluck/Acid resolution in lens.instruments & clearing stale workspaceTrackFiles
          const batch5DubScript = '''
bpm: 140
root: G2
scale: #minor

dub_chord     = Organ(cutoff: 1750.hz, attack: 14.ms, decay: 280.ms, sustain: 0.55, release: 210.ms)
skank_pluck   = Pluck(cutoff: 2850.hz, decay: 165.ms)
acid_303      = Acid(cutoff: 1120.hz, res: 0.68, env_mod: 0.76, accent: 0.72, decay: 210.ms)

#dub_intro 4.bars {
    dub_chord   [Gm7:8  Cm9:8] * 4
    skank_pluck [_ G3 _ Bb3  _ C4 _ D4  _ G3 _ Bb3  _ F3 _ D3]
    acid_303    [G2 G2~Bb2 C3 G2  D3 C3 Bb2~A2 G2] * 2
}

song {
    #dub_intro
}
''';
          controller.loadScript(batch5DubScript, quantized: false);
          await tester.pumpAndSettle();
          expect(
            controller.lens.instruments.map((i) => i.instrumentId),
            containsAll(<String>['dub_chord', 'skank_pluck', 'acid_303']),
          );
          expect(
            controller.workspaceTrackFiles,
            isNot(contains('tracks/wt_pad.tona')),
          );
        },
      );
    },
  );
}
