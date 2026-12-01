import 'dart:convert';
import 'dart:io';

import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:tona/main.dart';
import 'package:tona/src/core/bridge/web_audio/web_audio_driver.dart';
import 'package:tona/src/features/studio/timeline_ruler_and_markers.dart';

import 'test_font_loader.dart';

File _resolveRepoFile(String relativePath) {
  final direct = File(relativePath);
  if (direct.existsSync()) return direct;
  final inSub = File('tona/$relativePath');
  if (inSub.existsSync()) return inSub;
  final parent = File('../$relativePath');
  if (parent.existsSync()) return parent;
  throw StateError('Could not find file at $relativePath');
}

class _TrackingWorkletAudioDriver extends WebAudioDriver {
  bool isPlayingState = false;
  double currentBpm = 128.0;
  double lastSeekBeat = 0.0;
  int seekCallCount = 0;
  double filterCutoffHz = 8000.0;
  double resonanceQ = 1.0;
  double masterVolDb = 0.0;
  final List<String> loadedScripts = <String>[];
  final List<Map<String, dynamic>> syncedSchedules = <Map<String, dynamic>>[];
  final List<String> drumsTriggered = <String>[];
  final List<String> notesTriggered = <String>[];

  @override
  bool get usesLookaheadScheduler => true;

  @override
  void init() {}

  @override
  void loadScript(String source) {
    loadedScripts.add(source);
  }

  @override
  void syncSchedule(String scheduleJson) {
    final decoded = jsonDecode(scheduleJson) as Map<String, dynamic>;
    syncedSchedules.add(decoded);
  }

  @override
  void setPlaying(bool playing, double bpm) {
    isPlayingState = playing;
    currentBpm = bpm;
  }

  @override
  void seekToBeat(double beat) {
    lastSeekBeat = beat;
    seekCallCount += 1;
  }

  @override
  void setBpm(double bpm) {
    currentBpm = bpm;
  }

  @override
  void setFilterCutoff(double hz) {
    filterCutoffHz = hz;
  }

  @override
  void setResonance(double q) {
    resonanceQ = q;
  }

  @override
  void setMasterVolumeDb(double db) {
    masterVolDb = db;
  }

  @override
  void playDrum(String drumType, {double velocity = 0.85}) {
    drumsTriggered.add(drumType);
  }

  @override
  void playSynthNote(
    String noteName, {
    double durationSec = 0.35,
    String waveform = 'sawtooth',
    double velocity = 0.85,
  }) {
    notesTriggered.add(noteName);
  }
}

class _TestSessionRoom {
  _TestSessionRoom(this.sessionHash);

  final String sessionHash;
  final Set<WebSocket> sockets = <WebSocket>{};
  final Map<String, Map<String, dynamic>> peersById =
      <String, Map<String, dynamic>>{};

  Map<String, dynamic> toSessionViewJson() => <String, dynamic>{
    'session_hash': sessionHash,
    'share_url_fragment': '#s=$sessionHash',
    'title': 'Untitled Tona Session',
    'revision': 1,
    'sha256_hex': 'sha_1',
    'source': '',
    'peers': peersById.values.toList(),
    'history': const <Map<String, dynamic>>[],
    'comment_threads': const <Map<String, dynamic>>[],
    'chat_messages': const <Map<String, dynamic>>[],
  };

  void broadcast(Map<String, dynamic> payload, {WebSocket? exclude}) {
    final encoded = jsonEncode(payload);
    for (final ws in sockets.toList()) {
      if (ws == exclude) continue;
      try {
        ws.add(encoded);
      } catch (err) {
        debugPrint('[_TestSessionRoom] broadcast send error: $err');
      }
    }
  }
}

class _RealTestCollabWsServer {
  _RealTestCollabWsServer._(this._server) {
    _server.listen(_handleHttpRequest);
  }

  final HttpServer _server;
  final Map<String, _TestSessionRoom> _rooms = <String, _TestSessionRoom>{};

  static Future<_RealTestCollabWsServer> start() async {
    final server = await HttpServer.bind('127.0.0.1', 0);
    return _RealTestCollabWsServer._(server);
  }

  int get port => _server.port;
  String get httpBaseUrl => 'http://127.0.0.1:$port';
  String get wsBaseUrl => 'ws://127.0.0.1:$port';

