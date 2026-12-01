import 'dart:io';

import 'package:flutter/gestures.dart';
import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:tona/src/core/bridge/tona_rust_bridge.dart';
import 'package:tona/src/core/bridge/web_audio/web_audio_driver.dart';
import 'package:tona/src/core/constants/app_constants.dart';
import 'package:tona/src/core/protocol/studio_protocol.g.dart';
import 'package:tona/src/core/view_models/arranger_selection_view_model.dart';
import 'package:tona/src/features/arranger/in_place_arrangement_mixer.dart';
import 'package:tona/src/features/preferences/theme_manager.dart';
import 'package:tona/src/features/studio/center_arrangement_timeline.dart';
import 'package:tona/src/features/studio/track_header_column.dart';

import 'test_font_loader.dart';

class _SpyWebAudioDriver extends WebAudioDriver {
  final List<(String node, String param, double value)> liveParams =
      <(String, String, double)>[];

  @override
  void init() {}

  @override
  void setPlaying(bool playing, double bpm) {}

  @override
  void setBpm(double bpm) {}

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
  void setFilterCutoff(double hz) {}

  @override
  void setResonance(double q) {}

  @override
  void setNodeParameter(String nodeName, String paramName, double value) {
    liveParams.add((nodeName, paramName, value));
  }
}

const String _kMultiTrackFixture = '''
bpm: 124
meter: 4/4

kick = Drum(#kick, punch: 0.85)
lead = PolySynth(waveform: #saw, cutoff: 1400hz).eq(low: 2db).reverb(mix: 0.25)
pad = Sine(attack: 120ms, release: 400ms).chorus(mix: 0.3)

mix {
    kick 0db
    lead -3db pan: 0.15
    pad -6db pan: -0.2
}

#intro 4bars {
    kick [x _ _ _ x _ _ _]
    lead [C4 _ E4 _ G4 _ B4 _]
    pad [C3 _ _ _ G3 _ _ _]
}

song {
    #intro
}
''';

