import 'dart:io';

import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:tona/main.dart';
import 'package:tona/src/core/bridge/studio_bridge_web.dart';
import 'package:tona/src/core/protocol/studio_protocol.g.dart';
import 'package:tona/src/features/sequencer/sampler_chop_widgets.dart';

import 'test_font_loader.dart';
import 'm41_9_drum_rack_sampler_chop_and_ssot_test_harness.dart';

void main() {
  setUpAll(() async {
    TestWidgetsFlutterBinding.ensureInitialized();
    await loadRealTestFonts();
  });

  group(
    'M41.9 — DrumRack Live Audition, Per-Pad/Row M+S, SamplerChop Fidelity & Rust SSOT',
    () {
      testWidgets(
        '3. [B1/B2/B3] Rust SSOT swap_track_generator, SampleChopLens customSliceMarkers/warpMode, & TonaVideoStageDeckPanel fromLens',
        (WidgetTester tester) async {
          const multiLineSrc =
              'bpm: 124\r\n'
              '// lead = PolySynth(waveform: #square, cutoff: 9999hz)\r\n'
              'lead = PolySynth(\r\n'
              '    waveform: #saw,\r\n'
              '    cutoff: 1.8khz,\r\n'
              '    res: 0.35\r\n'
              ')\r\n'
              '    .lpf(900hz, res: 0.4)\r\n'
              '    .reverb(mix: 0.25)\r\n'
              '// chop = Sample("@drums/kick.wav")\r\n'
              'chop = Sample(\r\n'
              '    "@drums/snare.wav",\r\n'
              '    warp: #complex_pro\r\n'
              ')\r\n'
              '    .hpf(3.4khz, res: 0.55)\r\n'
              '// VideoOut(scene: #minimal_scope, bloom: 0.99)\r\n'
              'stage = VideoOut(\r\n'
              '    scene: #synthwave_canyon,\r\n'
              '    spectrum_mode: #waterfall,\r\n'
              '    scope_mode: #orbital_ring,\r\n'
              '    color_theme: #outrun,\r\n'
              '    mirror_mode: #quad,\r\n'
              '    bloom: 0.82,\r\n'
              '    kaleidoscope: 0.44,\r\n'
              '    reactivity: 0.91,\r\n'
              '    zoom: 1.75,\r\n'
              '    aberration: 0.33,\r\n'
              '    strobe: 0.15\r\n'
              ')\r\n'
              '#main 4bars {\r\n'
              '    lead [C4 _ Eb4 _]\r\n'
              '    chop [0 1 2 3]\r\n'
              '}\r\n';
          final mounted = await mountStudioApp(
            tester,
            script: multiLineSrc,
            initialTab: StudioWorkbenchTab.drumMatrix,
          );
          final controller = mounted.controller;

          // [B1] Swap multi-line `lead` generator via Rust SSOT (`swap_track_generator`) AND inspector tap
          controller.detailEditor.dispatchCommand(<String, dynamic>{
            'cmd': 'bake_punch_in_fx',
            'target_id': 'lead',
            'fx_method': 'swap_track_generator',
            'args_code': 'ModalSynth',
          });
          expect(
            controller.sourceCode,
            contains('lead = ModalSynth(cutoff: 1.8khz, res: 0.35)'),
          );
          expect(controller.sourceCode, contains('.lpf(900hz, res: 0.4)'));
          expect(controller.sourceCode, contains('.reverb(mix: 0.25)'));
          expect(
            controller.sourceCode,
            contains('// lead = PolySynth(waveform: #square, cutoff: 9999hz)'),
          );

          controller.selectInstrument('lead');
          controller.dockingEngine.openRightDock(RightDockTab.inspector);
          await tester.pumpWidget(
            MaterialApp(
              home: Scaffold(
                body: LiveStudioRightInspector(
                  controller: controller,
                  width: 340.0,
                  initialTab: RightDockTab.inspector,
                  initialInspectorContext: 'track',
                ),
              ),
            ),
          );
          await tester.pumpAndSettle();
          final typeSelector = find.byKey(
            const Key('inspector_track_type_selector'),
          );
          expect(typeSelector, findsOneWidget);
          // Cycle Track Type 3 steps ('Synth / MIDI' -> 'Drum Machine' -> 'Audio / Sampler' -> 'FM Synth')
          // so melodic `lead [C4 _ Eb4 _]` compiles with 0 diagnostics under Rust SSOT validation!
          for (int tap = 0; tap < 3; tap++) {
            await tester.tap(typeSelector);
            await tester.pumpAndSettle();
          }
          expect(controller.sourceCode, contains('lead = Fm('));

          // [B2] Set custom slice markers + cycle warp mode via unconditional Rust SSOT dispatch & verify SampleChopLens projection
          controller.setCustomSliceMarkersForTrack('chop', const <double>[
            0.0,
            0.22,
            0.51,
            0.78,
          ]);
          expect(
            controller.sourceCode,
            contains('.slice([0, 0.22, 0.51, 0.78])'),
          );
          expect(controller.sourceCode, contains('.hpf(3.4khz, res: 0.55)'));

          final projectedChop = controller.lens.sampleChops.firstWhere(
            (SampleChopLens c) => c.instrumentId == 'chop',
          );
          expect(
            projectedChop.customSliceMarkers,
            equals(const <double>[0.0, 0.22, 0.51, 0.78]),
          );
          expect(projectedChop.warpMode, equals(SampleWarpMode.texture));
          expect(
            controller.customSliceMarkersForTrack('chop'),
            equals(const <double>[0.0, 0.22, 0.51, 0.78]),
          );
          expect(controller.sampleWarpModeForTrack('chop'), equals('Texture'));

          final cycledWarp = controller.cycleSampleWarpModeForTrack('chop');
          expect(cycledWarp, equals('Re-Pitch'));
          expect(controller.sourceCode, contains('warp: #off'));
          expect(
            controller.lens.sampleChops
                .firstWhere((SampleChopLens c) => c.instrumentId == 'chop')
                .warpMode,
            equals(SampleWarpMode.rePitch),
          );

          // [R2-B1] StudioIntentSetTempoBpm (`_lens.copyWith(bpm: 130.0)`) must preserve
          // `controller.lens.sampleChops`, `customSliceMarkersForTrack('chop')`, and
          // `sampleWarpModeForTrack('chop')` without wiping `sampleChops` to `[]`!
          controller.postIntent(const StudioIntentSetTempoBpm(bpm: 130.0));
          expect(controller.lens.bpm, closeTo(130.0, 1e-4));
          expect(
            controller.lens.sampleChops.where(
              (SampleChopLens c) => c.instrumentId == 'chop',
            ),
            isNotEmpty,
          );
          final chopAfterBpm = controller.lens.sampleChops.firstWhere(
            (SampleChopLens c) => c.instrumentId == 'chop',
          );
          expect(
            chopAfterBpm.customSliceMarkers,
            equals(const <double>[0.0, 0.22, 0.51, 0.78]),
          );
          expect(chopAfterBpm.warpMode, equals(SampleWarpMode.rePitch));
          expect(
            controller.customSliceMarkersForTrack('chop'),
            equals(const <double>[0.0, 0.22, 0.51, 0.78]),
          );
          expect(controller.sampleWarpModeForTrack('chop'), equals('Re-Pitch'));
          final extractedChop = SampleChopLens.extractFromScript(
            controller.sourceCode,
          ).firstWhere((SampleChopLens c) => c.instrumentId == 'chop');
          expect(
            extractedChop.customSliceMarkers,
            equals(const <double>[0.0, 0.22, 0.51, 0.78]),
          );
          expect(extractedChop.warpMode, equals(SampleWarpMode.rePitch));
          final copiedChop = chopAfterBpm.copyWith(pitchSemitones: 2.0);
          expect(
            copiedChop.customSliceMarkers,
            equals(const <double>[0.0, 0.22, 0.51, 0.78]),
          );
          expect(copiedChop.warpMode, equals(SampleWarpMode.rePitch));

          // [R3-B2] DetailEditorViewModel / TonaStudioController parameter, preset, step, and reverse mutations
          // preserve `activeSampleChop!.customSliceMarkers` and `activeSampleChop!.warpMode` via `chop.copyWith(...)`!
          const expectedMarkers = <double>[0.0, 0.22, 0.51, 0.78];
          expect(controller.activeSampleChop?.instrumentId, equals('chop'));
          controller.updateActiveSampleParameters(
            filterMode: SampleFilterMode.highPass,
            pitchSemitones: 2.5,
            fadeInRatio: 0.06,
          );
          expect(
            controller.activeSampleChop?.filterMode,
            equals(SampleFilterMode.highPass),
          );
          expect(
            controller.activeSampleChop?.customSliceMarkers,
            equals(expectedMarkers),
          );
          expect(
            controller.activeSampleChop?.warpMode,
            equals(SampleWarpMode.rePitch),
          );

          controller.applySampleChopPresetPattern(
            SampleChopPresetPattern.stutterDrill,
          );
          expect(
            controller.activeSampleChop?.customSliceMarkers,
            equals(expectedMarkers),
          );
          expect(
            controller.activeSampleChop?.warpMode,
            equals(SampleWarpMode.rePitch),
          );

          controller.detailEditor.updateSampleChopStep(
            chopIndex: 0,
            stepIndex: 0,
            newStep: const SampleChopStep(
              stepIndex: 0,
              sliceIndex: 2,
              repeatCount: 2,
            ),
          );
          controller.reverseActiveSampleSlice();
          expect(
            controller.activeSampleChop?.customSliceMarkers,
            equals(expectedMarkers),
          );
          expect(
            controller.activeSampleChop?.warpMode,
            equals(SampleWarpMode.rePitch),
          );

          // [B3] Verify TonaVideoStageState.fromLens & mounted TonaVideoStageDeckPanel reflect all 11 Rust VideoStageLens fields!
          final stageLens = controller.lens.videoStage;
          expect(stageLens, isNotNull);
          final stage = TonaVideoStageState.fromLens(stageLens);
          expect(stage.scene, equals(TonaVideoScenePreset.synthwaveCanyon));
          expect(
            stage.spectrumMode,
            equals(TonaVideoSpectrumMode.horizonWaterfall),
          );
          expect(stage.scopeMode, equals(TonaVideoScopeMode.orbitalRing));
          expect(stage.colorTheme, equals(TonaVideoColorTheme.outrun));
          expect(stage.mirrorMode, equals(TonaVideoMirrorMode.quad));
          expect(stage.bloom, closeTo(0.82, 1e-4));
          expect(stage.kaleidoscope, closeTo(0.44, 1e-4));
          expect(stage.reactivity, closeTo(0.91, 1e-4));
          expect(stage.zoom, closeTo(1.75, 1e-4));
          expect(stage.aberration, closeTo(0.33, 1e-4));
          expect(stage.strobe, closeTo(0.15, 1e-4));

          controller.setVisualizerDeckExpanded(true);
          await tester.pumpWidget(
            MaterialApp(
              home: Scaffold(
                body: TonaVideoStageDeckPanel(controller: controller),
              ),
            ),
          );
          await tester.pumpAndSettle();
          expect(find.text('Video Stage · Synthwave'), findsOneWidget);
          expect(
            tester
                .widget<Slider>(
                  find.byKey(const Key('video_macro_slider_kaleidoscope')),
                )
                .value,
            closeTo(0.44, 1e-4),
          );
          expect(
            tester
                .widget<Slider>(
                  find.byKey(const Key('video_macro_slider_zoom')),
                )
                .value,
            closeTo(1.75, 1e-4),
          );
          expect(
            tester
                .widget<Slider>(
                  find.byKey(const Key('video_macro_slider_aberration')),
                )
                .value,
            closeTo(0.33, 1e-4),
          );
          // Surgical edit updates `controller.lens.videoStage` directly -> mounted deck updates immediately!
          final canyonIdx = controller.sourceCode.indexOf('#synthwave_canyon');
          expect(canyonIdx, greaterThan(0));
          controller.dispatchStudioEvent(<String, dynamic>{
            'event_kind': 'apply_surgical_edit',
            'start_byte': canyonIdx,
            'end_byte': canyonIdx + '#synthwave_canyon'.length,
            'replacement_text': '#solar_eclipse',
          });
          await tester.pumpAndSettle();
          expect(find.text('Video Stage · Solar Eclipse'), findsOneWidget);

          // Also verify legacy multi-line Sampler(...) upgrades cleanly to Sample(...).slice([...]) via Rust SSOT
          controller.loadScript(
            'bpm: 124\nchop = Sampler(\n    "@drums/snare.wav"\n)\n#main 1bar {\n    chop [0 1 2 3]\n}\n',
            quantized: false,
          );
          controller.setCustomSliceMarkersForTrack('chop', const <double>[
            0.0,
            0.25,
            0.5,
            0.75,
          ]);
          expect(controller.sourceCode, contains('chop = Sample('));
          expect(controller.sourceCode, isNot(contains('Sampler(')));
          expect(
            controller.sourceCode,
            contains('.slice([0, 0.25, 0.5, 0.75])'),
          );
          expect(controller.lens.diagnostics.where((d) => d.isError), isEmpty);
        },
      );

      testWidgets(
        '4. [R2-B2] Web async webBridge (!isNativeFfiBound) optimistically caches warp-mode cycle & reset until Rust lens update arrives',
        (WidgetTester tester) async {
          tester.view.physicalSize = const Size(1600, 1120);
          tester.view.devicePixelRatio = 1.0;
          addTearDown(() {
            tester.view.resetPhysicalSize();
            tester.view.resetDevicePixelRatio();
          });

          final workerDir = Directory.systemTemp.createTempSync(
            'tona_m41_9_worker_',
          );
          final clientDir = Directory.systemTemp.createTempSync(
            'tona_m41_9_web_client_',
          );
          addTearDown(() {
            if (workerDir.existsSync()) workerDir.deleteSync(recursive: true);
            if (clientDir.existsSync()) clientDir.deleteSync(recursive: true);
          });

          final workerRustBridge = TonaRustBridge.open(
            storageDirPath: workerDir.path,
          );
          addTearDown(workerRustBridge.dispose);
          expect(workerRustBridge.isNativeFfiBound, isTrue);

          final unboundClientBridge = TonaRustBridge.open(
            storageDirPath: clientDir.path,
            explicitLibraryPath: '${clientDir.path}/unbound_web_mode.so',
          );
          addTearDown(unboundClientBridge.dispose);
          expect(
            unboundClientBridge.isNativeFfiBound,
            isFalse,
            reason: 'Client bridge must simulate Web (!isNativeFfiBound) mode',
          );

          final asyncWorkerTransport = AsyncRealRustWorkerTransport(
            rustWorkerBridge: workerRustBridge,
          );
          final webBridge = StudioBridgeWeb(
            transport: asyncWorkerTransport,
            projectId: 'm41_9_async_warp_test',
          );
          addTearDown(webBridge.dispose);

          const asyncScript = '''
bpm: 124
chop = Sample("@drums/snare.wav").slice([0, 0.25, 0.5, 0.75])
#main 2bars {
    chop [0 1 2 3]
}
''';
          final webDriver = RecordingSilentWebAudioDriver();
          final webController = TonaStudioController(
            bridge: unboundClientBridge,
            webBridge: webBridge,
            webAudioDriver: webDriver,
            initialScript: asyncScript,
            initialIsPlaying: false,
          );
          addTearDown(webController.dispose);
          await webController.initialize(
            startTelemetryLoop: false,
            restoreFromDisk: false,
          );
          webController.loadScript(asyncScript, quantized: false);
          webController.selectWorkbenchTab(StudioWorkbenchTab.samplerChops);
          webController.dockingEngine.setLeftCollapsed(true);
          webController.dockingEngine.setRightCollapsed(true);

          await tester.pumpWidget(TonaLiveStudioApp(controller: webController));
          await tester.pumpAndSettle();

          // Enable 25 ms simulated Web Worker postMessage latency for warp-mode mutations!
          asyncWorkerTransport.responseDelay = const Duration(milliseconds: 25);

          expect(webController.bridge.isNativeFfiBound, isFalse);
          expect(
            webController.lens.deviceChains.any(
              (TrackDeviceChainLens c) => c.trackName == 'chop',
            ),
            isTrue,
            reason: 'chop must be a declared track (hasChain == true)',
          );
          expect(webController.sampleWarpModeForTrack('chop'), equals('Beats'));

          // Cycle 1 via mounted UI tap (`Beats` -> `Tones`): assert immediate optimistic
          // update BEFORE the 25 ms async worker response arrives!
          webDriver.nodeParamCalls.clear();
          final srcBeforeCycle1 = webController.sourceCode;
          final warpBtn = find.byKey(const Key('sampler_warp_mode_btn'));
          expect(warpBtn, findsOneWidget);

          await tester.tap(warpBtn);
          expect(
            webController.sourceCode,
            equals(srcBeforeCycle1),
            reason: 'Async webBridge has not yet resolved sourceCode',
          );
          expect(webController.sampleWarpModeForTrack('chop'), equals('Tones'));
          expect(
            webController.activeHoverInfo,
            equals('Warp Mode (chop): Tones'),
          );
          final immediateToneParam = webDriver.nodeParamCalls.lastWhere(
            (c) => c.nodeName == 'chop' && c.paramName == 'warp_mode',
          );
          expect(
            immediateToneParam.value,
            closeTo(SampleWarpMode.tones.engineIndex, 1e-6),
          );
          await tester.pump(const Duration(milliseconds: 1));
          expect(
            find.descendant(
              of: find.byKey(const Key('sampler_warp_mode_badge')),
              matching: find.text('Tones'),
            ),
            findsOneWidget,
          );

          // Flush async Rust worker response -> sourceCode & lens.sampleChops converge on `#complex` (`Tones`)!
          await tester.pump(const Duration(milliseconds: 60));
          await tester.pumpAndSettle();
          expect(webController.sourceCode, contains('warp: #complex'));
          expect(
            webController.lens.sampleChops
                .firstWhere((SampleChopLens c) => c.instrumentId == 'chop')
                .warpMode,
            equals(SampleWarpMode.tones),
          );
          expect(webController.sampleWarpModeForTrack('chop'), equals('Tones'));

          // Cycle 2 (`Tones` -> `Texture`) and flush async worker
          webDriver.nodeParamCalls.clear();
          final immediateCycle2 = webController.cycleSampleWarpModeForTrack(
            'chop',
          );
          expect(immediateCycle2, equals('Texture'));
          expect(
            webDriver.nodeParamCalls
                .lastWhere(
                  (c) => c.nodeName == 'chop' && c.paramName == 'warp_mode',
                )
                .value,
            closeTo(SampleWarpMode.texture.engineIndex, 1e-6),
          );
          await tester.pump(const Duration(milliseconds: 60));
          await tester.pumpAndSettle();
          expect(webController.sourceCode, contains('warp: #complex_pro'));

          // Reset (`Texture` -> `Beats`): assert immediate optimistic reset BEFORE async worker resolves!
          webDriver.nodeParamCalls.clear();
          final srcBeforeReset = webController.sourceCode;
          webController.resetSampleWarpModeForTrack('chop');
          expect(webController.sourceCode, equals(srcBeforeReset));
          expect(webController.sampleWarpModeForTrack('chop'), equals('Beats'));
          expect(
            webController.activeHoverInfo,
            equals('Warp Mode (chop): Beats'),
          );
          expect(
            webDriver.nodeParamCalls
                .lastWhere(
                  (c) => c.nodeName == 'chop' && c.paramName == 'warp_mode',
                )
                .value,
            closeTo(SampleWarpMode.beats.engineIndex, 1e-6),
          );
          await tester.pump(const Duration(milliseconds: 1));
          expect(
            find.descendant(
              of: find.byKey(const Key('sampler_warp_mode_badge')),
              matching: find.text('Beats'),
            ),
            findsOneWidget,
          );

          // Flush async Rust worker response -> sourceCode & lens.sampleChops converge on `#beats`!
          await tester.pump(const Duration(milliseconds: 60));
          await tester.pumpAndSettle();
          expect(webController.sourceCode, contains('warp: #beats'));
          expect(
            webController.lens.sampleChops
                .firstWhere((SampleChopLens c) => c.instrumentId == 'chop')
                .warpMode,
            equals(SampleWarpMode.beats),
          );
          expect(webController.sampleWarpModeForTrack('chop'), equals('Beats'));
        },
      );
    },
  );
}
