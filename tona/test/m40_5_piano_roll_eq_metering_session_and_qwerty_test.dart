import 'dart:io';

import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:tona/main.dart';
import 'package:tona/src/core/bridge/web_audio/web_audio_driver.dart';
import 'package:tona/src/features/live_arranger/live_scene_clip_launcher_grid.dart';

import 'test_font_loader.dart';

RuntimeTelemetryFrame _frame({
  bool isRunning = false,
  double peakL = 0.0,
  double peakR = 0.0,
  double phaseCorrelation = 1.0,
  List<double> spectrumBins = const <double>[],
  List<double> trackEqSpectrumBins = const <double>[],
  Map<String, (double, double)> trackPeaks = const <String, (double, double)>{},
  double cpuLoadPercent = 0.0,
  double integratedLufs = -70.0,
  double momentaryLufs = -70.0,
  double shortTermLufs = -70.0,
  Map<String, double> compressorGrDb = const <String, double>{},
}) => RuntimeTelemetryFrame(
  currentBeat: 0.0,
  bpm: 124.0,
  isRunning: isRunning,
  loopLengthBeats: 16.0,
  activeSection: 'intro',
  peakL: peakL,
  peakR: peakR,
  rmsL: peakL * 0.7,
  rmsR: peakR * 0.7,
  phaseCorrelation: phaseCorrelation,
  scopeSamples: const <double>[],
  spectrumBins: spectrumBins,
  activeModulations: const <ModArcTelemetry>[],
  trackPeaks: trackPeaks,
  activeSourceSpans: const <(int, int, double)>[],
  cpuLoadPercent: cpuLoadPercent,
  integratedLufs: integratedLufs,
  momentaryLufs: momentaryLufs,
  shortTermLufs: shortTermLufs,
  compressorGrDb: compressorGrDb,
  trackEqSpectrumBins: trackEqSpectrumBins,
);

/// Captures note-on / note-off calls dispatched by UI surfaces directly to WebAudioDriver.
final class _RecordingWebAudioDriver extends WebAudioDriver {
  final List<String> noteOns = <String>[];
  final List<String> noteOffs = <String>[];
  final List<bool> sessionRecordArmCalls = <bool>[];
  bool simulateLookaheadWeb = false;
  String? cannedRecordedSpansJson;

  @override
  bool get usesLookaheadScheduler => simulateLookaheadWeb;

  @override
  void init() {}

  @override
  Future<String?> setSessionRecordingArmed(bool armed) async {
    sessionRecordArmCalls.add(armed);
    return armed ? '[]' : cannedRecordedSpansJson;
  }

  @override
  void playSynthNote(
    String noteName, {
    double durationSec = 0.35,
    String waveform = 'sawtooth',
    double velocity = 0.85,
  }) {
    noteOns.add(noteName);
  }