ArrangementTrackStrip _makeStrip(String id, String name, Color color) =>
    ArrangementTrackStrip(
      trackId: id,
      name: name,
      color: color,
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

Future<({TonaStudioController controller, _SpyWebAudioDriver audio})>
_createController({String script = _kMultiTrackFixture}) async {
  final audio = _SpyWebAudioDriver();
  final controller = TonaStudioController(
    bridge: TonaRustBridge.open(),
    webAudioDriver: audio,
    initialScript: script,
    initialIsPlaying: false,
  );
  controller.loadScript(script, quantized: false);
  return (controller: controller, audio: audio);
}

void main() {
  setUpAll(() async {
    TestWidgetsFlutterBinding.ensureInitialized();
    await loadRealTestFonts();
  });

  group('M39.6 Timeline & Track Ergonomics', () {
    testWidgets(
      '1. Empty-lane double-click & pencil tool persist real .tona song rows (never phantom Dart-only)',
      (WidgetTester tester) async {
        tester.view.physicalSize = const Size(1280.0, 720.0);
        tester.view.devicePixelRatio = 1.0;
        addTearDown(tester.view.resetPhysicalSize);
        addTearDown(tester.view.resetDevicePixelRatio);

        final h = await _createController();
        addTearDown(() async {
          await tester.pumpWidget(const SizedBox.shrink());
          h.controller.dispose();
        });

        await tester.pumpWidget(
          MaterialApp(
            home: Scaffold(
              body: CenterArrangementTimeline(
                controller: h.controller,
                studioTheme: StudioThemeData.nordicObsidian,
              ),
            ),
          ),
        );
        await tester.pump();

        final leadLane = find.byKey(const Key('timeline_empty_lane_grid_lead'));
        expect(leadLane, findsOneWidget);
        final rect = tester.getRect(leadLane);
        // Beat 20 (bar 6): truly empty lane space after 4-bar #intro (beats 0..16)
        final targetPos = Offset(rect.left + 560.0, rect.center.dy);

        // Double-click empty lane space on lead
        await tester.tapAt(targetPos);
        await tester.pump(const Duration(milliseconds: 50));
        await tester.tapAt(targetPos);
        await tester.pumpAndSettle();

        expect(
          h.controller.studioEventLog.any(
            (e) =>
                e['event_kind'] == 'create_empty_lane_clip' &&
                e['track_id'] == 'lead',
          ),
          isTrue,
          reason:
              'Double-clicking empty lane must dispatch create_empty_lane_clip',
        );
        expect(
          h.controller.sourceCode.contains('lead ') &&
              h.controller.sourceCode.contains('lead_bar'),
          isTrue,
          reason: 'Empty-lane clip must be persisted into .tona song {} block',
        );
        expect(h.controller.clipsForTrack('lead'), isNotEmpty);

        // Pencil tool single-tap on empty space of pad lane (bar 7) persists into .tona as well
        h.controller.selectEditTool('pencil');
        final padLane = find.byKey(const Key('timeline_empty_lane_grid_pad'));
        final padRect = tester.getRect(padLane);
        await tester.tapAt(Offset(padRect.left + 680.0, padRect.center.dy));
        await tester.pumpAndSettle();

        expect(
          h.controller.studioEventLog.any(
            (e) =>
                e['event_kind'] == 'create_empty_lane_clip' &&
                e['track_id'] == 'pad',
          ),
          isTrue,
          reason: 'Pencil tool tap on empty lane must persist clip into .tona',
        );
        expect(h.controller.clipsForTrack('pad'), isNotEmpty);
      },
    );

    testWidgets(
      '2. Marquee rubber-band, Shift+Click toggle, multi-clip drag/trim/copy/paste/delete, and exact track_id Consolidate',
      (WidgetTester tester) async {
        tester.view.physicalSize = const Size(1280.0, 720.0);
        tester.view.devicePixelRatio = 1.0;
        addTearDown(tester.view.resetPhysicalSize);
        addTearDown(tester.view.resetDevicePixelRatio);

        const marqueeScript = '''
bpm: 124
meter: 4/4

kick = Drum(#kick, punch: 0.85)
lead = PolySynth(waveform: #saw, cutoff: 1400hz).eq(low: 2db).reverb(mix: 0.25)
pad = Sine(attack: 120ms, release: 400ms).chorus(mix: 0.3)

mix {
    kick 0db
    lead -3db pan: 0.15
    pad -6db pan: -0.2
}

#intro 4bars {
    kick [x _ _ _ x _ _ _]
    lead [C4 _ E4 _ G4 _ B4 _]
    pad [C3 _ _ _ G3 _ _ _]
}

song {
    kick 1 #intro dur: 1bar name: "kick_c1"
    lead 2 #intro dur: 1bar name: "lead_a"
    lead 4 #intro dur: 1bar name: "lead_b"
    pad 2 #intro dur: 2bars name: "pad_c1"
}
''';
        final h = await _createController(script: marqueeScript);
        addTearDown(() async {
          await tester.pumpWidget(const SizedBox.shrink());
          h.controller.dispose();
        });
        h.controller.syncStoreSlicesFromCurrentState();

        await tester.pumpWidget(
          MaterialApp(
            home: Scaffold(
              body: CenterArrangementTimeline(
                controller: h.controller,
                studioTheme: StudioThemeData.nordicObsidian,
              ),
            ),
          ),
        );
        await tester.pump();

        // Rubber-band marquee drag starting on empty space at bar 1 of lead lane across lead_a, lead_b, pad_c1
        final leadLane = find.byKey(const Key('timeline_empty_lane_grid_lead'));
        final leadRect = tester.getRect(leadLane);
        final startPt = Offset(leadRect.left + 12.0, leadRect.top + 8.0);
        final endPt = Offset(leadRect.left + 440.0, leadRect.bottom + 36.0);
        final gesture = await tester.startGesture(startPt);
        await tester.pump();
        await gesture.moveTo(endPt);
        await tester.pump();

        expect(
          find.byKey(const Key('timeline_marquee_selection_rect')),
          findsOneWidget,
          reason:
              'Active marquee drag must render translucent selection rectangle',
        );
        expect(
          h.controller.selectedClipIds,
          containsAll(<String>['lead_a', 'lead_b', 'pad_c1']),
        );
        expect(
          h.controller.arrangerSelection.selectedClipKeys,
          containsAll(<String>['lead_a', 'lead_b', 'pad_c1']),
        );
        await gesture.up();
        await tester.pump();
        expect(
          find.byKey(const Key('timeline_marquee_selection_rect')),
          findsNothing,
        );

        // Shift+Click toggles pad_c1 OUT of selection cleanly
        await tester.sendKeyDownEvent(LogicalKeyboardKey.shiftLeft);
        await tester.tap(find.byKey(const Key('arrangement_clip_pad_c1')));
        await tester.pumpAndSettle();
        await tester.sendKeyUpEvent(LogicalKeyboardKey.shiftLeft);
        await tester.pump();

        expect(
          h.controller.selectedClipIds,
          containsAll(<String>['lead_a', 'lead_b']),
        );
        expect(h.controller.selectedClipIds.contains('pad_c1'), isFalse);

        // Multi-clip coherent move commits both selected clips
        final snaps =
            <String, ({String trackId, double startBeat, double lengthBeats})>{
              'lead_a': (trackId: 'lead', startBeat: 4.0, lengthBeats: 4.0),
              'lead_b': (trackId: 'lead', startBeat: 12.0, lengthBeats: 4.0),
            };
        h.controller.moveMultiSelectedClipsCoherently(
          snapshots: snaps,
          leadClipId: 'lead_a',
          deltaBeats: 4.0,
          commit: true,
        );
        expect(
          h.controller.arranger.findClipBlock('lead_b')?.startBeat,
          closeTo(16.0, 0.01),
        );
        expect(
          h.controller.studioEventLog.any((e) {
            if (e['event_kind'] != 'batch_clip_mutations') return false;
            final muts = e['mutations'];
            return muts is List<Object?> &&
                muts.any(
                  (m) =>
                      m is Map<Object?, Object?> &&
                      m['kind'] == 'move' &&
                      m['clip_id'] == 'lead_b',
                );
          }),
          isTrue,
        );

        // Multi-clip coherent right-trim commits sibling clip
        h.controller.trimEndMultiSelectedClipsCoherently(
          snapshots: <
            String,
            ({String trackId, double startBeat, double lengthBeats})
          >{
            'lead_a': (trackId: 'lead', startBeat: 4.0, lengthBeats: 4.0),
            'lead_b': (trackId: 'lead', startBeat: 16.0, lengthBeats: 4.0),
          },
          leadClipId: 'lead_a',
          deltaLengthBeats: 2.0,
          commit: true,
        );
        expect(
          h.controller.arranger.findClipBlock('lead_b')?.lengthBeats,
          closeTo(6.0, 0.01),
        );

        // Multi-clip Copy / Paste / Delete across tracks
        h.controller.setSelectedArrangementClipIds(<String>[
          'kick_c1',
          'pad_c1',
        ]);
        h.controller.copyMultiSelectedClips();
        h.controller.pasteMultiSelectedClipsAtBeat(24.0);
        expect(h.controller.clipsForTrack('kick').length, equals(2));
        expect(h.controller.clipsForTrack('pad').length, equals(2));

        final pastedIds = Set<String>.from(h.controller.selectedClipIds);
        expect(pastedIds.length, equals(2));
        h.controller.deleteMultiSelectedClips();
        expect(h.controller.clipsForTrack('kick').length, equals(1));
        expect(h.controller.clipsForTrack('pad').length, equals(1));
        expect(h.controller.selectedClipIds, isEmpty);

        // Consolidate (Cmd+J) on track 2 ('lead') MUST pass exact track_id='lead' (never default to track 1 'kick'!)
        final leadClipIds =
            h.controller.clipsForTrack('lead').map((c) => c.clipId).toList();
        expect(leadClipIds, isNotEmpty);
        h.controller.setSelectedArrangementClipIds(leadClipIds);
        h.controller.consolidateSelectedArrangementClips();
        final consEvents =
            h.controller.studioEventLog
                .where((e) => e['event_kind'] == 'consolidate_selection')
                .toList();
        expect(consEvents, isNotEmpty);
        expect(
          consEvents.last['track_id'],
          equals('lead'),
          reason:
              'Consolidate must pass selected track_id (lead), never track 1',
        );
        expect(h.controller.clipsForTrack('kick').length, equals(1));

        // Verify ArrangerSelectionViewModel.consolidateSelectedClips also passes exact track_id
        final recordedEvents = <Map<String, dynamic>>[];
        final vm = ArrangerSelectionViewModel(
          store: h.controller.store,
          dispatchIntent: (_, {clientSeq}) => true,
          dispatchStudioEvent: recordedEvents.add,
          dispatchCommand: (_) {},
        );
        final leadClips =
            h.controller.store.arrangementSlice!.clips
                .where((c) => c.trackId == const TrackId(2))
                .toList();
        expect(leadClips, isNotEmpty);
        vm.selectClip(leadClips.first.id);
        expect(vm.consolidateSelectedClips(), isTrue);
        expect(
          recordedEvents.last['track_id'],
          equals('lead'),
          reason:
              'ArrangerSelectionViewModel consolidate must forward exact track_id',
        );
      },
    );

    testWidgets(
      '3. 1-click Track Instrument swapper + sticky above-fold + Add Track visible with 12 tracks',
      (WidgetTester tester) async {
        tester.view.physicalSize = const Size(1280.0, 720.0);
        tester.view.devicePixelRatio = 1.0;
        addTearDown(tester.view.resetPhysicalSize);
        addTearDown(tester.view.resetDevicePixelRatio);

        final h = await _createController();
        addTearDown(() async {
          await tester.pumpWidget(const SizedBox.shrink());
          h.controller.dispose();
        });

        final twelveStrips = <ArrangementTrackStrip>[
          for (int i = 0; i < 12; i++)
            _makeStrip('track_$i', 'Track ${i + 1}', AppConstants.accentCyan),
        ];

        await tester.pumpWidget(
          MaterialApp(
            home: Scaffold(
              body: TrackHeaderColumn(
                tracks: twelveStrips,
                selectedIndex: 0,
                expandedTrackId: null,
                controller: h.controller,
                onToggleMute: (_) {},
                onToggleSolo: (_) {},
                onToggleAutomation: (_) {},
              ),
            ),
          ),
        );
        await tester.pump();

        final addBtn = find.byKey(const Key('add_track_button_pill'));
        expect(addBtn, findsOneWidget);
        final addRect = tester.getRect(addBtn);
        expect(
          addRect.top >= 0.0 && addRect.bottom <= 720.0,
          isTrue,
          reason:
              '+ Add Track must stay pinned above the fold even with 12 tracks (got $addRect)',
        );

        // Now mount timeline with 3 tracks and test 1-click Instrument Swapper preserving FX chain
        await tester.pumpWidget(
          MaterialApp(
            home: Scaffold(
              body: CenterArrangementTimeline(
                controller: h.controller,
                studioTheme: StudioThemeData.nordicObsidian,
              ),
            ),
          ),
        );
        await tester.pump();

        // Select lead track header to reveal the calm 1-click Instrument Swapper pill
        await tester.tap(find.byKey(const Key('integrated_track_header_lead')));
        await tester.pump();

        final pickerBtn = find.byKey(const Key('track_instrument_picker_lead'));
        expect(pickerBtn, findsOneWidget);
        await tester.tap(pickerBtn);
        await tester.pump();

        // Instant menu (AnimationStyle.noAnimation) shows grouped options on frame 1
        final fmOpt = find.byKey(const Key('track_instrument_opt_lead_fm'));
        expect(fmOpt, findsOneWidget);
        await tester.tap(fmOpt);
        await tester.pumpAndSettle();

        expect(
          h.controller.sourceCode.contains('lead = Fm(algo: 3, index: 2.4)'),
          isTrue,
          reason: 'Swapping instrument must update generator constructor',
        );
        expect(
          h.controller.sourceCode.contains('.eq(low: 2db).reverb(mix: 0.25)'),
          isTrue,
          reason: 'Swapping instrument must preserve entire FX method chain',
        );
        expect(
          h.controller.studioEventLog.any(
            (e) =>
                e['event_kind'] == 'swap_track_instrument' &&
                e['track_id'] == 'lead',
          ),
          isTrue,
        );
      },
    );

    testWidgets(
      '4. Track drag-reorder, per-track height resize, folder bus collapse/expand, freeze/unfreeze, full-fidelity duplicate & mid-song meter ruler',
      (WidgetTester tester) async {
        tester.view.physicalSize = const Size(1280.0, 720.0);
        tester.view.devicePixelRatio = 1.0;
        addTearDown(tester.view.resetPhysicalSize);
        addTearDown(tester.view.resetDevicePixelRatio);

        final h = await _createController();
        addTearDown(() async {
          await tester.pumpWidget(const SizedBox.shrink());
          h.controller.dispose();
        });

        await tester.pumpWidget(
          MaterialApp(
            home: Scaffold(
              body: CenterArrangementTimeline(
                controller: h.controller,
                studioTheme: StudioThemeData.nordicObsidian,
              ),
            ),
          ),
        );
        await tester.pump();

        // (a) Per-track height resize splitter
        final leadLaneBefore = tester.getSize(
          find.byKey(const Key('timeline_track_lane_lead')),
        );
        final splitter = find.byKey(const Key('track_height_splitter_lead'));
        expect(splitter, findsOneWidget);
        await tester.drag(splitter, const Offset(0.0, 52.0));
        await tester.pumpAndSettle();
        final leadLaneAfter = tester.getSize(
          find.byKey(const Key('timeline_track_lane_lead')),
        );
        expect(
          leadLaneAfter.height,
          greaterThan(leadLaneBefore.height + 25.0),
          reason:
              'Dragging per-track height splitter must grow track lane height',
        );
        expect(
          h.controller.customTrackHeightFor('lead'),
          inInclusiveRange(44.0, 240.0),
        );

        // (b) Drag-to-reorder tracks (drag pad onto kick)
        final padHandle = find.byKey(const Key('track_reorder_handle_pad'));
        final kickDrop = find.byKey(
          const Key('track_reorder_drop_target_kick'),
        );
        expect(padHandle, findsOneWidget);
        expect(kickDrop, findsOneWidget);
        final dragDelta =
            tester.getCenter(kickDrop) - tester.getCenter(padHandle);
        await tester.drag(padHandle, dragDelta);
        await tester.pumpAndSettle();

        expect(
          h.controller.visibleOrderedTrackStrips().first.trackId,
          equals('pad'),
          reason: 'Dragging pad onto kick must reorder pad to index 0',
        );
        expect(
          h.controller.studioEventLog.any(
            (e) => e['event_kind'] == 'reorder_track' && e['track_id'] == 'pad',
          ),
          isTrue,
        );

        // (c) Folder Bus group + collapse/expand hides/shows child lane
        h.controller.groupTrackIntoFolderBus('lead', busName: 'lead_bus');
        await tester.pumpAndSettle();
        final chevron = find.byKey(const Key('track_folder_chevron_lead_bus'));
        expect(chevron, findsOneWidget);
        expect(
          find.byKey(const Key('timeline_track_lane_lead')),
          findsOneWidget,
        );

        await tester.tap(chevron);
        await tester.pumpAndSettle();
        expect(
          find.byKey(const Key('timeline_track_lane_lead')),
          findsNothing,
          reason: 'Collapsing folder bus must hide child track lane',
        );

        await tester.tap(chevron);
        await tester.pumpAndSettle();
        expect(
          find.byKey(const Key('timeline_track_lane_lead')),
          findsOneWidget,
          reason: 'Expanding folder bus must restore child track lane',
        );

        // (d) Non-destructive Freeze -> Unfreeze
        final originalBeforeFreeze = h.controller.sourceCode;
        await h.controller.freezeTrack('lead');
        await tester.pumpAndSettle();
        expect(h.controller.isTrackFrozen('lead'), isTrue);
        expect(
          h.controller.sourceCode.contains('audio/freeze/lead.wav'),
          isTrue,
        );
        expect(find.text('FRZ'), findsOneWidget);

        h.controller.unfreezeTrack('lead');
        await tester.pumpAndSettle();
        expect(h.controller.isTrackFrozen('lead'), isFalse);
        expect(h.controller.sourceCode, equals(originalBeforeFreeze));

        // (e) Full-fidelity Duplicate Track preserves full FX chain
        h.controller.duplicateTrackFullFidelity('lead');
        await tester.pumpAndSettle();
        final dupLeadLine =
            h.controller.sourceCode
                .split('\n')
                .where((String l) => l.trimLeft().startsWith('lead_2'))
                .firstOrNull;
        expect(
          dupLeadLine,
          isNotNull,
          reason: 'Duplicate Track must create lead_2 declaration in .tona',
        );
        expect(
          dupLeadLine!.contains('PolySynth(waveform: #saw') &&
              (dupLeadLine.contains('1400hz') ||
                  dupLeadLine.contains('1.4khz')) &&
              dupLeadLine.contains('.eq(low: 2db)') &&
              dupLeadLine.contains('.reverb(mix: 0.25)'),
          isTrue,
          reason:
              'Duplicate Track must clone full generator + FX chain (got: $dupLeadLine)',
        );

        // (f) Mid-song meter change via timeline ruler right-click dialog
        final rulerZone = find.byKey(
          const Key('timeline_bar_ruler_meter_menu_zone'),
        );
        expect(rulerZone, findsOneWidget);
        final rulerRect = tester.getRect(rulerZone);
        await tester.tapAt(
          Offset(rulerRect.left + 120.0, rulerRect.center.dy),
          buttons: kSecondaryMouseButton,
        );
        await tester.pumpAndSettle();

        final addMeterMenu = find.byKey(
          const Key('ruler_add_meter_change_item'),
        );
        expect(addMeterMenu, findsOneWidget);
        await tester.tap(addMeterMenu);
        await tester.pumpAndSettle();

        final preset78 = find.byKey(const Key('meter_preset_7_8'));
        expect(preset78, findsOneWidget);
        await tester.tap(preset78);
        await tester.pumpAndSettle();

        expect(h.controller.songMeterChanges, isNotEmpty);
        final addedBar = h.controller.songMeterChanges.first.bar;
        final normalizedMeterSource = h.controller.sourceCode
            .split('\n')
            .map(
              (String l) => l
                  .trim()
                  .split(' ')
                  .where((String s) => s.isNotEmpty)
                  .join(' '),
            )
            .join('\n');
        expect(normalizedMeterSource.contains('meter $addedBar: 7/8'), isTrue);
        expect(
          find.byKey(Key('timeline_meter_marker_bar_$addedBar')),
          findsOneWidget,
        );

        // Right-click meter marker badge deletes it
        await tester.tap(
          find.byKey(Key('timeline_meter_marker_bar_$addedBar')),
          buttons: kSecondaryMouseButton,
        );
        await tester.pumpAndSettle();
        expect(h.controller.songMeterChanges, isEmpty);
      },
    );

    test(
      '5. Zero fake setLiveNodeParameter UI event markers across ALL tona/lib/ Dart files & runtime spy',
      () async {
        final libDir = Directory('lib');
        expect(
          libDir.existsSync(),
          isTrue,
          reason: 'Expected lib/ directory to exist',
        );
        final allDartFiles =
            libDir
                .listSync(recursive: true)
                .whereType<File>()
                .where((File f) => f.path.endsWith('.dart'))
                .toList()
              ..sort((File a, File b) => a.path.compareTo(b.path));
        expect(allDartFiles, isNotEmpty);

        const bannedFakeMarkers = <String>[
          'track_file_spawned',
          'retry_save',
          'sync_outbox',
          'section_reorder_to',
          'morph_bars',
          'launch_quantize_beats',
          'scene_follow_action_idx',
          'clip_stopped',
          'active_scene_index',
          'clip_slot_index',
          'automation_curve_shape',
          'tempo_node_bpm',
          'timeline_px_per_beat',
          'follow_playhead',
          'live_command_executed',
          'live_command_now_modifier',
          'clip_loop_enabled',
          'clip_warp_enabled',
          'copy_selection',
          'cut_selection',
          'paste_selection',
          'delete_selection',
          'consolidate_selection',
          'undo_triggered',
          'redo_triggered',
          'project_saved',
          'snapshot_created',
          'theme_mode_idx',
          'edit_tool_idx',
          'root_note_changed',
          'scale_changed',
          "'spawned'",
          'track_type_idx',
          'input_routing_idx',
          'role_lock_idx',
          'chat_messages_sent',
          'ws_session_connected',
          'share_link_copied',
          'agent_prompt_submitted',
          'ntp_median_offset_ms',
          'transport_sync_mode_idx',
          'sync_transport_state_idx',
          'local_audition_solo',
          'completion_applied_len',
          'script_formatted',
          'link_sync_enabled',
          'sync_participation_mode',
          'cue_solo_beat',
          'agent_audition_cue',
          'clip_copied',
          'clip_deleted',
          'clip_pasted_beat',
          'clip_split_beat',
          'clip_trim_start_beats',
          'clip_trim_end_beats',
          'clip_slip_offset_beats',
          'clip_duplicated',
          'clip_muted',
          'clip_gain_db',
          'clip_fade_in_beats',
          'clip_fade_out_beats',
          'comp_promoted_beat',
          'automation_envelope_points',
          'macro_rack_mode',
          'workbench_tab_idx',
          'selected_melodic_seq_idx',
          'selected_drum_pattern_idx',
          'scale_lock',
          'in_code_line_filter',
          'dual_stacked_detail',
          'code_drawer_visible',
          'active_track_file_idx',
          'device_reordered_to',
          'expression_lane_idx',
          'selected_sample_chop_idx',
          'step_velocity',
          'step_chance',
          'step_ratchet',
          'step_appended',
          'transpose_semitones',
          'audition_velocity',
          'euclid_hits',
          'euclid_steps',
          'euclid_rotate',
          'euclid_converted',
          'voice_added',
          'sample_chop_spawned',
          'sample_uploaded_bpm',
          'step_slice_index',
          'preset_pattern_idx',
          'sample_loaded',
          'sample_reversed',
          'notes_quantized',
          'slide_duration_steps',
          'chord_stamped',
          'audition_slice_index',
          'sliced_to_drum_count',
          'sidechain_enabled',
          'script_exported_chars',
          'mod_removed',
          'automation_point_deleted',
          'time_sig_num',
          'in_place_mixer',
          'horizontal_mixer_dock',
          'track_renamed',
          'track_index',
          'mod_assigned',
          'mod_depth_',
          'flac_exported_bits',
          'wav_exported_bits',
          'telemetryKey',
          'clip_triplet_grid',
          'clip_takes_visible',
          'clip_automation_visible',
          'clip_macro_rack_visible',
          'editor_word_wrap',
          'module_library_category_idx',
          'piano_roll_hzoom',
          'piano_roll_vzoom',
          'piano_roll_fold_active_notes',
          'live_keys_step_cursor',
          'live_keys_octave',
          'live_keys_record_armed',
          'live_keys_two_octave',
          'piano_roll_prop_lane',
          'transient_sensitivity',
          'reverse_audition',
          'sample_normalized',
          'waveform_zoom',
          'show_transients',
          'active_automation_lane',
          'note_inspector_step_idx',
          'right_dock_tab_idx',
          'inspector_context_idx',
          'source_bpm',
          'branch_fork_created',
          'track_deleted_with_snapshot',
          'velocity_spread',
          'note_lock_toggled',
          'swing_pct',
          'show_time_in_seconds',
          'mobile_pad_bank_idx',
          'mobile_pad_roll_rate_idx',
          'review_comment_pinned',
          'review_comment_replied',
          'review_comment_resolved',
          'marker_beat',
          'marker_deleted_beat',
        ];
        for (final file in allDartFiles) {
          final lines = file.readAsLinesSync();
          for (int i = 0; i < lines.length; i++) {
            final line = lines[i];
            if (!line.contains('setLiveNodeParameter(')) continue;
            final window = lines
                .sublist(i, (i + 5).clamp(0, lines.length))
                .join(' ');
            for (final marker in bannedFakeMarkers) {
              expect(
                window.contains(marker),
                isFalse,
                reason:
                    'Found banned fake setLiveNodeParameter marker $marker in ${file.path}:${i + 1}',
              );
            }
          }
        }

        // Runtime spy verification: trigger UI operations and assert zero fake markers hit DSP
        final h = await _createController();
        addTearDown(h.controller.dispose);
        h.audio.liveParams.clear();

        await h.controller.retrySave();
        await h.controller.syncOutbox();
        h.controller.toggleArrangementSessionMode();
        h.controller.cycleActiveTrackAutomationCurveShape();
        h.controller.selectEditTool('pencil');
        h.controller.toggleTripletGridMode();
        h.controller.toggleMagneticSnapMode();
        h.controller.setTheme(StudioThemeMode.abletonLight);
        h.controller.swapTrackInstrument('lead', 'Saw()');
        h.controller.upsertSongMeterChange(
          bar: 5,
          numerator: 3,
          denominator: 4,
        );
        h.controller.undoLastOperation();
        h.controller.redoLastOperation();

        const genuineDspParams = <String>{
          'gain',
          'gain_db',
          'pan',
          'muted',
          'cutoff',
          'res',
          'resonance',
          'sustain',
          'vibrato_depth',
          'vibrato_rate',
          'timbre',
          'pitch',
          'pitch_bend',
          'bypass',
          'bypassed',
          'bpm',
          'subsystem_enabled',
          'bloom',
          'strobe',
          'scene_index',
          'theme_index',
        };
        final fakeParamsEmitted =
            h.audio.liveParams
                .where((entry) => !genuineDspParams.contains(entry.$2))
                .toList();
        expect(
          fakeParamsEmitted,
          isEmpty,
          reason:
              'UI/editor/workspace actions must emit ZERO fake setNodeParameter calls (got $fakeParamsEmitted)',
        );
      },
    );
  });
}
