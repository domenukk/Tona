import 'dart:io';

import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:tona/main.dart';
import 'package:tona/src/core/bridge/web_audio/web_audio_driver.dart';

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

const String _kCustomBidirectionalScript = '''
bpm: 136
root: D3
scale: #dorian

acid_bass  = Saw(cutoff: 480hz, res: 0.55).lpf(1400hz, q: 0.45).distortion(drive: 0.42)
pad_chords = PolySynth(waveform: #saw, cutoff: 2200hz, attack: 45ms, release: 420ms).chorus(rate: 0.6hz, depth: 0.75, mix: 0.55).reverb(room: 0.78, mix: 0.38)
amen_brk   = Sample("amen_break_168bpm.wav").slice(8, start: 0.0, end: 1.0, pitch: 0.0).lpf(6200hz, q: 0.35)
kick_909   = Drum(#kick, punch: 0.88, decay: 210ms)
hat_909    = Drum(#hat_closed, decay: 65ms)

mix {
    acid_bass   -2.5db pan: -0.20
    pad_chords  -4.0db pan: 0.25
    amen_brk    -1.5db
    kick_909    0db
    hat_909     -3.0db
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

  group('E2E Bidirectional UI <-> Tona <-> Audio PCM Verification & Evaluation', () {
    testWidgets(
      '1. UI Changes -> Tona (main.tona & tracks/<lane>.tona) -> Rendered Audio PCM',
      (WidgetTester tester) async {
        _configureViewport(tester, const Size(1440, 900));
        final tempDir = Directory.systemTemp.createTempSync(
          'tona_e2e_ui_to_vs_audio_',
        );
        addTearDown(() {
          if (tempDir.existsSync()) {
            tempDir.deleteSync(recursive: true);
          }
        });

        final bridge = TonaRustBridge.open(storageDirPath: tempDir.path);
        expect(bridge.isNativeFfiBound, isTrue);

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
        controller.loadScript(kCompactSixTrackGrooveScript, quantized: false);

        await tester.pumpWidget(
          TonaLiveStudioApp(
            controller: controller,
            initialShowCodeEditor: false,
          ),
        );
        await tester.pumpAndSettle();

        // (a) Transport BPM & Scale/Root -> .tona & Audio PCM
        final beforeTransport = await controller.bridge.renderAudioOffline(
          script: controller.sourceCode,
          durationSeconds: 2.0,
        );
        expect(beforeTransport.isNonSilent, isTrue);

        controller.setBpm(148.0);
        controller.setProjectRootNote('F#3');
        controller.selectMusicalScale('dorian');
        await tester.pumpAndSettle();

        expect(controller.sourceCode, contains('bpm: 148'));
        expect(controller.sourceCode, contains('root: F#3'));
        expect(controller.sourceCode, contains('scale: #dorian'));

        // Remove `macro filter` before testing static `lead.cutoff` -> PCM RMS so the macro range does not override `lead.cutoff` at runtime (M41.6)
        if (controller.sourceCode.contains('macro filter')) {
          controller.loadScript(
            controller.sourceCode
                .split('\n')
                .where((l) => !l.trimLeft().startsWith('macro filter'))
                .join('\n'),
            quantized: false,
          );
          await tester.pumpAndSettle();
        }

        // (b) Device Rack Knob & Effect Insertion -> .tona & Audio PCM
        // Verify cutoff PCM delta on `sub` (unautomated static cutoff: 145hz -> 3200hz)
        // and verify AST + track-file sync on `lead` (260hz) and `.distort()` on `sub`.
        controller.selectInstrument('sub');
        await tester.pumpAndSettle();
        controller.updateActiveTrackFilterCutoffHz(145.0);
        await tester.pumpAndSettle();
        final subBeforeCutoff = await controller.bridge.renderAudioOffline(
          script: controller.sourceCode,
          durationSeconds: 2.0,
          trackId: 'sub',
        );
        expect(subBeforeCutoff.rmsLeft, greaterThan(0.01));

        controller.updateActiveTrackFilterCutoffHz(3200.0);
        await tester.pumpAndSettle();

        final subAfterCutoff = await controller.bridge.renderAudioOffline(
          script: controller.sourceCode,
          durationSeconds: 2.0,
          trackId: 'sub',
        );
        expect(subAfterCutoff.rmsLeft, greaterThan(0.001));
        expect(
          (subBeforeCutoff.rmsLeft - subAfterCutoff.rmsLeft).abs(),
          greaterThan(0.002),
          reason:
              'Raising sub filter cutoff from 145hz to 3200hz must measurably change rendered PCM RMS',
        );

        controller.selectInstrument('lead');
        await tester.pumpAndSettle();
        controller.updateActiveTrackFilterCutoffHz(260.0);
        controller.insertEffect(
          instrumentId: 'sub',
          effectModule: 'Distortion',
        );
        await tester.pumpAndSettle();

        expect(
          controller.sourceCode,
          anyOf(contains('260.hz'), contains('260hz')),
        );
        expect(
          controller.trackFileSource('tracks/lead.tona'),
          anyOf(contains('260.hz'), contains('260hz')),
        );
        expect(controller.sourceCode, contains('.distort('));
        expect(
          controller.trackFileSource('tracks/sub.tona'),
          contains('.distort('),
        );

        // (c) Mixer Volume, Pan & Mute -> .tona mix {} & Stereo Audio PCM
        final subBeforeMix = await controller.bridge.renderAudioOffline(
          script: controller.sourceCode,
          durationSeconds: 2.0,
          trackId: 'sub',
        );
        expect(subBeforeMix.rmsLeft, greaterThan(0.01));

        controller.updateTrackVolume('sub', -12.0);
        controller.updateTrackPan('lead', 0.75);
        controller.toggleTrackMute('kick');
        await tester.pumpAndSettle();

        expect(
          controller.sourceCode.contains('-12.db') ||
              controller.sourceCode.contains('-12.0.db') ||
              controller.sourceCode.contains('-12db'),
          isTrue,
        );
        expect(controller.sourceCode, contains('pan: 0.75'));
        expect(controller.sourceCode, contains('mute'));
        expect(
          controller.trackFileSource('tracks/sub.tona').contains('-12.db') ||
              controller
                  .trackFileSource('tracks/sub.tona')
                  .contains('-12.0.db') ||
              controller.trackFileSource('tracks/sub.tona').contains('-12db'),
          isTrue,
        );
        expect(
          controller.trackFileSource('tracks/lead.tona'),
          contains('pan: 0.75'),
        );
        expect(
          controller.trackFileSource('tracks/kick.tona'),
          contains('mute'),
        );

        final subAfterMix = await controller.bridge.renderAudioOffline(
          script: controller.sourceCode,
          durationSeconds: 2.0,
          trackId: 'sub',
        );
        expect(
          subAfterMix.rmsLeft,
          lessThan(subBeforeMix.rmsLeft * 0.6),
          reason: 'Setting sub volume to -12 dB must reduce rendered sub RMS',
        );

        // (d) Piano Roll & Drum Matrix Edits -> .tona & 0 compile diagnostics
        controller.setDrumEuclidean(patternIndex: 2, hits: 6, steps: 8);
        controller.stampChordAtStep(
          seqIndex: 0,
          stepIndex: 0,
          rootNote: 'F#2',
          chordQuality: 'm9',
        );
        await tester.pumpAndSettle();

        expect(
          controller.sourceCode,
          anyOf(contains('.euclid(6, 8)'), contains('[x(6, 8)]')),
        );
        expect(controller.sourceCode, contains('<F#2'));
        expect(controller.lens.diagnostics, isEmpty);

        // (e) Adding a Lane -> .tona Lane Files
        controller.addTrack('arp_synth', moduleType: 'PolySynth');
        await tester.pumpAndSettle();
        expect(
          controller.workspaceTrackFiles,
          contains('tracks/arp_synth.tona'),
        );
        expect(
          controller.trackFileSource('tracks/arp_synth.tona').trim(),
          isNotEmpty,
        );
      },
    );

    testWidgets(
      '2. Tona Changes (main.tona & tracks/<lane>.tona) -> Full UI State & Widget Reflection + Audio PCM + 8 Multi-Surface Screenshots',
      (WidgetTester tester) async {
        _configureViewport(tester, const Size(1440, 900));
        final tempDir = Directory.systemTemp.createTempSync(
          'tona_e2e_vs_to_ui_audio_',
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
        controller.loadScript(kCompactSixTrackGrooveScript, quantized: false);

        await tester.pumpWidget(
          TonaLiveStudioApp(
            controller: controller,
            initialShowCodeEditor: true,
          ),
        );
        await tester.pumpAndSettle();

        // Load rich custom .tona script
        controller.loadScript(_kCustomBidirectionalScript, quantized: false);
        await tester.pumpAndSettle();
        expect(tester.takeException(), isNull);
        expect(
          controller.lens.diagnostics,
          isEmpty,
          reason: controller.lens.diagnostics
              .map((d) => '${d.severity}:${d.line}:${d.message}')
              .join(' | '),
        );

        // 1. Verify Transport UI state
        expect(controller.bpm, closeTo(136.0, 0.01));
        expect(controller.transport.bpm, closeTo(136.0, 0.01));
        expect(controller.lens.root, equals('D3'));
        expect(controller.lens.scale.replaceFirst('#', ''), equals('dorian'));

        // 2. Verify Code Editor Tabs (canonical main.tona for single-file songs, 0 stale starter tabs)
        expect(controller.workspaceTrackFiles, equals(<String>['main.tona']));
        expect(
          controller.workspaceTrackFiles.contains('tracks/sub.tona'),
          isFalse,
        );
        expect(
          controller.workspaceTrackFiles.contains('tracks/clap.tona'),
          isFalse,
        );

        // 3. Verify Timeline Lanes & Clips
        expect(
          controller.arrangementTrackStrips.map((s) => s.trackId).toList(),
          equals(<String>[
            'acid_bass',
            'pad_chords',
            'amen_brk',
            'kick_909',
            'hat_909',
          ]),
        );
        expect(controller.arrangementClips.length, greaterThanOrEqualTo(8));
        final padClips = controller.clipsForTrack('pad_chords');
        expect(padClips, isNotEmpty);
        expect(padClips.first.label, contains('Dm9'));
        final amenClips = controller.clipsForTrack('amen_brk');
        expect(amenClips, isNotEmpty);
        expect(amenClips.first.label, contains('amen_brk [0 1 2*2 3.rev]'));
        expect(amenClips.first.label.contains('[_ x'), isFalse);

        // 4. Verify Mixer ViewModel state from mix {} block
        final acidStrip = controller.arrangementTrackStrips.firstWhere(
          (s) => s.trackId == 'acid_bass',
        );
        final padStrip = controller.arrangementTrackStrips.firstWhere(
          (s) => s.trackId == 'pad_chords',
        );
        expect(acidStrip.volumeDb, closeTo(-2.5, 0.05));
        expect(acidStrip.pan, closeTo(-0.20, 0.02));
        expect(padStrip.volumeDb, closeTo(-4.0, 0.05));
        expect(padStrip.pan, closeTo(0.25, 0.02));

        // 5. Verify Device Rack slices for acid_bass (Saw, LPF, Distortion) and pad_chords (PolySynth, Chorus, Reverb)
        controller.selectTrackByIndex(0);
        await tester.pumpAndSettle();
        final track1Devices =
            controller.store.devicesSlice?.trackDevices
                .where((t) => t.trackId.value == 1)
                .firstOrNull;
        expect(track1Devices, isNotNull);
        expect(
          track1Devices!.devices.map((d) => d.deviceType).toList(),
          equals(<String>['Saw', 'LPF', 'Drive']),
        );

        controller.selectTrackByIndex(1);
        await tester.pumpAndSettle();
        final track2Devices =
            controller.store.devicesSlice?.trackDevices
                .where((t) => t.trackId.value == 2)
                .firstOrNull;
        expect(track2Devices, isNotNull);
        expect(
          track2Devices!.devices.map((d) => d.deviceType).toList(),
          equals(<String>['PolySynth', 'Chorus', 'Reverb']),
        );

        // 6. Verify Piano Roll, Drum Matrix (excludes sampler amen_brk) & Sampler Chop lenses
        expect(
          controller.lens.melodicSequences.length,
          greaterThanOrEqualTo(4),
        );
        expect(controller.lens.drumPatterns.length, equals(4));
        expect(
          controller.lens.drumPatterns.any((d) => d.instrumentId == 'amen_brk'),
          isFalse,
        );
        expect(controller.detailEditor.sampleChops, isNotEmpty);
        expect(
          controller.detailEditor.sampleChops.first.instrumentId,
          equals('amen_brk'),
        );
        expect(controller.detailEditor.sampleChops.first.sliceCount, equals(8));

        // 7. Edit tracks/acid_bass.tona stem file directly and verify merge into main.tona + Mixer + Audio PCM
        final acidAudioBefore = await controller.bridge.renderAudioOffline(
          script: controller.sourceCode,
          durationSeconds: 2.0,
          trackId: 'acid_bass',
        );
        expect(acidAudioBefore.rmsLeft, greaterThan(0.01));

        controller.selectTrackFile('tracks/acid_bass.tona');
        await tester.pumpAndSettle();
        expect(
          controller.activeFileSourceCode,
          anyOf(
            contains('acid_bass = Saw(cutoff: 480.hz'),
            contains('acid_bass = Saw(cutoff: 480hz'),
          ),
        );

        final editedAcidStem = controller.activeFileSourceCode
            .replaceFirst('cutoff: 480.hz', 'cutoff: 920.hz')
            .replaceFirst('cutoff: 480hz', 'cutoff: 920hz')
            .replaceFirst('-2.5.db', '-5.0.db')
            .replaceFirst('-2.5db', '-5db');
        controller.updateActiveFileSourceCode(editedAcidStem);
        await tester.pumpAndSettle();

        expect(
          controller.sourceCode,
          anyOf(contains('cutoff: 920.hz'), contains('cutoff: 920hz')),
        );
        expect(
          controller.sourceCode.contains('-5.db') ||
              controller.sourceCode.contains('-5.0.db') ||
              controller.sourceCode.contains('-5db'),
          isTrue,
        );
        final updatedAcidStrip = controller.arrangementTrackStrips.firstWhere(
          (s) => s.trackId == 'acid_bass',
        );
        expect(updatedAcidStrip.volumeDb, closeTo(-5.0, 0.05));

        final acidAudioAfter = await controller.bridge.renderAudioOffline(
          script: controller.sourceCode,
          durationSeconds: 2.0,
          trackId: 'acid_bass',
        );
        expect(acidAudioAfter.rmsLeft, greaterThan(0.01));
        expect(
          (acidAudioBefore.rmsLeft - acidAudioAfter.rmsLeft).abs(),
          greaterThan(0.002),
          reason:
              'Editing tracks/acid_bass.tona (cutoff 480->920.hz and -2.5->-5.0.db) must measurably change rendered PCM',
        );

        // --- Multi-Surface UI State Verification ---

        // Surface 1: 1440x900 Desktop Arrange + Code Drawer (tracks/acid_bass.tona) + Split Bottom Tray
        await tester.tap(
          find.byKey(BottomDetailTrayKeys.patternSubModePianoRoll),
        );
        await tester.pumpAndSettle();

        // Surface 2: 1440x900 Desktop Devices tab (pad_chords: PolySynth, Chorus, Reverb)
        controller.setCodeDrawerVisible(false);
        controller.selectTrackByIndex(1);
        await tester.pumpAndSettle();
        await tester.tap(find.byKey(BottomDetailTrayKeys.tabDevices));
        await tester.pumpAndSettle();

        // Surface 3: 1440x900 Desktop Mix Console view (toggle Sends & I/O to inspect device slots & routing)
        await tester.tap(find.byKey(AppConstants.inPlaceMixerToggleKey));
        await tester.pumpAndSettle();
        await tester.tap(find.byKey(const Key('mixer_toggle_advanced_io_btn')));
        await tester.pumpAndSettle();
        final acidMixerSlots = find.byKey(
          const Key('mixer_device_slots_acid_bass'),
        );
        expect(acidMixerSlots, findsOneWidget);
        expect(
          find.descendant(of: acidMixerSlots, matching: find.text('Saw')),
          findsOneWidget,
        );
        expect(
          find.descendant(of: acidMixerSlots, matching: find.text('LPF')),
          findsOneWidget,
        );
        expect(find.text('Main Out'), findsAtLeastNWidgets(1));

        // Switch back from Mix Console to Arrange
        await tester.tap(find.byKey(AppConstants.inPlaceMixerToggleKey));
        await tester.pumpAndSettle();

        // Surface 4: 1440x900 Desktop Audio (SamplerChopStudioPanel for amen_brk 8 slices) + Left Browser
        controller.selectInstrument('amen_brk');
        controller.dockingEngine.setLeftCollapsed(false);
        await tester.pumpAndSettle();
        expect(controller.activeTrackFile, equals('main.tona'));
        await tester.tap(find.byKey(BottomDetailTrayKeys.tabAudio));
        await tester.pumpAndSettle();
        expect(find.text('Beats'), findsOneWidget);

        // Surface 5: 1440x900 Desktop Live Launcher & XY Morph Pad
        controller.dockingEngine.setLeftCollapsed(true);
        controller.toggleArrangementSessionMode();
        await tester.pumpAndSettle();

        // Return to Arrangement mode
        controller.toggleArrangementSessionMode();
        await tester.pumpAndSettle();

        // Surface 6: 1440x900 Desktop Video Stage (via Bottom Detail More menu) + Right Inspector
        if (find.byKey(BottomDetailTrayKeys.tabVideo).evaluate().isEmpty) {
          await tester.tap(find.byKey(const Key('bottom_detail_more_menu')));
          await tester.pumpAndSettle();
        }
        await tester.tap(find.byKey(BottomDetailTrayKeys.tabVideo));
        await tester.pumpAndSettle();
        controller.dockingEngine.openRightDock(RightDockTab.inspector);
        await tester.pumpAndSettle();

        // Close right dock and switch BottomDetailTray back to Pattern (Drum Matrix) for Tablet
        controller.dockingEngine.setRightCollapsed(true);
        await tester.pumpAndSettle();
        await tester.tap(
          find.byKey(BottomDetailTrayKeys.patternSubModeDrumMatrix),
        );
        await tester.pumpAndSettle();

        // Surface 7: 820x1180 Tablet Multi-Pane
        tester.view.physicalSize = const Size(820, 1180);
        await tester.pumpAndSettle();
        expect(tester.takeException(), isNull);

        // Surface 8: 390x844 Mobile Phone Live Pads & Pattern
        tester.view.physicalSize = const Size(390, 844);
        await tester.pumpAndSettle();
        expect(tester.takeException(), isNull);
        expect(find.text('Bank A'), findsOneWidget);
        expect(find.text('Bank B'), findsOneWidget);
        expect(find.text('acid_bass'), findsOneWidget);
        expect(find.text('pad_chords'), findsOneWidget);
        expect(find.text('Velocity Y'), findsOneWidget);
      },
    );
  });
}
