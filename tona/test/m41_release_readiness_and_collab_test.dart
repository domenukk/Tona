import 'dart:typed_data';

import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:tona/main.dart';
import 'package:tona/src/core/bridge/native_push_port_executor.dart'
    show studioNativeSearchPaths;
import 'package:tona/src/core/widgets/tactile_rotary_knob.dart';
import 'package:tona/src/features/editor/tona_code_editor_ot_composition.dart';
import 'package:tona/src/features/midi/midi.dart';

TonaRustBridge _stubBridge() =>
    TonaRustBridge.open(explicitLibraryPath: '/nonexistent/stub_tonalang.so');

Uint8List _tinyWavBytes(int markerByte) {
  final bytes = Uint8List(48);
  bytes.setRange(0, 4, 'RIFF'.codeUnits);
  bytes.setRange(8, 12, 'WAVE'.codeUnits);
  bytes.setRange(12, 16, 'fmt '.codeUnits);
  bytes[16] = 16;
  bytes[20] = 1;
  bytes[22] = 1;
  bytes[24] = 0x44;
  bytes[25] = 0xAC;
  bytes[34] = 16;
  bytes.setRange(36, 40, 'data'.codeUnits);
  bytes[40] = 4;
  bytes[44] = markerByte;
  bytes[45] = 0x10;
  return bytes;
}

