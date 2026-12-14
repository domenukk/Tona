import 'dart:ui' as ui;

import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:tona/main.dart';
import 'package:tona/src/core/bridge/web_audio/web_audio_driver.dart';
import 'package:tona/src/core/protocol/studio_protocol.g.dart';
import 'package:tona/src/features/studio/arrangement_clip_painters.dart';
import 'package:tona/src/features/studio/arrangement_minimap.dart';
import 'package:tona/src/features/studio/timeline_ruler_and_markers.dart';

import 'test_font_loader.dart';
import 'test_starter_fixtures.dart';

class _SilentAudioDriver extends WebAudioDriver {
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

  group('M3.7 Timeline Ruler, Loop Brace, Markers & Real Previews', () {
    late TonaStudioController controller;

    setUp(() async {
      controller = TonaStudioController(
        bridge: TonaRustBridge.open(),
        webAudioDriver: _SilentAudioDriver(),
        initialScript: kCompactSixTrackGrooveScript,
        initialIsPlaying: false,
      );
      await controller.initialize(
        startTelemetryLoop: false,
        restoreFromDisk: false,
      );
    });

    tearDown(() {
      controller.dispose();
    });

    testWidgets(
      'a) TimelineRulerAndMarkers is mounted in production CenterArrangementTimeline and clicking ruler seeks playhead',
      (WidgetTester tester) async {
        _configureViewport(tester, const Size(1280, 800));

        await tester.pumpWidget(
          MaterialApp(
            home: Scaffold(
              body: CenterArrangementTimeline(
                controller: controller,
                studioTheme: StudioThemeData.nordicObsidian,
              ),
            ),
          ),
        );
        await tester.pumpAndSettle();

        // Verify TimelineRulerAndMarkers is mounted in CenterArrangementTimeline
        expect(find.byType(TimelineRulerAndMarkers), findsOneWidget);
        expect(
          find.byKey(const Key('timeline_loop_brace_band')),
          findsOneWidget,
        );
        expect(
          find.byKey(const Key('timeline_ruler_tick_band')),
          findsOneWidget,
        );
        expect(
          find.byKey(const Key('timeline_marker_lane_band')),
          findsOneWidget,
        );

        final rulerFinder = find.byKey(const Key('timeline_ruler_tick_band'));
        expect(rulerFinder, findsOneWidget);

        // Click at x = 224.0 px (beat 8.0: 8 * 28.0 = 224.0)
        await tester.tapAt(
          tester.getTopLeft(rulerFinder) + const Offset(224.0, 10.0),
        );
        await tester.pumpAndSettle();

        // Seek should update controller transport playhead beat to 8.0
        expect(controller.transport.playheadBeat, closeTo(8.0, 0.05));
      },
    );

    testWidgets(
      'b) Dragging loop brace handles changes loop start and end beats (bars 5..9)',
      (WidgetTester tester) async {
        _configureViewport(tester, const Size(1280, 800));

        // Set initial loop region: beats 0..16
        controller.setLoopRegion(0.0, 16.0);

        await tester.pumpWidget(
          MaterialApp(
            home: Scaffold(
              body: CenterArrangementTimeline(
                controller: controller,
                studioTheme: StudioThemeData.nordicObsidian,
              ),
            ),
          ),
        );
        await tester.pumpAndSettle();

        final leftHandleFinder = find.byKey(
          const Key('timeline_loop_brace_handle_left'),
        );
        final rightHandleFinder = find.byKey(
          const Key('timeline_loop_brace_handle_right'),
        );
        final bodyFinder = find.byKey(const Key('timeline_loop_brace_body'));
        expect(leftHandleFinder, findsOneWidget);
        expect(rightHandleFinder, findsOneWidget);
        expect(bodyFinder, findsOneWidget);

        // Drag left handle +224 px (8 beats: 0 -> 8)
        await tester.drag(leftHandleFinder, const Offset(224.0, 0.0));
        await tester.pumpAndSettle();
        expect(controller.transport.loopStartBeat, closeTo(8.0, 0.5));

        // Drag right handle +112 px (4 beats: 16 -> 20)
        final rightPos = tester.getCenter(rightHandleFinder);
        await tester.dragFrom(rightPos, const Offset(112.0, 0.0));
        await tester.pumpAndSettle();
        expect(controller.transport.loopEndBeat, closeTo(20.0, 0.5));

        // Drag loop body to shift window by +112 px (4 beats: 8..20 -> 12..24)
        await tester.drag(bodyFinder, const Offset(112.0, 0.0));
        await tester.pumpAndSettle();
        expect(controller.transport.loopStartBeat, closeTo(12.0, 0.5));
        expect(controller.transport.loopEndBeat, closeTo(24.0, 0.5));
      },
    );

    testWidgets(
      'c) Double clicking marker lane creates a cue marker, and tapping marker jumps playhead',
      (WidgetTester tester) async {
        _configureViewport(tester, const Size(1280, 800));

        await tester.pumpWidget(
          MaterialApp(
            home: Scaffold(
              body: CenterArrangementTimeline(
                controller: controller,
                studioTheme: StudioThemeData.nordicObsidian,
              ),
            ),
          ),
        );
        await tester.pumpAndSettle();

        final markerLaneFinder = find.byKey(
          const Key('timeline_marker_lane_band'),
        );
        expect(markerLaneFinder, findsOneWidget);

        // Double-click marker lane at x = 336.0 px (beat 12.0: 12 * 28 = 336)
        final laneTopLeft = tester.getTopLeft(markerLaneFinder);
        final targetOffset = laneTopLeft + const Offset(336.0, 8.0);
        await tester.tapAt(targetOffset);
        await tester.pump(const Duration(milliseconds: 50));
        await tester.tapAt(targetOffset);
        await tester.pumpAndSettle();

        // Verify a cue marker chip appeared
        final markerChipFinder = find.byKey(
          const Key('timeline_marker_chip_12'),
        );
        expect(markerChipFinder, findsOneWidget);

        // Reset playhead to 0.0
        controller.seekToBeat(0.0);
        expect(controller.transport.playheadBeat, 0.0);

        // Tap marker chip to jump playhead to marker beat (12.0)
        await tester.tap(markerChipFinder);
        await tester.pumpAndSettle();
        expect(controller.transport.playheadBeat, closeTo(12.0, 0.1));
      },
    );

    testWidgets(
      'd) Clip preview rendering produces non-sine real note/drum/waveform visuals',
      (WidgetTester tester) async {
        // 1. Audio clip real waveform peaks test:
        const audioPeaks = <double>[0.9, 0.3, 0.7, 0.5];
        const audioClip = ArrangementClipBlock(
          clipId: 'audio_test_clip',
          trackId: 'vocals',
          label: 'Lead Vocals',
          startBeat: 0.0,
          lengthBeats: 4.0,
          isAudioClip: true,
          audioPeaks: audioPeaks,
          previewSteps: audioPeaks,
        );

        // Verify proper field on ArrangementClipBlock
        expect(audioClip.audioPeaks, isNotNull);
        expect(audioClip.audioPeaks!.length, 4);
        expect(audioClip.audioPeaks, equals(audioPeaks));

        const audioPainter = ArrangementClipWaveformAndCurvePainter(
          color: Colors.cyan,
          clip: audioClip,
          showAutomationOverlay: false,
        );

        final recorder = ui.PictureRecorder();
        final canvas = Canvas(recorder);
        audioPainter.paint(canvas, const Size(112.0, 60.0));
        final picture = recorder.endRecording();
        expect(picture, isNotNull);

        // 2. MIDI clip real note bars test:
        const notes = <NoteEntry>[
          NoteEntry(
            id: NoteId(1),
            pitch: 60,
            start: Beat(0.0),
            duration: Beat(1.0),
            velocity: 100,
          ),
          NoteEntry(
            id: NoteId(2),
            pitch: 67,
            start: Beat(1.0),
            duration: Beat(2.0),
            velocity: 120,
          ),
        ];

        const midiClip = ArrangementClipBlock(
          clipId: 'midi_test_clip',
          trackId: 'synth',
          label: 'Arp Synth',
          startBeat: 0.0,
          lengthBeats: 4.0,
          isAudioClip: false,
          notes: notes,
        );

        // Verify proper field on ArrangementClipBlock
        expect(midiClip.notes, isNotNull);
        expect(midiClip.notes!.length, 2);
        expect(midiClip.notes, equals(notes));

        const midiPainter = ArrangementClipWaveformAndCurvePainter(
          color: Colors.purple,
          clip: midiClip,
          notes: notes,
          showAutomationOverlay: false,
        );

        final midiRecorder = ui.PictureRecorder();
        final midiCanvas = Canvas(midiRecorder);
        midiPainter.paint(midiCanvas, const Size(112.0, 60.0));
        final midiPicture = midiRecorder.endRecording();
        expect(midiPicture, isNotNull);

        // 3. Drum clip step blocks test:
        const drumClip = ArrangementClipBlock(
          clipId: 'drum_test_clip',
          trackId: 'drums',
          label: 'Trap Drums',
          startBeat: 0.0,
          lengthBeats: 4.0,
          isAudioClip: false,
          previewSteps: <double>[0.9, 0.0, 0.7, 0.4],
        );

        const drumPainter = ArrangementClipWaveformAndCurvePainter(
          color: Colors.amber,
          clip: drumClip,
          showAutomationOverlay: false,
        );

        final drumRecorder = ui.PictureRecorder();
        final drumCanvas = Canvas(drumRecorder);
        drumPainter.paint(drumCanvas, const Size(112.0, 60.0));
        final drumPicture = drumRecorder.endRecording();
        expect(drumPicture, isNotNull);

        // 4. Verify arranger view model clipsForTrack produces real synthesized note data
        controller.store.handleServerEnvelope(
          const ServerEnvelopeStateDelta(
            delta: StateDelta(
              rev: Rev(10),
              lastAppliedClientSeq: ClientSeq(1),
              description: 'Load synth arrangement clip and pattern notes',
              changedSlices: <StudioSlice>[
                TracksMixerSlice(
                  sliceVersion: SliceVersion(10),
                  tracks: <TrackMixerEntry>[
                    TrackMixerEntry(
                      id: TrackId(1),
                      name: 'synth',
                      trackType: 'synth',
                      volume: Db(0.0),
                      pan: Pan(0.0),
                      muted: false,
                      soloed: false,
                      armed: false,
                      sends: <Db>[],
                      colorHex: '#A855F7',
                    ),
                  ],
                ),
                ArrangementSlice(
                  sliceVersion: SliceVersion(10),
                  clips: <ClipSummary>[
                    ClipSummary(
                      id: ClipId(1),
                      trackId: TrackId(1),
                      name: 'Arp Synth',
                      start: Beat(0.0),
                      duration: Beat(4.0),
                      slipOffset: Beat(0.0),
                      gain: Db(0.0),
                      fadeIn: Beat(0.0),
                      fadeOut: Beat(0.0),
                      muted: false,
                      colorHex: '#A855F7',
                    ),
                  ],
                  markers: <MarkerSummary>[],
                  sections: <SectionSummary>[],
                ),
                PatternEditorSlice(
                  sliceVersion: SliceVersion(10),
                  activeClipId: ClipId(1),
                  activeTrackId: TrackId(1),
                  notes: notes,
                  drumPatterns: <DrumPatternEntry>[],
                ),
              ],
            ),
          ),
        );
        final clips = controller.arranger.clipsForTrack('synth');
        expect(clips, isNotEmpty);
        expect(clips.first.notes, isNotNull);
        expect(clips.first.notes, isNotEmpty);
        expect(clips.first.audioPeaks, isNotNull);
        expect(clips.first.audioPeaks, isNotEmpty);

        // 5. Empty audio clip & empty drum clip must not fabricate sine-wave or 8-step fallback
        const emptyAudioClip = ArrangementClipBlock(
          clipId: 'empty_audio_clip',
          trackId: 'kick_audio',
          label: 'Kick Audio',
          startBeat: 0.0,
          lengthBeats: 4.0,
          isAudioClip: true,
          audioPeaks: <double>[],
          previewSteps: <double>[],
        );
        const emptyAudioPainter = ArrangementClipWaveformAndCurvePainter(
          color: Colors.cyan,
          clip: emptyAudioClip,
          showAutomationOverlay: false,
        );
        expect(emptyAudioPainter.resolvedAudioPeaks, isEmpty);

        const emptyDrumClip = ArrangementClipBlock(
          clipId: 'empty_drum_clip',
          trackId: 'drums_empty',
          label: 'Empty Drum Pattern',
          startBeat: 0.0,
          lengthBeats: 4.0,
          isAudioClip: false,
          previewSteps: <double>[],
        );
        const emptyDrumPainter = ArrangementClipWaveformAndCurvePainter(
          color: Colors.amber,
          clip: emptyDrumClip,
          showAutomationOverlay: false,
        );
        expect(emptyDrumPainter.resolvedStepBlocks, isEmpty);
      },
    );

    testWidgets(
      'e) Section flag labels and bar number labels occupy non-overlapping vertical Rect bands and WebEmbedPlayerCard shows true silent telemetry',
      (WidgetTester tester) async {
        _configureViewport(tester, const Size(1280, 800));

        await tester.pumpWidget(
          MaterialApp(
            home: Scaffold(
              body: CenterArrangementTimeline(
                controller: controller,
                studioTheme: StudioThemeData.nordicObsidian,
              ),
            ),
          ),
        );
        await tester.pumpAndSettle();

        final rulerBandRect = tester.getRect(
          find.byKey(const Key('timeline_ruler_tick_band')),
        );
        final sectionFinder = find.byKey(
          const Key('timeline_ruler_section_intro'),
        );
        expect(sectionFinder, findsOneWidget);
        final sectionRect = tester.getRect(sectionFinder);

        final rulerPaintFinder = find.descendant(
          of: find.byKey(const Key('timeline_ruler_tick_band')),
          matching: find.byType(CustomPaint),
        );
        final rulerPainter =
            tester.widget<CustomPaint>(rulerPaintFinder.first).painter
                as TimelineRulerPainter;
        final barLabelBandTop =
            rulerBandRect.top +
            rulerPainter.barNumberBandTop(rulerBandRect.size);
        expect(sectionRect.bottom, lessThanOrEqualTo(barLabelBandTop));

        // Verify WebEmbedPlayerCard when stopped at beat 0.0 does not fabricate LUFS or spectrum bars
        await tester.pumpWidget(
          MaterialApp(home: WebEmbedPlayerCard(controller: controller)),
        );
        await tester.pumpAndSettle();

        expect(find.textContaining('--.-'), findsNothing);
        expect(find.textContaining('LUFS'), findsNothing);
        expect(find.textContaining('tracks · '), findsOneWidget);
        final progressBar = tester.widget<LinearProgressIndicator>(
          find.byType(LinearProgressIndicator),
        );
        expect(progressBar.value, equals(0.0));
        final spectrumBars = tester.widgetList<FractionallySizedBox>(
          find.descendant(
            of: find.byKey(const Key('web_embed_player_card')),
            matching: find.byType(FractionallySizedBox),
          ),
        );
        for (final bar in spectrumBars) {
          expect(bar.heightFactor, inInclusiveRange(0.0, 0.60));
        }
      },
    );

    test(
      'f) Drum step-pattern clips ignore [1.0] barcode peaks, Clap plugin tracks classify as melodic, 0db omits trailing dot, and Drum normalized decay formats as percentage',
      () {
        const kickStepClipWithUnitPeak = ArrangementClipBlock(
          clipId: 'kick_intro_c1',
          trackId: 'kick',
          label: '#intro · kick [x _ _ _]',
          startBeat: 0.0,
          lengthBeats: 4.0,
          isAudioClip: true,
          audioPeaks: <double>[1.0],
          previewSteps: <double>[1.0],
        );
        const kickPainter = ArrangementClipWaveformAndCurvePainter(
          color: Colors.orange,
          clip: kickStepClipWithUnitPeak,
          trackModuleType: 'Drum',
          showAutomationOverlay: false,
        );
        expect(kickPainter.resolvedAudioPeaks, isEmpty);
        expect(
          kickPainter.resolveRenderMode(),
          equals(ClipContentRenderMode.stepPatternBlocks),
        );
        expect(
          kickPainter.resolvedStepBlocks,
          equals(<double>[0.76, 0.0, 0.0, 0.0]),
        );

        const clapPluginClip = ArrangementClipBlock(
          clipId: 'clap_inst_c1',
          trackId: 'clap_instrument',
          label: 'clap_instrument (#intro)',
          startBeat: 0.0,
          lengthBeats: 4.0,
          isAudioClip: false,
          audioPeaks: <double>[0.8, 0.5, 0.7, 0.4],
          previewSteps: <double>[0.4, 0.6, 0.8, 0.5],
        );
        const clapPluginPainter = ArrangementClipWaveformAndCurvePainter(
          color: Colors.cyan,
          clip: clapPluginClip,
          trackModuleType: 'Clap',
          showAutomationOverlay: false,
        );
        expect(
          clapPluginPainter.resolveRenderMode(),
          equals(ClipContentRenderMode.stepPatternBlocks),
        );
        expect(
          ClipTrackModuleClass.fromModuleType('Clap'),
          equals(ClipTrackModuleClass.melodicOrPlugin),
        );
        expect(
          BottomDetailTrayController.inferClipType(
            'clap_inst_c1',
            'clap_instrument',
          ),
          equals(ClipDetailType.melodic),
        );

        const zeroDbLens = InCodeValueLens(
          span: SourceByteSpan(startByte: 0, endByte: 3, line: 1, column: 1),
          kind: InCodeTokenKind.numberUnit,
          rawText: '0db',
          numericValue: 0.0,
          unit: 'db',
          ownerId: 'kick',
          paramName: 'gain',
          minVal: -48.0,
          maxVal: 12.0,
          stepVal: 0.5,
          defaultVal: 0.0,
          allowedTags: <String>[],
        );
        expect(zeroDbLens.displayValue, equals('0db'));
        expect(zeroDbLens.displayValue.contains('.db'), isFalse);

        expect(
          formatDeviceParamValue(0.5, 'ms', 0.0, 1.0, paramName: 'decay'),
          equals('50%'),
        );
      },
    );
  });
}
