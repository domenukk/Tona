import 'dart:io';
import 'dart:typed_data';

import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:tona/main.dart';
import 'package:tona/src/features/arranger/sample_timeline_painters.dart'
    hide AutomationCurveShape;
import 'package:tona/src/features/browser/browser_models.dart';
import 'package:tona/src/features/studio/arrangement_clip_painters.dart';

import 'test_font_loader.dart';

TonaRustBridge _openTempBridge() {
  final dir = Directory.systemTemp.createTempSync('tona_m39_3_dart_');
  addTearDown(() {
    if (dir.existsSync()) dir.deleteSync(recursive: true);
  });
  return TonaRustBridge.open(storageDirPath: dir.path);
}

/// Normalizes multi-space `tona_fmt` column alignment to single spaces for readable row checks.
String _collapseSpaces(String text) {
  final buf = StringBuffer();
  bool prevSpace = false;
  for (int i = 0; i < text.length; i++) {
    final c = text.codeUnitAt(i);
    if (c == 0x20 || c == 0x09) {
      if (!prevSpace) {
        buf.writeCharCode(0x20);
        prevSpace = true;
      }
    } else {
      buf.writeCharCode(c);
      prevSpace = false;
    }
  }
  return buf.toString();
}

/// Generates a real PCM 16-bit stereo RIFF/WAVE file with asymmetric L/R envelopes:
/// L ramps positively from `+0.15` -> `+0.92`, R decays negatively from `-0.85` -> `-0.10`.
Uint8List _buildAsymmetricStereoWavBytes({
  int frames = 16384,
  int sampleRate = 44100,
}) {
  const int channels = 2;
  const int bitsPerSample = 16;
  const int blockAlign = channels * (bitsPerSample ~/ 8);
  final int dataSize = frames * blockAlign;
  final bytes = Uint8List(44 + dataSize);
  final bd = ByteData.sublistView(bytes);
  bytes.setRange(0, 4, 'RIFF'.codeUnits);
  bd.setUint32(4, 36 + dataSize, Endian.little);
  bytes.setRange(8, 12, 'WAVE'.codeUnits);
  bytes.setRange(12, 16, 'fmt '.codeUnits);
  bd.setUint32(16, 16, Endian.little);
  bd.setUint16(20, 1, Endian.little);
  bd.setUint16(22, channels, Endian.little);
  bd.setUint32(24, sampleRate, Endian.little);
  bd.setUint32(28, sampleRate * blockAlign, Endian.little);
  bd.setUint16(32, blockAlign, Endian.little);
  bd.setUint16(34, bitsPerSample, Endian.little);
  bytes.setRange(36, 40, 'data'.codeUnits);
  bd.setUint32(40, dataSize, Endian.little);
  var cur = 44;
  for (int i = 0; i < frames; i++) {
    final t = i / (frames - 1);
    final sL = ((0.15 + 0.77 * t) * 32767.0).round().clamp(-32768, 32767);
    final sR = ((-0.85 + 0.75 * t) * 32767.0).round().clamp(-32768, 32767);
    bd.setInt16(cur, sL, Endian.little);
    bd.setInt16(cur + 2, sR, Endian.little);
    cur += 4;
  }
  return bytes;
}

Future<TonaStudioController> _mountStudioApp(
  WidgetTester tester, {
  required String initialScript,
}) async {
  tester.view.physicalSize = const Size(1600, 1000);
  tester.view.devicePixelRatio = 1.0;
  addTearDown(() {
    tester.view.resetPhysicalSize();
    tester.view.resetDevicePixelRatio();
  });

  final bridge = _openTempBridge();
  expect(
    bridge.isNativeFfiBound,
    isTrue,
    reason: 'Gate S requires real compiled Rust FFI (libtonalang.so)',
  );
  final controller = TonaStudioController(
    bridge: bridge,
    initialScript: initialScript,
    initialIsPlaying: false,
  );
  addTearDown(controller.dispose);
  await controller.initialize(
    startTelemetryLoop: false,
    restoreFromDisk: false,
  );
  controller.loadScript(initialScript, quantized: false);
  await tester.pumpWidget(TonaLiveStudioApp(controller: controller));
  await tester.pumpAndSettle();
  return controller;
}

