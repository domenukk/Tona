import 'dart:math' as math;

import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:tona/main.dart';
import 'package:tona/src/core/bridge/sample_waveform_decoder.dart';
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
        '1. [P0-5] DrumRackPadEditorView auditions live DrumRackNode MIDI pitches (respecting pad M/S) & _DrumPatternRow exposes borderless M/S toggles',
        (WidgetTester tester) async {
          const script = '''
bpm: 128

kick = Drum(#kick)
perc = Drum(#conga_hi)
rack = DrumRack(sample: "analog_kick_909", rim.pitch: 0.72, crash.pan: 0.35)

#main 4bars {
    kick [X*2?0.65 _ _ _  X _ _ _  X _ _ _  X _ _ _]
    perc [x(5, 16, 3)]
    rack.snare [_ _ X _  _ _ X _  _ _ X _  _ _ X _]
}
''';
          final mounted = await mountStudioApp(
            tester,
            script: script,
            initialTab: StudioWorkbenchTab.drumMatrix,
          );
          final controller = mounted.controller;

          // 1A. Verify Euclidean rotation is projected from Rust DrumPatternLens (`Rot: 3`)
          expect(controller.lens.drumPatterns[1].euclideanRotation, equals(3));
          expect(find.text('Rot: 3'), findsOneWidget);

          // 1B. Verify _DrumPatternRow header M / S toggles are borderless, >= 24x24, and route
          // regular tracks to toggleTrackMute/Solo while dotted `rack.<voice>` rows route to pad `<voice>`!
          final kickMuteBtn = find.byKey(const Key('drum_row_mute_btn_kick'));
          final kickSoloBtn = find.byKey(const Key('drum_row_solo_btn_kick'));
          expect(kickMuteBtn, findsOneWidget);
          expect(kickSoloBtn, findsOneWidget);
          final kickMuteSize = tester.getSize(kickMuteBtn);
          expect(kickMuteSize.width, greaterThanOrEqualTo(24.0));
          expect(kickMuteSize.height, greaterThanOrEqualTo(24.0));
          final idleMuteContainer = tester.widget<Container>(
            find.descendant(of: kickMuteBtn, matching: find.byType(Container)),
          );
          expect(
            isBorderlessBox(idleMuteContainer.decoration as BoxDecoration?),
            isTrue,
          );

          await tester.tap(kickMuteBtn);
          await tester.pumpAndSettle();
          expect(
            controller.arrangementTrackStrips
                .firstWhere((s) => s.trackId == 'kick')
                .isMuted,
            isTrue,
          );

          await tester.tap(kickSoloBtn);
          await tester.pumpAndSettle();
          expect(
            controller.arrangementTrackStrips
                .firstWhere((s) => s.trackId == 'kick')
                .isSoloed,
            isTrue,
          );
          // Restore kick unmuted/unsoloed
          await tester.tap(kickMuteBtn);
          await tester.tap(kickSoloBtn);
          await tester.pumpAndSettle();

          // Dotted `rack.snare` row M / S routes to pad 2 (`snare`) on `rack`, NOT whole-rack mute!
          final rackSnareMuteBtn = find.byKey(
            const Key('drum_row_mute_btn_rack.snare'),
          );
          final rackSnareSoloBtn = find.byKey(
            const Key('drum_row_solo_btn_rack.snare'),
          );
          expect(rackSnareMuteBtn, findsOneWidget);
          expect(rackSnareSoloBtn, findsOneWidget);
          await tester.tap(rackSnareMuteBtn);
          await tester.pumpAndSettle();
          expect(controller.lens.drumRacks.first.pads[2].muted, isTrue);
          expect(controller.sourceCode, contains('snare.gain: 0'));
          expect(
            controller.arrangementTrackStrips
                .where((s) => s.trackId == 'rack')
                .every((s) => !s.isMuted),
            isTrue,
          );
          await tester.tap(rackSnareMuteBtn);
          await tester.pumpAndSettle();
          expect(controller.lens.drumRacks.first.pads[2].muted, isFalse);

          // 1C. Vertical drag on step 0 (`X*2?0.65`) coalesces mid-drag (0 .vs commits) and preserves `*2` & `?0.65`!
          final sourceBeforeStepDrag = controller.sourceCode;
          final step0 = find.byKey(const Key('drum_step_cell_0_0'));
          expect(step0, findsOneWidget);
          final stepDrag = await tester.startGesture(tester.getCenter(step0));
          for (int k = 0; k < 5; k++) {
            await stepDrag.moveBy(const Offset(0.0, 6.0));
            await tester.pump(const Duration(milliseconds: 16));
            expect(
              controller.sourceCode,
              equals(sourceBeforeStepDrag),
              reason:
                  'Vertical step drag must NOT commit .vs on mid-drag frames',
            );
          }
          await stepDrag.up();
          await tester.pumpAndSettle();
          expect(controller.sourceCode, isNot(equals(sourceBeforeStepDrag)));
          final updatedCell0 = controller.lens.drumPatterns.first.steps.first;
          expect(updatedCell0.subdivision, equals(2));
          expect(updatedCell0.probability, closeTo(0.65, 0.02));
          expect(controller.lens.diagnostics.where((d) => d.isError), isEmpty);

          // 1D. Switch to 16-Pad DrumRack Editor and verify live DrumRackNode audition + per-pad M/S
          await tester.tap(find.byKey(const Key('drum_matrix_pads_tab_btn')));
          await tester.pumpAndSettle();
          expect(
            find.byKey(const Key('drum_rack_pad_editor_root')),
            findsOneWidget,
          );

          final inspectorBox =
              tester
                      .widget<Container>(
                        find.byKey(const Key('drum_rack_pad_inspector')),
                      )
                      .decoration
                  as BoxDecoration?;
          expect(isBorderlessBox(inspectorBox), isTrue);

          mounted.driver.legacyPlayDrumCalls.clear();
          mounted.driver.playSynthNoteCalls.clear();
          controller.transport.drainCapturedMidiEvents();

          // Tap Pad 1 (`C#1 · rim`, MIDI 37 -> scientific C#2) -> routes via `playSynthNote('C#2', waveform: 'rack')`, NOT `playDrum`!
          await tester.tap(find.byKey(const Key('drum_rack_pad_1')));
          await tester.pumpAndSettle();
          expect(mounted.driver.legacyPlayDrumCalls, isEmpty);
          expect(mounted.driver.playSynthNoteCalls, hasLength(1));
          expect(
            mounted.driver.playSynthNoteCalls.last.noteName,
            equals('C#2'),
          );
          expect(
            mounted.driver.playSynthNoteCalls.last.waveform,
            equals('rack'),
          );
          expect(
            mounted.driver.playSynthNoteCalls.last.velocity,
            closeTo(0.90, 0.01),
          );
          expect(
            controller.transport.capturedMidiEvents.last.noteName,
            equals('C#2'),
          );
          expect(
            controller.transport.capturedMidiEvents.last.velocity,
            closeTo(0.90, 0.01),
          );

          // Tap Pad 13 (`C#2 · crash`, MIDI 49 -> scientific C#3) -> routes via `playSynthNote('C#3', waveform: 'rack')`, NOT `playDrum`!
          await tester.tap(find.byKey(const Key('drum_rack_pad_13')));
          await tester.pumpAndSettle();
          expect(mounted.driver.legacyPlayDrumCalls, isEmpty);
          expect(mounted.driver.playSynthNoteCalls, hasLength(2));
          expect(
            mounted.driver.playSynthNoteCalls.last.noteName,
            equals('C#3'),
          );
          expect(
            mounted.driver.playSynthNoteCalls.last.waveform,
            equals('rack'),
          );
          expect(
            controller.transport.capturedMidiEvents.last.noteName,
            equals('C#3'),
          );
          final unselectedSamplePadBox =
              tester
                      .widget<Container>(
                        find
                            .descendant(
                              of: find.byKey(const Key('drum_rack_pad_0')),
                              matching: find.byType(Container),
                            )
                            .first,
                      )
                      .decoration
                  as BoxDecoration?;
          expect(isBorderlessBox(unselectedSamplePadBox), isTrue);

          // Tap `[Hit]` (`drum_rack_pad_audition_btn`) while Pad 13 is unmuted -> `playSynthNote('C#3', waveform: 'rack')`, `0` `playDrum`!
          mounted.driver.playSynthNoteCalls.clear();
          await tester.tap(find.byKey(const Key('drum_rack_pad_audition_btn')));
          await tester.pumpAndSettle();
          expect(mounted.driver.legacyPlayDrumCalls, isEmpty);
          expect(mounted.driver.playSynthNoteCalls, hasLength(1));
          expect(
            mounted.driver.playSynthNoteCalls.last.noteName,
            equals('C#3'),
          );
          expect(
            mounted.driver.playSynthNoteCalls.last.waveform,
            equals('rack'),
          );

          // Mute Pad 13 via inspector `M` button -> tapping Pad 13 or `[Hit]` must NOT audition!
          await tester.tap(find.byKey(const Key('drum_rack_pad_mute_btn')));
          await tester.pumpAndSettle();
          expect(controller.lens.drumRacks.first.pads[13].muted, isTrue);
          expect(controller.sourceCode, contains('crash.gain: 0'));
          expect(controller.lens.diagnostics.where((d) => d.isError), isEmpty);

          mounted.driver.playSynthNoteCalls.clear();
          controller.transport.drainCapturedMidiEvents();
          await tester.tap(find.byKey(const Key('drum_rack_pad_audition_btn')));
          await tester.pumpAndSettle();
          expect(mounted.driver.legacyPlayDrumCalls, isEmpty);
          expect(mounted.driver.playSynthNoteCalls, isEmpty);
          expect(controller.transport.capturedMidiEvents, isEmpty);

          // Unmute Pad 13, then Solo Pad 1 (`C#1`, MIDI 37) via grid micro-toggle -> Pad 13 is silenced by Solo, Pad 1 plays!
          await tester.tap(find.byKey(const Key('drum_rack_pad_mute_btn')));
          await tester.pumpAndSettle();
          await tester.tap(find.byKey(const Key('drum_rack_pad_solo_1')));
          await tester.pumpAndSettle();
          expect(controller.lens.drumRacks.first.pads[1].soloed, isTrue);

          mounted.driver.playSynthNoteCalls.clear();
          controller.transport.drainCapturedMidiEvents();
          await tester.tap(find.byKey(const Key('drum_rack_pad_13')));
          await tester.pumpAndSettle();
          expect(mounted.driver.legacyPlayDrumCalls, isEmpty);
          expect(mounted.driver.playSynthNoteCalls, isEmpty);
          expect(controller.transport.capturedMidiEvents, isEmpty);

          await tester.tap(find.byKey(const Key('drum_rack_pad_1')));
          await tester.pumpAndSettle();
          expect(mounted.driver.legacyPlayDrumCalls, isEmpty);
          expect(mounted.driver.playSynthNoteCalls, hasLength(1));
          expect(
            mounted.driver.playSynthNoteCalls.last.noteName,
            equals('C#2'),
          );
          expect(
            mounted.driver.playSynthNoteCalls.last.waveform,
            equals('rack'),
          );
          expect(
            controller.transport.capturedMidiEvents.last.noteName,
            equals('C#2'),
          );
        },
      );

      testWidgets(
        '2. [P1-2] SamplerChop zero-crossing snap (Shift bypass), commit-on-release, custom marker/fade preservation, & Slice to DrumRack',
        (WidgetTester tester) async {
          // 2A. Direct mathematical & RIFF WAV (16-bit, 24-bit PCM, & 32-bit IEEE float) verification of signed-PCM zero-crossing snap
          final sine201 = List<double>.generate(
            201,
            (int i) => math.sin((i - 50) * (math.pi / 25.0)),
            growable: false,
          );
          final decodedPcm24 = SampleWaveformDecoder.decodeSignedPcmWavBytes(
            encode24BitMonoRiffWav(sine201),
          );
          expect(decodedPcm24, hasLength(201));
          expect(decodedPcm24.first, closeTo(0.0, 1e-4));
          expect(decodedPcm24[37], lessThan(-0.9));
          final decodedFloat32Pcm =
              SampleWaveformDecoder.decodeSignedPcmWavBytes(
                encode32BitFloatMonoRiffWav(sine201),
              );
          expect(decodedFloat32Pcm, hasLength(201));
          expect(decodedFloat32Pcm.any((double s) => s < -0.9), isTrue);
          // Exact zero crossing at i = 50 -> ratio = 50 / 200 = 0.25
          final snapped = SamplerChopStudioPanel.snapRatioToNearestZeroCrossing(
            rawRatio: 0.241,
            samples: decodedFloat32Pcm,
            searchWindowRatio: 0.03,
            bypassSnap: false,
          );
          expect(snapped, closeTo(0.25, 1e-4));

          final bypassed =
              SamplerChopStudioPanel.snapRatioToNearestZeroCrossing(
                rawRatio: 0.241,
                samples: decodedFloat32Pcm,
                searchWindowRatio: 0.03,
                bypassSnap: true,
              );
          expect(bypassed, closeTo(0.241, 1e-6));

          // Build a 4,001-frame 16-bit stereo RIFF WAV whose UNIQUE signed zero-crossing in `[0.22, 0.30]`
          // is at frame 1000 (`ratio = 1000 / 4000 = 0.2500`), with a deceptive strictly-positive (`+0.03`)
          // envelope dip at frame 1032 (`ratio = 0.2580`) so unsigned peak fallback would snap to `0.258` instead of `0.25`!
          final pcmFrames = List<double>.generate(4001, (int i) {
            if (i < 880 || i > 1200) {
              return math.sin(i * 0.08) * 0.75;
            }
            if (i < 995) return -0.80;
            if (i <= 1005) return (i - 1000) * 0.16;
            final d = i - 1032;
            return 0.80 - 0.77 * math.exp(-(d * d) / 18.0);
          }, growable: false);
          final snareWavBytes = encode16BitStereoRiffWav(pcmFrames, pcmFrames);

          // 2B. Mounted SamplerChopStudioPanel drag commit-on-release + Slice to Drum Pattern + Slice to DrumRack + 1-slice chop
          const samplerScript = '''
bpm: 128
// sampler_bounds: brk loop=0.08..0.94 fade=0.04..0.09
brk = Sample("@drums/snare.wav")
    .slice([0, 0.24, 0.53, 0.79], start: 0.08, end: 0.94)
    .lpf(4.8khz, res: 0.4)

#main 2bars {
    brk [0 _ 1 _]
}
''';
          final mounted = await mountStudioApp(
            tester,
            script: samplerScript,
            initialTab: StudioWorkbenchTab.samplerChops,
          );
          final controller = mounted.controller;
          controller.sampleWaveformDecoder.registerSampleBytes(
            '@drums/snare.wav',
            snareWavBytes,
          );
          final resolvedPcm = controller.getDecodedPcmOrPeaksForSample(
            '@drums/snare.wav',
          );
          expect(resolvedPcm, hasLength(4001));
          expect(resolvedPcm.any((double s) => s < -0.75), isTrue);
          await tester.pumpAndSettle();

          // Idle step cell (`hasSlice == true`) is borderless, and default `'Beats'` warp badge uses monochrome secondaryText!
          final idleStep0Box =
              tester
                      .widget<Container>(
                        find.byKey(const Key('sampler_chop_step_0')),
                      )
                      .decoration
                  as BoxDecoration?;
          expect(isBorderlessBox(idleStep0Box), isTrue);
          final warpBadgeText = tester.widget<Text>(
            find.descendant(
              of: find.byKey(const Key('sampler_warp_mode_badge')),
              matching: find.byType(Text),
            ),
          );
          expect(warpBadgeText.data, equals('Beats'));
          expect(
            warpBadgeText.style?.color,
            equals(controller.themeManager.theme.secondaryText),
          );

          final marker1 = find.byKey(const Key('slice_marker_1'));
          expect(marker1, findsOneWidget);
          final srcBeforeMarkerDrag = controller.sourceCode;

          final mDrag = await tester.startGesture(tester.getCenter(marker1));
          for (int step = 0; step < 6; step++) {
            await mDrag.moveBy(
              step == 0 ? const Offset(20.0, 0.0) : const Offset(1.5, 0.0),
            );
            await tester.pump(const Duration(milliseconds: 16));
            expect(
              controller.sourceCode,
              equals(srcBeforeMarkerDrag),
              reason:
                  'Dragging slice_marker_1 must pass persist: false until release',
            );
          }
          await mDrag.up();
          await tester.pumpAndSettle();
          expect(controller.sourceCode, isNot(equals(srcBeforeMarkerDrag)));
          expect(controller.sourceCode, contains('0.25'));
          expect(
            controller.lens.diagnostics.where((d) => d.isError),
            isEmpty,
            reason:
                '${controller.lens.diagnostics.map((d) => d.message).toList()}',
          );

          // Slice to Drum Pattern preserves custom .slice([...]) markers & fades and emits 4 steps (not clamped to 8!)
          await tester.tap(
            find.byKey(const Key('sampler_slice_to_drum_pattern_btn')),
          );
          await tester.pumpAndSettle();
          expect(controller.sourceCode, contains('[0, 0.25, 0.53, 0.79]'));
          expect(
            controller.sourceCode,
            contains('// sampler_bounds: brk loop=0.08..0.94 fade=0.04..0.09'),
          );
          expect(controller.sourceCode, contains('brk [0 1 2 3]'));

          // Slice to DrumRack button is borderless & generates `brk_rack` + chromatic MIDI sequence
          final sliceToMidiBox =
              tester
                      .widget<Container>(
                        find.byKey(const Key('sampler_slice_to_midi_btn')),
                      )
                      .decoration
                  as BoxDecoration?;
          expect(isBorderlessBox(sliceToMidiBox), isTrue);

          final sliceToRackBtn = find.byKey(
            const Key('sampler_slice_to_drum_rack_btn'),
          );
          await tester.ensureVisible(sliceToRackBtn);
          await tester.pumpAndSettle();
          await tester.tap(sliceToRackBtn);
          await tester.pumpAndSettle();
          expect(
            controller.sourceCode,
            contains(
              'brk_rack = Sample("@drums/snare.wav").slice_to_drum_rack(4, choke_group: 1)',
            ),
          );
          expect(
            controller.lens.drumRacks.any((r) => r.instrumentId == 'brk_rack'),
            isTrue,
          );
          expect(
            controller.lens.melodicSequences.any(
              (m) => m.instrumentId == 'brk_rack',
            ),
            isTrue,
          );
          expect(
            controller.lens.diagnostics.where((d) => d.isError),
            isEmpty,
            reason:
                '${controller.lens.diagnostics.map((d) => d.message).toList()}',
          );

          // [R3-B4] 1-slice chop (`1..32` range) via updateActiveSampleParameters + mounted `Slice to Drum Pattern` tap
          // emits `.slice(1` and `brk [0]` (never clamped up to `.slice(2)` / `[0 1]`)!
          controller.clearCustomSliceMarkersForTrack('brk');
          controller.updateActiveSampleParameters(
            sliceCount: 1,
            startRatio: 0.0,
            endRatio: 1.0,
            fadeInRatio: 0.0,
            fadeOutRatio: 0.0,
          );
          await tester.pumpAndSettle();
          expect(controller.activeSampleChop?.sliceCount, equals(1));
          expect(controller.sourceCode, contains('.slice(1)'));

          final sliceToDrumBtn = find.byKey(
            const Key('sampler_slice_to_drum_pattern_btn'),
          );
          await tester.ensureVisible(sliceToDrumBtn);
          await tester.pumpAndSettle();
          await tester.tap(sliceToDrumBtn);
          await tester.pumpAndSettle();
          expect(controller.sourceCode, contains('.slice(1)'));
          expect(controller.sourceCode, contains('    brk      [0]\n'));
          expect(controller.sourceCode, isNot(contains('[0 1]')));
          expect(
            controller.lens.diagnostics.where((d) => d.isError),
            isEmpty,
            reason:
                '${controller.lens.diagnostics.map((d) => d.message).toList()}',
          );
        },
      );
    },
  );
}
