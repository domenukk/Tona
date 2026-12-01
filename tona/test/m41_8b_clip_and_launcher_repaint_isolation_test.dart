import 'dart:io';

import 'package:flutter/gestures.dart';
import 'package:flutter/material.dart';
import 'package:flutter/rendering.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:tona/src/core/bridge/tona_rust_bridge.dart';
import 'package:tona/src/core/constants/app_constants.dart';
import 'package:tona/src/core/models/studio_models.dart';
import 'package:tona/src/core/protocol/studio_protocol.g.dart';
import 'package:tona/src/features/arranger/session_clip_matrix_view.dart';
import 'package:tona/src/features/live_arranger/live_scene_clip_launcher_grid.dart';
import 'package:tona/src/features/studio/arrangement_clip_painters.dart';
import 'package:tona/src/features/studio/live_studio_app_shell.dart';

import 'test_font_loader.dart';

/// Multi-track, 3-section (`[0..4]`, `[4..8]`, `[8..12]`) Tonalang fixture for M41.8b.
const String _kM418bArrangementScript = '''
bpm: 120
root: C3
scale: #minor

kick = Drum(#kick)
sub = Sub(cutoff: 380hz, res: 0.25)
lead = PolySynth(waveform: #saw, cutoff: 1400hz, res: 0.25)

mix {
    kick   0db
    sub   -1db
    lead   0db
    master 0db
}

#intro 1bars {
    kick [X _ _ _]
    sub  [C2 _ Eb2 _]
    lead [C4 Eb4 G4 Bb4]
}

#drop 1bars {
    kick [X X X X]
    sub  [F2 F2 G2 G2]
    lead [F4 Ab4 C5 Eb5]
}

#outro 1bars {
    kick [X _ X _]
}

song {
    1 #intro
    2 #drop
    3 #outro
}
''';

Future<void> _configureViewport(WidgetTester tester, Size size) async {
  await tester.binding.setSurfaceSize(size);
  tester.view.physicalSize = size;
  tester.view.devicePixelRatio = 1.0;
  addTearDown(() async {
    await tester.binding.setSurfaceSize(null);
    tester.view.resetPhysicalSize();
    tester.view.resetDevicePixelRatio();
  });
}

Future<TonaStudioController> _createController(
  String tag, {
  String script = _kM418bArrangementScript,
  bool initialIsPlaying = true,
}) async {
  final dir = Directory.systemTemp.createTempSync('tona_m41_8b_${tag}_');
  addTearDown(() {
    if (dir.existsSync()) {
      dir.deleteSync(recursive: true);
    }
  });
  final controller = TonaStudioController(
    bridge: TonaRustBridge.open(storageDirPath: dir.path),
    initialIsPlaying: initialIsPlaying,
    initialScript: script,
  );
  addTearDown(controller.dispose);
  await controller.initialize(
    startTelemetryLoop: false,
    restoreFromDisk: false,
  );
  controller.loadScript(script, quantized: false, isProjectSwitch: true);
  return controller;
}

int _repaintBoundaryPaintCount(WidgetTester tester, Finder finder) {
  RenderObject? cursor = tester.renderObject(finder);
  while (cursor != null && cursor is! RenderRepaintBoundary) {
    cursor = cursor.parent;
  }
  if (cursor is! RenderRepaintBoundary) {
    throw StateError('Expected an ancestor RenderRepaintBoundary for $finder');
  }
  return cursor.debugSymmetricPaintCount + cursor.debugAsymmetricPaintCount;
}

int _repaintBoundarySymmetricPaintCount(WidgetTester tester, Finder finder) {
  RenderObject? cursor = tester.renderObject(finder);
  while (cursor != null && cursor is! RenderRepaintBoundary) {
    cursor = cursor.parent;
  }
  if (cursor is! RenderRepaintBoundary) {
    throw StateError('Expected an ancestor RenderRepaintBoundary for $finder');
  }
  return cursor.debugSymmetricPaintCount;
}

