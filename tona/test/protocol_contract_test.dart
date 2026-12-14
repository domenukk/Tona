import 'dart:convert';

import 'package:flutter_test/flutter_test.dart';
import 'package:tona/src/core/protocol/studio_protocol.g.dart';

void main() {
  group('Studio Protocol - Strongly Typed Newtypes Contract', () {
    test('ClientSeq, Rev, SliceVersion roundtrip and equality', () {
      const seq = ClientSeq(42);
      expect(seq.value, 42);
      expect(seq.toJson(), 42);
      expect(
        ClientSeq.fromJson(jsonDecode(jsonEncode(seq.toJson()))),
        equals(seq),
      );

      const rev = Rev(100);
      expect(rev.value, 100);
      expect(rev.toJson(), 100);
      expect(Rev.fromJson(jsonDecode(jsonEncode(rev.toJson()))), equals(rev));

      const sliceVer = SliceVersion(7);
      expect(sliceVer.value, 7);
      expect(sliceVer.toJson(), 7);
      expect(
        SliceVersion.fromJson(jsonDecode(jsonEncode(sliceVer.toJson()))),
        equals(sliceVer),
      );
    });

    test('Domain IDs roundtrip and equality', () {
      const trackId = TrackId(1);
      expect(trackId.toJson(), 1);
      expect(TrackId.fromJson(1), equals(trackId));

      const clipId = ClipId(2);
      expect(clipId.toJson(), 2);
      expect(ClipId.fromJson(2), equals(clipId));

      const deviceId = DeviceId(3);
      expect(deviceId.toJson(), 3);
      expect(DeviceId.fromJson(3), equals(deviceId));

      const nodeId = NodeId(4);
      expect(nodeId.toJson(), 4);
      expect(NodeId.fromJson(4), equals(nodeId));

      const paramId = ParamId(5);
      expect(paramId.toJson(), 5);
      expect(ParamId.fromJson(5), equals(paramId));

      const markerId = MarkerId(6);
      expect(markerId.toJson(), 6);
      expect(MarkerId.fromJson(6), equals(markerId));

      const sectionId = SectionId(7);
      expect(sectionId.toJson(), 7);
      expect(SectionId.fromJson(7), equals(sectionId));

      const noteId = NoteId(8);
      expect(noteId.toJson(), 8);
      expect(NoteId.fromJson(8), equals(noteId));

      final opId = OpId(BigInt.parse('12345678901234567890'));
      expect(OpId.fromJson(opId.toJson()), equals(opId));
    });

    test('Audio units (Beat, Db, Pan) roundtrip and equality', () {
      const beat = Beat(16.5);
      expect(beat.value, 16.5);
      expect(beat.toJson(), 16.5);
      expect(Beat.fromJson(16.5), equals(beat));

      const db = Db(-6.0);
      expect(db.value, -6.0);
      expect(db.toJson(), -6.0);
      expect(Db.fromJson(-6.0), equals(db));

      const pan = Pan(0.25);
      expect(pan.value, 0.25);
      expect(pan.toJson(), 0.25);
      expect(Pan.fromJson(0.25), equals(pan));
    });
  });

  group('Studio Protocol - All 64 StudioIntent Variants Contract', () {
    final List<StudioIntent> all64Intents = <StudioIntent>[
      const StudioIntentEditCodeText(newText: 'bpm: 120\n'),
      const StudioIntentMoveClip(
        trackId: TrackId(1),
        clipId: ClipId(2),
        newStart: Beat(4.0),
        targetTrackId: TrackId(2),
      ),
      const StudioIntentTrimClipStart(
        trackId: TrackId(1),
        clipId: ClipId(2),
        newStart: Beat(2.0),
      ),
      const StudioIntentTrimClipEnd(
        trackId: TrackId(1),
        clipId: ClipId(2),
        newEnd: Beat(8.0),
      ),
      const StudioIntentSlipClipContent(
        trackId: TrackId(1),
        clipId: ClipId(2),
        offset: Beat(1.0),
      ),
      const StudioIntentSplitClip(
        trackId: TrackId(1),
        clipId: ClipId(2),
        splitAt: Beat(6.0),
      ),
      const StudioIntentDuplicateClip(
        trackId: TrackId(1),
        clipId: ClipId(2),
        targetStart: Beat(12.0),
      ),
      const StudioIntentPasteClips(
        targetTrackId: TrackId(2),
        pasteAt: Beat(16.0),
        clipIds: <ClipId>[ClipId(2), ClipId(3)],
      ),
      const StudioIntentDeleteClips(
        trackId: TrackId(1),
        clipIds: <ClipId>[ClipId(2)],
      ),
      const StudioIntentSetClipGainDb(
        trackId: TrackId(1),
        clipId: ClipId(2),
        gain: Db(-3.5),
      ),
      const StudioIntentSetClipFade(
        trackId: TrackId(1),
        clipId: ClipId(2),
        fadeIn: Beat(0.5),
        fadeOut: Beat(1.0),
      ),
      const StudioIntentToggleClipMute(trackId: TrackId(1), clipId: ClipId(2)),
      const StudioIntentRenameClip(
        trackId: TrackId(1),
        clipId: ClipId(2),
        name: 'Main Lead',
      ),
      const StudioIntentSetClipColor(
        trackId: TrackId(1),
        clipId: ClipId(2),
        colorHex: '#38BDF8',
      ),
      const StudioIntentSetLoopRegion(start: Beat(4.0), end: Beat(12.0)),
      const StudioIntentToggleLoop(enabled: true),
      const StudioIntentUpsertMarker(
        markerId: MarkerId(1),
        position: Beat(16.0),
        label: 'Verse 1',
        colorHex: '#F43F5E',
      ),
      const StudioIntentDeleteMarker(markerId: MarkerId(1)),
      const StudioIntentSetTempoBpm(bpm: 128.0),
      const StudioIntentSetTimeSignature(numerator: 4, denominator: 4),
      const StudioIntentAddTrack(name: 'Bass 808', trackType: 'synth'),
      const StudioIntentDeleteTrack(trackId: TrackId(3)),
      const StudioIntentRenameTrack(trackId: TrackId(1), name: 'Drums'),
      const StudioIntentReorderTrack(trackId: TrackId(2), newIndex: 0),
      const StudioIntentSetTrackColor(trackId: TrackId(1), colorHex: '#10B981'),
      const StudioIntentSetTrackVolumeDb(trackId: TrackId(1), volume: Db(0.0)),
      const StudioIntentSetTrackPan(trackId: TrackId(1), pan: Pan(-0.2)),
      const StudioIntentToggleTrackMute(trackId: TrackId(1)),
      const StudioIntentToggleTrackSolo(trackId: TrackId(1)),
      const StudioIntentToggleTrackArm(trackId: TrackId(1)),
      const StudioIntentSetTrackSendLevel(
        trackId: TrackId(1),
        sendIndex: 0,
        levelDb: Db(-12.0),
      ),
      const StudioIntentInsertDevice(
        trackId: TrackId(1),
        deviceId: DeviceId(10),
        deviceType: 'Reverb',
        slotIndex: 1,
      ),
      const StudioIntentRemoveDevice(
        trackId: TrackId(1),
        deviceId: DeviceId(10),
      ),
      const StudioIntentReorderDevice(
        trackId: TrackId(1),
        deviceId: DeviceId(10),
        newSlotIndex: 0,
      ),
      const StudioIntentToggleDeviceBypass(
        trackId: TrackId(1),
        deviceId: DeviceId(10),
      ),
      const StudioIntentSetDeviceParam(
        trackId: TrackId(1),
        deviceId: DeviceId(10),
        paramId: ParamId(1),
        value: 0.75,
      ),
      const StudioIntentResetDeviceParam(
        trackId: TrackId(1),
        deviceId: DeviceId(10),
        paramId: ParamId(1),
      ),
      const StudioIntentAddModulator(
        trackId: TrackId(1),
        modulatorType: 'LFO',
        targetDeviceId: DeviceId(10),
        targetParamId: ParamId(1),
      ),
      const StudioIntentSetModulationDepth(
        trackId: TrackId(1),
        modulatorId: 1,
        depth: 0.5,
      ),
      const StudioIntentRemoveModulator(trackId: TrackId(1), modulatorId: 1),
      const StudioIntentUpsertAutomationPoint(
        trackId: TrackId(1),
        laneId: 2,
        position: Beat(4.0),
        value: 0.6,
      ),
      const StudioIntentMoveAutomationPoint(
        trackId: TrackId(1),
        laneId: 2,
        pointIndex: 0,
        newPosition: Beat(5.0),
        newValue: 0.8,
      ),
      const StudioIntentDeleteAutomationPoint(
        trackId: TrackId(1),
        laneId: 2,
        pointIndex: 0,
      ),
      const StudioIntentSetAutomationCurve(
        trackId: TrackId(1),
        laneId: 2,
        segmentIndex: 0,
        curveType: 's_curve',
        tension: 0.4,
      ),
      const StudioIntentToggleDrumStep(
        trackId: TrackId(1),
        patternIndex: 0,
        voice: 0,
        step: 4,
      ),
      const StudioIntentSetDrumStepVelocity(
        trackId: TrackId(1),
        patternIndex: 0,
        voice: 0,
        step: 4,
        velocity: 110,
      ),
      const StudioIntentSetDrumEuclid(
        trackId: TrackId(1),
        patternIndex: 0,
        voice: 0,
        hits: 5,
        steps: 16,
        rotation: 2,
      ),
      const StudioIntentAddNote(
        trackId: TrackId(1),
        clipId: ClipId(2),
        noteId: NoteId(100),
        pitch: 60,
        start: Beat(0.0),
        duration: Beat(1.0),
        velocity: 100,
      ),
      const StudioIntentMoveNotes(
        trackId: TrackId(1),
        clipId: ClipId(2),
        noteIds: <NoteId>[NoteId(100)],
        deltaPitch: 2,
        deltaStart: Beat(1.0),
      ),
      const StudioIntentResizeNotes(
        trackId: TrackId(1),
        clipId: ClipId(2),
        noteIds: <NoteId>[NoteId(100)],
        deltaDuration: Beat(0.5),
      ),
      const StudioIntentDeleteNotes(
        trackId: TrackId(1),
        clipId: ClipId(2),
        noteIds: <NoteId>[NoteId(100)],
      ),
      const StudioIntentSetNoteVelocity(
        trackId: TrackId(1),
        clipId: ClipId(2),
        noteIds: <NoteId>[NoteId(100)],
        velocity: 120,
      ),
      const StudioIntentSetNoteExpression(
        trackId: TrackId(1),
        clipId: ClipId(2),
        noteId: NoteId(100),
        expressionKind: 'pressure',
        value: 0.9,
      ),
      const StudioIntentQuantizeNotes(
        trackId: TrackId(1),
        clipId: ClipId(2),
        noteIds: <NoteId>[NoteId(100)],
        grid: Beat(0.25),
      ),
      const StudioIntentLaunchScene(sceneIndex: 1),
      const StudioIntentLaunchClipSlot(trackId: TrackId(1), slotIndex: 0),
      const StudioIntentStopClipTrack(trackId: TrackId(1)),
      const StudioIntentReturnToArrangement(trackId: TrackId(1)),
      const StudioIntentSetSceneFollowAction(
        sceneIndex: 1,
        action: 'next',
        durationBeats: Beat(16.0),
      ),
      const StudioIntentAddSection(name: 'Chorus', lengthBars: 8.0),
      const StudioIntentResizeSection(
        sectionId: SectionId(1),
        newLengthBars: 16.0,
      ),
      const StudioIntentRenameSection(
        sectionId: SectionId(1),
        newName: 'Outro',
      ),
      const StudioIntentDuplicateSection(sectionId: SectionId(1)),
      const StudioIntentDeleteSection(sectionId: SectionId(1)),
    ];

    test(
      'verifies exactly 64 intent variants roundtrip cleanly through JSON',
      () {
        expect(
          all64Intents.length,
          64,
          reason: 'Must test exactly 64 StudioIntent variants',
        );

        for (int i = 0; i < all64Intents.length; i++) {
          final intent = all64Intents[i];
          final jsonMap = intent.toJson();
          final encoded = jsonEncode(jsonMap);
          final decodedMap = jsonDecode(encoded) as Map<String, Object?>;
          final decodedIntent = StudioIntent.fromJson(decodedMap);

          expect(
            decodedIntent,
            equals(intent),
            reason: 'Failed roundtrip for intent #$i: ${intent.runtimeType}',
          );
        }
      },
    );
  });

  group('Studio Protocol - Studio Commands Contract', () {
    final List<StudioCommand> testCommands = <StudioCommand>[
      const StudioCommandOpenProject(path: '/path/to/song.tona'),
      const StudioCommandSaveProject(path: '/path/to/song.tona', force: true),
      const StudioCommandSaveProject(force: false),
      const StudioCommandExportFile(
        format: 'wav',
        outputPath: '/out.wav',
        sampleRate: 48000,
      ),
      const StudioCommandApplyIntent(StudioIntentToggleLoop(enabled: null)),
      const StudioCommandUndo(),
      const StudioCommandRedo(),
      const StudioCommandTransport(TransportCommandPlay()),
      const StudioCommandTransport(TransportCommandPause()),
      const StudioCommandTransport(TransportCommandStop()),
      const StudioCommandTransport(TransportCommandTogglePlay()),
      const StudioCommandTransport(TransportCommandSeek(position: Beat(32.0))),
      const StudioCommandTransport(
        TransportCommandSetLoop(
          start: Beat(16.0),
          end: Beat(32.0),
          enabled: true,
        ),
      ),
      const StudioCommandTransport(TransportCommandToggleLoop()),
      const StudioCommandTransport(TransportCommandSetBpm(bpm: 140.0)),
      const StudioCommandTransport(TransportCommandSetRecording(enabled: true)),
      const StudioCommandUpdatePreferences(preferencesJson: '{"theme":"dark"}'),
      const StudioCommandBindShortcut(
        action: 'play_pause',
        keyCombination: 'Space',
      ),
      const StudioCommandAgentChat(
        AgentCommandPrompt(
          prompt: 'add a synth lead',
          contextClipId: ClipId(3),
        ),
      ),
      const StudioCommandAgentChat(AgentCommandCancel(requestId: 'req_123')),
      const StudioCommandAgentChat(
        AgentCommandAcceptDiff(requestId: 'req_123'),
      ),
      const StudioCommandAgentChat(
        AgentCommandRejectDiff(requestId: 'req_123'),
      ),
      const StudioCommandCollab(
        CollabCommandJoin(
          peerId: 'peer_1',
          displayName: 'Alice',
          colorHex: '#F43F5E',
        ),
      ),
      const StudioCommandCollab(CollabCommandLeave(peerId: 'peer_1')),
      const StudioCommandCollab(
        CollabCommandHeartbeat(
          peerId: 'peer_1',
          cursorByte: 120,
          activeSection: 'Chorus',
          activeTrack: TrackId(1),
        ),
      ),
      const StudioCommandCollab(CollabCommandSendChat(text: 'Sounds great!')),
    ];

    test(
      'all studio commands roundtrip cleanly through JSON and ClientEnvelope',
      () {
        for (int i = 0; i < testCommands.length; i++) {
          final cmd = testCommands[i];
          final envelope = ClientEnvelope(
            clientSeq: ClientSeq(i + 1),
            baseRev: const Rev(5),
            command: cmd,
          );

          final jsonMap = envelope.toJson();
          final encoded = jsonEncode(jsonMap);
          final decodedMap = jsonDecode(encoded) as Map<String, Object?>;
          final decodedEnvelope = ClientEnvelope.fromJson(decodedMap);

          expect(
            decodedEnvelope,
            equals(envelope),
            reason: 'Failed roundtrip for command #$i: ${cmd.runtimeType}',
          );
        }
      },
    );
  });

  group('Studio Protocol - Server Envelope Contract', () {
    final List<ServerEnvelope> testEnvelopes = <ServerEnvelope>[
      const ServerEnvelopeSnapshot(
        rev: Rev(10),
        epochMs: 1700000000000,
        source: 'bpm: 128\nkick = Drum(#kick)',
        sliceVersion: SliceVersion(2),
      ),
      ServerEnvelopeDelta(
        rev: const Rev(11),
        opId: OpId(BigInt.from(999)),
        clientSeq: const ClientSeq(42),
        description: 'Move clip 2 to beat 4',
        patch: '@@ -1,1 +1,1 @@',
      ),
      ServerEnvelopeDelta(
        rev: const Rev(12),
        opId: OpId(BigInt.from(1000)),
        description: 'Remote peer op',
        patch: '',
      ),
      const ServerEnvelopeReject(
        clientSeq: ClientSeq(42),
        code: 4001,
        reason: 'Invalid note duration',
      ),
      const ServerEnvelopeCompileDiagnostics(
        rev: Rev(11),
        diagnostics: <DiagnosticItem>[
          DiagnosticItem(
            severity: DiagnosticSeverity.error,
            message: "Unknown identifier 'foo'",
            startByte: 10,
            endByte: 13,
            line: 2,
            column: 5,
          ),
          DiagnosticItem(
            severity: DiagnosticSeverity.warning,
            message: "Unused track 'lead'",
            startByte: 20,
            endByte: 24,
            line: 3,
            column: 1,
          ),
        ],
      ),
      const ServerEnvelopeRealtimeTelemetry(
        playheadBeat: Beat(16.25),
        bpm: 128.0,
        isPlaying: true,
        cpuLoad: 0.125,
        peakDb: Db(-1.2),
        rmsDb: Db(-8.4),
      ),
      const ServerEnvelopeAgentStream(
        requestId: 'agent_req_42',
        chunk: 'Adding reverb to track 1...',
        isDone: false,
      ),
      const ServerEnvelopeAgentStream(
        requestId: 'agent_req_42',
        chunk: 'Done',
        isDone: true,
        error: 'partial warning',
      ),
      const ServerEnvelopeSaveStatusChanged(status: SaveStatusSaving()),
      const ServerEnvelopeSaveStatusChanged(
        status: SaveStatusSavedLocal(localOpsCount: 5),
      ),
      const ServerEnvelopeSaveStatusChanged(
        status: SaveStatusSynced(rev: Rev(15), peerCount: 3),
      ),
      const ServerEnvelopeSaveStatusChanged(
        status: SaveStatusError(message: 'Disk quota exceeded'),
      ),
    ];

    test('all server envelopes roundtrip cleanly through JSON', () {
      for (int i = 0; i < testEnvelopes.length; i++) {
        final env = testEnvelopes[i];
        final jsonMap = env.toJson();
        final encoded = jsonEncode(jsonMap);
        final decodedMap = jsonDecode(encoded) as Map<String, Object?>;
        final decodedEnv = ServerEnvelope.fromJson(decodedMap);

        expect(
          decodedEnv,
          equals(env),
          reason: 'Failed roundtrip for envelope #$i: ${env.runtimeType}',
        );
      }
    });

    test('deserializes literal Rust JSON fixtures identically', () {
      const rustJson =
          '{"snapshot":{"rev":10,"epoch_ms":1700000000000,"source":"bpm: 128","slice_version":2}}';
      final parsed = ServerEnvelope.fromJson(
        jsonDecode(rustJson) as Map<String, Object?>,
      );
      expect(parsed, isA<ServerEnvelopeSnapshot>());
      final snap = parsed as ServerEnvelopeSnapshot;
      expect(snap.rev, equals(const Rev(10)));
      expect(snap.epochMs, equals(1700000000000));
      expect(snap.source, equals('bpm: 128'));
      expect(snap.sliceVersion, equals(const SliceVersion(2)));

      const rejectJson =
          '{"reject":{"client_seq":7,"code":404,"reason":"Clip not found"}}';
      final parsedReject = ServerEnvelope.fromJson(
        jsonDecode(rejectJson) as Map<String, Object?>,
      );
      expect(parsedReject, isA<ServerEnvelopeReject>());
      final rej = parsedReject as ServerEnvelopeReject;
      expect(rej.clientSeq, equals(const ClientSeq(7)));
      expect(rej.code, equals(404));
      expect(rej.reason, equals('Clip not found'));
    });
  });

  group('Studio Protocol - Slices and StateDelta Contract', () {
    final List<StudioSlice> testSlices = <StudioSlice>[
      const WorkspaceSlice(
        sliceVersion: SliceVersion(1),
        codeText: 'track lead { synth {} }',
        activeFile: 'tracks/02_lead.tona',
      ),
      const ArrangementSlice(
        sliceVersion: SliceVersion(2),
        clips: [
          ClipSummary(
            id: ClipId(1),
            trackId: TrackId(1),
            name: 'Bassline',
            start: Beat(0.0),
            duration: Beat(16.0),
            slipOffset: Beat(0.0),
            gain: Db(-1.5),
            fadeIn: Beat(0.25),
            fadeOut: Beat(0.5),
            muted: false,
            colorHex: '#3b82f6',
          ),
        ],
        markers: [
          MarkerSummary(
            id: MarkerId(1),
            position: Beat(32.0),
            label: 'Drop',
            colorHex: '#ef4444',
          ),
        ],
        sections: [
          SectionSummary(id: SectionId(1), name: 'Intro', lengthBars: 8.0),
        ],
      ),
      const TracksMixerSlice(
        sliceVersion: SliceVersion(3),
        tracks: [
          TrackMixerEntry(
            id: TrackId(1),
            name: 'Master',
            trackType: 'master',
            volume: Db(0.0),
            pan: Pan(0.0),
            muted: false,
            soloed: false,
            armed: false,
            sends: [Db(-12.0)],
            colorHex: '#10b981',
          ),
        ],
      ),
      const DevicesSlice(
        sliceVersion: SliceVersion(4),
        trackDevices: [
          TrackDevicesEntry(
            trackId: TrackId(1),
            devices: [
              DeviceEntry(
                id: DeviceId(1),
                deviceType: 'reverb',
                slotIndex: 0,
                bypassed: false,
                params: [ParamEntry(id: ParamId(1), value: 0.65)],
              ),
            ],
            modulators: [
              ModulatorEntry(
                id: 1,
                modulatorType: 'lfo',
                targetDeviceId: DeviceId(1),
                targetParamId: ParamId(1),
                depth: 0.3,
              ),
            ],
            automationLanes: [
              AutomationLaneEntry(
                laneId: 1,
                points: [
                  AutomationPointEntry(
                    position: Beat(0.0),
                    value: 0.2,
                    curveType: 'linear',
                    tension: 0.0,
                  ),
                ],
              ),
            ],
          ),
        ],
      ),
      const PatternEditorSlice(
        sliceVersion: SliceVersion(5),
        activeTrackId: TrackId(2),
        activeClipId: ClipId(3),
        notes: [
          NoteEntry(
            id: NoteId(1),
            pitch: 60,
            start: Beat(1.0),
            duration: Beat(0.5),
            velocity: 100,
          ),
        ],
        drumPatterns: [
          DrumPatternEntry(
            patternIndex: 0,
            steps: [
              DrumStepEntry(voice: 0, step: 0, active: true, velocity: 120),
            ],
          ),
        ],
      ),
      const LiveSlice(
        sliceVersion: SliceVersion(6),
        scenes: [
          SceneEntry(index: 0, action: 'next', durationBeats: Beat(16.0)),
        ],
        tracksSlots: [
          TrackSlotsEntry(
            trackId: TrackId(1),
            slots: [
              ClipSlotEntry(slotIndex: 0, clipId: ClipId(1), isPlaying: true),
            ],
            activeSlot: 0,
            inSessionMode: true,
          ),
        ],
      ),
      const TransportSlice(
        sliceVersion: SliceVersion(7),
        bpm: 124.0,
        timeSignatureNumerator: 4,
        timeSignatureDenominator: 4,
        loopStart: Beat(0.0),
        loopEnd: Beat(16.0),
        loopEnabled: true,
        playhead: Beat(4.0),
        isPlaying: false,
      ),
      const CollabSlice(
        sliceVersion: SliceVersion(8),
        peers: [
          PeerEntry(
            peerId: 'peer_1',
            displayName: 'Alice',
            colorHex: '#8b5cf6',
            cursorByte: 42,
            activeSection: 'Intro',
            activeTrack: TrackId(1),
          ),
        ],
        chatMessages: [
          ChatMessageEntry(
            id: 'msg_1',
            senderId: 'peer_1',
            text: 'Sounds great!',
            timestampMs: 1700000001000,
          ),
        ],
      ),
      const AgentChatSlice(
        sliceVersion: SliceVersion(9),
        isBusy: false,
        messages: [
          AgentMessageEntry(
            id: 'agent_msg_1',
            role: 'assistant',
            content: 'Applied compression to kick drum.',
            timestampMs: 1700000002000,
          ),
        ],
        pendingDiff: '+ track sub {}',
      ),
      const PreferencesSlice(
        sliceVersion: SliceVersion(10),
        theme: 'high_contrast',
        preferencesJson: '{"keymap":"daw_standard"}',
      ),
    ];

    test('all 10 studio slices roundtrip cleanly through JSON', () {
      for (int i = 0; i < testSlices.length; i++) {
        final slice = testSlices[i];
        final jsonMap = slice.toJson();
        final encoded = jsonEncode(jsonMap);
        final decodedMap = jsonDecode(encoded) as Map<String, Object?>;
        final decodedSlice = StudioSlice.fromJson(decodedMap);

        expect(
          decodedSlice,
          equals(slice),
          reason: 'Failed roundtrip for slice #$i: ${slice.runtimeType}',
        );
      }
    });

    test(
      'StateDelta and ServerEnvelopeStateDelta roundtrip cleanly through JSON',
      () {
        final delta = StateDelta(
          rev: const Rev(42),
          lastAppliedClientSeq: const ClientSeq(99),
          changedSlices: testSlices,
          opId: OpId(BigInt.from(12345)),
          description: 'Multi-slice update',
          patch: '+ added devices',
        );

        final deltaJson = delta.toJson();
        final decodedDelta = StateDelta.fromJson(
          jsonDecode(jsonEncode(deltaJson)) as Map<String, Object?>,
        );
        expect(decodedDelta, equals(delta));

        final env = ServerEnvelopeStateDelta(delta: delta);
        final envJson = env.toJson();
        final decodedEnv = ServerEnvelope.fromJson(
          jsonDecode(jsonEncode(envJson)) as Map<String, Object?>,
        );
        expect(decodedEnv, equals(env));
      },
    );
  });
}
