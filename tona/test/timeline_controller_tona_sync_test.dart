import 'dart:io';

import 'package:flutter_test/flutter_test.dart';
import 'package:tona/src/core/bridge/tona_rust_bridge.dart';
import 'package:tona/src/core/protocol/studio_protocol.g.dart';

_CountingStudioController _openIsolatedController(String initialScript) {
  final dir = Directory.systemTemp.createTempSync('tona_gate_r_sync_');
  addTearDown(() {
    if (dir.existsSync()) {
      dir.deleteSync(recursive: true);
    }
  });
  final ctrl = _CountingStudioController(
    bridge: TonaRustBridge.open(storageDirPath: dir.path),
    initialScript: initialScript,
  );
  addTearDown(ctrl.dispose);
  return ctrl;
}

class _CountingStudioController extends TonaStudioController {
  _CountingStudioController({
    required super.bridge,
    required super.initialScript,
  }) : super(initialIsPlaying: false);

  final List<StudioIntent> emittedIntents = <StudioIntent>[];
  final List<Map<String, Object?>> emittedEvents = <Map<String, Object?>>[];

  void resetCounts() {
    emittedIntents.clear();
    emittedEvents.clear();
  }

  int get totalBackendMutations => emittedIntents.length + emittedEvents.length;

  @override
  bool postIntent(StudioIntent intent, {ClientSeq? clientSeq}) {
    emittedIntents.add(intent);
    return super.postIntent(intent, clientSeq: clientSeq);
  }

  @override
  void dispatchStudioEvent(Map<String, Object?> rawEventPayload) {
    emittedEvents.add(Map<String, Object?>.from(rawEventPayload));
    super.dispatchStudioEvent(rawEventPayload);
  }
}

const String _kMultiTrackFixture = '''
bpm: 124
meter: 4/4

kick = Drum(#kick, punch: 0.85)
lead = PolySynth(waveform: #saw, cutoff: 1400hz)
pad  = PolySynth(waveform: #triangle, cutoff: 2000hz)

#intro 4bars {
    kick [x _ _ _ x _ _ _]
    lead [C4 _ E4 _ G4 _ B4 _]
}

#drop 4bars {
    kick [x _ x _ x _ x _]
    lead [G4 _ B4 _ D5 _ F5 _]
    pad  [C3 _ _ _ G3 _ _ _]
}

song {
    #intro
    #drop
}
''';