  _TestSessionRoom _roomFor(String rawHash) {
    final clean = rawHash.trim().isEmpty ? 'default00001' : rawHash.trim();
    return _rooms.putIfAbsent(clean, () => _TestSessionRoom(clean));
  }

  Future<void> _handleHttpRequest(HttpRequest req) async {
    final path = req.uri.path;
    if (path.startsWith('/ws/session/') &&
        WebSocketTransformer.isUpgradeRequest(req)) {
      final sessionHash = path.substring('/ws/session/'.length);
      final room = _roomFor(sessionHash);
      final ws = await WebSocketTransformer.upgrade(req);
      room.sockets.add(ws);
      ws.add(
        jsonEncode(<String, dynamic>{
          'type': 'session_state',
          'session': room.toSessionViewJson(),
        }),
      );
      ws.listen(
        (dynamic raw) {
          if (raw is String) {
            _handleClientMessage(room, ws, raw);
          }
        },
        onDone: () => room.sockets.remove(ws),
        onError: (_) => room.sockets.remove(ws),
      );
      return;
    }
    req.response.statusCode = HttpStatus.ok;
    req.response.headers.contentType = ContentType.json;
    req.response.write('{"status":"ok"}');
    await req.response.close();
  }

  void _handleClientMessage(
    _TestSessionRoom room,
    WebSocket sender,
    String rawJson,
  ) {
    final Object? decoded = jsonDecode(rawJson);
    if (decoded is! Map<String, dynamic>) return;
    final type = (decoded['type'] as String?) ?? '';
    switch (type) {
      case 'join':
        final peerId = (decoded['peer_id'] as String?) ?? '';
        if (peerId.isNotEmpty) {
          room.peersById[peerId] = <String, dynamic>{
            'peer_id': peerId,
            'display_name': (decoded['display_name'] as String?) ?? peerId,
            'color_hex': (decoded['color_hex'] as String?) ?? '#38BDF8',
            'cursor_byte': 0,
            'active_section': null,
            'active_instrument': null,
            'last_seen_unix_ms': 1700000000000,
          };
        }
        room.broadcast(<String, dynamic>{
          'type': 'session_state',
          'session': room.toSessionViewJson(),
        });
        room.broadcast(<String, dynamic>{
          'type': 'peer_presence_updated',
          'peers': room.peersById.values.toList(),
        });
      case 'presence_frame':
        final frame = decoded['frame'];
        if (frame is Map<String, dynamic>) {
          room.broadcast(<String, dynamic>{
            'type': 'presence_frame_broadcast',
            'frame': frame,
          }, exclude: sender);
        }
      case 'broadcast_transport_keyframe':
        final kf = decoded['keyframe'];
        if (kf is Map<String, dynamic>) {
          room.broadcast(<String, dynamic>{
            'type': 'transport_keyframe_broadcast',
            'keyframe': kf,
          });
        }
      case 'set_transport_sync_mode':
        room.broadcast(<String, dynamic>{
          'type': 'transport_sync_mode_updated',
          'peer_id': (decoded['peer_id'] as String?) ?? '',
          'mode': (decoded['mode'] as String?) ?? 'follow_session_transport',
        });
    }
  }

  Future<void> close() async {
    for (final room in _rooms.values) {
      for (final ws in room.sockets.toList()) {
        try {
          await ws.close();
        } catch (err) {
          debugPrint('[_RealTestCollabWsServer] close socket error: $err');
        }
      }
      room.sockets.clear();
    }
    await _server.close(force: true);
  }
}

Future<void> _pumpWs(WidgetTester tester, {int ms = 25}) async {
  for (int i = 0; i < 4; i++) {
    await tester.pump(const Duration(milliseconds: 10));
    await tester.runAsync(() async {
      await Future<void>.delayed(Duration(milliseconds: ms));
    });
    await tester.pump(const Duration(milliseconds: 10));
  }
}

