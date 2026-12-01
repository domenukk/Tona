import 'dart:async';
import 'dart:convert';
import 'dart:io';

import 'package:flutter/gestures.dart';
import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:tona/src/core/bridge/studio_bridge_web.dart';
import 'package:tona/src/core/bridge/tona_rust_bridge.dart';
import 'package:tona/src/core/models/studio_preferences_models.dart';
import 'package:tona/src/core/protocol/studio_protocol.g.dart';
import 'package:tona/src/core/store/studio_preferences_store.dart';
import 'package:tona/src/core/view_models/arranger_selection_view_model.dart';
import 'package:tona/src/core/view_models/collab_view_model.dart';
import 'package:tona/src/core/view_models/preferences_view_model.dart';
import 'package:tona/src/features/editor/tona_code_editor_panel.dart'
    show computeTonaTrackFileDiagnostics;
import 'package:tona/src/features/export/export_studio_modal.dart';
import 'package:tona/src/features/live_arranger/live_scene_clip_launcher_grid.dart';
import 'package:tona/src/features/preferences/preferences_modal.dart';
import 'package:tona/src/features/sequencer/drum_and_euclidean_matrix_panel.dart';
import 'package:tona/src/features/studio/automation_recording_engine.dart';
import 'package:tona/src/features/studio/center_primary_workspace.dart';
import 'package:tona/src/features/studio/docking_layout_engine.dart'
    show RightDockTab;
import 'package:tona/src/features/studio/live_studio_app_shell.dart'
    show TonaLiveStudioApp;
import 'package:tona/src/features/studio/live_studio_right_inspector.dart';
import 'package:tona/src/features/studio/timeline_comp_and_warp_extension.dart';
import 'package:tona/src/features/studio/track_header_column.dart';
import 'package:tona/src/features/visualizers_and_collab/visualizers_and_collab_panel.dart'
    show TonaVideoStageDeckPanel;

import '../../test_font_loader.dart';
import 'm40_8f_test_helpers.dart';