void main() {
  TestWidgetsFlutterBinding.ensureInitialized();

  group('Gate R: Timeline Controller & Tona Bidirectional Sync', () {
    test(
      '1. Single-commit dispatch count == 1 for move, trim, slip, and pasteClipboardClip preserves source clipId/trackId',
      () {
        final ctrl = _openIsolatedController(_kMultiTrackFixture);

        ctrl.arranger.insertClipBlock(
          const ArrangementClipBlock(
            clipId: 'lead_intro',
            trackId: 'lead',
            label: 'lead_intro',
            startBeat: 0.0,
            lengthBeats: 16.0,
            durationBeats: 16.0,
          ),
        );
        ctrl.resetCounts();

        // Move commit via drag release -> exactly 1 backend mutation (never 2!)
        ctrl.beginArrangementClipDrag('lead_intro');
        ctrl.arranger.moveArrangementClipToBeat(
          'lead_intro',
          8.0,
          commit: false,
        );
        ctrl.endArrangementClipDrag('lead_intro', commit: true);
        expect(
          ctrl.totalBackendMutations,
          equals(1),
          reason: 'commitClipEdit (move) must emit exactly 1 mutation, never 2',
        );

        // Trim start commit -> exactly 1 backend mutation
        ctrl.resetCounts();
        ctrl.trimArrangementClipStart('lead_intro', 2.0, commit: true);
        expect(
          ctrl.totalBackendMutations,
          equals(1),
          reason: 'trimArrangementClipStart must emit exactly 1 mutation',
        );

        // Trim end commit -> exactly 1 backend mutation
        ctrl.resetCounts();
        ctrl.trimArrangementClipEnd('lead_intro', -2.0, commit: true);
        expect(
          ctrl.totalBackendMutations,
          equals(1),
          reason: 'trimArrangementClipEnd must emit exactly 1 mutation',
        );

        // Slip commit -> exactly 1 backend mutation
        ctrl.resetCounts();
        ctrl.slipArrangementClipContent('lead_intro', 1.5, commit: true);
        expect(
          ctrl.totalBackendMutations,
          equals(1),
          reason: 'slipArrangementClipContent must emit exactly 1 mutation',
        );

        // setArrangementClipLoopLength & resetClipModifications -> 1 mutation each
        ctrl.resetCounts();
        ctrl.arranger.setArrangementClipLoopLength('lead_intro', 8.0);
        expect(ctrl.totalBackendMutations, equals(1));
        ctrl.resetCounts();
        ctrl.arranger.resetClipModifications('lead_intro');
        expect(ctrl.totalBackendMutations, equals(1));

        // Deterministic ClipId FNV-1a & per-clip colorHex preservation
        final cidIntro = deterministicStudioClipId(
          'acid_303',
          'acid_303_intro',
        );
        final cidDrop = deterministicStudioClipId('acid_303', 'acid_303_drop');
        expect(cidIntro, isNot(equals(cidDrop)));
        expect(cidIntro, greaterThanOrEqualTo(1));
        expect(cidIntro, lessThanOrEqualTo(900000000));

        // pasteClipboardClip must preserve real src.clipId & src.trackId
        ctrl.selectArrangementClip('lead_intro', trackId: 'lead');
        ctrl.arranger.copyActiveClip();
        ctrl.resetCounts();
        ctrl.arranger.pasteClipboardClip(
          playheadBeat: 24.0,
          targetTrackId: 'pad',
        );
        final pasteEv =
            ctrl.emittedEvents
                .where((e) => e['event_kind'] == 'paste_arrangement_clip')
                .toList();
        expect(pasteEv.length, equals(1));
        expect(pasteEv.single['clip_id'], equals('lead_intro'));
        expect(pasteEv.single['track_id'], equals('lead'));
        expect(pasteEv.single['target_track_id'], equals('pad'));
        expect(pasteEv.single['target_beat'], equals(24.0));
      },
    );

    test(
      '2. loadScript mid-file edit preserves workspaceTrackFiles and comment pins while updating clips and masterTempoMap without fake lane comments',
      () {
        final ctrl = _openIsolatedController(_kMultiTrackFixture);

        ctrl.spawnTrackFile('tracks/extra.tona');
        ctrl.collab.createCommentPin(
          'Keep filter warm on bar 2',
          trackId: 'lead',
          startBeat: 4.0,
        );
        expect(ctrl.workspaceTrackFiles, contains('tracks/extra.tona'));
        expect(ctrl.collab.timelineCommentPins, isNotEmpty);

        // Mid-file character edit (changing cutoff 1400hz -> 1850hz and adding bpm ramp)
        final midEdited = _kMultiTrackFixture
            .replaceFirst('cutoff: 1400hz', 'cutoff: 1850hz')
            .replaceFirst(
              'song {\n    #intro',
              'song {\n    bpm 1: 124 #lin 5: 138\n    #intro',
            );
        ctrl.loadScript(midEdited, quantized: true);

        expect(
          ctrl.workspaceTrackFiles,
          contains('tracks/extra.tona'),
          reason: 'Mid-file edit must not wipe _workspaceTrackFiles',
        );
        expect(
          ctrl.collab.timelineCommentPins,
          isNotEmpty,
          reason: 'Mid-file edit must not clear comment pins',
        );

        // syncFromRustMetadata must always update masterTempoMap even when _lastLoadedScript != null
        ctrl.arranger.syncFromRustMetadata(<String, Object?>{
          'arrangement_clips': <String, Object?>{
            'lead': <Map<String, Object?>>[
              <String, Object?>{
                'clip_id': 'lead_intro',
                'track_id': 'lead',
                'label': 'lead_intro',
                'start_bar': 1.0,
                'length_bars': 4.0,
                'loop_length_bars': 4.0,
                'is_midi': true,
                'color_hex': '#FF5500',
              },
            ],
            'pad': <Map<String, Object?>>[],
          },
          'master_tempo_map': <Map<String, Object?>>[
            <String, Object?>{
              'bar': 1.0,
              'bpm': 124.0,
              'curve_to_next': '#lin',
              'time_signature': '4/4',
            },
            <String, Object?>{
              'bar': 5.0,
              'bpm': 138.0,
              'curve_to_next': '#step',
              'time_signature': '4/4',
            },
          ],
        });
        expect(ctrl.masterTempoMap.length, equals(2));
        expect(ctrl.masterTempoMap.last.bpm, closeTo(138.0, 0.01));
        expect(ctrl.clipsForTrack('pad'), isEmpty);
        final syncedLeadClip = ctrl.clipsForTrack('lead').single;
        expect(syncedLeadClip.colorHex, equals('#FF5500'));
        expect(
          syncedLeadClip.copyWith(gainDb: -1.5).colorHex,
          equals('#FF5500'),
        );
        ctrl.syncStoreSlicesFromCurrentState();
        expect(
          ctrl.store.arrangementSlice?.clips
              .where((c) => c.name == 'lead_intro')
              .single
              .colorHex,
          equals('#FF5500'),
        );

        // Moving clip must NEVER inject fake 0-based // <track>: 0bars.. comments into tracks/*.tona
        ctrl.spawnTrackFile(
          'tracks/lead.tona',
          initialSource:
              'lead = PolySynth(waveform: #saw)\n#intro 4bars {\n    lead [C4 _ E4 _]\n}\nsong {\n    #intro\n}\n',
        );
        ctrl.moveArrangementClipToBeat('lead_intro', 4.0, commit: true);
        expect(
          ctrl.trackFileSources['tracks/lead.tona'] ?? '',
          isNot(contains('0bars..')),
        );
      },
    );

    test(
      '3. Multi-clip pasteMultiSelectedClipsAtBeat emits items with relative beat offsets and multi-track consolidateSelectedArrangementClips dispatches per track',
      () {
        final ctrl = _openIsolatedController(_kMultiTrackFixture);

        ctrl.arranger.insertClipBlock(
          const ArrangementClipBlock(
            clipId: 'kick_c1',
            trackId: 'kick',
            label: 'kick_c1',
            startBeat: 4.0,
            lengthBeats: 4.0,
            durationBeats: 4.0,
          ),
        );
        ctrl.arranger.insertClipBlock(
          const ArrangementClipBlock(
            clipId: 'kick_c2',
            trackId: 'kick',
            label: 'kick_c2',
            startBeat: 12.0,
            lengthBeats: 4.0,
            durationBeats: 4.0,
          ),
        );
        ctrl.arranger.insertClipBlock(
          const ArrangementClipBlock(
            clipId: 'lead_c1',
            trackId: 'lead',
            label: 'lead_c1',
            startBeat: 8.0,
            lengthBeats: 4.0,
            durationBeats: 4.0,
          ),
        );
        ctrl.arranger.insertClipBlock(
          const ArrangementClipBlock(
            clipId: 'lead_c2',
            trackId: 'lead',
            label: 'lead_c2',
            startBeat: 16.0,
            lengthBeats: 4.0,
            durationBeats: 4.0,
          ),
        );

        ctrl.setSelectedArrangementClipIds(<String>['kick_c1', 'lead_c1']);
        ctrl.copyMultiSelectedClips();
        ctrl.resetCounts();
        ctrl.pasteMultiSelectedClipsAtBeat(32.0);

        final pasteEvents =
            ctrl.emittedEvents
                .where((e) => e['event_kind'] == 'paste_selection')
                .toList();
        expect(pasteEvents, isNotEmpty);
        final itemsRaw = pasteEvents.last['items'];
        expect(itemsRaw, isA<List<Map<String, Object?>>>());
        final items = itemsRaw! as List<Map<String, Object?>>;
        expect(items.length, equals(2));
        expect(items[0]['track_id'], equals('kick'));
        expect(items[0]['clip_id'], equals('kick_c1'));
        expect(items[0]['target_track_id'], equals('kick'));
        expect(items[0]['target_beat'], closeTo(32.0, 0.001));
        expect(items[1]['track_id'], equals('lead'));
        expect(items[1]['clip_id'], equals('lead_c1'));
        expect(items[1]['target_track_id'], equals('lead'));
        expect(items[1]['target_beat'], closeTo(36.0, 0.001));

        // Multi-track consolidate across kick & lead dispatches an atomic batch
        // covering both tracks (or per-track consolidate_selection events).
        final kickIds =
            ctrl.clipsForTrack('kick').map((c) => c.clipId).toList();
        final leadIds =
            ctrl.clipsForTrack('lead').map((c) => c.clipId).toList();
        expect(kickIds, isNotEmpty);
        expect(leadIds, isNotEmpty);
        ctrl.setSelectedArrangementClipIds(<String>[...kickIds, ...leadIds]);
        ctrl.resetCounts();
        ctrl.consolidateSelectedArrangementClips();
        final consolidatedTracks = <String>{};
        for (final ev in ctrl.emittedEvents) {
          if (ev['event_kind'] == 'consolidate_selection') {
            final tid = ev['track_id'];
            if (tid is String) consolidatedTracks.add(tid);
          } else if (ev['event_kind'] == 'batch_clip_mutations') {
            final muts = ev['mutations'];
            if (muts is List<Object?>) {
              for (final m in muts) {
                if (m is Map<Object?, Object?> && m['track_id'] is String) {
                  consolidatedTracks.add(m['track_id']! as String);
                }
              }
            }
          }
        }
        expect(consolidatedTracks, containsAll(<String>['kick', 'lead']));
      },
    );

    test(
      '4. 3/4 and 6/8 meter math in splitArrangementClipAtBar, loop 5..9 off, loop 1.3..5.1, in-clip automation merge, freezeTrack CAS, and bounceTrackInPlace bounds',
      () async {
        final ctrl = _openIsolatedController(
          'bpm: 120\nmeter: 3/4\nlead = PolySynth(waveform: #saw)\n#intro 4bars {\n    lead [C4 E4 G4]\n}\nsong {\n    loop 5..9 off\n    #intro\n}\n',
        );

        expect(
          ctrl.transport.loopEnabled,
          isFalse,
          reason: 'loop 5..9 off must disable loopEnabled',
        );
        expect(
          ctrl.transport.loopStartBeat,
          closeTo(12.0, 0.01),
          reason: 'Bar 5 in 3/4 (3 beats/bar) starts at beat 12.0',
        );
        expect(
          ctrl.transport.loopEndBeat,
          closeTo(24.0, 0.01),
          reason: 'Bar 9 in 3/4 (3 beats/bar) ends at beat 24.0',
        );

        ctrl.arranger.insertClipBlock(
          const ArrangementClipBlock(
            clipId: 'waltz_clip',
            trackId: 'lead',
            label: 'waltz_clip',
            startBeat: 0.0,
            lengthBeats: 12.0,
            durationBeats: 12.0,
            automationPoints: <Offset>[
              Offset(0.0, 0.25),
              Offset(0.5, 0.50),
              Offset(1.0, 0.75),
            ],
          ),
        );

        // Split at bar 3.0 in 3/4 -> must split at beat 6.0 (not 8.0!)
        ctrl.splitArrangementClipAtBar(
          trackId: 'lead',
          clipId: 'waltz_clip',
          splitBar: 3.0,
        );
        final left34 = ctrl.arranger.findClipBlock('waltz_clip_L');
        final right34 = ctrl.arranger.findClipBlock('waltz_clip_R');
        expect(left34, isNotNull);
        expect(right34, isNotNull);
        expect(left34!.durationBeats, closeTo(6.0, 0.01));
        expect(right34!.startBeat, closeTo(6.0, 0.01));

        // 6/8 meter (6 eighth notes = 3.0 quarter-note beats/bar) + 1.3..5.1 bar.beat loop
        ctrl.loadScript(
          'bpm: 120\nmeter: 6/8\nlead = PolySynth(waveform: #saw)\n#intro 4bars {\n    lead [C4 E4 G4]\n}\nsong {\n    loop 1.3..5.1\n    #intro\n}\n',
          quantized: false,
        );
        expect(ctrl.transport.loopEnabled, isTrue);
        expect(
          ctrl.transport.loopStartBeat,
          closeTo(2.0, 0.01),
          reason: '1.3 (bar 1, beat 3) must map to beat 2.0',
        );
        expect(
          ctrl.transport.loopEndBeat,
          closeTo(12.0, 0.01),
          reason: '5.1 in 6/8 (3 beats/bar) must map to beat 12.0',
        );

        ctrl.arranger.insertClipBlock(
          const ArrangementClipBlock(
            clipId: 'jig_clip',
            trackId: 'lead',
            label: 'jig_clip',
            startBeat: 3.0,
            lengthBeats: 9.0,
            durationBeats: 9.0,
            automationPoints: <Offset>[
              Offset(0.0, 0.2),
              Offset(0.5, 0.5),
              Offset(1.0, 0.8),
            ],
          ),
        );
        ctrl.splitArrangementClipAtBar(
          trackId: 'lead',
          clipId: 'jig_clip',
          splitBar: 3.0,
        );
        expect(
          ctrl.arranger.findClipBlock('jig_clip_R')?.startBeat,
          closeTo(6.0, 0.01),
          reason: 'Bar 3 in 6/8 starts at beat 6.0',
        );

        // In-clip automation drag (laneId == null) merges into existing points sorted by beat
        final translated = ctrl
            .translateAutomationEventForNativeFfi(<String, Object?>{
              'event_kind': 'upsert_automation_point',
              'track_id': 'lead',
              'target': 'lead.cutoff',
              'beat': 7.5,
              'value': 1800.0,
              'curve_type': '#smooth',
            });
        expect(
          translated['event_kind'],
          equals('commit_touch_automation_envelope'),
        );
        final mergedPts = translated['points'] as List<Object?>?;
        expect(mergedPts, isNotNull);
        expect(
          mergedPts!.length,
          greaterThan(1),
          reason:
              'laneId == null must merge into existing clip automation points',
        );

        // bounceTrackInPlace derives bounds from selected clip instead of hardcoded 16.0
        ctrl.selectArrangementClip('jig_clip_R', trackId: 'lead');
        ctrl.resetCounts();
        ctrl.bounceTrackInPlace('lead');
        final bounceEv =
            ctrl.emittedEvents
                .where((e) => e['event_kind'] == 'bounce_in_place')
                .single;
        expect(bounceEv['start_beat'], closeTo(6.0, 0.01));
        expect(bounceEv['duration_beats'], closeTo(6.0, 0.01));

        // freezeTrack dispatches single-pass Rust freeze_track and registers rendered WAV into sample CAS (M40.2)
        ctrl.resetCounts();
        final frozeOk = await ctrl.freezeTrack('lead');
        expect(frozeOk, isTrue);
        final freezeEvents =
            ctrl.emittedEvents
                .where((e) => e['event_kind'] == 'freeze_track')
                .toList();
        expect(
          freezeEvents,
          isNotEmpty,
          reason:
              'freezeTrack must dispatch authoritative Rust freeze_track event',
        );
        expect(freezeEvents.last['track_id'], equals('lead'));
        expect(
          ctrl.collabSampleCasRefs['audio/freeze/lead.wav'],
          isNotEmpty,
          reason:
              'freezeTrack must register audio/freeze/lead.wav into sample CAS',
        );
        expect(
          File(
            '${ctrl.bridge.storageDirPath}/audio/freeze/lead.wav',
          ).existsSync(),
          isTrue,
        );
      },
    );
  });
}
