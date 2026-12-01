import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:tona/src/core/bridge/tona_rust_bridge.dart';
import 'package:tona/src/core/bridge/web_audio/web_audio_driver.dart';
import 'package:tona/src/core/protocol/studio_protocol.g.dart';
import 'package:tona/src/core/view_models/arranger_view_model.dart';
import 'package:tona/src/features/arranger/in_place_arrangement_mixer.dart';
import 'package:tona/src/features/studio/arrangement_clip_painters.dart';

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

void main() {
  setUpAll(() async {
    TestWidgetsFlutterBinding.ensureInitialized();
    await loadRealTestFonts();
  });

  StudioStore seedStore({
    required int clipId,
    List<int> trackIds = const <int>[10],
  }) {
    final store = StudioStore();
    store.tracksMixerSliceNotifier.value = TracksMixerSlice(
      sliceVersion: const SliceVersion(1),
      tracks: <TrackMixerEntry>[
        for (final tid in trackIds)
          TrackMixerEntry(
            id: TrackId(tid),
            name: 'Track $tid',
            trackType: 'Instrument',
            volume: const Db(0.0),
            pan: const Pan(0.0),
            muted: false,
            soloed: false,
            armed: false,
            sends: const <Db>[],
            colorHex: '#38BDF8',
          ),
      ],
    );
    store.arrangementSliceNotifier.value = ArrangementSlice(
      sliceVersion: const SliceVersion(1),
      clips: <ClipSummary>[
        ClipSummary(
          id: ClipId(clipId),
          trackId: TrackId(trackIds.first),
          name: 'clip_$clipId',
          start: const Beat(4.0),
          duration: const Beat(8.0),
          slipOffset: const Beat(0.0),
          gain: const Db(0.0),
          fadeIn: const Beat(0.0),
          fadeOut: const Beat(0.0),
          muted: false,
          colorHex: '#38BDF8',
        ),
      ],
      markers: const <MarkerSummary>[],
      sections: const <SectionSummary>[],
    );
    return store;
  }

  group('M3.3 ArrangerViewModel Gesture Geometry & Intent Dispatching', () {
    test(
      '1. MoveClip translates start_beat snapped to grid, and Shift bypasses snap',
      () {
        final recordedIntents = <StudioIntent>[];
        final store = seedStore(clipId: 101);
        final vm = ArrangerViewModel(
          store: store,
          dispatchIntent: (intent, {clientSeq}) {
            recordedIntents.add(intent);
            return true;
          },
          dispatchStudioEvent: (_) {},
          dispatchCommand: (_) {},
        );

        const clip = ArrangementClipBlock(
          clipId: 'clip_101',
          trackId: '10',
          label: 'Lead Synth',
          startBeat: 4.0,
          lengthBeats: 8.0,
          durationBeats: 8.0,
        );
        vm.insertClipBlock(clip);

        // Drag start at X=100.0 with startBeat=4.0
        vm.beginDragGeometry(
          clipId: 'clip_101',
          kind: ClipDragGestureKind.move,
          startBeat: 4.0,
          startDur: 8.0,
          startOffset: 0.0,
          startX: 100.0,
          trackId: '10',
        );

        // Move by +100px: totalWidth=1000px, totalBeats=100 -> delta = +10.0 beats -> 14.0 beats
        vm.updateDragGeometry(
          currentX: 200.0,
          timelineTotalWidth: 1000.0,
          totalTimelineBeats: 100.0,
          bypassSnap: false,
          gridBeats: 1.0,
        );

        final moving = vm.findClipBlock('clip_101');
        expect(moving, isNotNull);
        expect(moving!.startBeat, equals(14.0));
        expect(moving.durationBeats, equals(8.0));

        // Test snap bypass with Shift: drag to 203.4px -> delta = +10.34 beats -> 14.34 beats
        vm.updateDragGeometry(
          currentX: 203.4,
          timelineTotalWidth: 1000.0,
          totalTimelineBeats: 100.0,
          bypassSnap: true,
          gridBeats: 1.0,
        );
        final unSnapped = vm.findClipBlock('clip_101');
        expect(unSnapped!.startBeat, closeTo(14.34, 0.001));

        // End drag and verify typed StudioIntentMoveClip
        vm.endDragGeometry(commit: true);
        expect(recordedIntents, isNotEmpty);
        expect(recordedIntents.last, isA<StudioIntentMoveClip>());
        final moveIntent = recordedIntents.last as StudioIntentMoveClip;
        expect(moveIntent.clipId, equals(const ClipId(101)));
        expect(moveIntent.trackId, equals(const TrackId(10)));
        expect(moveIntent.newStart.value, closeTo(14.34, 0.001));
      },
    );

    test(
      '2. MoveClip cross-track move shifts trackId and sets target_track_id',
      () {
        final recordedIntents = <StudioIntent>[];
        final store = seedStore(clipId: 201, trackIds: const <int>[10, 20]);
        final vm = ArrangerViewModel(
          store: store,
          dispatchIntent: (intent, {clientSeq}) {
            recordedIntents.add(intent);
            return true;
          },
          dispatchStudioEvent: (_) {},
          dispatchCommand: (_) {},
        );

        const clip = ArrangementClipBlock(
          clipId: 'clip_201',
          trackId: '10',
          label: 'Bass Line',
          startBeat: 8.0,
          lengthBeats: 4.0,
          durationBeats: 4.0,
        );
        vm.insertClipBlock(clip);

        const tracks = <ArrangementTrackStrip>[
          ArrangementTrackStrip(
            trackId: '10',
            name: 'Track 1',
            color: Colors.blue,
            volumeDb: 0.0,
            pan: 0.0,
            isMuted: false,
            isSoloed: false,
            isArmed: false,
            sendADb: -60.0,
            sendBDb: -60.0,
            peakLevelL: 0.0,
            peakLevelR: 0.0,
            activePeerTouchHalo: null,
          ),
          ArrangementTrackStrip(
            trackId: '20',
            name: 'Track 2',
            color: Colors.red,
            volumeDb: 0.0,
            pan: 0.0,
            isMuted: false,
            isSoloed: false,
            isArmed: false,
            sendADb: -60.0,
            sendBDb: -60.0,
            peakLevelL: 0.0,
            peakLevelR: 0.0,
            activePeerTouchHalo: null,
          ),
        ];

        // Drag from Track 1 (Y=50) to Track 2 (Y=120) with deltaY=+70 (trackRowHeight=60)
        vm.beginDragGeometry(
          clipId: 'clip_201',
          kind: ClipDragGestureKind.move,
          startBeat: 8.0,
          startDur: 4.0,
          startOffset: 0.0,
          startX: 100.0,
          startY: 50.0,
          trackId: '10',
        );

        vm.updateDragGeometry(
          currentX: 150.0, // +5 beats -> 13.0
          currentY: 120.0, // moved down to next track row
          timelineTotalWidth: 1000.0,
          totalTimelineBeats: 100.0,
          trackStrips: tracks,
          trackRowHeight: 60.0,
        );

        vm.endDragGeometry(commit: true);
        expect(recordedIntents, isNotEmpty);
        expect(recordedIntents.last, isA<StudioIntentMoveClip>());
        final moveIntent = recordedIntents.last as StudioIntentMoveClip;
        expect(moveIntent.trackId, equals(const TrackId(10)));
        expect(moveIntent.targetTrackId, equals(const TrackId(20)));
        expect(moveIntent.newStart.value, equals(13.0));
      },
    );

    test(
      '3. Trim Left advances start_beat, shrinks dur, and advances from: (slipOffsetBeats)',
      () {
        final recordedIntents = <StudioIntent>[];
        final store = seedStore(clipId: 301);
        final vm = ArrangerViewModel(
          store: store,
          dispatchIntent: (intent, {clientSeq}) {
            recordedIntents.add(intent);
            return true;
          },
          dispatchStudioEvent: (_) {},
          dispatchCommand: (_) {},
        );

        const clip = ArrangementClipBlock(
          clipId: 'clip_301',
          trackId: '10',
          label: 'Acoustic Guitar',
          startBeat: 4.0,
          lengthBeats: 8.0,
          durationBeats: 8.0,
          slipOffsetBeats: 1.0,
        );
        vm.insertClipBlock(clip);

        // Drag left trim bracket by +20px (+2 beats)
        vm.beginDragGeometry(
          clipId: 'clip_301',
          kind: ClipDragGestureKind.trimStart,
          startBeat: 4.0,
          startDur: 8.0,
          startOffset: 1.0,
          startX: 100.0,
          trackId: '10',
        );

        vm.updateDragGeometry(
          currentX: 120.0, // delta = +20px = +2 beats
          timelineTotalWidth: 1000.0,
          totalTimelineBeats: 100.0,
          bypassSnap: true,
        );

        final trimmed = vm.findClipBlock('clip_301');
        expect(trimmed, isNotNull);
        expect(
          trimmed!.startBeat,
          equals(6.0),
          reason: 'start_beat advanced by +2.0',
        );
        expect(
          trimmed.durationBeats,
          equals(6.0),
          reason: 'dur shrunk by -2.0',
        );
        expect(
          trimmed.slipOffsetBeats,
          equals(3.0),
          reason: 'slipOffset advanced by +2.0 to anchor notes',
        );

        vm.endDragGeometry(commit: true);
        expect(recordedIntents, isNotEmpty);
        expect(recordedIntents.last, isA<StudioIntentTrimClipStart>());
        final trimIntent = recordedIntents.last as StudioIntentTrimClipStart;
        expect(trimIntent.clipId, equals(const ClipId(301)));
        expect(trimIntent.newStart.value, equals(6.0));
      },
    );

    test('4. Trim Right adjusts dur past bar 17 with NO 32-beat clamp', () {
      final recordedIntents = <StudioIntent>[];
      final store = seedStore(clipId: 401);
      final vm = ArrangerViewModel(
        store: store,
        dispatchIntent: (intent, {clientSeq}) {
          recordedIntents.add(intent);
          return true;
        },
        dispatchStudioEvent: (_) {},
        dispatchCommand: (_) {},
      );

      const clip = ArrangementClipBlock(
        clipId: 'clip_401',
        trackId: '10',
        label: 'Ambient Pad',
        startBeat: 4.0,
        lengthBeats: 8.0,
        durationBeats: 8.0,
      );
      vm.insertClipBlock(clip);

      // Drag right trim bracket by +560px (+56 beats) -> newEnd = 4.0 + 8.0 + 56.0 = 68.0 beats (bar 18!)
      vm.beginDragGeometry(
        clipId: 'clip_401',
        kind: ClipDragGestureKind.trimEnd,
        startBeat: 4.0,
        startDur: 8.0,
        startOffset: 0.0,
        startX: 100.0,
        trackId: '10',
      );

      vm.updateDragGeometry(
        currentX: 660.0, // delta = +560px = +56 beats
        timelineTotalWidth: 1000.0,
        totalTimelineBeats: 100.0,
        bypassSnap: true,
      );

      final extended = vm.findClipBlock('clip_401');
      expect(extended, isNotNull);
      expect(extended!.startBeat, equals(4.0));
      expect(
        extended.durationBeats,
        equals(64.0),
        reason: 'Unclamped past bar 17 / 32 beats',
      );

      vm.endDragGeometry(commit: true);
      expect(recordedIntents, isNotEmpty);
      expect(recordedIntents.last, isA<StudioIntentTrimClipEnd>());
      final trimEndIntent = recordedIntents.last as StudioIntentTrimClipEnd;
      expect(trimEndIntent.clipId, equals(const ClipId(401)));
      expect(trimEndIntent.newEnd.value, equals(68.0));
    });

    test('5. Alt-slip shifts offset_beats while keeping bounds fixed', () {
      final recordedIntents = <StudioIntent>[];
      final store = seedStore(clipId: 501);
      final vm = ArrangerViewModel(
        store: store,
        dispatchIntent: (intent, {clientSeq}) {
          recordedIntents.add(intent);
          return true;
        },
        dispatchStudioEvent: (_) {},
        dispatchCommand: (_) {},
      );

      const clip = ArrangementClipBlock(
        clipId: 'clip_501',
        trackId: '10',
        label: 'Vocal Chop',
        startBeat: 8.0,
        lengthBeats: 16.0,
        durationBeats: 16.0,
        slipOffsetBeats: 0.0,
      );
      vm.insertClipBlock(clip);

      // Drag body with slip kind by +35px (+3.5 beats)
      vm.beginDragGeometry(
        clipId: 'clip_501',
        kind: ClipDragGestureKind.slip,
        startBeat: 8.0,
        startDur: 16.0,
        startOffset: 0.0,
        startX: 100.0,
        trackId: '10',
      );

      vm.updateDragGeometry(
        currentX: 135.0, // delta = +35px = +3.5 beats
        timelineTotalWidth: 1000.0,
        totalTimelineBeats: 100.0,
        bypassSnap: true,
      );

      final slipped = vm.findClipBlock('clip_501');
      expect(slipped, isNotNull);
      expect(
        slipped!.startBeat,
        equals(8.0),
        reason: 'startBeat strictly fixed',
      );
      expect(
        slipped.durationBeats,
        equals(16.0),
        reason: 'duration strictly fixed',
      );
      expect(
        slipped.slipOffsetBeats,
        equals(3.5),
        reason: 'slipOffset updated',
      );

      vm.endDragGeometry(commit: true);
      expect(recordedIntents, isNotEmpty);
      expect(recordedIntents.last, isA<StudioIntentSlipClipContent>());
      final slipIntent = recordedIntents.last as StudioIntentSlipClipContent;
      expect(slipIntent.clipId, equals(const ClipId(501)));
      expect(slipIntent.offset.value, equals(3.5));
    });
  });

  group('M3.3 InteractiveArrangementClipCard Widget Gestures at 1:1 Speed', () {
    testWidgets(
      'Widget handles trigger 1:1 move, left trim, right trim, and slip',
      (tester) async {
        tester.view.physicalSize = const Size(1280, 800);
        tester.view.devicePixelRatio = 1.0;
        addTearDown(() {
          tester.view.resetPhysicalSize();
          tester.view.resetDevicePixelRatio();
        });

        final controller = TonaStudioController(
          bridge: TonaRustBridge.open(),
          webAudioDriver: _SilentWebAudioDriver(),
          initialIsPlaying: false,
        );
        addTearDown(controller.dispose);
        await controller.initialize(
          startTelemetryLoop: false,
          restoreFromDisk: false,
        );

        const strip = ArrangementTrackStrip(
          trackId: '10',
          name: 'Track 1',
          color: Color(0xFF38BDF8),
          volumeDb: 0.0,
          pan: 0.0,
          isMuted: false,
          isSoloed: false,
          isArmed: false,
          sendADb: -60.0,
          sendBDb: -60.0,
          peakLevelL: 0.0,
          peakLevelR: 0.0,
          activePeerTouchHalo: null,
        );

        const testClip = ArrangementClipBlock(
          clipId: 'card_clip_1',
          trackId: '10',
          label: 'Card Test Clip',
          startBeat: 4.0,
          lengthBeats: 8.0,
          durationBeats: 8.0,
          loopLengthBeats: 4.0,
          slipOffsetBeats: 0.0,
        );
        controller.arranger.insertClipBlock(testClip);

        await tester.pumpWidget(
          MaterialApp(
            home: Scaffold(
              body: Center(
                child: SizedBox(
                  width: 400.0,
                  height: 70.0,
                  child: ListenableBuilder(
                    listenable: Listenable.merge(<Listenable>[
                      controller,
                      controller.arranger,
                    ]),
                    builder: (BuildContext context, Widget? child) {
                      final liveClip =
                          controller.arranger.findClipBlock('card_clip_1') ??
                          testClip;
                      return InteractiveArrangementClipCard(
                        controller: controller,
                        strip: strip,
                        clip: liveClip,
                        timelineTotalWidth: 1000.0,
                        totalTimelineBeats: 100.0,
                        trackRowHeight: 70.0,
                      );
                    },
                  ),
                ),
              ),
            ),
          ),
        );
        await tester.pumpAndSettle();

        // Verify all interactive handles are present
        expect(
          find.byKey(const Key('clip_move_handle_card_clip_1')),
          findsOneWidget,
        );
        expect(
          find.byKey(const Key('clip_trim_left_card_clip_1')),
          findsOneWidget,
        );
        expect(
          find.byKey(const Key('clip_trim_right_card_clip_1')),
          findsOneWidget,
        );
        expect(
          find.byKey(const Key('clip_slip_handle_card_clip_1')),
          findsOneWidget,
        );
        expect(
          find.byKey(const Key('clip_loop_handle_card_clip_1')),
          findsOneWidget,
        );

        Future<void> dragHandle(Finder finder, Offset offset) async {
          final gesture = await tester.startGesture(tester.getCenter(finder));
          await tester.pump();
          const int steps = 20;
          final Offset stepOffset = offset / steps.toDouble();
          for (int i = 0; i < steps; i++) {
            await gesture.moveBy(stepOffset);
            await tester.pump(const Duration(milliseconds: 8));
          }
          await gesture.up();
          await tester.pumpAndSettle();
        }

        // 1. Right trim drag by +40px (+4.0 beats)
        await dragHandle(
          find.byKey(const Key('clip_trim_right_card_clip_1')),
          const Offset(40.0, 0.0),
        );
        final rightTrimmed = controller.arranger.findClipBlock('card_clip_1');
        expect(rightTrimmed, isNotNull);
        expect(rightTrimmed!.durationBeats, equals(12.0));

        // 2. Left trim drag by +20px (+2.0 beats)
        await dragHandle(
          find.byKey(const Key('clip_trim_left_card_clip_1')),
          const Offset(20.0, 0.0),
        );
        await tester.pumpAndSettle();
        final leftTrimmed = controller.arranger.findClipBlock('card_clip_1');
        expect(leftTrimmed, isNotNull);
        expect(leftTrimmed!.startBeat, equals(6.0));
        expect(leftTrimmed.durationBeats, equals(10.0));
        expect(leftTrimmed.slipOffsetBeats, equals(2.0));

        // 3. Move handle drag by +30px (+3.0 beats)
        await dragHandle(
          find.byKey(const Key('clip_move_handle_card_clip_1')),
          const Offset(30.0, 0.0),
        );
        await tester.pumpAndSettle();
        final moved = controller.arranger.findClipBlock('card_clip_1');
        expect(moved, isNotNull);
        expect(moved!.startBeat, equals(9.0));

        // 4. Slip handle drag with editTool = 'slip'
        controller.selectEditTool('slip');
        await dragHandle(
          find.byKey(const Key('clip_slip_handle_card_clip_1')),
          const Offset(25.0, 0.0),
        );
        await tester.pumpAndSettle();
        final slipped = controller.arranger.findClipBlock('card_clip_1');
        expect(slipped, isNotNull);
        expect(
          slipped!.startBeat,
          equals(9.0),
          reason: 'startBeat untouched during slip',
        );
        expect(
          slipped.slipOffsetBeats,
          equals(4.5),
          reason: 'offset increased by 2.5',
        );

        // 5. Loop handle drag by +20px (+2.0 beats)
        await dragHandle(
          find.byKey(const Key('clip_loop_handle_card_clip_1')),
          const Offset(20.0, 0.0),
        );
        await tester.pumpAndSettle();
        final looped = controller.arranger.findClipBlock('card_clip_1');
        expect(looped, isNotNull);
        expect(looped!.loopLengthBeats, equals(6.0));
      },
    );
  });
}