void main() {
  group('M41 Release Readiness, Collab, Hardware & A11y', () {
    test(
      'P0-2: Sample CAS manifest hydration & stale-sha re-fetch on overwrite',
      () async {
        final ctrl = TonaStudioController(
          bridge: _stubBridge(),
          localPeerId: 'peer_b',
          localDisplayName: 'Bob',
        );
        addTearDown(ctrl.dispose);

        const shaV1 =
            '1111111111111111111111111111111111111111111111111111111111111111';
        const shaV2 =
            '2222222222222222222222222222222222222222222222222222222222222222';
        final fetchedShas = <String>[];
        ctrl.setCollabSampleSyncTransport(
          CollabSampleSyncTransport(
            fetchCasBlob: ({
              required String sessionId,
              required String sha256Hex,
              required String serverBaseUrl,
            }) async {
              fetchedShas.add(sha256Hex);
              return sha256Hex == shaV1
                  ? _tinyWavBytes(0x11)
                  : _tinyWavBytes(0x22);
            },
          ),
        );

        // SessionState manifest carries peer A's recorded take.
        final sessionEvent = StudioBridgeEvent.fromJson(<String, dynamic>{
          'type': 'session_state',
          'session': <String, dynamic>{
            'session_hash': 'room_cas_1',
            'share_url_fragment': '#s=room_cas_1',
            'title': 'CAS Room',
            'revision': 2,
            'sha256_hex': shaV1,
            'source': 'bpm: 120\nvox = Sample("audio/rec/vox_take1.wav")\n',
            'peers': const <Object?>[],
            'history': const <Object?>[],
            'sample_cas_refs': <String, String>{
              'audio/rec/vox_take1.wav': shaV1,
            },
          },
        });
        expect(sessionEvent, isA<SessionStateBridgeEvent>());
        final view = (sessionEvent as SessionStateBridgeEvent).session;
        expect(view.sampleCasRefs['audio/rec/vox_take1.wav'], shaV1);

        final hydrated = await ctrl.syncSessionSampleCasManifest(
          view.sampleCasRefs,
          source: view.source,
        );
        expect(hydrated, greaterThanOrEqualTo(1));
        expect(fetchedShas, <String>[shaV1]);
        final regV1 = ctrl.studioEventLog.lastWhere(
          (Map<String, dynamic> e) =>
              e['event_kind'] == 'register_sample_cas_asset',
        );
        expect(regV1['sha256_hex'], shaV1);
        expect((regV1['byte_data'] as Uint8List)[44], 0x11);

        // Re-freeze / overwrite of the SAME logicalPath with a NEW sha MUST fetch shaV2!
        final okV2 = await ctrl.fetchAndHydrateCollabSampleAsset(
          logicalPath: 'audio/rec/vox_take1.wav',
          sha256Hex: shaV2,
        );
        expect(okV2, isTrue);
        expect(fetchedShas, <String>[shaV1, shaV2]);
        final regV2 = ctrl.studioEventLog.lastWhere(
          (Map<String, dynamic> e) =>
              e['event_kind'] == 'register_sample_cas_asset',
        );
        expect(regV2['sha256_hex'], shaV2);
        expect((regV2['byte_data'] as Uint8List)[44], 0x22);
      },
    );

    test(
      'P0-6 / P0-9 / P1-6: ClockPong local t1, punch_in_fx peer_id, create_comment_pin, UTF-8 cursor',
      () {
        final beforeMs = DateTime.now().millisecondsSinceEpoch;
        final pongEv = StudioBridgeEvent.fromJson(<String, dynamic>{
          'type': 'clock_pong',
          't0_client_ms': 1000,
          'server_ts_ms': 5000,
          't1_client_ms':
              999999999, // server value must be ignored in favor of local clock
        });
        final afterMs = DateTime.now().millisecondsSinceEpoch;
        expect(pongEv, isA<ClockPongBridgeEvent>());
        final pong = pongEv as ClockPongBridgeEvent;
        expect(pong.t1ClientMs, inInclusiveRange(beforeMs, afterMs));

        final ctrl = TonaStudioController(
          bridge: _stubBridge(),
          localPeerId: 'peer_alice',
          localDisplayName: 'Alice',
        );
        addTearDown(ctrl.dispose);
        ctrl.connectSessionWebSocket(
          'room_wire_1',
          customWsBaseUrl: 'ws://127.0.0.1:1',
        );
        ctrl.collab.clearSentWsMessages();

        ctrl.triggerPunchInFx(
          PunchInFxKind.stutter16,
          active: true,
          intensity: 0.9,
        );
        final punchMsg = ctrl.collab.sentWsMessages.firstWhere(
          (m) => m['type'] == 'punch_in_fx',
        );
        expect(punchMsg['peer_id'], 'peer_alice');

        ctrl.createCommentPin('Boost kick', startBeat: 8.0, trackId: 'kick');
        final pinMsg = ctrl.collab.sentWsMessages.firstWhere(
          (m) => m['type'] == 'create_comment_pin',
        );
        expect(
          (pinMsg['thread'] as Map<String, dynamic>)['author_peer_id'],
          'peer_alice',
        );

        // Multibyte UTF-8 cursor offset conversion (🎹 is 4 UTF-8 bytes, 2 UTF-16 code units).
        const unicodeSrc = '// 🎹 intro\nbpm: 120\n';
        ctrl.loadScript(unicodeSrc, quantized: false);
        final line2Utf16 = unicodeSrc.indexOf('bpm');
        ctrl.collab.clearSentWsMessages();
        ctrl.updateCursorOffset(line2Utf16, sourceOverride: unicodeSrc);
        final curMsg = ctrl.collab.sentWsMessages.firstWhere(
          (m) => m['type'] == 'update_cursor',
        );
        // '// ' (3) + '🎹' (4) + ' intro\n' (7) = 14 UTF-8 bytes
        expect(curMsg['cursor_byte'], 14);
        const peer = PeerPresence(
          peerId: 'peer_alice',
          displayName: 'Alice',
          colorHex: '#00E5FF',
          cursorByte: 14,
          activeSection: null,
          activeInstrument: null,
          lastSeenUnixMs: 0,
        );
        expect(peer.resolveLineInSource(unicodeSrc), 2);
      },
    );

    test(
      'P0-9: Remote slidie denormalization for BPM, dB volume, cutoff Hz/kHz & FX slot',
      () {
        final ctrl = TonaStudioController(
          bridge: _stubBridge(),
          localPeerId: 'peer_b',
          localDisplayName: 'Bob',
        );
        addTearDown(ctrl.dispose);

        // Normalized BPM 0.5 -> 20 + 0.5 * (300 - 20) = 160 BPM
        ctrl.handleIncomingCollabBridgeEvent(
          const SliderSlidieUpdatedBridgeEvent(
            peerId: 'peer_a',
            paramName: StudioParamKeys.bpm,
            value: 0.5,
            unit: '',
          ),
        );
        expect(ctrl.transport.bpm, closeTo(160.0, 0.01));

        // Master volume in explicit dB
        ctrl.handleIncomingCollabBridgeEvent(
          const SliderSlidieUpdatedBridgeEvent(
            peerId: 'peer_a',
            paramName: 'master.volume_db',
            value: -6.0,
            unit: 'dB',
          ),
        );
        expect(ctrl.mixer.masterVolumeDb, closeTo(-6.0, 0.01));

        // Cutoff in kHz -> Hz
        ctrl.handleIncomingCollabBridgeEvent(
          const SliderSlidieUpdatedBridgeEvent(
            peerId: 'peer_a',
            paramName: 'lead.cutoff',
            value: 2.5,
            unit: 'kHz',
          ),
        );
        expect(
          ctrl.deviceChain.activeTrackFilterCutoffHz,
          closeTo(2500.0, 1.0),
        );
      },
    );

    test(
      'P1-1: Deep link role=viewer enforces read-only viewer role & rejects edits',
      () async {
        final ctrl = TonaStudioController(
          bridge: _stubBridge(),
          localPeerId: 'peer_viewer',
          localDisplayName: 'Viewer',
        );
        addTearDown(ctrl.dispose);

        final link = TonaDeepLink.parse(
          'https://tona.local/#s=room_rbac&role=viewer',
        );
        expect(link.role, 'viewer');
        await ctrl.applyDeepLink(link);
        expect(ctrl.collab.isProjectOwner, isFalse);
        expect(ctrl.collab.activeSessionRole, SessionRole.readOnlyViewer);

        final wsUri = ctrl.collab.buildSessionWebSocketUri('room_rbac');
        expect(wsUri.queryParameters['role'], 'read_only_viewer');

        final edit = ctrl.submitLocalCollabEditWithOt(
          oldSource: 'bpm: 120\n',
          newSource: 'bpm: 130\n',
          relativePath: 'main.tona',
        );
        expect(edit, isNull);
        expect(ctrl.collab.lastPermissionRejection, isNotNull);
      },
    );

    test(
      'P0-3: Native FFI search paths contain zero world-writable /tmp entries',
      () {
        for (final path in studioNativeSearchPaths) {
          expect(
            path.startsWith('/tmp/'),
            isFalse,
            reason: 'Unsafe FFI path: $path',
          );
        }
      },
    );

    test(
      'P0-8: Shared-room AI patch audition does not broadcast room transport',
      () {
        final ctrl = TonaStudioController(
          bridge: _stubBridge(),
          localPeerId: 'peer_a',
          localDisplayName: 'Alice',
        );
        addTearDown(ctrl.dispose);
        ctrl.connectSessionWebSocket(
          'room_ai_1',
          customWsBaseUrl: 'ws://127.0.0.1:1',
        );
        ctrl.collab.clearSentWsMessages();

        const patch = ProposedAgentPatch(
          id: 'patch_1',
          path: 'tracks/lead.tona',
          baseRev: 1,
          startLine: 1,
          endLine: 2,
          explanation: 'Brighten lead',
          originalSource: 'bpm: 120\n',
          unifiedDiff: '+lead = PolySynth(cutoff: 2400hz)',
          formattedSource: 'bpm: 120\nlead = PolySynth(cutoff: 2400hz)\n',
        );
        ctrl.auditionAgentPatch(patch);
        expect(
          ctrl.collab.sentWsMessages.where(
            (m) => m['type'] == 'broadcast_transport_keyframe',
          ),
          isEmpty,
        );
        ctrl.stopAgentAudition();
        expect(
          ctrl.collab.sentWsMessages.where(
            (m) => m['type'] == 'broadcast_transport_keyframe',
          ),
          isEmpty,
        );

        // Applying a patch targeting an unspawned tracks/*.tona spawns that lane instead of overwriting main.tona
        final mainBefore = ctrl.sourceCode;
        ctrl.applyAgentPatch(patch);
        expect(ctrl.workspaceTrackFiles, contains('tracks/lead.tona'));
        expect(ctrl.sourceCode, mainBefore);
      },
    );

    testWidgets(
      'P0-5 / P1-5 / P1-8: Fader & Knob Semantics, MIDI Connect button, Embed Open in Tona',
      (WidgetTester tester) async {
        final semanticsHandle = tester.ensureSemantics();
        try {
          final ctrl = TonaStudioController(
            bridge: _stubBridge(),
            localPeerId: 'peer_ui',
            localDisplayName: 'UI',
          );
          addTearDown(ctrl.dispose);

          double faderDb = 0.0;
          double knobVal = 0.5;
          await tester.pumpWidget(
            MaterialApp(
              home: Scaffold(
                body: Row(
                  children: <Widget>[
                    TactileLogFader(
                      label: 'Kick',
                      volumeDb: faderDb,
                      onChanged: (double v) => faderDb = v,
                    ),
                    TactileRotaryKnob(
                      label: 'Cutoff',
                      value: knobVal,
                      onChanged: (double v) => knobVal = v,
                    ),
                  ],
                ),
              ),
            ),
          );
          expect(find.byType(MidiLearnTargetWidget), findsNWidgets(2));
          final faderSem =
              tester
                  .getSemantics(find.byType(TactileLogFader))
                  .getSemanticsData();
          expect(faderSem.label, contains('Kick fader'));
          expect(faderSem.value, contains('0.0 dB'));
          expect(faderSem.increasedValue, contains('+1.0 dB'));
          expect(faderSem.decreasedValue, contains('-1.0 dB'));
          final knobSem =
              tester
                  .getSemantics(find.byType(TactileRotaryKnob))
                  .getSemanticsData();
          expect(knobSem.label, contains('Cutoff'));
          expect(knobSem.increasedValue, isNotEmpty);
          expect(knobSem.decreasedValue, isNotEmpty);

          // Verify WebEmbedPlayerCard has "Open in Tona" button exiting embed mode
          ctrl.setEmbedMode(true);
          expect(ctrl.isEmbedMode, isTrue);
          await tester.pumpWidget(
            MaterialApp(home: WebEmbedPlayerCard(controller: ctrl)),
          );
          expect(
            find.byKey(const Key('embed_open_in_tona_btn')),
            findsOneWidget,
          );
          await tester.tap(find.byKey(const Key('embed_open_in_tona_btn')));
          await tester.pump();
          expect(ctrl.isEmbedMode, isFalse);

          // Verify Preferences MIDI tab renders Connect MIDI button and 24-PPQN MIDI Clock toggle
          await tester.pumpWidget(
            MaterialApp(
              home: PreferencesModal(
                initialPreferences: ctrl.preferences,
                onSavePreferences: (_) {},
                controller: ctrl,
                initialTabName: 'midi',
              ),
            ),
          );
          await tester.pumpAndSettle();
          expect(
            find.byKey(const Key('pref_midi_connect_btn')),
            findsOneWidget,
          );
          expect(find.text('Send MIDI Clock (24 PPQN)'), findsOneWidget);
        } finally {
          semanticsHandle.dispose();
        }
      },
    );

    test(
      'H6 / H8 / H9 / H11: UTF-16 surrogate OT compose, single WS replay per epoch, fragment token strip, FX slidie',
      () {
        // H6: Emoji surrogate pair must never split when rebasing a debounced local edit onto a remote edit.
        const base = '// 🎹 intro\nbpm: 120\n';
        const local = '// 🎹 intro\nbpm: 128\n';
        const remote = '// 🎹🎵 intro\nbpm: 120\n';
        final res = composePendingLocalEditOntoRemoteWithCursor(
          baseCode: base,
          localCode: local,
          remoteCode: remote,
          localCursor: local.indexOf('128') + 3,
        );
        expect(res.text, '// 🎹🎵 intro\nbpm: 128\n');
        expect(res.cursor, res.text.indexOf('128') + 3);
        expect(() => res.text.runes.toList(), returnsNormally);

        // H9: Fragment auth_token & token stripping preserves session hash and role.
        expect(
          stripAuthParamsFromFragment(
            '#s=room42&auth_token=secret123&role=editor&token=tok999',
          ),
          's=room42&role=editor',
        );
        expect(stripAuthParamsFromFragment('#auth_token=only'), isEmpty);

        // H8: Dual SessionState frames in the same wsConnectionEpoch must not double-replay unacked edits.
        final ctrl = TonaStudioController(
          bridge: _stubBridge(),
          localPeerId: 'peer_h8',
          localDisplayName: 'H8',
        );
        addTearDown(ctrl.dispose);
        ctrl.connectSessionWebSocket(
          'room_h8',
          customWsBaseUrl: 'ws://127.0.0.1:1',
        );
        ctrl.submitLocalCollabEditWithOt(
          oldSource: 'bpm: 120\n',
          newSource: 'bpm: 124\n',
          relativePath: 'main.tona',
          baseRevision: 1,
        );
        ctrl.collab.clearSentWsMessages();

        final sessionEv =
            StudioBridgeEvent.fromJson(<String, dynamic>{
                  'type': 'session_state',
                  'session': <String, dynamic>{
                    'session_hash': 'room_h8',
                    'share_url_fragment': '#s=room_h8',
                    'title': 'H8 Room',
                    'revision': 2,
                    'sha256_hex':
                        'aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa',
                    'source': 'bpm: 120\n// peer\n',
                    'peers': const <Object?>[],
                    'history': const <Object?>[],
                  },
                })
                as SessionStateBridgeEvent;

        ctrl.handleIncomingCollabBridgeEvent(sessionEv);
        final firstReplayCount =
            ctrl.collab.sentWsMessages
                .where((m) => m['type'] == 'surgical_edit')
                .length;
        expect(firstReplayCount, 1);

        // Second SessionState in the SAME wsConnectionEpoch must NOT re-send.
        ctrl.handleIncomingCollabBridgeEvent(sessionEv);
        final secondReplayCount =
            ctrl.collab.sentWsMessages
                .where((m) => m['type'] == 'surgical_edit')
                .length;
        expect(secondReplayCount, 1);

        // H11: FX-slot slidie updates active device chain when matching track is selected.
        ctrl.selectInstrument('lead');
        ctrl.handleIncomingCollabBridgeEvent(
          const SliderSlidieUpdatedBridgeEvent(
            peerId: 'peer_other',
            paramName: 'lead_fx_0.cutoff',
            value: 3200.0,
            unit: 'Hz',
          ),
        );
        expect(
          ctrl.deviceChain.activeTrackFilterCutoffHz,
          closeTo(3200.0, 1.0),
        );
      },
    );

    testWidgets(
      'MIDI Learn mount registration, log fader CC mapping & dB CC feedback',
      (WidgetTester tester) async {
        final hw = MidiHardwareService();
        final sent = <MidiMessage>[];
        final sub = hw.onOutboundMessage.listen(sent.add);
        final mgr = MidiLearnManager(hardwareService: hw);
        final prevMgr = MidiLearnManager.instance;
        MidiLearnManager.resetInstance(mgr);
        addTearDown(() async {
          await sub.cancel();
          MidiLearnManager.resetInstance(prevMgr);
          hw.dispose();
        });

        // Pre-load persisted binding BEFORE widget mounts.
        mgr.loadFromTable(const <String, int>{'fader:kick': 7});
        double faderDb = -12.0;
        await tester.pumpWidget(
          MaterialApp(
            home: Scaffold(
              body: TactileLogFader(
                label: 'Kick',
                volumeDb: faderDb,
                onChanged: (double v) => faderDb = v,
              ),
            ),
          ),
        );

        // Incoming CC7 at ~0.78 (CC 99/127) must map via log travel to ~0.0 dB unity immediately on mount!
        mgr.handleMidiMessage(
          const MidiMessage(
            type: MidiMessageType.controlChange,
            channel: 1,
            data1: 7,
            data2: 99,
            timestampMs: 100,
          ),
        );
        expect(faderDb, closeTo(0.0, 0.35));

        // Outgoing feedback for 0.0 dB unity must send CC ~99 (0.78 * 127), NOT 127 or 0!
        sent.clear();
        expect(mgr.sendFeedbackForTarget('fader:kick', 0.0), isTrue);
        expect(sent, hasLength(1));
        expect(sent.single.data1, 7);
        expect(sent.single.data2, inInclusiveRange(97, 101));

        // sendFeedbackForParam('kick', 'volume', 0.0) must also match `fader:kick`!
        sent.clear();
        expect(mgr.sendFeedbackForParam('kick', 'volume', 0.0), 1);
        expect(sent, hasLength(1));
        expect(sent.single.data2, inInclusiveRange(97, 101));
      },
    );

    test(
      'Post-fix Verifier B regressions: cursor rebase coords, #?auth_token strip, off-tab flush, H10 room RBAC',
      () async {
        // Defect #3: Counterexamples 1 & 2 for composePendingLocalEditOntoRemoteWithCursor
        final c1 = composePendingLocalEditOntoRemoteWithCursor(
          baseCode: 'ab',
          localCode: 'aXXXXXb',
          remoteCode: 'ab😀',
          localCursor: 6,
        );
        expect(c1.text, 'aXXXXXb😀');
        expect(c1.cursor, 6);

        final c2 = composePendingLocalEditOntoRemoteWithCursor(
          baseCode: 'abcdef',
          localCode: '0123456789abcdef',
          remoteCode: 'abc',
          localCursor: 10,
        );
        expect(c2.text, '0123456789abc');
        expect(c2.cursor, 10);

        // Defect #1: Fragment route/query `?auth_token=` and uppercase `TOKEN=` stripping
        expect(
          stripAuthParamsFromFragment('#?auth_token=SECRET&s=room1'),
          's=room1',
        );
        expect(
          stripAuthParamsFromFragment('#/studio?TOKEN=SECRET&s=room1'),
          '/studio?s=room1',
        );

        // Defect #2: updateActiveFileSourceCode with explicit off-tab filePath must NOT revert activeTrackFile
        final ctrl = TonaStudioController(
          bridge: _stubBridge(),
          localPeerId: 'peer_b2',
          localDisplayName: 'B2',
        );
        addTearDown(ctrl.dispose);
        ctrl.spawnTrackFile(
          'tracks/lead.tona',
          initialSource: 'lead = Saw()\n',
        );
        ctrl.selectTrackFile('main.tona');
        expect(ctrl.activeTrackFile, 'main.tona');
        ctrl.updateActiveFileSourceCode(
          'lead = Saw(cutoff: 1200hz)\n',
          quantized: false,
          filePath: 'tracks/lead.tona',
        );
        expect(ctrl.activeTrackFile, 'main.tona');
        ctrl.selectTrackFile('tracks/lead.tona');
        expect(ctrl.activeFileSourceCode, 'lead = Saw(cutoff: 1200hz)\n');

        // Defect #5: Shared-room readOnlyViewer cannot run AI prompt
        await ctrl.applyDeepLink(
          TonaDeepLink.parse('https://tona.local/#s=room_rbac_ai&role=viewer'),
        );
        ctrl.connectSessionWebSocket(
          'room_rbac_ai',
          customWsBaseUrl: 'ws://127.0.0.1:1',
        );
        final denied = await ctrl.submitAgentPromptVerified('Add hihats');
        expect(denied.diagnosticError, isNotNull);
        expect(denied.turn.isError, isTrue);
      },
    );
  });
}