RuntimeTelemetryFrame _makeTickFrame({
  required double beat,
  required String activeSection,
  required int tickIndex,
  bool isRunning = true,
}) {
  final mod = (tickIndex % 10) / 10.0;
  return RuntimeTelemetryFrame(
    isRunning: isRunning,
    bpm: 120.0,
    currentBeat: beat,
    loopLengthBeats: 12.0,
    activeSection: activeSection,
    peakL: 0.35 + mod * 0.45,
    peakR: 0.32 + mod * 0.44,
    rmsL: 0.18 + mod * 0.20,
    rmsR: 0.17 + mod * 0.20,
    phaseCorrelation: 0.86,
    cpuLoadPercent: 12.0 + tickIndex * 0.4,
    trackPeaks: <String, (double, double)>{
      'kick': (0.55 + mod * 0.30, 0.54 + mod * 0.30),
      'sub': (0.42 + mod * 0.25, 0.41 + mod * 0.25),
      'lead': (0.48 + mod * 0.28, 0.47 + mod * 0.28),
    },
    scopeSamples: const <double>[0.1, -0.1, 0.2, -0.2],
    spectrumBins: <double>[0.2 + mod * 0.3, 0.4, 0.3, 0.15],
  );
}

void main() {
  setUpAll(() async {
    TestWidgetsFlutterBinding.ensureInitialized();
    await loadRealTestFonts();
  });

  group(
    'M41.8b — 60-FPS Zero-Churn InteractiveArrangementClipCard & Session/Live RepaintBoundary Isolation',
    () {
      testWidgets(
        '1. Multi-track multi-clip ([0..4], [4..8], [8..12]) 30-tick 60-Hz playback: 0 waveform paints, 0 inactive-clip overlay paints, active-clip smooth playhead + clean [4..8] handoff, & stable cached note/step references',
        (WidgetTester tester) async {
          await _configureViewport(tester, const Size(1440, 900));
          final controller = await _createController('arrangement_60hz');

          await tester.pumpWidget(
            TonaLiveStudioApp(
              controller: controller,
              initialShowCodeEditor: false,
            ),
          );
          await tester.pumpAndSettle();

          final kickClips = List<ArrangementClipBlock>.of(
            controller.clipsForTrack('kick'),
          )..sort((a, b) => a.startBeat.compareTo(b.startBeat));
          final leadClips = List<ArrangementClipBlock>.of(
            controller.clipsForTrack('lead'),
          )..sort((a, b) => a.startBeat.compareTo(b.startBeat));
          final subClips = List<ArrangementClipBlock>.of(
            controller.clipsForTrack('sub'),
          )..sort((a, b) => a.startBeat.compareTo(b.startBeat));

          expect(kickClips.length, equals(3));
          expect(leadClips.length, greaterThanOrEqualTo(2));
          expect(subClips.length, greaterThanOrEqualTo(2));

          // Verify [0..4], [4..8], [8..12] bounds on kick and [0..4], [4..8] on lead & sub
          expect(kickClips[0].startBeat, closeTo(0.0, 1e-4));
          expect(kickClips[0].endBeat, closeTo(4.0, 1e-4));
          expect(kickClips[1].startBeat, closeTo(4.0, 1e-4));
          expect(kickClips[1].endBeat, closeTo(8.0, 1e-4));
          expect(kickClips[2].startBeat, closeTo(8.0, 1e-4));
          expect(kickClips[2].endBeat, closeTo(12.0, 1e-4));
          expect(leadClips[0].startBeat, closeTo(0.0, 1e-4));
          expect(leadClips[0].endBeat, closeTo(4.0, 1e-4));
          expect(leadClips[1].startBeat, closeTo(4.0, 1e-4));
          expect(leadClips[1].endBeat, closeTo(8.0, 1e-4));

          final activeClips = <ArrangementClipBlock>[
            kickClips[0],
            leadClips[0],
            subClips[0],
          ];
          final inactiveClips = <ArrangementClipBlock>[
            kickClips[1],
            kickClips[2],
            leadClips[1],
            subClips[1],
          ];
          final allMonitoredClips = <ArrangementClipBlock>[
            ...activeClips,
            ...inactiveClips,
          ];

          // Prime playhead at beat 0.05 inside #intro ([0..4]) and settle initial mount paints.
          controller.transport.playheadBeatNotifier.value = 0.05;
          controller.telemetryNotifier.value = _makeTickFrame(
            beat: 0.05,
            activeSection: '#intro',
            tickIndex: 0,
          );
          await tester.pump();

          final Element leadIntroElement = tester.element(
            find.byKey(Key('arrangement_clip_${leadClips[0].clipId}')),
          );
          final Element kickIntroElement = tester.element(
            find.byKey(Key('arrangement_clip_${kickClips[0].clipId}')),
          );
          final List<NoteEntry>? initialLeadSynthNotes =
              InteractiveArrangementClipCard.debugCachedSynthNotesFor(
                leadIntroElement,
              );
          final List<double>? initialKickDrumSteps =
              InteractiveArrangementClipCard.debugCachedDrumStepsFor(
                kickIntroElement,
              );
          expect(initialLeadSynthNotes, isNotNull);
          expect(initialLeadSynthNotes, isNotEmpty);
          expect(initialKickDrumSteps, isNotNull);
          expect(initialKickDrumSteps, isNotEmpty);

          // Snapshot RenderRepaintBoundary counters on both static waveform and foreground overlay layers.
          InteractiveArrangementClipCard.resetDebugCounters();
          final waveformBoundaryBaseline = <String, int>{
            for (final c in allMonitoredClips)
              c.clipId: _repaintBoundaryPaintCount(
                tester,
                find.byKey(Key('clip_waveform_paint_${c.clipId}')),
              ),
          };
          final overlayBoundaryBaseline = <String, int>{
            for (final c in allMonitoredClips)
              c.clipId: _repaintBoundaryPaintCount(
                tester,
                find.byKey(Key('clip_playhead_overlay_${c.clipId}')),
              ),
          };

          // Pump 30 consecutive 60-Hz ticks across [0.10 .. 3.80].
          const int tickCount = 30;
          for (int i = 0; i < tickCount; i++) {
            final beat = 0.10 + (3.70 * i / (tickCount - 1));
            controller.transport.playheadBeatNotifier.value = beat;
            controller.telemetryNotifier.value = _makeTickFrame(
              beat: beat,
              activeSection: '#intro',
              tickIndex: i + 1,
            );
            await tester.pump(const Duration(milliseconds: 16));

            // Cached references must stay strictly identical on every 60-Hz tick!
            expect(
              identical(
                InteractiveArrangementClipCard.debugCachedSynthNotesFor(
                  leadIntroElement,
                ),
                initialLeadSynthNotes,
              ),
              isTrue,
              reason:
                  'Tick $i: synthNotes reference must stay identical with 0 per-tick allocations',
            );
            expect(
              identical(
                InteractiveArrangementClipCard.debugCachedDrumStepsFor(
                  kickIntroElement,
                ),
                initialKickDrumSteps,
              ),
              isTrue,
              reason:
                  'Tick $i: drumSteps reference must stay identical with 0 per-tick allocations',
            );
          }

          // 1A. Static waveform/MIDI/curve layer did ZERO paint() calls across BOTH active and inactive clips!
          expect(
            ArrangementClipWaveformAndCurvePainter.debugWaveformPaintCount,
            equals(0),
            reason:
                'ArrangementClipWaveformAndCurvePainter must do 0 paint() calls across 30 60-Hz ticks',
          );
          expect(
            InteractiveArrangementClipCard.debugContentProjectionComputeCount,
            equals(0),
            reason:
                'Clip note/step projection cache must record 0 recomputations across 30 60-Hz ticks',
          );
          for (final c in allMonitoredClips) {
            final afterWaveformPaints = _repaintBoundaryPaintCount(
              tester,
              find.byKey(Key('clip_waveform_paint_${c.clipId}')),
            );
            expect(
              afterWaveformPaints - waveformBoundaryBaseline[c.clipId]!,
              equals(0),
              reason:
                  'Static waveform RenderRepaintBoundary for ${c.clipId} must not repaint during playback',
            );
          }

          // 1B. Inactive clips ([4..8], [8..12]) did ZERO overlay paints and ZERO RenderRepaintBoundary paints!
          for (final inactive in inactiveClips) {
            expect(
              ArrangementClipPlayheadOverlayPainter
                      .debugOverlayPaintCountByClipId[inactive.clipId] ??
                  0,
              equals(0),
              reason:
                  'Inactive clip ${inactive.clipId} ([${inactive.startBeat}..${inactive.endBeat}]) must do 0 overlay paints',
            );
            final afterOverlayBoundary = _repaintBoundaryPaintCount(
              tester,
              find.byKey(Key('clip_playhead_overlay_${inactive.clipId}')),
            );
            expect(
              afterOverlayBoundary - overlayBoundaryBaseline[inactive.clipId]!,
              equals(0),
              reason:
                  'Inactive clip ${inactive.clipId} overlay RenderRepaintBoundary must have 0 paint delta',
            );
            final inactiveElem = tester.element(
              find.byKey(Key('arrangement_clip_${inactive.clipId}')),
            );
            expect(
              InteractiveArrangementClipCard.debugInClipPlayheadBeatFor(
                inactiveElem,
              )!.value,
              isNull,
            );
          }

          // 1C. Active clips ([0..4]) smoothly repainted ONLY their foreground playhead overlay on every tick!
          for (final active in activeClips) {
            expect(
              ArrangementClipPlayheadOverlayPainter
                  .debugOverlayPaintCountByClipId[active.clipId],
              equals(tickCount),
              reason:
                  'Active clip ${active.clipId} ([0..4]) must repaint its foreground playhead overlay across all $tickCount ticks',
            );
            final afterOverlayBoundary = _repaintBoundaryPaintCount(
              tester,
              find.byKey(Key('clip_playhead_overlay_${active.clipId}')),
            );
            expect(
              afterOverlayBoundary - overlayBoundaryBaseline[active.clipId]!,
              equals(tickCount),
            );
            final activeElem = tester.element(
              find.byKey(Key('arrangement_clip_${active.clipId}')),
            );
            expect(
              InteractiveArrangementClipCard.debugInClipPlayheadBeatFor(
                activeElem,
              )!.value,
              closeTo(3.80, 1e-4),
            );
          }

          // 1D. Advance playhead across bar boundary into [4..8] (#drop at beat 4.25):
          // [0..4] clears cleanly to null (and stops repainting on subsequent [4..8] ticks),
          // [4..8] activates at 4.25, [8..12] remains at 0 overlay paints, and static waveform stays at 0 paints!
          final kickOutroId = kickClips[2].clipId;
          final preCrossOutroSymmetricBoundary =
              _repaintBoundarySymmetricPaintCount(
                tester,
                find.byKey(Key('clip_playhead_overlay_$kickOutroId')),
              );

          controller.transport.playheadBeatNotifier.value = 4.25;
          controller.telemetryNotifier.value = _makeTickFrame(
            beat: 4.25,
            activeSection: '#drop',
            tickIndex: 31,
          );
          await tester.pump(const Duration(milliseconds: 16));

          for (final prevActive in activeClips) {
            final elem = tester.element(
              find.byKey(Key('arrangement_clip_${prevActive.clipId}')),
            );
            expect(
              InteractiveArrangementClipCard.debugInClipPlayheadBeatFor(
                elem,
              )!.value,
              isNull,
              reason:
                  'Previous [0..4] clip ${prevActive.clipId} must clear inClipPlayheadBeat to null on entering [4..8]',
            );
          }

          final kickDropElem = tester.element(
            find.byKey(Key('arrangement_clip_${kickClips[1].clipId}')),
          );
          expect(
            InteractiveArrangementClipCard.debugInClipPlayheadBeatFor(
              kickDropElem,
            )!.value,
            closeTo(4.25, 1e-4),
          );
          expect(
            ArrangementClipPlayheadOverlayPainter
                    .debugOverlayPaintCountByClipId[kickClips[1].clipId] ??
                0,
            greaterThanOrEqualTo(1),
          );

          // Subsequent tick at 4.50 inside [4..8] causes ZERO further repaints on cleared [0..4] clips and [8..12] clips!
          final postClearIntroOverlayPaints =
              ArrangementClipPlayheadOverlayPainter
                  .debugOverlayPaintCountByClipId[kickClips[0].clipId]!;
          final postTransitionOutroBoundary = _repaintBoundaryPaintCount(
            tester,
            find.byKey(Key('clip_playhead_overlay_$kickOutroId')),
          );
          controller.transport.playheadBeatNotifier.value = 4.50;
          controller.telemetryNotifier.value = _makeTickFrame(
            beat: 4.50,
            activeSection: '#drop',
            tickIndex: 32,
          );
          await tester.pump(const Duration(milliseconds: 16));

          expect(
            ArrangementClipPlayheadOverlayPainter
                .debugOverlayPaintCountByClipId[kickClips[0].clipId],
            equals(postClearIntroOverlayPaints),
            reason:
                'Once cleared on crossing into [4..8], [0..4] clip must emit 0 further overlay paints',
          );
          expect(
            ArrangementClipPlayheadOverlayPainter
                    .debugOverlayPaintCountByClipId[kickOutroId] ??
                0,
            equals(0),
            reason:
                '[8..12] clip must still have 0 overlay paints even after crossing #intro -> #drop',
          );
          expect(
            _repaintBoundarySymmetricPaintCount(
                  tester,
                  find.byKey(Key('clip_playhead_overlay_$kickOutroId')),
                ) -
                preCrossOutroSymmetricBoundary,
            equals(0),
          );
          expect(
            _repaintBoundaryPaintCount(
                  tester,
                  find.byKey(Key('clip_playhead_overlay_$kickOutroId')),
                ) -
                postTransitionOutroBoundary,
            equals(0),
          );
          expect(
            ArrangementClipWaveformAndCurvePainter.debugWaveformPaintCount,
            equals(0),
            reason:
                'Static waveform layer must remain at 0 paints even across #intro -> #drop section transition',
          );

          await tester.pumpWidget(const SizedBox.shrink());
          await tester.pump();
        },
      );

      testWidgets(
        '2. Immediate cache invalidation on melodic note & drum step edits + clean controller swap/dispose listener detachment',
        (WidgetTester tester) async {
          await _configureViewport(tester, const Size(1440, 900));
          final controller = await _createController('cache_invalidation');

          await tester.pumpWidget(
            TonaLiveStudioApp(
              controller: controller,
              initialShowCodeEditor: false,
            ),
          );
          await tester.pumpAndSettle();

          final kickIntro =
              (List<ArrangementClipBlock>.of(controller.clipsForTrack('kick'))
                ..sort((a, b) => a.startBeat.compareTo(b.startBeat))).first;
          final leadIntro =
              (List<ArrangementClipBlock>.of(controller.clipsForTrack('lead'))
                ..sort((a, b) => a.startBeat.compareTo(b.startBeat))).first;

          final kickElemBefore = tester.element(
            find.byKey(Key('arrangement_clip_${kickIntro.clipId}')),
          );
          final leadElemBefore = tester.element(
            find.byKey(Key('arrangement_clip_${leadIntro.clipId}')),
          );
          final drumBefore =
              InteractiveArrangementClipCard.debugCachedDrumStepsFor(
                kickElemBefore,
              )!;
          final notesBefore =
              InteractiveArrangementClipCard.debugCachedSynthNotesFor(
                leadElemBefore,
              )!;
          expect(drumBefore.where((v) => v > 0.0).length, equals(1));
          expect(notesBefore.first.pitch, equals(60)); // C4

          InteractiveArrangementClipCard.resetDebugCounters();

          // Mutate #intro kick pattern ([X _ _ _] -> [X X X _]) and #intro lead notes (C4 -> G4 = MIDI 67).
          final mutatedScript = _kM418bArrangementScript
              .replaceFirst('kick [X _ _ _]', 'kick [X X X _]')
              .replaceFirst('lead [C4 Eb4 G4 Bb4]', 'lead [G4 Bb4 D5 F5]');
          controller.loadScript(mutatedScript, quantized: false);
          await tester.pumpAndSettle();

          final kickAfterClip =
              (List<ArrangementClipBlock>.of(controller.clipsForTrack('kick'))
                ..sort((a, b) => a.startBeat.compareTo(b.startBeat))).first;
          final leadAfterClip =
              (List<ArrangementClipBlock>.of(controller.clipsForTrack('lead'))
                ..sort((a, b) => a.startBeat.compareTo(b.startBeat))).first;
          final kickElemAfter = tester.element(
            find.byKey(Key('arrangement_clip_${kickAfterClip.clipId}')),
          );
          final leadElemAfter = tester.element(
            find.byKey(Key('arrangement_clip_${leadAfterClip.clipId}')),
          );
          final drumAfter =
              InteractiveArrangementClipCard.debugCachedDrumStepsFor(
                kickElemAfter,
              )!;
          final notesAfter =
              InteractiveArrangementClipCard.debugCachedSynthNotesFor(
                leadElemAfter,
              )!;

          expect(identical(drumBefore, drumAfter), isFalse);
          expect(drumAfter.where((v) => v > 0.0).length, equals(3));
          expect(identical(notesBefore, notesAfter), isFalse);
          expect(notesAfter.first.pitch, equals(67)); // G4
          expect(
            ArrangementClipWaveformAndCurvePainter.debugWaveformPaintCount,
            greaterThanOrEqualTo(2),
            reason:
                'Edited melodic and drum clips must immediately invalidate cache and repaint their waveforms',
          );

          // Trigger an explicit clip-card setState rebuild via mouse hover enter/exit:
          // cache must hit with 0 recomputations, identical list references, and 0 waveform repaints!
          InteractiveArrangementClipCard.resetDebugCounters();
          final mouse = await tester.createGesture(
            kind: PointerDeviceKind.mouse,
          );
          await mouse.addPointer(location: Offset.zero);
          addTearDown(mouse.removePointer);
          await mouse.moveTo(
            tester.getCenter(
              find.byKey(Key('arrangement_clip_${leadAfterClip.clipId}')),
            ),
          );
          await tester.pump();
          await mouse.moveTo(Offset.zero);
          await tester.pump();
          expect(
            InteractiveArrangementClipCard.debugContentProjectionComputeCount,
            equals(0),
          );
          expect(
            identical(
              InteractiveArrangementClipCard.debugCachedSynthNotesFor(
                leadElemAfter,
              ),
              notesAfter,
            ),
            isTrue,
          );
          expect(
            ArrangementClipWaveformAndCurvePainter.debugWaveformPaintCount,
            equals(0),
          );

          // Unmount full app cleanly before testing didUpdateWidget controller swap on our M41.8b widgets.
          await tester.pumpWidget(const SizedBox.shrink());
          await tester.pump();

          final secondController = await _createController('swap_target');
          final swapStrip = controller.arrangementTrackStrips.firstWhere(
            (s) => s.trackId == 'lead',
          );
          final swapClip = leadAfterClip;
          await tester.pumpWidget(
            MaterialApp(
              home: Scaffold(
                body: Column(
                  children: <Widget>[
                    SizedBox(
                      width: 240,
                      height: 64,
                      child: InteractiveArrangementClipCard(
                        controller: controller,
                        strip: swapStrip,
                        clip: swapClip,
                        timelineTotalWidth: 480,
                        totalTimelineBeats: 12.0,
                        trackRowHeight: 64.0,
                      ),
                    ),
                    Expanded(
                      child: SessionClipMatrixView(controller: controller),
                    ),
                    Expanded(
                      child: LiveSceneClipLauncherGrid(controller: controller),
                    ),
                  ],
                ),
              ),
            ),
          );
          await tester.pumpAndSettle();

          // Swap controller -> secondController in-place (invoking didUpdateWidget on all 3 widgets).
          final swapStrip2 = secondController.arrangementTrackStrips.firstWhere(
            (s) => s.trackId == 'lead',
          );
          final swapClip2 =
              (List<ArrangementClipBlock>.of(
                secondController.clipsForTrack('lead'),
              )..sort((a, b) => a.startBeat.compareTo(b.startBeat))).first;
          await tester.pumpWidget(
            MaterialApp(
              home: Scaffold(
                body: Column(
                  children: <Widget>[
                    SizedBox(
                      width: 240,
                      height: 64,
                      child: InteractiveArrangementClipCard(
                        controller: secondController,
                        strip: swapStrip2,
                        clip: swapClip2,
                        timelineTotalWidth: 480,
                        totalTimelineBeats: 12.0,
                        trackRowHeight: 64.0,
                      ),
                    ),
                    Expanded(
                      child: SessionClipMatrixView(
                        controller: secondController,
                      ),
                    ),
                    Expanded(
                      child: LiveSceneClipLauncherGrid(
                        controller: secondController,
                      ),
                    ),
                  ],
                ),
              ),
            ),
          );
          await tester.pumpAndSettle();

          InteractiveArrangementClipCard.resetDebugCounters();
          SessionClipMatrixView.resetDebugBuildCount();
          LiveSceneClipLauncherGrid.resetDebugBuildCount();

          // Ticking or transitioning the OLD controller after swap must trigger 0 repaints and 0 rebuilds!
          controller.transport.playheadBeatNotifier.value = 1.5;
          controller.telemetryNotifier.value = _makeTickFrame(
            beat: 1.5,
            activeSection: '#drop',
            tickIndex: 1,
          );
          await tester.pump(const Duration(milliseconds: 16));
          expect(
            ArrangementClipPlayheadOverlayPainter.debugOverlayPaintCount,
            equals(0),
            reason:
                'Old controller ticks after didUpdateWidget swap must trigger 0 clip overlay repaints',
          );
          expect(SessionClipMatrixView.debugRootBuildCount, equals(0));
          expect(LiveSceneClipLauncherGrid.debugRootBuildCount, equals(0));

          await tester.pumpWidget(const SizedBox.shrink());
          await tester.pump();
        },
      );

      testWidgets(
        '3. SessionClipMatrixView 30-tick 60-Hz isolation: 0 root grid rebuilds, 0 non-playing cell repaints, & immediate #intro -> #drop scene highlight',
        (WidgetTester tester) async {
          await _configureViewport(tester, const Size(1280, 760));
          final controller = await _createController('session_matrix_60hz');

          controller.telemetryNotifier.value = _makeTickFrame(
            beat: 0.05,
            activeSection: '#intro',
            tickIndex: 0,
          );

          await tester.pumpWidget(
            MaterialApp(
              home: Scaffold(
                body: SizedBox(
                  width: 1120,
                  height: 520,
                  child: SessionClipMatrixView(controller: controller),
                ),
              ),
            ),
          );
          await tester.pumpAndSettle();

          expect(
            find.byKey(const Key('session_clip_state_playing_0_kick')),
            findsOneWidget,
          );
          expect(
            find.byKey(const Key('session_clip_state_idle_1_kick')),
            findsOneWidget,
          );

          // Idle cells attach zero CustomPaint telemetry progress listeners.
          expect(
            find.byKey(const Key('session_clip_progress_paint_1_kick')),
            findsNothing,
          );
          expect(
            find.byKey(const Key('session_clip_progress_paint_0_kick')),
            findsOneWidget,
          );

          SessionClipMatrixView.resetDebugBuildCount();
          final idleCellKeys = <String>[
            'session_clip_cell_repaint_boundary_1_kick',
            'session_clip_cell_repaint_boundary_1_sub',
            'session_clip_cell_repaint_boundary_1_lead',
            'session_clip_cell_repaint_boundary_2_kick',
            'session_clip_cell_repaint_boundary_2_sub',
            'session_clip_cell_repaint_boundary_2_lead',
          ];
          final idleCellBaseline = <String, int>{
            for (final k in idleCellKeys)
              k: _repaintBoundaryPaintCount(tester, find.byKey(Key(k))),
          };
          final activeOuterBaseline = _repaintBoundaryPaintCount(
            tester,
            find.byKey(const Key('session_clip_cell_repaint_boundary_0_kick')),
          );
          final activeProgressBaseline = _repaintBoundaryPaintCount(
            tester,
            find.byKey(
              const Key('session_clip_progress_repaint_boundary_0_kick'),
            ),
          );

          // Pump 30 consecutive 60-Hz telemetry ticks within #intro.
          for (int i = 0; i < 30; i++) {
            final beat = 0.10 + (3.70 * i / 29.0);
            controller.telemetryNotifier.value = _makeTickFrame(
              beat: beat,
              activeSection: '#intro',
              tickIndex: i + 1,
            );
            await tester.pump(const Duration(milliseconds: 16));
          }

          expect(
            SessionClipMatrixView.debugRootBuildCount,
            equals(0),
            reason:
                'SessionClipMatrixView must record 0 root builds across 30 60-Hz telemetry ticks in #intro',
          );
          for (final k in idleCellKeys) {
            expect(
              _repaintBoundaryPaintCount(tester, find.byKey(Key(k))) -
                  idleCellBaseline[k]!,
              equals(0),
              reason:
                  'Idle SessionClipMatrixView cell $k must have 0 RenderRepaintBoundary repaints',
            );
          }
          expect(
            _repaintBoundaryPaintCount(
                  tester,
                  find.byKey(
                    const Key('session_clip_cell_repaint_boundary_0_kick'),
                  ),
                ) -
                activeOuterBaseline,
            equals(0),
            reason:
                'Outer active cell card must stay isolated while inner progress boundary repaints',
          );
          expect(
            _repaintBoundaryPaintCount(
                  tester,
                  find.byKey(
                    const Key('session_clip_progress_repaint_boundary_0_kick'),
                  ),
                ) -
                activeProgressBaseline,
            equals(30),
          );

          // Transition activeSection from '#intro' -> '#drop': root updates immediately!
          controller.telemetryNotifier.value = _makeTickFrame(
            beat: 4.20,
            activeSection: '#drop',
            tickIndex: 31,
          );
          await tester.pump(const Duration(milliseconds: 16));

          expect(SessionClipMatrixView.debugRootBuildCount, equals(1));
          expect(
            find.byKey(const Key('session_clip_state_playing_1_kick')),
            findsOneWidget,
          );
          expect(
            find.byKey(const Key('session_clip_state_idle_0_kick')),
            findsOneWidget,
          );
        },
      );

      testWidgets(
        '4. LiveSceneClipLauncherGrid 30-tick 60-Hz isolation: 0 root grid rebuilds, 0 idle-cell listeners/repaints, isolated ring repaint, & immediate #intro -> #drop scene highlight',
        (WidgetTester tester) async {
          await _configureViewport(tester, const Size(1280, 760));
          final controller = await _createController('live_launcher_60hz');

          controller.telemetryNotifier.value = _makeTickFrame(
            beat: 0.05,
            activeSection: '#intro',
            tickIndex: 0,
          );

          await tester.pumpWidget(
            MaterialApp(
              home: Scaffold(
                body: SizedBox(
                  width: 1180,
                  height: 520,
                  child: LiveSceneClipLauncherGrid(controller: controller),
                ),
              ),
            ),
          );
          await tester.pumpAndSettle();

          // Idle cells (Scene 1 #drop & Scene 2 #outro) attach 0 telemetry ValueListenableBuilders!
          for (final idleScene in const <int>[1, 2]) {
            for (final trk in const <String>['kick', 'sub', 'lead']) {
              expect(
                find.descendant(
                  of: find.byKey(
                    Key('live_clip_cell_repaint_boundary_${idleScene}_$trk'),
                  ),
                  matching: find.byType(
                    ValueListenableBuilder<RuntimeTelemetryFrame>,
                  ),
                ),
                findsNothing,
                reason:
                    'Idle cell (${idleScene}_$trk) must attach 0 telemetryNotifier listeners',
              );
            }
          }

          // Active Scene 0 cells attach their ValueListenableBuilder strictly inside live_clip_ring_repaint_boundary_0_<track>.
          expect(
            find.byKey(const Key('live_clip_ring_repaint_boundary_0_kick')),
            findsOneWidget,
          );

          LiveSceneClipLauncherGrid.resetDebugBuildCount();
          final idleCellKeys = <String>[
            'live_clip_cell_repaint_boundary_1_kick',
            'live_clip_cell_repaint_boundary_1_sub',
            'live_clip_cell_repaint_boundary_1_lead',
            'live_clip_cell_repaint_boundary_2_kick',
            'live_clip_cell_repaint_boundary_2_sub',
            'live_clip_cell_repaint_boundary_2_lead',
          ];
          final idleBaseline = <String, int>{
            for (final k in idleCellKeys)
              k: _repaintBoundaryPaintCount(tester, find.byKey(Key(k))),
          };
          final activeCellCardBaseline = _repaintBoundaryPaintCount(
            tester,
            find.byKey(const Key('live_clip_cell_repaint_boundary_0_kick')),
          );
          final activeRingBaseline = _repaintBoundaryPaintCount(
            tester,
            find.byKey(const Key('live_clip_ring_repaint_boundary_0_kick')),
          );

          // Pump 30 consecutive 60-Hz telemetry ticks within #intro.
          for (int i = 0; i < 30; i++) {
            final beat = 0.10 + (3.70 * i / 29.0);
            controller.telemetryNotifier.value = _makeTickFrame(
              beat: beat,
              activeSection: '#intro',
              tickIndex: i + 1,
            );
            await tester.pump(const Duration(milliseconds: 16));
          }

          expect(
            LiveSceneClipLauncherGrid.debugRootBuildCount,
            equals(0),
            reason:
                'LiveSceneClipLauncherGrid must record 0 root builds across 30 60-Hz telemetry ticks in #intro',
          );
          for (final k in idleCellKeys) {
            expect(
              _repaintBoundaryPaintCount(tester, find.byKey(Key(k))) -
                  idleBaseline[k]!,
              equals(0),
              reason:
                  'Idle LiveSceneClipLauncherGrid cell $k must have 0 RenderRepaintBoundary repaints',
            );
          }
          expect(
            _repaintBoundaryPaintCount(
                  tester,
                  find.byKey(
                    const Key('live_clip_cell_repaint_boundary_0_kick'),
                  ),
                ) -
                activeCellCardBaseline,
            equals(0),
            reason:
                'Outer playing cell card must record 0 repaints while inner progress ring boundary repaints',
          );
          expect(
            _repaintBoundaryPaintCount(
                  tester,
                  find.byKey(
                    const Key('live_clip_ring_repaint_boundary_0_kick'),
                  ),
                ) -
                activeRingBaseline,
            equals(30),
          );

          // Transition activeSection from '#intro' -> '#drop': active scene highlight updates immediately!
          controller.telemetryNotifier.value = _makeTickFrame(
            beat: 4.20,
            activeSection: '#drop',
            tickIndex: 31,
          );
          await tester.pump(const Duration(milliseconds: 16));

          expect(LiveSceneClipLauncherGrid.debugRootBuildCount, equals(1));
          final scene0Card = tester.widget<Container>(
            find.byKey(const Key('live_scene_header_card_0')),
          );
          final scene1Card = tester.widget<Container>(
            find.byKey(const Key('live_scene_header_card_1')),
          );
          expect((scene0Card.decoration! as BoxDecoration).border, isNull);
          final scene1Border =
              (scene1Card.decoration! as BoxDecoration).border! as Border;
          expect(scene1Border.top.color, equals(AppConstants.statusGreen));
          expect(
            find.byKey(const Key('live_clip_ring_repaint_boundary_1_kick')),
            findsOneWidget,
          );
          expect(
            find.byKey(const Key('live_clip_ring_repaint_boundary_0_kick')),
            findsNothing,
          );
        },
      );
    },
  );
}
