import 'package:flutter_test/flutter_test.dart';
import 'package:tona/src/core/protocol/studio_protocol.g.dart';
import 'package:tona/src/core/store/studio_store.dart';
import 'package:tona/src/core/view_models/arranger_selection_view_model.dart';

void main() {
  TestWidgetsFlutterBinding.ensureInitialized();

  group('M3.5 ArrangerSelectionViewModel & Clip Editing Verbs', () {
    late StudioStore store;
    late List<StudioIntent> dispatchedIntents;
    late List<Map<String, dynamic>> dispatchedEvents;
    late List<Map<String, dynamic>> dispatchedCommands;
    late ArrangerSelectionViewModel viewModel;

    const track1 = TrackId(1);
    const track2 = TrackId(2);

    const clip1 = ClipSummary(
      id: ClipId(101),
      trackId: track1,
      name: 'Kick Intro',
      start: Beat(0.0),
      duration: Beat(4.0),
      slipOffset: Beat(0.0),
      gain: Db(0.0),
      fadeIn: Beat(0.0),
      fadeOut: Beat(0.0),
      muted: false,
      colorHex: '#ff3366',
    );

    const clip2 = ClipSummary(
      id: ClipId(102),
      trackId: track1,
      name: 'Kick Build',
      start: Beat(4.0),
      duration: Beat(4.0),
      slipOffset: Beat(0.0),
      gain: Db(0.0),
      fadeIn: Beat(0.0),
      fadeOut: Beat(0.0),
      muted: false,
      colorHex: '#ff3366',
    );

    const clip3 = ClipSummary(
      id: ClipId(103),
      trackId: track2,
      name: 'Snare Verse',
      start: Beat(0.0),
      duration: Beat(8.0),
      slipOffset: Beat(0.0),
      gain: Db(-2.0),
      fadeIn: Beat(0.0),
      fadeOut: Beat(0.0),
      muted: false,
      colorHex: '#33ccff',
    );

    setUp(() {
      dispatchedIntents = <StudioIntent>[];
      dispatchedEvents = <Map<String, dynamic>>[];
      dispatchedCommands = <Map<String, dynamic>>[];

      store = StudioStore(
        initialArrangement: const ArrangementSlice(
          sliceVersion: SliceVersion(1),
          clips: [clip1, clip2, clip3],
          markers: <MarkerSummary>[],
          sections: <SectionSummary>[],
        ),
        initialTransport: const TransportSlice(
          sliceVersion: SliceVersion(1),
          bpm: 124.0,
          timeSignatureNumerator: 4,
          timeSignatureDenominator: 4,
          loopStart: Beat(0.0),
          loopEnd: Beat(16.0),
          loopEnabled: false,
          playhead: Beat(4.0),
          isPlaying: false,
        ),
      );

      viewModel = ArrangerSelectionViewModel(
        store: store,
        dispatchIntent: (intent, {clientSeq}) {
          dispatchedIntents.add(intent);
          return true;
        },
        dispatchStudioEvent: (event) => dispatchedEvents.add(event),
        dispatchCommand: (cmd) => dispatchedCommands.add(cmd),
      );
    });

    test('initial selection state is empty', () {
      expect(viewModel.selectedClips, isEmpty);
      expect(viewModel.selectedClipRefs, isEmpty);
      expect(viewModel.hasSelection, isFalse);
      expect(viewModel.isClipSelected(clip1.id), isFalse);
    });

    test('single click selects single clip and clears previous by default', () {
      viewModel.selectClip(
        clip1.id,
        trackId: clip1.trackId,
        startBeat: clip1.start,
      );
      expect(viewModel.selectedClips, contains(clip1.id));
      expect(viewModel.selectedClips.length, 1);
      expect(viewModel.isClipSelected(clip1.id), isTrue);

      viewModel.selectClip(
        clip2.id,
        trackId: clip2.trackId,
        startBeat: clip2.start,
      );
      expect(viewModel.selectedClips, contains(clip2.id));
      expect(viewModel.selectedClips, isNot(contains(clip1.id)));
      expect(viewModel.selectedClips.length, 1);
    });

    test('single click with addToSelection toggles/adds clip', () {
      viewModel.selectClip(
        clip1.id,
        trackId: clip1.trackId,
        startBeat: clip1.start,
      );
      viewModel.selectClip(
        clip2.id,
        trackId: clip2.trackId,
        startBeat: clip2.start,
        clearOthers: false,
      );
      expect(viewModel.selectedClips.length, 2);
      expect(
        viewModel.selectedClips,
        containsAll(<ClipId>[clip1.id, clip2.id]),
      );
    });

    test('Shift+Click range select selects contiguous clips', () {
      viewModel.selectClip(
        clip1.id,
        trackId: clip1.trackId,
        startBeat: clip1.start,
      );
      viewModel.rangeSelectTo(clip2.id, availableClips: [clip1, clip2, clip3]);
      expect(
        viewModel.selectedClips,
        containsAll(<ClipId>[clip1.id, clip2.id]),
      );
      expect(viewModel.selectedClips.length, 2);
    });

    test('Cmd/Ctrl+A selects all clips in arrangement', () {
      viewModel.selectAll();
      expect(viewModel.selectedClips.length, 3);
      expect(
        viewModel.selectedClips,
        containsAll(<ClipId>[clip1.id, clip2.id, clip3.id]),
      );
    });

    test(
      'Rubber-band marquee drag rectangle selects clips intersecting the box',
      () {
        // Marquee from beat 0 to beat 8 on track 1 only (bounds clip1 and clip2, but not track 2)
        viewModel.selectClipsInMarquee(
          startBeat: 0.0,
          endBeat: 8.0,
          tracks: [track1],
        );

        expect(viewModel.selectedClips.length, 2);
        expect(
          viewModel.selectedClips,
          containsAll(<ClipId>[clip1.id, clip2.id]),
        );
        expect(viewModel.selectedClips, isNot(contains(clip3.id)));
      },
    );

    test(
      'Rubber-band marquee drag lifecycle updates active marquee and final selection',
      () {
        viewModel.startMarquee(startBeat: 0.0, trackIndex: 0);
        expect(viewModel.isMarqueeActive, isTrue);

        viewModel.updateMarquee(
          currentBeat: 8.0,
          currentTrackIndex: 0,
          trackOrder: [track1, track2],
        );

        expect(viewModel.selectedClips.length, 2);
        expect(
          viewModel.selectedClips,
          containsAll(<ClipId>[clip1.id, clip2.id]),
        );

        viewModel.endMarquee();
        expect(viewModel.isMarqueeActive, isFalse);
        expect(viewModel.selectedClips.length, 2);
      },
    );

    test(
      'Core workflow: marquee select 2 clips, Cmd+D duplicate, Cmd+E split, Delete right half',
      () {
        // Step 1: Select 2 clips via marquee drag
        viewModel.selectClipsInMarquee(
          startBeat: 0.0,
          endBeat: 8.0,
          tracks: [track1],
        );
        expect(viewModel.selectedClips.length, 2);
        expect(
          viewModel.selectedClips,
          containsAll(<ClipId>[clip1.id, clip2.id]),
        );

        // Step 2: Press Cmd/Ctrl+D (Duplicate) — M40.8 single batched pass!
        final dupSuccess = viewModel.duplicateSelectedClips();
        expect(dupSuccess, isTrue);
        expect(dispatchedIntents, isEmpty);
        expect(dispatchedEvents.length, 1);
        expect(dispatchedEvents.single['event_kind'], 'batch_clip_mutations');
        final dupMuts =
            dispatchedEvents.single['mutations'] as List<Map<String, Object?>>;
        expect(dupMuts.length, 2);
        expect(dupMuts[0]['kind'], 'paste');
        expect(dupMuts[0]['track_id'], '1');
        expect(dupMuts[0]['clip_id'], '101');
        expect(dupMuts[0]['new_start_bar'], 3.0);
        expect(dupMuts[1]['kind'], 'paste');
        expect(dupMuts[1]['track_id'], '1');
        expect(dupMuts[1]['clip_id'], '102');
        expect(dupMuts[1]['new_start_bar'], 4.0);

        // Simulate store state updating with the 2 duplicated clips
        const dupClip1 = ClipSummary(
          id: ClipId(201),
          trackId: track1,
          name: 'Kick Intro [dup]',
          start: Beat(8.0),
          duration: Beat(4.0),
          slipOffset: Beat(0.0),
          gain: Db(0.0),
          fadeIn: Beat(0.0),
          fadeOut: Beat(0.0),
          muted: false,
          colorHex: '#ff3366',
        );
        const dupClip2 = ClipSummary(
          id: ClipId(202),
          trackId: track1,
          name: 'Kick Build [dup]',
          start: Beat(12.0),
          duration: Beat(4.0),
          slipOffset: Beat(0.0),
          gain: Db(0.0),
          fadeIn: Beat(0.0),
          fadeOut: Beat(0.0),
          muted: false,
          colorHex: '#ff3366',
        );
        store.arrangementSliceNotifier.value = const ArrangementSlice(
          sliceVersion: SliceVersion(2),
          clips: [clip1, clip2, clip3, dupClip1, dupClip2],
          markers: <MarkerSummary>[],
          sections: <SectionSummary>[],
        );

        // Step 3: Select second copy (dupClip2 at 12.0..16.0) and press Cmd/Ctrl+E to split at beat 14.0
        viewModel.selectClip(
          dupClip2.id,
          trackId: track1,
          startBeat: dupClip2.start,
        );
        final splitSuccess = viewModel.splitSelectedClips(
          splitAt: const Beat(14.0),
        );
        expect(splitSuccess, isTrue);
        expect(dispatchedIntents.length, 1);
        final splitIntent = dispatchedIntents[0] as StudioIntentSplitClip;
        expect(splitIntent.trackId, track1);
        expect(splitIntent.clipId, dupClip2.id);
        expect(splitIntent.splitAt, const Beat(14.0));

        // Simulate store state updating with split clips
        const splitLeft = ClipSummary(
          id: ClipId(202),
          trackId: track1,
          name: 'Kick Build [dup]',
          start: Beat(12.0),
          duration: Beat(2.0),
          slipOffset: Beat(0.0),
          gain: Db(0.0),
          fadeIn: Beat(0.0),
          fadeOut: Beat(0.0),
          muted: false,
          colorHex: '#ff3366',
        );
        const splitRight = ClipSummary(
          id: ClipId(203),
          trackId: track1,
          name: 'Kick Build [dup] [split]',
          start: Beat(14.0),
          duration: Beat(2.0),
          slipOffset: Beat(2.0),
          gain: Db(0.0),
          fadeIn: Beat(0.0),
          fadeOut: Beat(0.0),
          muted: false,
          colorHex: '#ff3366',
        );
        store.arrangementSliceNotifier.value = const ArrangementSlice(
          sliceVersion: SliceVersion(3),
          clips: [clip1, clip2, clip3, dupClip1, splitLeft, splitRight],
          markers: <MarkerSummary>[],
          sections: <SectionSummary>[],
        );

        // Step 4: Select right half (splitRight at 14.0..16.0) and press Delete
        viewModel.selectClip(
          splitRight.id,
          trackId: track1,
          startBeat: splitRight.start,
        );
        final deleteSuccess = viewModel.deleteSelectedClips();
        expect(deleteSuccess, isTrue);
        expect(dispatchedIntents.length, 2);
        final deleteIntent = dispatchedIntents[1] as StudioIntentDeleteClips;
        expect(deleteIntent.trackId, track1);
        expect(deleteIntent.clipIds, contains(splitRight.id));
        expect(viewModel.selectedClips, isEmpty);
      },
    );

    test(
      'Cmd/Ctrl+C, Cmd/Ctrl+X, Cmd/Ctrl+V clipboard operations work cleanly',
      () {
        viewModel.selectClip(
          clip1.id,
          trackId: clip1.trackId,
          startBeat: clip1.start,
        );
        viewModel.copySelectedClips();
        expect(viewModel.hasClipboardData, isTrue);

        final pasteSuccess = viewModel.pasteClips(
          targetTrackId: track2,
          pasteAt: const Beat(16.0),
        );
        expect(pasteSuccess, isTrue);
        expect(dispatchedIntents.length, 1);
        final pasteIntent = dispatchedIntents.first as StudioIntentPasteClips;
        expect(pasteIntent.targetTrackId, track2);
        expect(pasteIntent.pasteAt, const Beat(16.0));
        expect(pasteIntent.clipIds, contains(clip1.id));

        // Cut
        viewModel.cutSelectedClips();
        expect(dispatchedIntents.length, 2);
        expect(dispatchedIntents.last, isA<StudioIntentDeleteClips>());
      },
    );

    test('M toggles clip mute for all selected clips in a single batch', () {
      viewModel.selectAll();
      final muteSuccess = viewModel.toggleMuteSelectedClips();
      expect(muteSuccess, isTrue);
      expect(dispatchedIntents, isEmpty);
      expect(dispatchedEvents.length, 1);
      expect(dispatchedEvents.single['event_kind'], 'batch_clip_mutations');
      final muts =
          dispatchedEvents.single['mutations'] as List<Map<String, Object?>>;
      expect(muts.length, 3);
      for (final m in muts) {
        expect(m['kind'], 'mute');
        expect(m['muted'], isTrue);
      }
    });

    test(
      'Right-click context menu action handlers dispatch correct intents',
      () {
        viewModel.selectClip(
          clip1.id,
          trackId: clip1.trackId,
          startBeat: clip1.start,
        );

        viewModel.handleContextMenuAction(ClipContextMenuAction.duplicate);
        expect(dispatchedIntents.last, isA<StudioIntentDuplicateClip>());

        viewModel.handleContextMenuAction(ClipContextMenuAction.toggleMute);
        expect(dispatchedIntents.last, isA<StudioIntentToggleClipMute>());

        viewModel.handleContextMenuAction(
          ClipContextMenuAction.split,
          targetBeat: const Beat(2.0),
        );
        expect(dispatchedIntents.last, isA<StudioIntentSplitClip>());

        viewModel.handleContextMenuAction(ClipContextMenuAction.deleteClip);
        expect(dispatchedIntents.last, isA<StudioIntentDeleteClips>());
      },
    );

    test('Keyboard shortcut dispatcher routes combinations accurately', () {
      viewModel.selectClip(
        clip1.id,
        trackId: clip1.trackId,
        startBeat: clip1.start,
      );

      // Cmd+D
      expect(viewModel.handleShortcut(key: 'd', ctrlOrCmd: true), isTrue);
      expect(dispatchedIntents.last, isA<StudioIntentDuplicateClip>());

      // S (Split)
      expect(
        viewModel.handleShortcut(key: 's', atBeat: const Beat(1.0)),
        isTrue,
      );
      expect(dispatchedIntents.last, isA<StudioIntentSplitClip>());

      // M (Mute)
      expect(viewModel.handleShortcut(key: 'm'), isTrue);
      expect(dispatchedIntents.last, isA<StudioIntentToggleClipMute>());

      // Delete
      expect(viewModel.handleShortcut(key: 'Delete'), isTrue);
      expect(dispatchedIntents.last, isA<StudioIntentDeleteClips>());
    });
  });
}