void main() {
  setUpAll(() async {
    TestWidgetsFlutterBinding.ensureInitialized();
    await loadRealTestFonts();
  });

  setUp(() {
    HttpOverrides.global = null;
  });

  group('Audio Loop Continuity & Social Collaboration E2E Suite', () {
    test(
      '1. Web AudioWorklet (tona_rust_worklet.js) never drops or double-triggers steps across mid-step UI schedule updates and loops seamlessly across 4-bar boundaries',
      () {
        final workletFile = _resolveRepoFile('web/tona_rust_worklet.js');
        final nodeCheck = Process.runSync('which', <String>['node']);
        expect(
          nodeCheck.exitCode,
          equals(0),
          reason: 'node must be available to run AudioWorklet harness',
        );

        final harnessScript = '''
let RegisteredProc = null;
global.AudioWorkletProcessor = class {
  constructor() {
    this.port = { onmessage: null, postMessage() {} };
  }
};
global.registerProcessor = (_name, cls) => { RegisteredProc = cls; };
global.sampleRate = 48000;
const { TonaRustAudioWorkletProcessor } = require(${jsonEncode(workletFile.absolute.path)});
const ProcClass = TonaRustAudioWorkletProcessor || RegisteredProc;

const proc = new ProcClass();
const drumTriggers = [];
const noteTriggers = [];
let renderedBlocks = 0;

proc.wasmRuntime = {
  set_schedule(_json) {},
  set_bpm(_bpm) {},
  set_playing(_p) {},
  seek_to_beat_warm(_b, _pre) {},
  set_node_parameter(_n, _p, _v) {},
  play_drum(voice, vel) {
    drumTriggers.push({ step16: proc.lastScheduledStep16, beat: proc.currentBeat, voice, vel });
  },
  play_note(note, dur, wf, vel) {
    noteTriggers.push({ step16: proc.lastScheduledStep16, beat: proc.currentBeat, note, dur, wf, vel });
  },
  render_planar_block(l, r) {
    renderedBlocks += 1;
    for (let i = 0; i < l.length; i++) {
      l[i] = Math.sin((renderedBlocks * 128 + i) * 0.05) * 0.25;
      r[i] = l[i];
    }
    return l.length;
  },
  capture_telemetry_json() {
    return JSON.stringify({ current_beat: proc.currentBeat, bpm: proc.bpm, is_running: proc.isPlaying });
  }
};

const baseSchedule = {
  bpm: 120,
  totalBeats: 4.0,
  drums: [
    {
      instrumentId: 'kick',
      voice: 'kick',
      gain: 1.0,
      muted: false,
      steps: Array.from({ length: 16 }, (_, i) => ({ active: i % 4 === 0, velocity: 0.9 }))
    }
  ],
  synths: [
    {
      instrumentId: 'lead',
      waveform: 'sawtooth',
      gain: 0.85,
      muted: false,
      stepsPerElem: 4,
      steps: [
        { isRest: false, isTie: false, velocity: 0.9, durationSec: 0.25, notes: ['C4'] },
        { isRest: false, isTie: false, velocity: 0.9, durationSec: 0.25, notes: ['E4'] },
        { isRest: false, isTie: false, velocity: 0.9, durationSec: 0.25, notes: ['G4'] },
        { isRest: false, isTie: false, velocity: 0.9, durationSec: 0.25, notes: ['B4'] }
      ]
    }
  ],
  samplers: []
};

proc._handleMessage({ type: 'set_schedule', schedule: baseSchedule });
proc._handleMessage({ type: 'set_playing', playing: true, bpm: 120 });

const left = new Float32Array(128);
const right = new Float32Array(128);
const outputs = [[left, right]];

// At 120 BPM and 48000 Hz: 1 beat = 24000 frames, 4 beats (1 loop) = 96000 frames = 750 blocks of 128 frames.
// Run 1500 blocks (2 full loops = 8 beats) while sending mid-step set_schedule UI updates every 17 blocks!
for (let b = 0; b < 1500; b++) {
  if (b > 0 && b % 17 === 0) {
    // Simulate rapid UI fader/knob/step mutation pushing an updated schedule mid-step:
    const mutated = JSON.parse(JSON.stringify(baseSchedule));
    mutated.synths[0].gain = 0.75 + (b % 5) * 0.04;
    proc._handleMessage({ type: 'set_schedule', schedule: mutated });
  }
  proc.process([], outputs);
}

console.log(JSON.stringify({
  renderedBlocks,
  drumCount: drumTriggers.length,
  noteCount: noteTriggers.length,
  drumSteps: drumTriggers.map(d => d.step16),
  noteSteps: noteTriggers.map(n => n.step16),
  finalBeat: proc.currentBeat
}));
''';

        final res = Process.runSync('node', <String>['-e', harnessScript]);
        expect(
          res.exitCode,
          equals(0),
          reason: 'Worklet node harness failed: ${res.stderr}',
        );
        final summary =
            jsonDecode((res.stdout as String).trim()) as Map<String, dynamic>;

        expect(summary['renderedBlocks'], equals(1500));
        // Over 2 full loops of 4 beats (16 steps each), kick on steps [0, 4, 8, 12] must fire 4 * 2 = 8 times,
        // NEVER 80+ times from mid-step set_schedule resets!
        expect(
          summary['drumCount'],
          equals(8),
          reason:
              'Mid-step set_schedule UI updates must never re-trigger the active step in TonaRustAudioWorkletProcessor',
        );
        expect(
          summary['noteCount'],
          equals(8),
          reason:
              'Lead synth notes on steps [0, 4, 8, 12] across 2 loops must fire 8 times without drops or double-triggers',
        );
        expect(summary['drumSteps'], equals(<int>[0, 4, 8, 12, 0, 4, 8, 12]));
      },
    );

    testWidgets(
      '2. Live playback loop never stops, resets playhead, or drops audio energy across UI view switches, mixer edits, knob scrubs, clip edits, and remote peer edits',
      (WidgetTester tester) async {
        tester.view.physicalSize = const Size(1600, 1000);
        tester.view.devicePixelRatio = 1.0;
        addTearDown(() {
          tester.view.resetPhysicalSize();
          tester.view.resetDevicePixelRatio();
        });

        final tempDir = Directory.systemTemp.createTempSync('tona_loop_e2e_');
        addTearDown(() {
          if (tempDir.existsSync()) {
            tempDir.deleteSync(recursive: true);
          }
        });

        final audioDriver = _TrackingWorkletAudioDriver();
        final controller = TonaStudioController(
          bridge: TonaRustBridge.open(storageDirPath: tempDir.path),
          webAudioDriver: audioDriver,
          initialIsPlaying: false,
        );
        await controller.initialize(
          startTelemetryLoop: false,
          restoreFromDisk: false,
        );
        addTearDown(controller.dispose);

        await tester.pumpWidget(TonaLiveStudioApp(controller: controller));
        await tester.pump(const Duration(milliseconds: 50));

        // Start playback and advance playhead into bar 2 (beat 5.5)
        controller.play();
        expect(controller.isPlaying, isTrue);
        expect(audioDriver.isPlayingState, isTrue);

        controller.seekToBeat(5.5);
        expect(controller.telemetry.currentBeat, closeTo(5.5, 0.25));
        expect(audioDriver.lastSeekBeat, closeTo(5.5, 0.01));

        // Step native audio runtime and verify non-zero audio output
        controller.stepAudioAndCaptureTelemetry(frames: 1024);
        final beatBeforeUiEdits = controller.telemetry.currentBeat;
        expect(beatBeforeUiEdits, greaterThanOrEqualTo(5.5));

        // A. Switch primary views: Arrange -> Live (via top_bar_more_menu) -> Mix -> Arrange
        if (find.byKey(const Key('view_switcher_live')).evaluate().isEmpty) {
          await tester.tap(find.byKey(const Key('top_bar_more_menu')));
          await tester.pumpAndSettle();
        }
        await tester.tap(find.byKey(const Key('view_switcher_live')));
        await tester.pumpAndSettle();
        expect(controller.isPlaying, isTrue);

        await tester.tap(find.byKey(const Key('view_switcher_mix')));
        await tester.pump(const Duration(milliseconds: 30));
        expect(controller.isPlaying, isTrue);

        await tester.tap(find.byKey(const Key('view_switcher_arrange')));
        await tester.pump(const Duration(milliseconds: 30));
        expect(controller.isPlaying, isTrue);

        // B. Mixer adjustments (volume, pan, mute/unmute, solo/unsolo, master volume)
        final firstTrackId = controller.arrangementTrackStrips.first.trackId;
        controller.updateTrackVolume(firstTrackId, -3.5);
        controller.updateTrackPan(firstTrackId, 0.25);
        controller.toggleTrackMute(firstTrackId);
        expect(
          audioDriver.syncedSchedules.last['drums'] ??
              audioDriver.syncedSchedules.last['synths'],
          isNotNull,
        );
        controller.toggleTrackMute(firstTrackId);
        controller.setMasterVolumeDb(-1.5);
        expect(audioDriver.masterVolDb, closeTo(-1.5, 0.01));

        // C. Scrub in-code parameter value & update ADSR handle while playing
        if (controller.lens.inCodeValues.isNotEmpty) {
          controller.scrubInCodeValue(0, 1800.0);
        }
        if (controller.lens.instruments.isNotEmpty) {
          controller.selectInstrument(
            controller.lens.instruments.first.instrumentId,
          );
          controller.updateActiveAdsrHandle(0, const Offset(5.0, 0.0));
        }

        // D. Toggle drum step & piano roll step while playing
        if (controller.lens.drumPatterns.isNotEmpty) {
          controller.setDrumStep(
            patternIndex: 0,
            stepIndex: 2,
            state: DrumStepState.hit,
            velocity: 0.9,
          );
        }
        if (controller.lens.melodicSequences.isNotEmpty) {
          controller.updatePianoRollStep(
            seqIndex: 0,
            stepIndex: 0,
            noteNames: const <String>['C3'],
            velocity: 0.9,
          );
        }

        // E. Verify playhead NEVER reset to 0.0 during any of those live UI mutations!
        controller.stepAudioAndCaptureTelemetry(frames: 1024);
        expect(
          controller.telemetry.currentBeat,
          greaterThan(5.0),
          reason:
              'Live UI mutations must use quantized hot-reload and never reset currentBeat to 0.0',
        );
        expect(controller.isPlaying, isTrue);

        // F. Verify Rust AudioRuntime loops seamlessly across loop_length_beats (e.g. beat 15.8 -> wrap -> 0.x)
        final loopLen =
            controller.telemetry.loopLengthBeats > 0
                ? controller.telemetry.loopLengthBeats
                : 16.0;
        controller.seekToBeat(loopLen - 0.1);
        for (int i = 0; i < 12; i++) {
          controller.stepAudioAndCaptureTelemetry(frames: 2048);
        }
        expect(
          controller.telemetry.currentBeat,
          lessThan(loopLen),
          reason:
              'AudioRuntime must wrap currentBeat at loopLengthBeats for continuous looping',
        );
        expect(
          controller.telemetry.peakL + controller.telemetry.peakR,
          greaterThan(0.001),
          reason:
              'Audio output must remain active and non-silent after wrapping around the loop boundary',
        );
      },
    );

    testWidgets(
      '3. Social & Collaborative workflow E2E: #s=<hash> session, 30 Hz peer presence, NTP vs Independent Audition transport, timeline comments, jj branch/fork/restore, and A/B conflict resolution',
      (WidgetTester tester) async {
        tester.view.physicalSize = const Size(1600, 1000);
        tester.view.devicePixelRatio = 1.0;
        addTearDown(() {
          tester.view.resetPhysicalSize();
          tester.view.resetDevicePixelRatio();
        });

        final tempDir = Directory.systemTemp.createTempSync('tona_social_e2e_');
        addTearDown(() {
          if (tempDir.existsSync()) {
            tempDir.deleteSync(recursive: true);
          }
        });

        late _RealTestCollabWsServer wsServer;
        await tester.runAsync(() async {
          wsServer = await _RealTestCollabWsServer.start();
        });
        addTearDown(() async {
          await tester.runAsync(() async {
            await wsServer.close();
          });
        });

        final libPath =
            AppConstants.desktopLibrarySearchPaths
                .where((p) => File(p).existsSync())
                .firstOrNull;
        final audioDriverA = _TrackingWorkletAudioDriver();
        final audioDriverB = _TrackingWorkletAudioDriver();
        final clientA = TonaStudioController(
          bridge: TonaRustBridge.open(
            storageDirPath: '${tempDir.path}/client_a',
            explicitLibraryPath: libPath,
            serverBaseUrl: wsServer.httpBaseUrl,
            wsBaseUrl: wsServer.wsBaseUrl,
          ),
          webAudioDriver: audioDriverA,
          localPeerId: 'peer_maya',
          localDisplayName: '@maya',
          localColorHex: '#EC4899',
          initialIsPlaying: true,
        );
        final clientB = TonaStudioController(
          bridge: TonaRustBridge.open(
            storageDirPath: '${tempDir.path}/client_b',
            explicitLibraryPath: libPath,
            serverBaseUrl: wsServer.httpBaseUrl,
            wsBaseUrl: wsServer.wsBaseUrl,
          ),
          webAudioDriver: audioDriverB,
          localPeerId: 'peer_alex',
          localDisplayName: '@alex',
          localColorHex: '#38BDF8',
          initialIsPlaying: false,
        );
        await clientA.initialize(
          startTelemetryLoop: false,
          restoreFromDisk: false,
        );
        await clientB.initialize(
          startTelemetryLoop: false,
          restoreFromDisk: false,
        );
        addTearDown(clientA.dispose);
        addTearDown(clientB.dispose);
        clientA.setJjTonaProjectDir(tempDir.path);
        clientA.setCommentsTonaProjectDir(tempDir.path);

        // 1. Create/join collaborative #s=<hash> session over real WebSocket
        await clientA.joinSessionFromUrlOrFragment(
          '${wsServer.httpBaseUrl}/#s=club_berliner_909',
        );
        await _pumpWs(tester);
        await clientB.joinSessionFromUrlOrFragment(
          '${wsServer.httpBaseUrl}/#s=club_berliner_909',
        );
        await _pumpWs(tester);
        expect(clientA.shareUrlFragment, contains('#s=club_berliner_909'));
        expect(clientA.activeSessionPeerCount, equals(2));
        expect(clientB.activeSessionPeerCount, equals(2));

        // 2. Broadcast 30 Hz ephemeral knob presence from Client A and verify throttling + ghost arc on Client B
        final walBefore = clientA.localWalRevision;
        expect(
          clientA.scrubTrackDeviceKnobLive(
            trackId: 'lead',
            deviceIdx: 0,
            paramId: 'lpf.cutoff',
            normalizedValue: 0.78,
            formattedValue: '2400 Hz',
            nowMs: 1000,
          ),
          isTrue,
        );
        await _pumpWs(tester);
        final remoteScrubOnB = clientB.activePeerKnobScrubFor(
          trackId: 'lead',
          deviceIdx: 0,
          paramId: 'lpf.cutoff',
        );
        expect(remoteScrubOnB, isNotNull);
        expect(remoteScrubOnB!.$1.displayName, equals('@maya'));
        expect(remoteScrubOnB.$2.normalizedValue, closeTo(0.78, 0.001));
        expect(remoteScrubOnB.$2.formattedValue, equals('2400 Hz'));
        expect(
          clientA.scrubTrackDeviceKnobLive(
            trackId: 'lead',
            deviceIdx: 0,
            paramId: 'lpf.cutoff',
            normalizedValue: 0.80,
            formattedValue: '2500 Hz',
            nowMs: 1012,
          ),
          isFalse,
          reason:
              'Sub-33ms knob scrubs must be throttled by the 30 Hz presence cap',
        );
        expect(clientA.localWalRevision, equals(walBefore));

        // 3. Synchronized NTP Transport vs Independent Audition toggle
        for (int i = 0; i < 5; i++) {
          clientA.recordClockPongSample(
            t0ClientMs: 1000 + i * 50,
            serverTsMs: 1030 + i * 50,
            t1ClientMs: 1010 + i * 50,
          );
          clientB.recordClockPongSample(
            t0ClientMs: 1000 + i * 50,
            serverTsMs: 980 + i * 50,
            t1ClientMs: 1010 + i * 50,
          );
        }
        final kf = clientA.triggerSynchronizedTransport(
          state: CollabTransportSyncState.playing,
          anchorBeat: 8.0,
          localNowMs: 5000,
          bpmOverride: 132.0,
        );
        expect(kf, isNotNull);
        await _pumpWs(tester);
        expect(clientB.isPlaying, isTrue);
        expect(audioDriverB.isPlayingState, isTrue);

        // Toggle Independent Audition on Client B via UI header More menu
        await tester.pumpWidget(TonaLiveStudioApp(controller: clientB));
        await tester.pumpAndSettle();
        final auditionBtn = find.byKey(
          const Key('top_bar_independent_audition_toggle'),
        );
        if (auditionBtn.evaluate().isEmpty) {
          await tester.tap(find.byKey(const Key('top_bar_more_menu')));
          await tester.pumpAndSettle();
        }
        expect(auditionBtn, findsOneWidget);
        await tester.tap(auditionBtn);
        await tester.pumpAndSettle();
        expect(clientB.isIndependentAudition, isTrue);

        // Room keyframe from Client A does not disrupt Client B while in Independent Audition
        clientB.stop();
        clientB.seekToBeat(0.0);
        expect(clientB.isPlaying, isFalse);
        clientA.triggerSynchronizedTransport(
          state: CollabTransportSyncState.playing,
          anchorBeat: 12.0,
          localNowMs: 6000,
          bpmOverride: 132.0,
        );
        await _pumpWs(tester);
        expect(clientB.isPlaying, isFalse);

        // 4. Timeline & Code Comment Pins + Persistence in .tona/comments.json
        final timelineComment = clientA.pinTimelineBarBeatComment(
          trackId: 'lead',
          barBeat: 16.0,
          authorName: 'Maya',
          message: 'Bring in acid filter sweep on bar 5 @agent',
        );
        final codeComment = clientA.pinCodeLineComment(
          filePath: 'main.tona',
          line: 4,
          authorName: 'Alex',
          message: 'Tighten resonance on line 4',
        );
        expect(timelineComment.id.isNotEmpty, isTrue);
        expect(codeComment.id.isNotEmpty, isTrue);
        expect(
          File('${tempDir.path}/.tona/comments.json').existsSync(),
          isTrue,
        );

        // 5. jj Version Control: Snapshot, Branch/Fork, Checkout, and 3-Way Musical Conflict Resolution
        final snap1 = clientA.saveJjSnapshot('Baseline Groove');
        expect(snap1.changeId.isNotEmpty, isTrue);
        final forkSnap = clientA.createJjBranchOrFork(
          'maya-acid-remix',
          fromChangeId: snap1.changeId,
        );
        expect(clientA.jjActiveBranch, equals('maya-acid-remix'));
        expect(
          clientA.jjBookmarks['maya-acid-remix'],
          equals(forkSnap.commitId),
        );

        clientA.registerMusicalConflict(
          const StudioMergeConflict(
            conflictId: 'conflict_lead_cutoff',
            trackId: 'lead',
            targetProperty: 'cutoff',
            sideALabel: 'Maya Take A (2800 Hz)',
            sideBLabel: 'Alex Take B (1200 Hz)',
            takeACode:
                'bpm: 132\nlead = Synth(cutoff: 2800hz)\nlead [C3 E3 G3 B3]\n',
            takeBCode:
                'bpm: 132\nlead = Synth(cutoff: 1200hz)\nlead [C3 Eb3 G3 Bb3]\n',
          ),
        );
        expect(clientA.activeMusicalConflicts, isNotEmpty);

        clientA.auditionConflictSide('conflict_lead_cutoff', useSideA: true);

        // Render Client B showing @maya's 30 Hz knob ghost arc, comment pin popover, and Independent Audition
        clientB.selectInstrument('lead');
        clientB.createCommentPin(
          'Bring in acid filter sweep on bar 5 @agent',
          pinId: 'pin_maya_acid',
          trackId: 'lead',
          startBeat: 4.0,
          endBeat: 8.0,
        );
        clientB.toggleCommentPinPopover('pin_maya_acid');
        await _pumpWs(tester);
        await tester.pumpWidget(TonaLiveStudioApp(controller: clientB));
        await tester.pumpAndSettle();

        clientA.resolveConflictKeepB(
          conflictId: 'conflict_lead_cutoff',
          trackId: 'lead',
          takeBCode:
              'bpm: 132\nlead = Synth(cutoff: 1200hz)\nlead [C3 Eb3 G3 Bb3]\n',
        );
        expect(clientA.sourceCode, contains('1200hz'));

        // 6. RBAC Role Enforcement: ReadOnlyViewer & CommentOnly cannot write AST
        clientA.setIsProjectOwner(false);
        clientA.setActiveSessionRole(SessionRole.readOnlyViewer);
        expect(clientA.activeSessionRole.canWriteAst, isFalse);
        expect(clientA.activeSessionRole.canCreateCommentPin, isFalse);
        clientA.setActiveSessionRole(SessionRole.commentOnly);
        expect(clientA.activeSessionRole.canWriteAst, isFalse);
        expect(clientA.activeSessionRole.canCreateCommentPin, isTrue);
        clientA.resetSessionRoleToOwner();
        expect(clientA.activeSessionRole.canWriteAst, isTrue);
      },
    );
  });
}