  @override
  void noteOff(String noteName) {
    noteOffs.add(noteName);
  }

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

const String _m405PolyScript = '''
bpm: 120
root: C3
scale: #minor

lead = PolySynth(waveform: #saw)
bass = PolySynth(waveform: #sine)

#main 4bars {
    lead [<C3:2@0.90 E3:2@0.80 G3:2@0.75> _ _ _  A3:1@0.85 _ C4:1@0.80 _  _ _ _ _  _ _ _ _]
    bass [C2:4 _ _ _  G1:4 _ _ _  _ _ _ _  _ _ _ _]
}
''';

const String _m405EqAndSessionScript = '''
bpm: 124
lead = PolySynth(waveform: #saw).eq(low_freq: 100hz, low: 0db, mid_freq: 600hz, mid: 3db, mid_q: 1.4, high_freq: 6khz, high: -2db)
bass = PolySynth(waveform: #sine)
kick = Drum(#kick)
snare = Drum(#snare)

#intro 2bars {
    lead [C4 _ E4 _  G4 _ E4 _]
    kick [X _ _ _  x _ _ _]
}

#drop 2bars {
    lead [G4 _ B4 _  D5 _ B4 _]
    bass [C2:2 _ _ _  G1:2 _ _ _]
    kick [X _ _ _  X _ _ _]
    snare [_ _ _ _  X _ _ _]
}

live {
    launch: 1bar
    #intro then next
}

song {
    #intro
    #drop
}
''';

Future<({TonaStudioController controller, _RecordingWebAudioDriver audio})>
_mountRealStudioApp(
  WidgetTester tester, {
  required String script,
  required StudioWorkbenchTab initialTab,
  Size surfaceSize = const Size(1600, 1080),
  bool sessionMatrixMode = false,
}) async {
  tester.view.physicalSize = surfaceSize;
  tester.view.devicePixelRatio = 1.0;
  addTearDown(() {
    tester.view.resetPhysicalSize();
    tester.view.resetDevicePixelRatio();
  });

  final dir = Directory.systemTemp.createTempSync('tona_m40_5_test_');
  addTearDown(() {
    if (dir.existsSync()) dir.deleteSync(recursive: true);
  });

  final bridge = TonaRustBridge.open(storageDirPath: dir.path);
  expect(
    bridge.isNativeFfiBound,
    isTrue,
    reason: 'M40.5 requires compiled Rust FFI bridge (libtonalang.so)',
  );

  final audio = _RecordingWebAudioDriver();
  final controller = TonaStudioController(
    bridge: bridge,
    webAudioDriver: audio,
    initialScript: script,
    initialIsPlaying: false,
  );
  addTearDown(controller.dispose);
  await controller.initialize(
    startTelemetryLoop: false,
    restoreFromDisk: false,
  );
  controller.loadScript(script, quantized: false);
  controller.selectWorkbenchTab(initialTab);
  controller.dockingEngine.setLeftCollapsed(true);
  controller.dockingEngine.setRightCollapsed(true);
  if (sessionMatrixMode && !controller.sessionMatrixMode) {
    controller.toggleArrangementSessionMode();
  }

  await tester.pumpWidget(TonaLiveStudioApp(controller: controller));
  await tester.pumpAndSettle();
  return (controller: controller, audio: audio);
}

void _expectCleanStatusBanner(TonaStudioController ctrl) {
  final banner = (ctrl.lastStatusBanner ?? '').toLowerCase();
  expect(
    banner.contains('invalid') ||
        banner.contains('error') ||
        banner.contains('unknown'),
    isFalse,
    reason: 'Unexpected error in lastStatusBanner: "${ctrl.lastStatusBanner}"',
  );
}

void main() {
  setUpAll(() async {
    TestWidgetsFlutterBinding.ensureInitialized();
    await loadRealTestFonts();
  });

  group(
    'M40.5 Pillar 1: Piano Roll Atomic Editing, Expressive Tools & Continuous CC Lanes',
    () {
      test(
        'PianoRollPropertyLane exposes continuous Pitch-Bend / CC1 / CC64 / Expression lanes',
        () {
          expect(
            PianoRollPropertyLane.values
                .map((PianoRollPropertyLane l) => l.wireKey)
                .toList(),
            <String>[
              'velocity',
              'chance',
              'pan',
              'cutoff',
              'bend',
              'timbre',
              'sustain',
              'pressure',
            ],
          );
          expect(PianoRollPropertyLane.mpePitch.label, 'Pitch Bend');
          expect(PianoRollPropertyLane.mpePitch.isBipolar, isTrue);
          expect(PianoRollPropertyLane.mpePitch.isContinuousCurve, isTrue);
          expect(PianoRollPropertyLane.cc1Mod.label, 'CC1 Mod');
          expect(PianoRollPropertyLane.cc1Mod.isContinuousCurve, isTrue);
          expect(PianoRollPropertyLane.cc64Sustain.label, 'CC64 Sust');
          expect(PianoRollPropertyLane.cc64Sustain.isContinuousCurve, isTrue);
          expect(PianoRollPropertyLane.expression.label, 'Expr CC11');
          expect(PianoRollPropertyLane.expression.isContinuousCurve, isTrue);
          expect(PianoRollPropertyLane.velocity.isContinuousCurve, isFalse);
          expect(PianoRollPropertyLane.chance.isContinuousCurve, isFalse);
          expect(PianoRollStrumDirection.values.length, 3);
        },
      );

      testWidgets(
        'Mounted Piano Roll exposes Free off-grid toggle, Humanize, Strum, and Legato; chord mutations persist in 1 undo step',
        (WidgetTester tester) async {
          final env = await _mountRealStudioApp(
            tester,
            script: _m405PolyScript,
            initialTab: StudioWorkbenchTab.pianoRoll,
          );
          final ctrl = env.controller;

          // Open Piano Roll Tools drawer to reveal expressive tools
          await tester.tap(
            find.byKey(const Key('piano_roll_tools_drawer_toggle_btn')),
          );
          await tester.pumpAndSettle();

          final freeBtn = find.byKey(const Key('piano_roll_offgrid_snap_btn'));
          final humanizeBtn = find.byKey(const Key('piano_roll_humanize_btn'));
          final strumBtn = find.byKey(const Key('piano_roll_strum_btn'));
          final legatoBtn = find.byKey(const Key('piano_roll_legato_btn'));
          expect(freeBtn, findsOneWidget);
          expect(humanizeBtn, findsOneWidget);
          expect(strumBtn, findsOneWidget);
          expect(legatoBtn, findsOneWidget);

          // Toggle Free off-grid drag mode cleanly without layout overflow.
          await tester.ensureVisible(freeBtn);
          await tester.pumpAndSettle();
          await tester.tap(freeBtn);
          await tester.pumpAndSettle();
          expect(tester.takeException(), isNull);

          // Atomic multi-note move_polyphonic_notes (with off-grid nudge) preserves siblings
          // and rolls back ALL moved notes in 1 single undoLastOperation() step!
          final beforeMove = ctrl.sourceCode;
          ctrl.movePolyphonicPianoRollNotes(
            seqIndex: 0,
            moves: <
              ({
                int fromStep,
                int fromMidi,
                int toStep,
                int deltaSemitones,
                double? nudgeBeats,
              })
            >[
              (
                fromStep: 0,
                fromMidi: 48, // C3 -> D3 (+2st) at step 1
                toStep: 1,
                deltaSemitones: 2,
                nudgeBeats: 0.03,
              ),
              (
                fromStep: 0,
                fromMidi: 52, // E3 -> F3 (+1st) staying on step 0
                toStep: 0,
                deltaSemitones: 1,
                nudgeBeats: null,
              ),
            ],
          );
          await tester.pumpAndSettle();
          expect(ctrl.sourceCode, isNot(equals(beforeMove)));
          expect(ctrl.sourceCode, contains('D3'));
          expect(ctrl.sourceCode, contains('F3'));
          expect(ctrl.sourceCode, contains('G3'));
          expect(ctrl.sourceCode, contains('nudge:'));
          _expectCleanStatusBanner(ctrl);

          // 1 undo step restores BOTH C3 and E3 on step 0!
          ctrl.undoLastOperation();
          await tester.pumpAndSettle();
          expect(ctrl.sourceCode, contains('C3'));
          expect(ctrl.sourceCode, contains('E3'));
          expect(ctrl.sourceCode, isNot(contains('F3')));

          // Atomic paste + resize + delete round-trip through real Rust FFI in 1 undo step each.
          final beforePaste = ctrl.sourceCode;
          ctrl.pastePolyphonicPianoRollNotes(
            seqIndex: 0,
            inserts: <({int stepIndex, PolyphonicPitchSpec note})>[
              (
                stepIndex: 2,
                note: const PolyphonicPitchSpec(
                  noteName: 'Bb3',
                  midi: 58,
                  velocity: 0.84,
                  durationSteps: 1.0,
                ),
              ),
            ],
          );
          await tester.pumpAndSettle();
          expect(ctrl.sourceCode, contains('Bb3'));
          _expectCleanStatusBanner(ctrl);

          ctrl.resizePolyphonicPianoRollNotes(
            seqIndex: 0,
            resizes: <({int stepIndex, int pitchMidi, double durationSteps})>[
              (stepIndex: 2, pitchMidi: 58, durationSteps: 3.0),
            ],
          );
          await tester.pumpAndSettle();
          expect(ctrl.sourceCode, contains('Bb3:3'));
          _expectCleanStatusBanner(ctrl);

          ctrl.deletePolyphonicPianoRollNotes(
            seqIndex: 0,
            targets: <({int stepIndex, int pitchMidi})>[
              (stepIndex: 2, pitchMidi: 58),
            ],
          );
          await tester.pumpAndSettle();
          expect(ctrl.sourceCode, isNot(contains('Bb3')));
          _expectCleanStatusBanner(ctrl);
          expect(ctrl.sourceCode.trim(), isNotEmpty);
          expect(beforePaste.trim(), isNotEmpty);

          // Tap Legato -> dispatches canonical legato_melodic_sequence and extends shorter notes.
          final beforeLegato = ctrl.sourceCode;
          await tester.ensureVisible(legatoBtn);
          await tester.pumpAndSettle();
          await tester.tap(legatoBtn);
          await tester.pumpAndSettle();
          expect(ctrl.sourceCode, isNot(equals(beforeLegato)));
          expect(ctrl.sourceCode, contains('A3:2'));
          _expectCleanStatusBanner(ctrl);

          // Tap Strum -> dispatches canonical strum_melodic_sequence adding ascending nudge offsets.
          final beforeStrum = ctrl.sourceCode;
          await tester.ensureVisible(strumBtn);
          await tester.pumpAndSettle();
          await tester.tap(strumBtn);
          await tester.pumpAndSettle();
          expect(ctrl.sourceCode, isNot(equals(beforeStrum)));
          expect(ctrl.sourceCode, contains('nudge:'));
          _expectCleanStatusBanner(ctrl);

          // Tap Humanize -> dispatches canonical humanize_melodic_sequence (Rust fast_rands).
          final beforeHumanize = ctrl.sourceCode;
          await tester.ensureVisible(humanizeBtn);
          await tester.pumpAndSettle();
          await tester.tap(humanizeBtn);
          await tester.pumpAndSettle();
          expect(ctrl.sourceCode, isNot(equals(beforeHumanize)));
          _expectCleanStatusBanner(ctrl);

          // Verify canonical apply_expression_curve_to_sequence mutates SPEC.md §5.2 expression
          // locks (bend / timbre / sustain / pressure) in 1 atomic FFI edit per lane with 0 errors,
          // and hydrates expressionCurves directly on MelodicSequenceLens!
          final beforeCurve = ctrl.sourceCode;
          ctrl.applyExpressionCurveToSequence(
            seqIndex: 0,
            lane: 'bend',
            points: <({int stepIndex, double normalizedValue})>[
              (stepIndex: 4, normalizedValue: 0.75),
              (stepIndex: 6, normalizedValue: 0.25),
            ],
          );
          ctrl.applyExpressionCurveToSequence(
            seqIndex: 0,
            lane: 'timbre',
            points: <({int stepIndex, double normalizedValue})>[
              (stepIndex: 4, normalizedValue: 0.72),
            ],
          );
          ctrl.applyExpressionCurveToSequence(
            seqIndex: 0,
            lane: 'sustain',
            points: <({int stepIndex, double normalizedValue})>[
              (stepIndex: 4, normalizedValue: 1.0),
            ],
          );
          ctrl.applyExpressionCurveToSequence(
            seqIndex: 0,
            lane: 'pressure',
            points: <({int stepIndex, double normalizedValue})>[
              (stepIndex: 4, normalizedValue: 0.64),
            ],
          );
          await tester.pumpAndSettle();
          expect(ctrl.sourceCode, isNot(equals(beforeCurve)));
          _expectCleanStatusBanner(ctrl);
          expect(ctrl.sourceCode, contains('bend: 6'));
          expect(ctrl.sourceCode, contains('bend: -6'));
          expect(ctrl.sourceCode, contains('timbre: 0.72'));
          expect(ctrl.sourceCode, contains('sustain: 1'));
          expect(ctrl.sourceCode, contains('pressure: 0.64'));
          final hydratedSeq = ctrl.lens.melodicSequences.first;
          expect(hydratedSeq.expressionValueAt('bend', 4), closeTo(0.75, 0.03));
          expect(
            hydratedSeq.expressionValueAt('timbre', 4),
            closeTo(0.72, 0.03),
          );
          expect(
            hydratedSeq.expressionValueAt('sustain', 4),
            closeTo(1.0, 0.03),
          );
          expect(
            hydratedSeq.expressionValueAt('pressure', 4),
            closeTo(0.64, 0.03),
          );
        },
      );
    },
  );

  group('M40.5 Pillar 2: Parametric EQ Shapes, Scoped RTA & Mix/CPU/LUFS Metering', () {
    test(
      'EqBandShape responseDb renders distinct physics for all 6 parametric shapes',
      () {
        expect(EqBandShape.values.length, 6);
        expect(
          EqBandShape.responseDb(
            shape: EqBandShape.hpf,
            freqHz: 40.0,
            centerHz: 200.0,
            gainDb: 0.0,
            q: 1.0,
          ),
          lessThan(-10.0),
        );
        expect(
          EqBandShape.responseDb(
            shape: EqBandShape.hpf,
            freqHz: 2000.0,
            centerHz: 200.0,
            gainDb: 0.0,
            q: 1.0,
          ).abs(),
          lessThan(1.0),
        );
        expect(
          EqBandShape.responseDb(
            shape: EqBandShape.lpf,
            freqHz: 8000.0,
            centerHz: 1000.0,
            gainDb: 0.0,
            q: 1.0,
          ),
          lessThan(-10.0),
        );
        expect(
          EqBandShape.responseDb(
            shape: EqBandShape.lpf,
            freqHz: 100.0,
            centerHz: 1000.0,
            gainDb: 0.0,
            q: 1.0,
          ).abs(),
          lessThan(1.0),
        );
        expect(
          EqBandShape.responseDb(
            shape: EqBandShape.notch,
            freqHz: 1000.0,
            centerHz: 1000.0,
            gainDb: 0.0,
            q: 4.0,
          ),
          lessThan(-18.0),
        );
        expect(
          EqBandShape.responseDb(
            shape: EqBandShape.notch,
            freqHz: 200.0,
            centerHz: 1000.0,
            gainDb: 0.0,
            q: 4.0,
          ).abs(),
          lessThan(1.5),
        );

        final bellWide = EqBandShape.responseDb(
          shape: EqBandShape.bell,
          freqHz: 2000.0,
          centerHz: 1000.0,
          gainDb: 6.0,
          q: 0.7,
        );
        final bellNarrow = EqBandShape.responseDb(
          shape: EqBandShape.bell,
          freqHz: 2000.0,
          centerHz: 1000.0,
          gainDb: 6.0,
          q: 6.0,
        );
        expect(bellWide, greaterThan(bellNarrow));

        final lowShelfLow = EqBandShape.responseDb(
          shape: EqBandShape.lowShelf,
          freqHz: 40.0,
          centerHz: 200.0,
          gainDb: 6.0,
          q: 0.7,
        );
        final lowShelfHigh = EqBandShape.responseDb(
          shape: EqBandShape.lowShelf,
          freqHz: 8000.0,
          centerHz: 200.0,
          gainDb: 6.0,
          q: 0.7,
        );
        expect(lowShelfLow, greaterThan(lowShelfHigh + 4.0));

        final highShelfHigh = EqBandShape.responseDb(
          shape: EqBandShape.highShelf,
          freqHz: 12000.0,
          centerHz: 3000.0,
          gainDb: -6.0,
          q: 0.7,
        );
        final highShelfLow = EqBandShape.responseDb(
          shape: EqBandShape.highShelf,
          freqHz: 80.0,
          centerHz: 3000.0,
          gainDb: -6.0,
          q: 0.7,
        );
        expect(highShelfHigh, lessThan(highShelfLow - 4.0));

        // Verify painter composite matches band shape overrides.
        const painter = ParametricEqMiniPainter(
          bands: <EqBandLens>[
            EqBandLens(band: 'low', freqHz: 120.0, gainDb: 0.0, q: 0.8),
            EqBandLens(band: 'peak1', freqHz: 1000.0, gainDb: 6.0, q: 2.0),
          ],
          bandShapes: <EqBandShape>[EqBandShape.hpf, EqBandShape.bell],
          fallbackFreqHz: 1000.0,
          fallbackGainDb: 0.0,
          spectrum64: <double>[],
          accentColor: Colors.green,
        );
        expect(painter.evaluateCompositeDb(30.0), lessThan(-10.0));
        expect(painter.evaluateCompositeDb(1000.0), greaterThan(5.0));

        // Verify MobileFilterBodeCurvePainter supports notch & shelf constructors cleanly.
        const bode = MobileFilterBodeCurvePainter(
          cutoffHz: 1000.0,
          resonance: 2.0,
          filterMode: 'notch',
          gainDb: 0.0,
        );
        expect(bode.filterMode, 'notch');
      },
    );

    test(
      'resolveScopedTrackEqSpectrumBins NEVER falls back to master mix spectrum on track mismatch',
      () {
        const masterBins = <double>[0.9, 0.8, 0.7, 0.6];
        const trackEqBins = <double>[0.25, 0.45, 0.15, 0.05];
        final liveWithOnlyMaster = _frame(
          spectrumBins: masterBins,
          trackEqSpectrumBins: const <double>[],
        );
        final liveWithTrackEq = _frame(
          spectrumBins: masterBins,
          trackEqSpectrumBins: trackEqBins,
        );

        // Selected track has only master bins -> MUST return empty, never masterBins!
        expect(
          resolveScopedTrackEqSpectrumBins(
            trackName: 'lead',
            selectedTrackId: 'lead',
            live: liveWithOnlyMaster,
            fallback: liveWithOnlyMaster,
          ),
          isEmpty,
        );
        // Selected track differs from owning track -> MUST return empty!
        expect(
          resolveScopedTrackEqSpectrumBins(
            trackName: 'bass',
            selectedTrackId: 'lead',
            live: liveWithTrackEq,
            fallback: liveWithTrackEq,
          ),
          isEmpty,
        );
        // Matching track with real post-EQ bins -> MUST return exact trackEqBins!
        expect(
          resolveScopedTrackEqSpectrumBins(
            trackName: 'Lead',
            selectedTrackId: 'lead',
            live: liveWithTrackEq,
            fallback: liveWithOnlyMaster,
          ),
          equals(trackEqBins),
        );
      },
    );

    test(
      'Honest CPU % readout, dBFS peak-hold, track-scoped GR, and smooth LUFS decay on stop',
      () {
        expect(formatHonestCpuPercentLabel(null), 'CPU --');
        expect(formatHonestCpuPercentLabel(double.nan), 'CPU --');
        expect(formatHonestCpuPercentLabel(0.0), 'CPU --');
        expect(formatHonestCpuPercentLabel(14.2), 'CPU 14%');
        expect(formatHonestCpuPercentLabel(120.0), 'CPU 100%');

        expect(mixerLinearPeakToDb(0.0), -60.0);
        expect(mixerLinearPeakToDb(1.0), closeTo(0.0, 0.05));
        expect(mixerLinearPeakToDb(0.5), closeTo(-6.02, 0.1));
        expect(formatMixerPeakHoldDb(-60.0), '-inf');
        expect(formatMixerPeakHoldDb(-6.24), '-6.2');
        expect(formatMixerPeakHoldDb(0.0), '+0.0');

        final teleWithGr = RuntimeTelemetryFrame.idle.copyWith(
          compressorGrDb: const <String, double>{
            'lead:comp': -4.2,
            'master_limiter': -1.8,
          },
        );
        expect(
          resolveMixerCompressorGrDb(teleWithGr, 'lead'),
          closeTo(4.2, 1e-4),
        );
        expect(
          resolveMixerCompressorGrDb(teleWithGr, 'master'),
          closeTo(1.8, 1e-4),
        );
        expect(resolveMixerCompressorGrDb(teleWithGr, 'bass'), isNull);

        // Stopped playback MUST smoothly decay previous loud LUFS instead of latching indefinitely.
        final display = resolveDecayingTopBarLufs(
          momentaryLufs: -11.5,
          shortTermLufs: -13.0,
          integratedLufs: -14.0,
          previousDisplayed: -70.0,
          isPlaying: true,
          peakLinear: 0.4,
        );
        expect(display, closeTo(-11.5, 1e-4));
        final nextStopped = resolveDecayingTopBarLufs(
          momentaryLufs: -11.5,
          shortTermLufs: -13.0,
          integratedLufs: -14.0,
          previousDisplayed: display,
          isPlaying: false,
          peakLinear: 0.0,
        );
        expect(nextStopped, lessThan(display));
        expect(nextStopped, greaterThan(-70.0));

        final decayedMix = computeDecayingLufsStep(
          rawLufs: -12.0,
          previousLufs: -12.0,
          isPlaying: false,
          peakLinear: 0.0,
          decayStepDb: 3.5,
        );
        expect(decayedMix, closeTo(-15.5, 1e-4));
      },
    );

    testWidgets(
      'Mounted top header stays calm (tiny stereo meter, no CPU/LUFS text clutter); Mix console shows LUFS, dB scale ticks, peak-hold, GR, and phase correlation',
      (WidgetTester tester) async {
        final env = await _mountRealStudioApp(
          tester,
          script: _m405EqAndSessionScript,
          initialTab: StudioWorkbenchTab.arranger,
        );
        final ctrl = env.controller;

        // Simplified Top Bar removes CPU and LUFS text badges and shows a calm placeholder meter when stopped.
        expect(find.byKey(const Key('top_bar_cpu_meter_pill')), findsNothing);
        expect(find.byKey(const Key('top_bar_lufs_readout')), findsNothing);
        expect(find.byKey(AppConstants.topBarMasterMeterKey), findsOneWidget);
        expect(find.byKey(const Key('top_bar_master_meter_L')), findsNothing);

        // Push live playback + telemetry -> tiny stereo meter L/R bars activate in the top bar.
        ctrl.play();
        ctrl.telemetryNotifier.value = _frame(
          isRunning: true,
          peakL: 0.707,
          peakR: 0.5,
          cpuLoadPercent: 18.4,
          momentaryLufs: -12.6,
          shortTermLufs: -13.4,
          integratedLufs: -14.2,
          phaseCorrelation: 0.82,
          compressorGrDb: const <String, double>{
            'lead:comp': -3.6,
            'master_limiter': -1.4,
          },
          trackPeaks: const <String, (double, double)>{'lead': (0.5, 0.45)},
        );
        await tester.pump();
        expect(find.byKey(const Key('top_bar_master_meter_L')), findsOneWidget);
        expect(find.byKey(const Key('top_bar_master_meter_R')), findsOneWidget);
        ctrl.stop();
        await tester.pump();

        // Open Mix console in place to verify LUFS with tabularFigures, dB scale, peak-hold, GR, and phase correlation bar.
        if (!ctrl.inPlaceMixerVisible) {
          ctrl.toggleInPlaceMixer();
          await tester.pumpAndSettle();
        }
        ctrl.telemetryNotifier.value = _frame(
          isRunning: true,
          peakL: 0.707,
          peakR: 0.5,
          cpuLoadPercent: 18.4,
          momentaryLufs: -12.6,
          shortTermLufs: -13.4,
          integratedLufs: -14.2,
          phaseCorrelation: 0.82,
          compressorGrDb: const <String, double>{
            'lead:comp': -3.6,
            'master_limiter': -1.4,
          },
          trackPeaks: const <String, (double, double)>{'lead': (0.5, 0.45)},
        );
        await tester.pump();
        final lufsBadgeText = tester.widget<Text>(
          find.descendant(
            of: find.byKey(const Key('mixer_master_lufs_badge')),
            matching: find.byType(Text),
          ),
        );
        expect(lufsBadgeText.data, 'I -14.2 LUFS');
        expect(
          lufsBadgeText.style?.fontFeatures,
          contains(const FontFeature.tabularFigures()),
        );
        expect(find.byKey(const Key('mixer_db_scale_master')), findsOneWidget);
        expect(find.byKey(const Key('mixer_peak_hold_master')), findsOneWidget);
        expect(
          find.byKey(const Key('mixer_master_phase_correlation')),
          findsOneWidget,
        );
        expect(
          find.byKey(const Key('mixer_master_phase_corr_label')),
          findsOneWidget,
        );
        expect(find.byKey(const Key('mixer_comp_gr_master')), findsOneWidget);
        expect(find.byKey(const Key('mixer_db_scale_lead')), findsOneWidget);
        expect(find.byKey(const Key('mixer_peak_hold_lead')), findsOneWidget);
        expect(find.byKey(const Key('mixer_comp_gr_lead')), findsOneWidget);

        // Persist EQ band shape (`#hpf`, `#notch`, `#lpf`) and shelf `Q` (`low_q`, `high_q`)
        // through real Rust FFI `updateTrackEqBand` and verify `.tona` + `EqBandLens` round-trip!
        ctrl.updateTrackEqBand(
          trackId: 'lead',
          band: 'low',
          q: 1.25,
          shape: 'hpf',
        );
        ctrl.updateTrackEqBand(
          trackId: 'lead',
          band: 'mid1',
          q: 2.6,
          shape: 'notch',
        );
        ctrl.updateTrackEqBand(
          trackId: 'lead',
          band: 'high',
          q: 1.15,
          shape: 'lpf',
        );
        await tester.pumpAndSettle();
        _expectCleanStatusBanner(ctrl);
        expect(ctrl.sourceCode, contains('low_shape: #hpf'));
        expect(ctrl.sourceCode, contains('low_q: 1.25'));
        expect(ctrl.sourceCode, contains('peak1_shape: #notch'));
        expect(ctrl.sourceCode, contains('high_shape: #lpf'));
        expect(ctrl.sourceCode, contains('high_q: 1.15'));
        final eqLens = ctrl.lens.eqLenses.firstWhere(
          (TrackEqLens e) => e.trackId == 'lead',
        );
        expect(eqLens.bands[0].shape, 'hpf');
        expect(eqLens.bands[0].q, closeTo(1.25, 0.02));
        expect(eqLens.bands[1].shape, 'notch');
        expect(eqLens.bands[3].shape, 'lpf');
        expect(eqLens.bands[3].q, closeTo(1.15, 0.02));
        expect(tester.takeException(), isNull);
      },
    );
  });

  group(
    'M40.5 Pillar 3: Session Matrix Empty Stop Slots, Drum Row Dimming & Engine Port Filter',
    () {
      test(
        'isInternalEnginePortName hides Audio() / AudioClip plumbing ports while preserving musical controls',
        () {
          for (final internal in const <String>[
            'in',
            'audio_in',
            'audio_out',
            'position_in',
            'record_in',
            'sidechain',
            'midi',
            'trigger',
            'gate_in',
            'cv_in',
            'playing',
            'start_beat',
            'length_beats',
            'loop_start_beats',
            'loop_end_beats',
            'source_bpm',
            'target_bpm',
            'bypass',
            'param_mod_id',
          ]) {
            expect(
              isInternalEnginePortName(internal),
              isTrue,
              reason: 'should hide $internal',
            );
          }
          for (final musical in const <String>[
            'cutoff',
            'res',
            'drive',
            'decay',
            'mix',
            'gain',
            'attack',
          ]) {
            expect(
              isInternalEnginePortName(musical),
              isFalse,
              reason: 'should show $musical',
            );
          }
        },
      );

      test(
        'DrumMatrixTouchStudio.isInactiveSectionPlaceholder classifies synthetic empty rows accurately',
        () {
          const emptyPlaceholder = DrumPatternLens(
            patternIndex: 0,
            instrumentId: 'snare',
            methodName: 'step',
            sectionName: 'intro',
            euclideanHits: null,
            euclideanSteps: null,
            callSpan: SourceByteSpan(
              startByte: 0,
              endByte: 0,
              line: 0,
              column: 0,
            ),
            steps: <DrumStepCell>[
              DrumStepCell(
                stepIndex: 0,
                state: DrumStepState.off,
                velocity: 0.0,
                subdivision: 1,
                probability: 1.0,
              ),
              DrumStepCell(
                stepIndex: 1,
                state: DrumStepState.off,
                velocity: 0.0,
                subdivision: 1,
                probability: 1.0,
              ),
            ],
          );
          const activePattern = DrumPatternLens(
            patternIndex: 1,
            instrumentId: 'kick',
            methodName: 'step',
            sectionName: 'intro',
            euclideanHits: null,
            euclideanSteps: null,
            callSpan: SourceByteSpan(
              startByte: 120,
              endByte: 164,
              line: 7,
              column: 4,
            ),
            steps: <DrumStepCell>[
              DrumStepCell(
                stepIndex: 0,
                state: DrumStepState.accent,
                velocity: 1.0,
                subdivision: 1,
                probability: 1.0,
              ),
              DrumStepCell(
                stepIndex: 1,
                state: DrumStepState.off,
                velocity: 0.0,
                subdivision: 1,
                probability: 1.0,
              ),
            ],
          );
          expect(
            DrumMatrixTouchStudio.isInactiveSectionPlaceholder(
              emptyPlaceholder,
            ),
            isTrue,
          );
          expect(
            DrumMatrixTouchStudio.isInactiveSectionPlaceholder(activePattern),
            isFalse,
          );
        },
      );

      testWidgets(
        'Mounted Session clip matrix renders distinct idle/empty-stop slots and persists non-clobbering per-cell follow actions across Tab toggles',
        (WidgetTester tester) async {
          final env = await _mountRealStudioApp(
            tester,
            script: _m405EqAndSessionScript,
            initialTab: StudioWorkbenchTab.arranger,
            sessionMatrixMode: true,
          );
          final ctrl = env.controller;

          // Mounted LiveSceneClipLauncherGrid shows empty slots as Stop indicators without clipping/overflow.
          expect(find.byType(LiveSceneClipLauncherGrid), findsOneWidget);
          expect(find.text('Stop'), findsWidgets);

          // Configure distinct per-cell follow actions on two sibling tracks in scene 0 (`lead` & `kick`).
          final leadCell = find.byKey(const Key('matrix_clip_launch_0_lead'));
          final kickCell = find.byKey(const Key('matrix_clip_launch_0_kick'));
          expect(leadCell, findsOneWidget);
          expect(kickCell, findsOneWidget);

          // Secondary-tap lead once (-> Repeat) and kick twice (-> Repeat -> Random).
          await tester.ensureVisible(leadCell);
          await tester.pumpAndSettle();
          await tester.tap(leadCell, buttons: 2);
          await tester.pumpAndSettle();
          await tester.ensureVisible(kickCell);
          await tester.pumpAndSettle();
          await tester.tap(kickCell, buttons: 2);
          await tester.pumpAndSettle();
          await tester.tap(kickCell, buttons: 2);
          await tester.pumpAndSettle();
          _expectCleanStatusBanner(ctrl);

          expect(ctrl.cellFollowActionFor(0, 'lead'), 'repeat');
          expect(ctrl.cellFollowActionFor(0, 'kick'), 'random');
          expect(ctrl.sourceCode, contains('#intro.lead'));
          expect(ctrl.sourceCode, contains('#intro.kick'));

          // Toggle Tab view (Session -> Arrangement -> Session) — Rust SSOT cell follow badges MUST survive!
          ctrl.toggleArrangementSessionMode();
          await tester.pumpAndSettle();
          expect(find.byType(LiveSceneClipLauncherGrid), findsNothing);

          ctrl.toggleArrangementSessionMode();
          await tester.pumpAndSettle();
          expect(find.byType(LiveSceneClipLauncherGrid), findsOneWidget);
          expect(
            find.byKey(const Key('live_clip_follow_btn_0_lead')),
            findsOneWidget,
          );
          expect(
            find.byKey(const Key('live_clip_follow_btn_0_kick')),
            findsOneWidget,
          );
          expect(ctrl.cellFollowActionFor(0, 'lead'), 'repeat');
          expect(ctrl.cellFollowActionFor(0, 'kick'), 'random');
          expect(tester.takeException(), isNull);

          // Direct SessionClipMatrixView fallback grid exposes explicit state keys per slot + hydrated cell badges.
          await tester.pumpWidget(
            MaterialApp(
              home: Scaffold(
                body: SizedBox(
                  width: 1200,
                  height: 600,
                  child: SessionClipMatrixView(controller: ctrl),
                ),
              ),
            ),
          );
          await tester.pumpAndSettle();

          // #intro has lead & kick (clips), NOT bass or snare (empty stop slots!).
          expect(
            find.byKey(const Key('session_clip_state_empty_stop_0_bass')),
            findsOneWidget,
          );
          expect(
            find.byKey(const Key('session_clip_state_empty_stop_0_snare')),
            findsOneWidget,
          );
          expect(
            find.byKey(const Key('session_clip_state_empty_stop_0_lead')),
            findsNothing,
          );
          expect(
            find.byKey(const Key('session_clip_state_empty_stop_0_kick')),
            findsNothing,
          );
          expect(
            find.byKey(const Key('session_cell_follow_0_lead')),
            findsOneWidget,
          );
          expect(
            find.byKey(const Key('session_cell_follow_0_kick')),
            findsOneWidget,
          );
          expect(tester.takeException(), isNull);
        },
      );
    },
  );

  group('M40.5 Pillar 4: QWERTY note_off & Project Title Deduplication', () {
    test(
      'resolveDistinctTopBarPresetSubtitle & deduplicateTopBarProjectTitle eliminate Title · Title duplication',
      () {
        expect(
          deduplicateTopBarProjectTitle('Midnight Jam · Midnight Jam'),
          'Midnight Jam',
        );
        expect(
          deduplicateTopBarProjectTitle('Midnight Jam · Remix'),
          'Midnight Jam · Remix',
        );
        expect(deduplicateTopBarProjectTitle('   '), 'Untitled Session');

        expect(
          resolveDistinctTopBarPresetSubtitle('Neon Drift', 'Neon Drift'),
          isNull,
        );
        expect(
          resolveDistinctTopBarPresetSubtitle('Neon Drift', 'neon drift'),
          isNull,
        );
        expect(
          resolveDistinctTopBarPresetSubtitle('Neon Drift · Demo', 'Demo'),
          isNull,
        );
        expect(
          resolveDistinctTopBarPresetSubtitle('Neon Drift', 'Bass Starter'),
          'Bass Starter',
        );
      },
    );

    testWidgets(
      'Mounted Piano Roll live keyboard key-up calls webAudio.noteOff with zero bridge error banners and clean header title',
      (WidgetTester tester) async {
        final env = await _mountRealStudioApp(
          tester,
          script: _m405PolyScript,
          initialTab: StudioWorkbenchTab.pianoRoll,
        );
        final ctrl = env.controller;

        // Hydrate matching title + preset -> header must NOT duplicate "Title · Title",
        // and Share link generation MUST preserve the active custom project title!
        await ctrl.renameProject('Starter Groove');
        await tester.pumpAndSettle();
        expect(ctrl.sessionTitle, 'Starter Groove');
        expect(
          find.textContaining('Starter Groove · Starter Groove'),
          findsNothing,
        );
        final shareUrl = ctrl.createOrCopyShareSessionLink(
          host: '127.0.0.1',
          port: 3001,
        );
        expect(shareUrl, contains('/#s='));
        expect(ctrl.sessionTitle, 'Starter Groove');

        // Verify Native FFI session recording dispatches set_session_recording_armed cleanly.
        env.audio.simulateLookaheadWeb = false;
        ctrl.setSessionRecordArmed(true);
        ctrl.launchScene(0, now: true);
        await ctrl.stopSessionRecordingAndCommit();
        await tester.pumpAndSettle();
        _expectCleanStatusBanner(ctrl);

        // Verify Web session recording forwards setSessionRecordingArmed & commits Rust recordedSpansJson.
        env.audio.simulateLookaheadWeb = true;
        env.audio.cannedRecordedSpansJson =
            '[{"track_name":"lead","section_name":"main","start_beat":0.0,"duration_beats":8.0}]';
        ctrl.setSessionRecordArmed(true);
        expect(env.audio.sessionRecordArmCalls, <bool>[true]);
        await ctrl.stopSessionRecordingAndCommit();
        await tester.pumpAndSettle();
        expect(env.audio.sessionRecordArmCalls, <bool>[true, false]);
        expect(ctrl.sourceCode, contains('song'));
        _expectCleanStatusBanner(ctrl);

        // Open Piano Roll Tools drawer, then open Live Keys deck and simulate key-down + key-up for 'A' (C4).
        await tester.tap(
          find.byKey(const Key('piano_roll_tools_drawer_toggle_btn')),
        );
        await tester.pumpAndSettle();
        final liveKeysToggle = find.byKey(
          const Key('piano_roll_live_keys_mode_btn'),
        );
        expect(liveKeysToggle, findsOneWidget);
        await tester.ensureVisible(liveKeysToggle);
        await tester.pumpAndSettle();
        await tester.tap(liveKeysToggle);
        await tester.pumpAndSettle();

        final liveDeck = find.byKey(const Key('piano_roll_live_keyboard_deck'));
        expect(liveDeck, findsOneWidget);

        env.audio.noteOns.clear();
        env.audio.noteOffs.clear();
        await tester.sendKeyDownEvent(LogicalKeyboardKey.keyA);
        await tester.pump();
        await tester.sendKeyUpEvent(LogicalKeyboardKey.keyA);
        await tester.pumpAndSettle();

        // Direct key release MUST trigger both noteOn and noteOff with zero bridge error banners!
        _expectCleanStatusBanner(ctrl);
        expect(env.audio.noteOns, isNotEmpty);
        expect(env.audio.noteOffs, contains(env.audio.noteOns.first));
        expect(tester.takeException(), isNull);
      },
    );
  });
}