void main() {
  setUpAll(() async {
    TestWidgetsFlutterBinding.ensureInitialized();
    await loadRealTestFonts();
  });

  tearDown(() {
    ClipWaveformPyramidCache.clear();
    pickMultipleOsAudioFilesOverrideForTesting = null;
  });

  group(
    'M39.3 Gate S Mounted App: Rust SSOT Audio Track, OS/Browser Drops, Waveforms & Inspector',
    () {
      testWidgets(
        '+ Add Track -> Audio in mounted TonaLiveStudioApp spawns canonical Audio() track via Rust SSOT',
        (WidgetTester tester) async {
          final controller = await _mountStudioApp(
            tester,
            initialScript:
                'bpm: 120\nlead = PolySynth()\nmix {\n    lead 0db\n}\n#main 4bars {\n    lead [C4 _ E4 _]\n}\n',
          );

          final addBtn = find.byKey(const Key('btn_add_track'));
          expect(addBtn, findsOneWidget);
          await tester.tap(addBtn);
          await tester.pumpAndSettle();
          await tester.tap(find.byKey(const Key('add_track_menu_badge_audio')));
          await tester.pumpAndSettle();

          expect(controller.sourceCode, contains('audio = Audio()'));
          expect(_collapseSpaces(controller.sourceCode), contains('audio 0db'));
          expect(controller.sourceCode, isNot(contains('Sample(')));
          expect(controller.sourceCode, isNot(contains('Sampler(')));
          expect(controller.isCanonicalAudioTrack('audio'), isTrue);
          expect(
            controller.lens.diagnostics.where((d) => d.isError),
            isEmpty,
            reason: 'Rust SSOT Audio() spawn must compile with 0 errors',
          );
        },
      );

      testWidgets(
        'OS dragover, single-stem drop, multi-stem drop & picker in mounted TonaLiveStudioApp route through Rust SSOT',
        (WidgetTester tester) async {
          final wavA = _buildAsymmetricStereoWavBytes(
            frames: 44100,
            sampleRate: 44100,
          );
          final wavB = _buildAsymmetricStereoWavBytes(
            frames: 44100,
            sampleRate: 44100,
          );
          final controller = await _mountStudioApp(
            tester,
            initialScript:
                'bpm: 120\nlead = PolySynth()\nvox = Audio()\nmix {\n    lead 0db\n    vox 0db\n}\n#main 4bars {\n    lead [C4 _ E4 _]\n}\n',
          );

          final pxPerBeat = controller.arranger.pxPerBeat;
          final voxLaneFinder = find.byKey(
            const Key('timeline_track_lane_vox'),
          );
          expect(voxLaneFinder, findsOneWidget);
          final voxRect = tester.getRect(voxLaneFinder);
          final dropAtBar3OnVox = Offset(
            voxRect.left + 168.0 + 8.0 * pxPerBeat,
            voxRect.center.dy,
          );

          // 1. OS dragover shows lane highlight + drop playhead guide & beat badge (3.1)
          dispatchOsFileDragOverForTesting(
            OsFileDragHoverEvent(
              clientX: dropAtBar3OnVox.dx,
              clientY: dropAtBar3OnVox.dy,
              fileCount: 1,
            ),
          );
          await tester.pump();

          expect(
            find.byKey(const Key('timeline_drop_playhead_guide_vox')),
            findsOneWidget,
          );
          expect(
            find.byKey(const Key('timeline_drop_playhead_badge')),
            findsOneWidget,
          );
          expect(find.text('3.1'), findsOneWidget);

          // 2. Single OS WAV drop onto existing Audio() track `vox` reuses `vox` at bar 3 via Rust SSOT
          dispatchOsFileDropForTesting(
            OsFileDropEvent(
              clientX: dropAtBar3OnVox.dx,
              clientY: dropAtBar3OnVox.dy,
              files: <OsDroppedAudioFile>[
                OsDroppedAudioFile(fileName: 'take1.wav', bytes: wavA),
              ],
            ),
          );
          await tester.pumpAndSettle();

          expect(
            _collapseSpaces(controller.sourceCode),
            contains('vox 3 "take1.wav"'),
          );
          expect(controller.sourceCode, isNot(contains('Sample(')));
          expect(ClipWaveformPyramidCache.lookup('take1.wav'), isNotNull);
          final hydratedTake1 =
              controller.arranger
                  .clipsForTrack('vox')
                  .where((c) => c.samplePath == 'take1.wav')
                  .firstOrNull;
          expect(hydratedTake1, isNotNull);
          expect(hydratedTake1!.waveformPyramid, isNotNull);
          expect(
            find.byKey(const Key('timeline_drop_playhead_badge')),
            findsNothing,
          );

          // 3. Multi-stem OS drop (2 files) at bar 2 creates 2 separate Audio() tracks via Rust SSOT
          final dropAtBar2 = Offset(
            voxRect.left + 168.0 + 4.0 * pxPerBeat,
            voxRect.center.dy,
          );
          dispatchOsFileDropForTesting(
            OsFileDropEvent(
              clientX: dropAtBar2.dx,
              clientY: dropAtBar2.dy,
              files: <OsDroppedAudioFile>[
                OsDroppedAudioFile(fileName: 'drums_stem.wav', bytes: wavA),
                OsDroppedAudioFile(fileName: 'bass_stem.wav', bytes: wavB),
              ],
            ),
          );
          await tester.pumpAndSettle();

          final normMulti = _collapseSpaces(controller.sourceCode);
          expect(normMulti, contains('drums_stem = Audio()'));
          expect(normMulti, contains('bass_stem = Audio()'));
          expect(normMulti, contains('drums_stem 2 "drums_stem.wav"'));
          expect(normMulti, contains('bass_stem 2 "bass_stem.wav"'));

          // 4. Multi-stem file picker (`importMultipleAudioStems`) imports N stems via Rust SSOT
          pickMultipleOsAudioFilesOverrideForTesting =
              () async => <OsDroppedAudioFile>[
                OsDroppedAudioFile(fileName: 'pad_stem.wav', bytes: wavA),
                OsDroppedAudioFile(fileName: 'arp_stem.wav', bytes: wavB),
              ];
          final importedTracks = await controller.importMultipleAudioStems(
            startBeat: 16.0,
          );
          await tester.pumpAndSettle();
          expect(importedTracks, <String>['pad_stem', 'arp_stem']);
          final normPicker = _collapseSpaces(controller.sourceCode);
          expect(normPicker, contains('pad_stem = Audio()'));
          expect(normPicker, contains('arp_stem = Audio()'));
          expect(normPicker, contains('pad_stem 5 "pad_stem.wav"'));
          expect(normPicker, contains('arp_stem 5 "arp_stem.wav"'));
          expect(controller.lens.diagnostics.where((d) => d.isError), isEmpty);
        },
      );

      testWidgets(
        'Dragging BrowserItem from mounted LeftCollapsibleBrowser onto mounted timeline honors exact (track, beat) via Rust SSOT',
        (WidgetTester tester) async {
          final controller = await _mountStudioApp(
            tester,
            initialScript:
                'bpm: 120\nlead = PolySynth()\nvox = Audio()\n#main 4bars {\n    lead [C4 _ E4 _]\n}\n',
          );

          // Ensure left browser is expanded and switch to Samples tab
          controller.dockingEngine.setLeftCollapsed(false);
          await tester.pumpAndSettle();
          final samplesTab = find.byKey(LeftCollapsibleBrowserKeys.tabSamples);
          expect(samplesTab, findsOneWidget);
          await tester.tap(samplesTab);
          await tester.pumpAndSettle();

          final dragFinder = find.byKey(
            const Key('browser_item_row_amen_break'),
          );
          final voxLaneFinder = find.byKey(
            const Key('timeline_track_lane_vox'),
          );
          expect(dragFinder, findsOneWidget);
          expect(voxLaneFinder, findsOneWidget);

          final itemRect = tester.getRect(dragFinder);
          final dragStart = itemRect.topLeft + const Offset(12.0, 12.0);
          final voxRect = tester.getRect(voxLaneFinder);
          final pxPerBeat = controller.arranger.pxPerBeat;
          final targetDropPos = Offset(
            voxRect.left + 168.0 + 8.0 * pxPerBeat + 12.0,
            voxRect.center.dy + 12.0,
          );

          final gesture = await tester.startGesture(dragStart);
          await tester.pump(const Duration(milliseconds: 50));
          await gesture.moveBy(const Offset(40.0, 0.0));
          await tester.pump(const Duration(milliseconds: 50));
          await gesture.moveTo(targetDropPos);
          await tester.pump(const Duration(milliseconds: 50));
          await gesture.up();
          await tester.pumpAndSettle();

          expect(
            _collapseSpaces(controller.sourceCode),
            contains('vox 3 "assets/samples/amen.wav"'),
            reason:
                'BrowserItem drop must honor (vox, beat 8 -> bar 3), got:\n${controller.sourceCode}',
          );
          expect(controller.sourceCode, isNot(contains('Sample(')));
          expect(controller.lens.diagnostics.where((d) => d.isError), isEmpty);
        },
      );

      testWidgets(
        'Real MipmapWaveformPyramid zoom-LOD, signed stereo, fades, non-wrapping from:, reverse & mounted clip card badge',
        (WidgetTester tester) async {
          final wavBytes = _buildAsymmetricStereoWavBytes(
            frames: 16384,
            sampleRate: 44100,
          );
          final pyramid = ClipWaveformPyramidData.tryFromWavBytes(wavBytes);
          expect(pyramid, isNotNull);
          expect(pyramid!.isStereo, isTrue);
          expect(pyramid.detail16.length, 1024);
          expect(pyramid.mid256.length, 64);
          expect(pyramid.overview4096.length, 4);

          expect(
            pyramid.selectBucketsForZoom(samplesPerPixel: 32.0).length,
            1024,
          );
          expect(
            pyramid.selectBucketsForZoom(samplesPerPixel: 512.0).length,
            64,
          );
          expect(
            pyramid.selectBucketsForZoom(samplesPerPixel: 8192.0).length,
            4,
          );

          expect(
            ClipTrackModuleClass.fromModuleType('Audio'),
            ClipTrackModuleClass.audioSampler,
          );
          expect(
            ClipTrackModuleClass.fromModuleType('Sample'),
            ClipTrackModuleClass.audioSampler,
          );

          expect(
            ArrangementClipWaveformAndCurvePainter.evaluateFadeEnvelopeGain(
              0.5,
              AutomationCurveShape.sCurve,
            ),
            closeTo(0.7071, 0.01),
          );
          expect(
            ArrangementClipWaveformAndCurvePainter.evaluateFadeEnvelopeGain(
              0.5,
              AutomationCurveShape.linear,
            ),
            closeTo(0.5, 0.001),
          );
          expect(
            ArrangementClipWaveformAndCurvePainter.evaluateFadeEnvelopeGain(
              0.5,
              AutomationCurveShape.exponential,
            ),
            closeTo(0.25, 0.001),
          );

          final oneShotClip = ArrangementClipBlock(
            clipId: 'vox_take1',
            trackId: 'vox',
            label: 'take1.wav',
            samplePath: 'audio/take1.wav',
            sampleDisplayName: 'take1.wav',
            startBeat: 0.0,
            lengthBeats: 4.0,
            loopLengthBeats: 2.0,
            slipOffsetBeats: 2.0,
            isAudioClip: true,
            loopEnabled: false,
            sourceDurationBeats: 4.0,
            waveformPyramid: pyramid,
          );
          final oneShotCols = ArrangementClipWaveformAndCurvePainter(
            color: Colors.cyan,
            clip: oneShotClip,
            showAutomationOverlay: false,
            waveformPyramid: pyramid,
            pxPerBeat: 40.0,
            projectBpm: 120.0,
          ).computeRenderedWaveformColumns(120.0);
          expect(oneShotCols.first.maxL, greaterThan(0.4));
          expect(oneShotCols.first.minR, lessThan(-0.1));
          expect(oneShotCols.last.maxL, 0.0);
          expect(oneShotCols.last.minR, 0.0);

          final loopingCols = ArrangementClipWaveformAndCurvePainter(
            color: Colors.cyan,
            clip: oneShotClip.copyWith(loopEnabled: true, slipOffsetBeats: 0.0),
            showAutomationOverlay: false,
            waveformPyramid: pyramid,
            pxPerBeat: 40.0,
            projectBpm: 120.0,
          ).computeRenderedWaveformColumns(120.0);
          expect(loopingCols.last.maxL, greaterThan(0.4));

          final quietCols = ArrangementClipWaveformAndCurvePainter(
            color: Colors.cyan,
            clip: oneShotClip.copyWith(
              slipOffsetBeats: 0.0,
              gainDb: -12.0,
              fadeInBeats: 2.0,
              fadeInCurve: AutomationCurveShape.exponential,
            ),
            showAutomationOverlay: false,
            waveformPyramid: pyramid,
          ).computeRenderedWaveformColumns(120.0);
          final loudCols = ArrangementClipWaveformAndCurvePainter(
            color: Colors.cyan,
            clip: oneShotClip.copyWith(slipOffsetBeats: 0.0, gainDb: 6.0),
            showAutomationOverlay: false,
            waveformPyramid: pyramid,
          ).computeRenderedWaveformColumns(120.0);
          expect(loudCols[40].maxL, greaterThan(quietCols[40].maxL * 2.0));
          expect(quietCols.first.maxL, lessThan(0.01));

          final fwdCols = ArrangementClipWaveformAndCurvePainter(
            color: Colors.cyan,
            clip: oneShotClip.copyWith(slipOffsetBeats: 0.0, isReversed: false),
            showAutomationOverlay: false,
            waveformPyramid: pyramid,
          ).computeRenderedWaveformColumns(120.0);
          final revCols = ArrangementClipWaveformAndCurvePainter(
            color: Colors.cyan,
            clip: oneShotClip.copyWith(slipOffsetBeats: 0.0, isReversed: true),
            showAutomationOverlay: false,
            waveformPyramid: pyramid,
          ).computeRenderedWaveformColumns(120.0);
          expect(fwdCols.last.maxL, greaterThan(fwdCols.first.maxL));
          expect(revCols.first.maxL, greaterThan(revCols.last.maxL));

          final spectralPyr = WaveformMipmapPyramid.fromSignedStereoPyramid(
            pyramid,
          );
          expect(
            spectralPyr
                .leftForLevel(WaveformMipmapLevel.level2Arrangement1To256)
                .length,
            64,
          );
          expect(
            spectralPyr
                .rightForLevel(WaveformMipmapLevel.level3Overview1To4096)
                .first
                .minPeak,
            lessThan(-0.5),
          );

          // Verify mounted TonaLiveStudioApp renders individual `.wav` filename & warp/pitch/rev badge from Rust metadata
          await _mountStudioApp(
            tester,
            initialScript:
                'bpm: 120\nvox = Audio()\nsong {\n    vox 1 "audio/take1.wav" dur: 4bars warp: #complex_pro pitch: +3semitones reverse\n}\n',
          );
          expect(find.text('take1.wav'), findsOneWidget);
          expect(find.text('PRO·+3st·REV'), findsOneWidget);
        },
      );

      testWidgets(
        'Mounted TonaLiveStudioApp Right Inspector mutates warp, loop, reverse, pitch & source BPM via Rust SSOT',
        (WidgetTester tester) async {
          const script =
              'bpm: 120\n'
              'lead = PolySynth()\n'
              'vox = Audio()\n'
              '#main 4bars {\n'
              '    lead [C4 _ E4 _]\n'
              '}\n'
              'song {\n'
              '    vox 1 "audio/take1.wav" dur: 4bars loop: 2bars\n'
              '}\n';
          final controller = await _mountStudioApp(
            tester,
            initialScript: script,
          );

          final voxClip = controller.arranger.clipsForTrack('vox').first;
          expect(voxClip.samplePath, equals('audio/take1.wav'));
          expect(voxClip.loopEnabled, isTrue);
          expect(voxClip.loopLengthBeats, closeTo(8.0, 0.05));

          controller.selectArrangementClip(voxClip.clipId, trackId: 'vox');
          controller.dockingEngine.openRightDock(RightDockTab.inspector);
          await tester.pumpAndSettle();

          final clipTab = find.byKey(const Key('inspector_context_tab_clip'));
          if (clipTab.evaluate().isNotEmpty) {
            await tester.tap(clipTab);
            await tester.pumpAndSettle();
          }

          // 1. All 4 canonical SPEC warp mode pills mutate `warp: #...` via Rust SSOT
          for (final (String suffix, String expectedTag)
              in const <(String, String)>[
                ('off', 'warp: #off'),
                ('beats', 'warp: #beats'),
                ('complex', 'warp: #complex'),
                ('complex_pro', 'warp: #complex_pro'),
              ]) {
            final pill = find.byKey(Key('inspector_clip_warp_mode_$suffix'));
            expect(pill, findsOneWidget);
            await tester.ensureVisible(pill);
            await tester.tap(pill);
            await tester.pumpAndSettle();
            expect(controller.sourceCode, contains(expectedTag));
            expect(
              controller.lens.diagnostics.where((d) => d.isError),
              isEmpty,
            );
          }

          // 2. Explicit loop: <dur> preserved and resizable (loop: 2bars -> loop: 1bar -> off -> on cleanly!)
          expect(controller.sourceCode, contains('loop: 2bars'));
          final loop1BarChip = find.byKey(
            const Key('inspector_clip_loop_len_4'),
          );
          await tester.ensureVisible(loop1BarChip);
          await tester.tap(loop1BarChip);
          await tester.pumpAndSettle();
          expect(controller.sourceCode, contains('loop: 1bar'));

          final loopSwitch = find.byKey(
            const Key('inspector_clip_loop_switch'),
          );
          await tester.ensureVisible(loopSwitch);
          await tester.tap(loopSwitch);
          await tester.pumpAndSettle();
          expect(controller.sourceCode, isNot(contains('loop:')));
          expect(controller.sourceCode, isNot(contains(': 1bar')));

          await tester.tap(loopSwitch);
          await tester.pumpAndSettle();
          expect(controller.sourceCode, contains('loop: 1bar'));

          // 3. Reverse toggle mutates canonical `reverse` on song {} row (on & off)
          final revSwitch = find.byKey(
            const Key('inspector_clip_reverse_switch'),
          );
          await tester.ensureVisible(revSwitch);
          await tester.tap(revSwitch);
          await tester.pumpAndSettle();
          expect(controller.sourceCode, contains('reverse'));

          await tester.tap(revSwitch);
          await tester.pumpAndSettle();
          expect(controller.sourceCode, isNot(contains('reverse')));

          // 4. Transpose slider mutates `pitch: +Nsemitones` on song {} WITHOUT touching `lead [C4 _ E4 _]`!
          final transposeSlider = find.byKey(
            const Key('inspector_clip_transpose_slider'),
          );
          await tester.ensureVisible(transposeSlider);
          final sliderRect = tester.getRect(transposeSlider);
          await tester.dragFrom(sliderRect.center, const Offset(36.0, 0.0));
          await tester.pumpAndSettle();
          expect(controller.sourceCode, contains('pitch: +'));
          expect(controller.sourceCode, contains('semitones'));
          expect(
            controller.sourceCode,
            contains('lead [C4 _ E4 _]'),
            reason:
                'Audio clip pitch must NEVER mutate melodic pattern notes on other tracks',
          );

          // 5. Clip Source BPM slider mutates canonical `bpm: <n>` inside song {}
          final bpmSlider = find.byKey(const Key('inspector_clip_source_bpm'));
          await tester.ensureVisible(bpmSlider);
          final bpmRect = tester.getRect(bpmSlider);
          await tester.dragFrom(bpmRect.center, const Offset(-30.0, 0.0));
          await tester.pumpAndSettle();
          expect(
            controller.sourceCode.split('song {').last,
            contains('bpm: '),
            reason:
                'Source BPM slider must emit clip-level bpm: inside song {}',
          );
          expect(controller.lens.diagnostics.where((d) => d.isError), isEmpty);
        },
      );
    },
  );
}