void main() {
  TestWidgetsFlutterBinding.ensureInitialized();
  setUpAll(() async => loadRealTestFonts());

  group('M40.8f — Step-4 Deep-Audit Closure (Flutter tona)', () {
    test(
      '1. [FE P0-1] Cross-track consolidateSelectedArrangementClips & ArrangerSelectionViewModel never emit trim+delete and snapshot post-consolidation code',
      () {
        final ctrl = openIsolatedM408fController(kM408fMultiTrackSong);
        final kickClips = ctrl.clipsForTrack('kick');
        final leadClips = ctrl.clipsForTrack('lead');
        expect(kickClips.length, greaterThanOrEqualTo(2));
        expect(leadClips.length, greaterThanOrEqualTo(2));

        final preCode = ctrl.sourceCode;
        ctrl.setSelectedArrangementClipIds(<String>[
          kickClips[0].clipId,
          kickClips[1].clipId,
          leadClips[0].clipId,
          leadClips[1].clipId,
        ]);
        ctrl.resetCounts();

        ctrl.consolidateSelectedArrangementClips();

        final consolidateEvents =
            ctrl.emittedEvents
                .where((e) => e['event_kind'] == 'consolidate_selection')
                .toList();
        expect(
          consolidateEvents.length,
          equals(2),
          reason: 'Must emit consolidate_selection once per selected track',
        );
        final destructiveBatchEvents =
            ctrl.emittedEvents
                .where((e) => e['event_kind'] == 'batch_clip_mutations')
                .toList();
        expect(
          destructiveBatchEvents,
          isEmpty,
          reason: 'Cross-track consolidate must NEVER emit trim+delete batches',
        );
        expect(ctrl.clipsForTrack('kick'), isNotEmpty);
        expect(ctrl.clipsForTrack('lead'), isNotEmpty);

        final consolidatedCode = ctrl.sourceCode;
        final consolidatedSnap = ctrl.collab.jjSnapshots.lastWhere(
          (s) => s.description == 'Consolidated Selection',
        );
        // Make a subsequent edit so _latestAppliedSourceCode advances, then peek snapshot code
        ctrl.setBpm(130.0);
        final snapSource = ctrl.collab.peekJjSnapshotCode(
          consolidatedSnap.changeId,
        );
        expect(snapSource, isNotNull);
        expect(
          snapSource,
          equals(consolidatedCode),
          reason:
              'createSnapshot("Consolidated Selection") must run AFTER consolidate_selection completes',
        );
        expect(snapSource, isNot(equals(preCode)));

        // Also verify ArrangerSelectionViewModel.consolidateSelected across 2 tracks
        final ctrl2 = openIsolatedM408fController(kM408fMultiTrackSong);
        final k2 = ctrl2.clipsForTrack('kick');
        final l2 = ctrl2.clipsForTrack('lead');
        ctrl2.setSelectedArrangementClipIds(<String>[
          k2[0].clipId,
          k2[1].clipId,
          l2[0].clipId,
          l2[1].clipId,
        ]);
        ctrl2.resetCounts();
        final preSnaps2 =
            ctrl2.collab.jjSnapshots
                .where((s) => s.description == 'Consolidated Selection')
                .length;
        expect(ctrl2.arrangerSelection.consolidateSelectedClips(), isTrue);

        expect(
          ctrl2.emittedEvents
              .where((e) => e['event_kind'] == 'consolidate_selection')
              .length,
          equals(2),
        );
        expect(
          ctrl2.emittedEvents.where(
            (e) => e['event_kind'] == 'batch_clip_mutations',
          ),
          isEmpty,
        );
        final postSnaps2 =
            ctrl2.collab.jjSnapshots
                .where((s) => s.description == 'Consolidated Selection')
                .toList();
        expect(
          postSnaps2.length - preSnaps2,
          equals(1),
          reason:
              '[B4] Consolidating across 2 tracks via ArrangerSelectionViewModel must emit exactly 1 Consolidated Selection snapshot',
        );
        final consolidatedCode2 = ctrl2.sourceCode;
        ctrl2.setBpm(132.0);
        expect(
          ctrl2.collab.peekJjSnapshotCode(postSnaps2.last.changeId),
          equals(consolidatedCode2),
        );
      },
    );

    test(
      '2. [FE P0-2] Authenticated Collab Sample CAS forwards serverAuthToken and surfaces collab_sample_cas_error banner',
      () async {
        final transport = InMemoryWorkerTransport(
          onCommand: (req) => <String, Object?>{'status': 'ok'},
        );
        final webBridge = StudioBridgeWeb(
          transport: transport,
          projectId: 'm408fcas01',
        );
        addTearDown(webBridge.dispose);

        final ctrl = TonaStudioController(
          bridge: TonaRustBridge.open(
            explicitLibraryPath: 'nonexistent_web_only_m40_8f.so',
            serverBaseUrl: 'https://studio.example.test',
          ),
          webBridge: webBridge,
          webAudioDriver: ProbeWebAudioDriver(),
        );
        addTearDown(ctrl.dispose);

        const secretToken = 'cas_secret_bearer_m40_8f';
        ctrl.collab.setSessionHash('roomcas408f');
        ctrl.updatePreferences(
          ctrl.preferences.copyWith(
            collab: ctrl.preferences.collab.copyWith(
              serverAuthToken: secretToken,
            ),
          ),
        );

        final wav = buildMinimalM408fWavBytes();
        await ctrl.publishCollabSampleAsset(
          logicalPath: 'audio/vox_chop.wav',
          wavBytes: wav,
          sha256Hex:
              '0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef',
        );
        await ctrl.fetchAndHydrateCollabSampleAsset(
          logicalPath: 'audio/remote_vox.wav',
          sha256Hex:
              'fedcba9876543210fedcba9876543210fedcba9876543210fedcba9876543210',
        );
        await ctrl.importSampleBytes('lead_vox.wav', wav, spawnIfNone: false);

        final uploadMsg = transport.outbound.firstWhere(
          (m) => m['type'] == 'upload_collab_sample_cas',
        );
        final hydrateMsg = transport.outbound.firstWhere(
          (m) => m['type'] == 'sync_collab_sample_cas',
        );
        final customWavCmd = transport.commands.firstWhere(
          (c) => c['cmd'] == 'load_custom_sample_wav',
        );
        expect(uploadMsg['authToken'], equals(secretToken));
        expect(hydrateMsg['authToken'], equals(secretToken));
        expect(customWavCmd['authToken'], equals(secretToken));

        transport.emitWorkerMessage(const <String, Object?>{
          'type': 'collab_sample_cas_error',
          'logicalPath': 'audio/vox_chop.wav',
          'error': 'HTTP 401 Unauthorized',
        });
        await Future<void>.delayed(Duration.zero);

        expect(ctrl.lastStatusBanner, isNotNull);
        expect(ctrl.lastStatusBanner, contains('vox_chop.wav'));
        expect(ctrl.lastStatusBanner, contains('401'));
      },
    );

    test(
      '3. [FE P0-3] Web preferences localStorage survives F5 reload while excluding serverAuthToken from project sync and syncing PreferencesSlice',
      () async {
        clearWebPreferencesLocalStorageStub();
        addTearDown(clearWebPreferencesLocalStorageStub);

        final storageA = DefaultPreferencesStorage(
          useWebLocalStorageOverride: true,
        );
        final storeA = StudioPreferencesStore(storage: storageA);
        await storeA.initialize();
        await storeA.updateDeviceConfig(
          storeA.deviceConfig.copyWith(
            serverAuthToken: 'device_only_secret_f5',
            sampleRate: 48000,
          ),
        );
        await storeA.updateUserPrefs(
          storeA.userPrefs.copyWith(
            themePreset: StudioThemePreset.abletonLight,
          ),
        );

        // Simulate F5 browser reload with brand-new instances reading localStorage
        final storageB = DefaultPreferencesStorage(
          useWebLocalStorageOverride: true,
        );
        final storeB = StudioPreferencesStore(storage: storageB);
        await storeB.initialize();

        expect(
          storeB.deviceConfig.serverAuthToken,
          equals('device_only_secret_f5'),
        );
        expect(storeB.deviceConfig.sampleRate, equals(48000));
        expect(
          storeB.userPrefs.themePreset,
          equals(StudioThemePreset.abletonLight),
        );

        final syncPayload = storeB.createProjectSyncPayload();
        expect(syncPayload.containsKey('server_auth_token'), isFalse);
        expect(
          syncPayload.toString(),
          isNot(contains('device_only_secret_f5')),
        );

        final serializedPrefs = storeB.toStudioPreferences().toJson();
        final collabJson =
            serializedPrefs['collab'] as Map<String, Object?>? ??
            const <String, Object?>{};
        expect(collabJson.containsKey('server_auth_token'), isFalse);

        // Verify PreferencesViewModel listens to store.preferencesSliceNotifier
        final studioStore = StudioStore();
        final prefsVm = PreferencesViewModel(
          store: studioStore,
          preferencesStore: storeB,
          dispatchIntent: (_, {clientSeq = const ClientSeq(0)}) => true,
          dispatchStudioEvent: (_) {},
          dispatchCommand: (_) {},
        );
        studioStore.preferencesSliceNotifier.value = const PreferencesSlice(
          sliceVersion: SliceVersion(2),
          theme: 'cyberpunkSynthwave',
          preferencesJson:
              '{"warp":{"launch_quantization":"2 Bars"},"collab":{"server_auth_token":"attacker_override"}}',
        );
        expect(prefsVm.preferences.warp.launchQuantization, equals('2 Bars'));
        expect(
          prefsVm.preferences.collab.serverAuthToken,
          equals('device_only_secret_f5'),
          reason: 'Remote preferences slice must never wipe device-local token',
        );
        prefsVm.dispose();
      },
    );

    testWidgets(
      '4. [FE P1-1 & P1-3] Right-clicking multi-selected clip preserves selection; Mute, Duplicate, and Ctrl+E split batch cleanly without sticky razor',
      (WidgetTester tester) async {
        setM408fViewport(tester, const Size(1440.0, 900.0));
        final ctrl = openIsolatedM408fController(kM408fMultiTrackSong);
        final kickClip = ctrl.clipsForTrack('kick').first;
        final leadClip = ctrl.clipsForTrack('lead').first;
        ctrl.setSelectedArrangementClipIds(<String>[
          kickClip.clipId,
          leadClip.clipId,
        ]);

        await tester.pumpWidget(TonaLiveStudioApp(controller: ctrl));
        await tester.pump();
        await tester.pump(const Duration(milliseconds: 50));

        final kickFinder = find.byKey(
          Key('arrangement_clip_${kickClip.clipId}'),
        );
        expect(kickFinder, findsOneWidget);

        // Secondary-click one of the 2 selected clips -> must preserve both!
        final gesture = await tester.createGesture(
          kind: PointerDeviceKind.mouse,
          buttons: kSecondaryMouseButton,
        );
        await gesture.down(tester.getCenter(kickFinder));
        await tester.pump();
        await gesture.up();
        await tester.pumpAndSettle();

        expect(
          ctrl.selectedClipIds,
          containsAll(<String>[kickClip.clipId, leadClip.clipId]),
          reason:
              'Right-clicking an already-selected clip must keep multi-selection',
        );

        // Dismiss popup menu
        await tester.sendKeyEvent(LogicalKeyboardKey.escape);
        await tester.pumpAndSettle();

        // Batch Mute Selection -> 1 batch_clip_mutations with kind: 'mute'
        ctrl.resetCounts();
        ctrl.toggleMuteMultiSelectedClips();
        final muteBatches =
            ctrl.emittedEvents
                .where((e) => e['event_kind'] == 'batch_clip_mutations')
                .toList();
        expect(muteBatches.length, equals(1));
        final muteOps = muteBatches.first['mutations'] as List<Object?>;
        expect(muteOps.length, equals(2));

        // Split at playhead (Ctrl+E handler) -> splits intersecting selected clips without sticky 'razor'
        ctrl.selectEditTool('pointer');
        ctrl.seekToBeat(2.0);
        ctrl.setSelectedArrangementClipIds(<String>[
          kickClip.clipId,
          leadClip.clipId,
        ]);
        ctrl.resetCounts();
        ctrl.splitSelectedClipsAtPlayhead(playheadBeatOverride: 2.0);
        expect(
          ctrl.emittedEvents.any(
            (e) => e['event_kind'] == 'batch_clip_mutations',
          ),
          isTrue,
        );
        expect(
          ctrl.activeEditTool,
          equals('pointer'),
          reason:
              'Split at playhead must never sticky-switch activeEditTool to razor',
        );

        // Multi-clip duplicate (Ctrl+D / context menu route)
        final freshKick = ctrl.clipsForTrack('kick').first;
        final freshLead = ctrl.clipsForTrack('lead').first;
        final preCount = ctrl.arrangementClips.length;
        ctrl.setSelectedArrangementClipIds(<String>[
          freshKick.clipId,
          freshLead.clipId,
        ]);
        ctrl.duplicateMultiSelectedClips();
        expect(
          ctrl.arrangementClips.length,
          greaterThanOrEqualTo(preCount + 2),
        );
      },
    );

    test(
      '5. [FE P1-2 & P1-6] Project transition stops active recordings, clears selection/CAS/warp state, and undo clears stale warp markers',
      () async {
        const audioSong = '''bpm: 120
vox = Audio()
song {
  vox 1 "audio/vox_loop.wav" dur: 2bars
}
''';
        final audioProbe = ProbeWebAudioDriver();
        final ctrl = openIsolatedM408fController(
          audioSong,
          audioDriver: audioProbe,
        );
        final voxClip = ctrl.clipsForTrack('vox').first;

        final baseMarkers = ctrl.warpMarkersForClip(
          voxClip.clipId,
          clip: voxClip,
        );
        final added = ctrl.addClipWarpMarker(clip: voxClip, beatOffset: 1.75);
        expect(
          ctrl.warpMarkersForClip(voxClip.clipId, clip: voxClip).length,
          equals(baseMarkers.length + 1),
        );

        // Undo must clear the added warp marker instead of leaving stale keys cached
        ctrl.undoLastOperation();
        final afterUndo = ctrl.warpMarkersForClip(
          voxClip.clipId,
          clip: voxClip,
        );
        expect(
          afterUndo.any(
            (m) => (m.timelineBeat - added.timelineBeat).abs() < 1e-3,
          ),
          isFalse,
          reason:
              'Undoing warp marker insertion must clear stale _warpState markers',
        );

        // Re-add warp marker, start recordings, and transition to a new project
        ctrl.addClipWarpMarker(clip: voxClip, beatOffset: 2.25);
        ctrl.startTakeRecordingOnce(trackId: 'vox');
        expect(ctrl.isTakeRecordingActive, isTrue);
        ctrl.setSessionRecordArmed(true);
        expect(ctrl.sessionRecordArmed, isTrue);
        ctrl.setAutomationRecordMode(StudioAutomationRecordMode.touch);
        ctrl.setSelectedArrangementClipIds(<String>[voxClip.clipId]);
        ctrl.registerCollabSampleCasRef('audio/vox_loop.wav', 'a' * 64);

        await ctrl.createNewProject(title: 'Fresh M40.8f Project');

        expect(ctrl.isTakeRecordingActive, isFalse);
        expect(ctrl.sessionRecordArmed, isFalse);
        expect(ctrl.selectedClipIds, isEmpty);
        expect(ctrl.collabSampleCasRefs, isEmpty);
        expect(ctrl.warpMarkersForClip(voxClip.clipId), isEmpty);
      },
    );

    testWidgets(
      '6. [FE P1-4] AutomationRecordingEngine handles loop wraparound, preserves curve tags, snaps Mixer Touch back to baseline, and wires Live macro knobs',
      (WidgetTester tester) async {
        final engine = AutomationRecordingEngine();
        engine
            .seedUnderlyingCurve('lead.cutoff', const <AutomationLaneKeyframe>[
              (beat: 0.0, value: 300.0, curve: '#step'),
              (beat: 4.0, value: 900.0, curve: '#exp'),
              (beat: 12.0, value: 2200.0, curve: '#log'),
            ]);

        engine.recordSample(
          target: 'lead.cutoff',
          modeKey: 'latch',
          beat: 5.0,
          domainValue: 1500.0,
        );
        engine.advancePlayhead(modeKey: 'latch', currentBeat: 7.8);
        // Simulate loop wraparound from 7.8 -> 0.2 (< lastPlayheadBeat - 0.25)
        engine.advancePlayhead(modeKey: 'latch', currentBeat: 0.2);

        final wrapBatches = engine.drainPendingWrapBatches();
        expect(
          wrapBatches,
          hasLength(1),
          reason: 'Loop wraparound must flush pre-wrap pass [5.0..7.8] cleanly',
        );
        final preWrapKfs = wrapBatches.first.resolvedKeyframes;
        final preservedStep = preWrapKfs.firstWhere(
          (AutomationLaneKeyframe k) => (k.beat - 0.0).abs() < 1e-4,
        );
        final preservedLog = preWrapKfs.firstWhere(
          (AutomationLaneKeyframe k) => (k.beat - 12.0).abs() < 1e-4,
        );
        expect(preservedStep.curve, equals('#step'));
        expect(preservedLog.curve, equals('#log'));
        expect(
          engine.livePoints['lead.cutoff']?.first.dx,
          closeTo(0.2, 1e-4),
          reason: 'Post-wrap pass must restart cleanly at wrapped beat 0.2',
        );

        // Verify Touch fallbackBaselineValue snap-back on controller
        final ctrl = openIsolatedM408fController(kM408fMultiTrackSong);
        ctrl.play();
        ctrl.setAutomationRecordMode(StudioAutomationRecordMode.touch);
        ctrl.recordLiveAutomationSample(
          'lead.gain_db',
          -2.0,
          beatOverride: 1.0,
        );
        ctrl.recordLiveAutomationSample(
          'lead.gain_db',
          -1.0,
          beatOverride: 2.0,
        );
        final released = ctrl.releaseLiveAutomationTouch(
          'lead.gain_db',
          releaseBeat: 2.0,
          fallbackBaselineValue: -9.5,
        );
        expect(released, isTrue);
        final leadAfterTouch = ctrl.arrangementTrackStrips.firstWhere(
          (s) => s.trackId == 'lead',
        );
        expect(leadAfterTouch.volumeDb, closeTo(-9.5, 0.25));

        // Mount Live View and verify macro knob records live Touch automation
        setM408fViewport(tester, const Size(1440.0, 900.0));
        ctrl.setViewMode(StudioViewMode.live);
        await tester.pumpWidget(
          wrapThemedM408f(ctrl, CenterPrimaryWorkspace(controller: ctrl)),
        );
        await tester.pump();

        ctrl.seekToBeat(1.5);
        ctrl.resetCounts();
        final macroKnob1 = find.byKey(const Key('live_macro_knob_1'));
        expect(macroKnob1, findsOneWidget);
        await tester.timedDrag(
          macroKnob1,
          const Offset(0.0, -30.0),
          const Duration(milliseconds: 80),
        );
        await tester.pump();
        expect(
          ctrl.emittedEvents.any(
            (e) => e['event_kind'] == 'commit_touch_automation_envelope',
          ),
          isTrue,
        );
      },
    );

    testWidgets(
      '7. [FE P1-5 & P1-9] Honest WebM video labels on Web and !kIsWeb gating on desktop VST3 controls',
      (WidgetTester tester) async {
        setM408fViewport(tester, const Size(1440.0, 900.0));
        final ctrl = openIsolatedM408fController(kM408fMultiTrackSong);

        await tester.pumpWidget(
          wrapThemedM408f(
            ctrl,
            ExportStudioModal(controller: ctrl, isWebOverride: true),
          ),
        );
        await tester.pump();
        expect(find.textContaining('Video (WebM)'), findsWidgets);
        expect(find.text('Video (MP4)'), findsNothing);

        await tester.pumpWidget(
          wrapThemedM408f(
            ctrl,
            PreferencesModal(
              key: const ValueKey<String>('pref_video'),
              initialPreferences: ctrl.preferences,
              onSavePreferences: (_) {},
              controller: ctrl,
              initialTabName: 'video',
              isWebOverride: true,
            ),
          ),
        );
        await tester.pump();
        expect(find.text('Export Video (WebM)'), findsOneWidget);

        await tester.pumpWidget(
          wrapThemedM408f(
            ctrl,
            PreferencesModal(
              key: const ValueKey<String>('pref_plugins'),
              initialPreferences: ctrl.preferences,
              onSavePreferences: (_) {},
              controller: ctrl,
              initialTabName: 'plugins',
              isWebOverride: true,
            ),
          ),
        );
        await tester.pump();
        expect(find.text('VST3 / CLAP Scan Paths'), findsNothing);
        expect(
          find.byKey(const Key('pref_web_wasm_plugin_section')),
          findsOneWidget,
        );
      },
    );

    testWidgets(
      '8. [FE P1-7] Drag controls emit 0 backend commits mid-drag and exactly 1 commit on pointer release',
      (WidgetTester tester) async {
        setM408fViewport(tester, const Size(1440.0, 900.0));
        final ctrl = openIsolatedM408fController(kM408fMultiTrackSong);
        final leadClip = ctrl.clipsForTrack('lead').first;
        ctrl.selectInstrument('lead');
        ctrl.selectArrangementClip(leadClip.clipId, trackId: 'lead');

        // A. Inspector clip transpose slider
        await tester.pumpWidget(
          wrapThemedM408f(
            ctrl,
            SizedBox(
              width: 320.0,
              height: 1200.0,
              child: LiveStudioRightInspector(
                controller: ctrl,
                width: 320.0,
                initialTab: RightDockTab.inspector,
                initialInspectorContext: 'clip',
              ),
            ),
          ),
        );
        await tester.pump();
        final transposeSlider = find.byKey(
          const Key('inspector_clip_transpose_slider'),
        );
        await tester.ensureVisible(transposeSlider);
        await tester.pump();
        expect(transposeSlider, findsOneWidget);
        final preTransposeCode = ctrl.sourceCode;
        ctrl.resetCounts();
        final g1 = await tester.startGesture(tester.getCenter(transposeSlider));
        await tester.pump();
        await g1.moveBy(const Offset(40.0, 0.0));
        await tester.pump();
        await g1.moveBy(const Offset(25.0, 0.0));
        await tester.pump();
        expect(
          ctrl.sourceCode,
          equals(preTransposeCode),
          reason: 'Transpose slider must NOT mutate .tona source during drag',
        );
        await g1.up();
        await tester.pump();
        expect(
          ctrl.sourceCode,
          isNot(equals(preTransposeCode)),
          reason:
              'Transpose slider must commit .tona transpose once on release',
        );

        // B. Drum matrix swing slider
        ctrl.selectInstrument('kick');
        await tester.pumpWidget(
          wrapThemedM408f(
            ctrl,
            SizedBox(
              width: 900.0,
              height: 420.0,
              child: DrumAndEuclideanMatrixPanel(controller: ctrl),
            ),
          ),
        );
        await tester.pump();
        final drumSwing = find.byKey(const Key('drum_matrix_swing_slider'));
        expect(drumSwing, findsOneWidget);
        ctrl.resetCounts();
        final g2 = await tester.startGesture(tester.getCenter(drumSwing));
        await tester.pump();
        await g2.moveBy(const Offset(35.0, 0.0));
        await tester.pump();
        expect(ctrl.totalBackendMutations, equals(0));
        await g2.up();
        await tester.pump();
        expect(ctrl.totalBackendMutations, equals(1));

        // C. Live macro knob 6 (Master Vol) & knob 8 (Pan) — revealed via live_toggle_console_btn when collapsed
        ctrl.setViewMode(StudioViewMode.live);
        await tester.pumpWidget(
          wrapThemedM408f(ctrl, CenterPrimaryWorkspace(controller: ctrl)),
        );
        await tester.pump();
        if (find.byKey(const Key('live_macro_knob_6')).evaluate().isEmpty) {
          final toggleConsoleBtn = find.byKey(
            const Key('live_toggle_console_btn'),
          );
          expect(toggleConsoleBtn, findsOneWidget);
          await tester.tap(toggleConsoleBtn);
          await tester.pump();
        }
        for (final keyName in const <String>[
          'live_macro_knob_6',
          'live_macro_knob_8',
        ]) {
          final knob = find.byKey(Key(keyName));
          expect(knob, findsOneWidget);
          await tester.ensureVisible(knob);
          await tester.pump();
          ctrl.resetCounts();
          final gk = await tester.startGesture(tester.getCenter(knob));
          await tester.pump();
          await gk.moveBy(const Offset(0.0, -24.0));
          await tester.pump();
          await gk.moveBy(const Offset(0.0, -16.0));
          await tester.pump();
          expect(
            ctrl.totalBackendMutations,
            equals(0),
            reason: '$keyName must preview live without .tona commit mid-drag',
          );
          await gk.up();
          await tester.pump();
          expect(ctrl.totalBackendMutations, equals(1));
        }

        // D. Track header volume bar (no double commit on tapDown + dragEnd)
        ctrl.setViewMode(StudioViewMode.arrange);
        await tester.pumpWidget(
          wrapThemedM408f(
            ctrl,
            SizedBox(
              width: 240.0,
              height: 400.0,
              child: TrackHeaderColumn(
                tracks: ctrl.arrangementTrackStrips,
                selectedIndex: 0,
                expandedTrackId: null,
                onToggleMute: ctrl.toggleTrackMute,
                onToggleSolo: ctrl.toggleTrackSolo,
                onToggleAutomation: ctrl.toggleTrackAutomationSubLane,
                controller: ctrl,
              ),
            ),
          ),
        );
        await tester.pump();
        final volBar = find.byKey(const Key('track_header_volume_bar_kick'));
        expect(volBar, findsOneWidget);
        ctrl.resetCounts();
        final gv = await tester.startGesture(tester.getCenter(volBar));
        await tester.pump();
        await gv.moveBy(const Offset(24.0, 0.0));
        await tester.pump();
        expect(ctrl.totalBackendMutations, equals(0));
        await gv.up();
        await tester.pump();
        expect(ctrl.totalBackendMutations, equals(1));

        // E. Mobile AppBar BPM badge drag + mobile >= 40px hit target
        setM408fViewport(tester, const Size(412.0, 915.0));
        await tester.pumpWidget(TonaLiveStudioApp(controller: ctrl));
        await tester.pump();
        await tester.pump(const Duration(milliseconds: 50));
        final bpmBadge = find.byKey(const Key('mobile_app_bar_bpm_badge'));
        expect(bpmBadge, findsOneWidget);
        expect(tester.getSize(bpmBadge).height, greaterThanOrEqualTo(40.0));
        final preBpm = ctrl.transport.bpm;
        final preBpmCode = ctrl.sourceCode;
        final gb = await tester.startGesture(tester.getCenter(bpmBadge));
        await tester.pump();
        await gb.moveBy(const Offset(0.0, -24.0));
        await tester.pump();
        await gb.moveBy(const Offset(0.0, -20.0));
        await tester.pump();
        expect(ctrl.transport.bpm, isNot(equals(preBpm)));
        expect(
          ctrl.sourceCode,
          equals(preBpmCode),
          reason:
              'mobile_app_bar_bpm_badge must update live BPM without .tona rewrite mid-drag',
        );
        await gb.up();
        await tester.pump();
        expect(
          ctrl.sourceCode,
          isNot(equals(preBpmCode)),
          reason:
              'mobile_app_bar_bpm_badge must commit .tona bpm once on drag end',
        );
      },
    );

    testWidgets(
      '9. [FE P1-8] Collapsed folder bus resolves canonical track indices in TrackHeaderColumn and syncs inline automation +44px drawer heights',
      (WidgetTester tester) async {
        setM408fViewport(tester, const Size(1440.0, 900.0));
        final ctrl = openIsolatedM408fController(kM408fMultiTrackSong);

        // Group 'kick' under a folder bus and collapse the folder so 'kick' is hidden
        ctrl.groupTrackIntoFolderBus('kick', busName: 'drums_bus');
        if (!ctrl.isFolderBusCollapsed('drums_bus')) {
          ctrl.toggleFolderBusCollapsed('drums_bus');
        }
        expect(ctrl.isFolderBusCollapsed('drums_bus'), isTrue);

        // Expand inline automation (+44px) on visible 'lead' track
        ctrl.toggleTrackAutomationSubLane('lead');
        expect(ctrl.isTrackAutomationSubLaneExpanded('lead'), isTrue);
        expect(
          computeExpandedTrackExtraDrawerHeight(ctrl, 'lead'),
          equals(44.0),
        );

        await tester.pumpWidget(TonaLiveStudioApp(controller: ctrl));
        await tester.pump();
        await tester.pump(const Duration(milliseconds: 50));

        // Tapping mute on 'pad' (whose visible row index differs from canonical index!) must mute 'pad', NOT 'lead'!
        final padMuteBtn = find.byKey(const Key('track_mute_btn_pad'));
        expect(padMuteBtn, findsOneWidget);
        await tester.tap(padMuteBtn);
        await tester.pump();

        final stripsAfter = ctrl.arrangementTrackStrips;
        final padStrip = stripsAfter.firstWhere((s) => s.trackId == 'pad');
        final leadStrip = stripsAfter.firstWhere((s) => s.trackId == 'lead');
        expect(padStrip.isMuted, isTrue);
        expect(leadStrip.isMuted, isFalse);
      },
    );

    testWidgets(
      '10. [FE P1-9..P2-5] TactileLogFader touch gate, Bus/Return AddTrack, clip intents, WS role/reconnect, Scene i double-tap, groove labels & track diagnostics',
      (WidgetTester tester) async {
        setM408fViewport(tester, const Size(1440.0, 900.0));
        final ctrl = openIsolatedM408fController(kM408fMultiTrackSong);

        // A. TactileLogFader(enableTouchGestures: false) ignores touch drags but accepts mouse drags
        double faderDb = 0.0;
        await tester.pumpWidget(
          wrapThemedM408f(
            ctrl,
            Center(
              child: TactileLogFader(
                key: const Key('test_fader_touch_disabled'),
                label: 'Lead',
                volumeDb: faderDb,
                enableTouchGestures: false,
                onChanged: (v) => faderDb = v,
              ),
            ),
          ),
        );
        await tester.pump();
        final faderFinder = find.byKey(const Key('test_fader_touch_disabled'));
        final touchG = await tester.createGesture(
          kind: PointerDeviceKind.touch,
        );
        await touchG.down(tester.getCenter(faderFinder));
        await tester.pump();
        await touchG.moveBy(const Offset(0.0, -40.0));
        await tester.pump();
        await touchG.up();
        await tester.pump();
        expect(
          faderDb,
          equals(0.0),
          reason:
              'Touch drag must be ignored when enableTouchGestures is false',
        );

        final mouseG = await tester.createGesture(
          kind: PointerDeviceKind.mouse,
        );
        await mouseG.down(tester.getCenter(faderFinder));
        await tester.pump();
        await mouseG.moveBy(const Offset(0.0, 35.0));
        await tester.pump();
        await mouseG.up();
        await tester.pump();
        expect(faderDb, isNot(equals(0.0)));

        // B. AddTrackButton routes 'Bus / Group' and 'Return'
        await tester.pumpWidget(
          wrapThemedM408f(ctrl, AddTrackButton(controller: ctrl)),
        );
        await tester.pump();
        await tester.tap(find.byKey(const Key('btn_add_track')));
        await tester.pumpAndSettle();
        await tester.tap(find.text('Bus / Group').last);
        await tester.pumpAndSettle();
        expect(ctrl.sourceCode, contains('Bus('));

        await tester.tap(find.byKey(const Key('btn_add_track')));
        await tester.pumpAndSettle();
        await tester.tap(find.text('Return').last);
        await tester.pumpAndSettle();
        expect(ctrl.sourceCode, contains('Reverb('));

        // C. StudioIntentSetClipColor & StudioIntentRenameClip wired end-to-end
        final leadClip = ctrl.clipsForTrack('lead').first;
        final leadTrackId = ctrl.resolveTrackIdForDevice('lead');
        final leadClipId = ClipId(
          deterministicStudioClipId('lead', leadClip.clipId),
        );
        ctrl.postIntent(
          StudioIntentSetClipColor(
            trackId: leadTrackId,
            clipId: leadClipId,
            colorHex: '#F43F5E',
          ),
        );
        expect(
          ctrl.clipsForTrack('lead').first.colorHex?.toUpperCase(),
          equals('#F43F5E'),
        );

        ctrl.postIntent(
          StudioIntentRenameClip(
            trackId: leadTrackId,
            clipId: leadClipId,
            name: 'Hook_Lead',
          ),
        );
        expect(
          ctrl.clipsForTrack('lead').any((c) => c.label.contains('Hook_Lead')),
          isTrue,
        );

        // D. LiveSceneClipLauncherGrid double-tap on Scene 1 (#drop) launches Scene 1 (never Scene 0!)
        ctrl.seekToBeat(0.0);
        await tester.pumpWidget(
          wrapThemedM408f(
            ctrl,
            SizedBox(
              width: 1100.0,
              height: 500.0,
              child: LiveSceneClipLauncherGrid(controller: ctrl),
            ),
          ),
        );
        await tester.pump();
        final scene1Btn = find.byKey(const Key('live_scene_launch_btn_1'));
        expect(scene1Btn, findsOneWidget);
        await tester.tap(scene1Btn);
        await tester.pump(const Duration(milliseconds: 40));
        await tester.tap(scene1Btn);
        await tester.pump(const Duration(milliseconds: 50));
        expect(
          ctrl.currentBeat,
          greaterThanOrEqualTo(16.0),
          reason:
              'Double-tapping Scene 2 (#drop at beat 16) must immediately jump to beat >= 16, never Scene 0 (beat 0)',
        );

        // E. Groove label formatting, Agent 'Refresh Models', & per-file tracks/*.tona diagnostics
        expect(formatGrooveTemplateLabel('#mpc_62'), equals('Swing 62%'));
        expect(formatGrooveTemplateLabel('#straight'), equals('Straight'));
        expect(formatGrooveTemplateLabel('#arp16'), equals('Arp 1/16'));

        final diags = computeTonaTrackFileDiagnostics(
          'lead = PolySynth(cutoff: "unterminated\nlead = [C4\n',
        );
        expect(diags.length, greaterThanOrEqualTo(2));
        expect(
          diags.any((d) => d.message.contains('Unterminated string')),
          isTrue,
        );

        await tester.pumpWidget(
          wrapThemedM408f(
            ctrl,
            PreferencesModal(
              key: const ValueKey<String>('pref_agent'),
              initialPreferences: ctrl.preferences,
              onSavePreferences: (_) {},
              controller: ctrl,
              initialTabName: 'agent',
            ),
          ),
        );
        await tester.pump();
        expect(find.text('Refresh Models'), findsOneWidget);
      },
    );

    test(
      '11. [FE P1-10] CollabViewModel sends snake_case wire role on join and schedules exponential-backoff reconnect on socket drop',
      () async {
        final serverSockets = <WebSocket>[];
        final receivedFrames = <Map<String, Object?>>[];
        final firstJoin = Completer<void>();
        final reconnectedJoin = Completer<void>();

        final server = await HttpServer.bind(InternetAddress.loopbackIPv4, 0);
        addTearDown(() => server.close(force: true));
        server.listen((HttpRequest req) async {
          if (!WebSocketTransformer.isUpgradeRequest(req)) {
            req.response.statusCode = HttpStatus.badRequest;
            await req.response.close();
            return;
          }
          final ws = await WebSocketTransformer.upgrade(req);
          serverSockets.add(ws);
          ws.listen((Object? raw) {
            if (raw is String) {
              final decoded = jsonDecode(raw);
              if (decoded is Map<String, Object?>) {
                receivedFrames.add(decoded);
                if (decoded['type'] == 'join') {
                  if (!firstJoin.isCompleted) {
                    firstJoin.complete();
                  } else if (!reconnectedJoin.isCompleted) {
                    reconnectedJoin.complete();
                  }
                }
              }
            }
          });
        });

        final collabVm = CollabViewModel(
          store: StudioStore(),
          dispatchIntent: (_, {clientSeq = const ClientSeq(0)}) => true,
          dispatchStudioEvent: (_) {},
          dispatchCommand: (_) {},
          initialSessionHash: 'room408f',
        );
        addTearDown(collabVm.dispose);

        collabVm.setActiveSessionRole(SessionRole.commentOnly);
        final wsBase = 'ws://127.0.0.1:${server.port}';
        collabVm.connectWebSocketSession('room408f', customWsBaseUrl: wsBase);

        await firstJoin.future.timeout(const Duration(seconds: 3));
        expect(receivedFrames.first['role'], equals('comment_only'));

        // Drop server socket unexpectedly -> client onDone marks disconnected and reconnects (~250ms)
        await serverSockets.first.close();
        await reconnectedJoin.future.timeout(const Duration(seconds: 3));
        expect(serverSockets.length, greaterThanOrEqualTo(2));
        collabVm.disconnectWebSocketSession();
        expect(collabVm.isWsConnected, isFalse);
      },
    );

    testWidgets(
      '12. [B2 & B3] Master Limiter, Track Volume, and Video Bloom sliders emit 0 mid-drag .tona commits + 1 release commit; Web lowered intents emit 0 duplicate client_envelope messages',
      (WidgetTester tester) async {
        setM408fViewport(tester, const Size(1440.0, 900.0));
        final ctrl = openIsolatedM408fController(kM408fMultiTrackSong);

        // A. [B2] inspector_project_master_limiter: 0 mid-drag .tona commits, 1 release commit
        await pumpInspectorContextM408f(tester, ctrl, 'project');
        final limiterSlider = find.byKey(
          const Key('inspector_project_master_limiter'),
        );
        final preLimiterCode = ctrl.sourceCode;
        await assertZeroMidDragSingleReleaseCommit(
          tester,
          ctrl: ctrl,
          target: limiterSlider,
          step1: const Offset(-36.0, 0.0),
          step2: const Offset(-24.0, 0.0),
        );
        expect(ctrl.sourceCode, isNot(equals(preLimiterCode)));

        // B. [B2] inspector_track_volume_slider: 0 mid-drag .tona commits, 1 set_track_mix on release
        ctrl.selectInstrument('lead');
        await pumpInspectorContextM408f(tester, ctrl, 'track');
        await assertZeroMidDragSingleReleaseCommit(
          tester,
          ctrl: ctrl,
          target: find.byKey(const Key('inspector_track_volume_slider')),
          step1: const Offset(-30.0, 0.0),
          step2: const Offset(-20.0, 0.0),
          expectedReleaseIntentsAndEvents: 2,
        );
        expect(
          ctrl.emittedEvents
              .where((e) => e['event_kind'] == 'set_track_mix')
              .length,
          equals(1),
        );
        expect(
          ctrl.emittedIntents.whereType<StudioIntentSetTrackVolumeDb>().length,
          equals(1),
        );

        // C. [B2] video_macro_slider_bloom: 0 mid-drag .tona commits, 1 update_video_out_stage on release
        ctrl.setVisualizerDeckExpanded(true);
        await tester.pumpWidget(
          wrapThemedM408f(
            ctrl,
            SizedBox(
              width: 900.0,
              height: 480.0,
              child: TonaVideoStageDeckPanel(controller: ctrl),
            ),
          ),
        );
        await tester.pump();
        await assertZeroMidDragSingleReleaseCommit(
          tester,
          ctrl: ctrl,
          target: find.byKey(const Key('video_macro_slider_bloom')),
          step1: const Offset(20.0, 0.0),
          step2: const Offset(14.0, 0.0),
        );

        // D. [B3] Web lowered intents emit 0 duplicate client_envelope messages
        final (
          :controller,
          :transport,
          webBridge: _,
        ) = openWebOnlyM408fController(kM408fMultiTrackSong);
        await tester.pump(const Duration(milliseconds: 20));
        final webLeadClip = controller.clipsForTrack('lead').first;
        final webLeadTid = controller.resolveTrackIdForDevice('lead');
        final webLeadCid = ClipId(
          deterministicStudioClipId('lead', webLeadClip.clipId),
        );
        transport.outbound.clear();
        transport.commands.clear();

        controller.postIntent(
          StudioIntentSetClipColor(
            trackId: webLeadTid,
            clipId: webLeadCid,
            colorHex: '#22D3EE',
          ),
        );
        controller.postIntent(
          StudioIntentRenameClip(
            trackId: webLeadTid,
            clipId: webLeadCid,
            name: 'Web_Hook',
          ),
        );
        expect(
          transport.outbound.where((m) => m['type'] == 'client_envelope'),
          isEmpty,
          reason:
              '[B3] Lowered clip intents on Web must NOT double-dispatch client_envelope',
        );
        expect(
          transport.commands
              .where((c) => c['cmd'] == 'dispatch_studio_event')
              .length,
          equals(2),
        );
      },
    );
  });
}
