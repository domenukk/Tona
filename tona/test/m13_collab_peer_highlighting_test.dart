import 'dart:convert';
import 'dart:io';

import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:tona/src/core/bridge/tona_rust_bridge.dart';
import 'package:tona/src/core/bridge/web_audio/web_audio_driver.dart';
import 'package:tona/src/core/constants/app_constants.dart';
import 'package:tona/src/core/models/studio_models.dart';
import 'package:tona/src/core/store/studio_preferences_store.dart';
import 'package:tona/src/features/studio/live_studio_app_shell.dart';

import 'test_font_loader.dart';
import 'test_starter_fixtures.dart';

class _SilentWebAudioDriver extends WebAudioDriver {
  @override
  bool get usesLookaheadScheduler => false;

  @override
  void init() {}

  @override
  void setLoop(double startBeat, double lengthBeats) {}

  @override
  void loadScript(String source) {}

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
  void playSampleSlice(
    String sampleName, {
    required int sliceIndex,
    int sliceCount = 16,
    double startRatio = 0.0,
    double endRatio = 1.0,
    double durationSec = 0.25,
    double pitchSemitones = 0.0,
    double cutoffHz = 6500.0,
    double resonanceQ = 1.5,
    double velocity = 0.90,
    int repeatCount = 1,
    bool isReversed = false,
    String filterType = 'lowpass',
  }) {}

  @override
  void syncSchedule(String scheduleJson) {}

  @override
  void setPlaying(bool playing, double bpm) {}

  @override
  void seekToBeat(double beat) {}

  @override
  double? getAudioClockBeat() => null;

  @override
  void setBpm(double bpm) {}

  @override
  void setFilterCutoff(double hz) {}

  @override
  void setResonance(double q) {}

  @override
  void setMasterVolumeDb(double db) {}

  @override
  void setSynthParams({
    required double attackMs,
    required double decayMs,
    required double sustain,
    required double releaseMs,
    required double drive,
    required double reverbMix,
  }) {}

  @override
  void setPunchInFx(
    String fxName, {
    required bool active,
    double intensity = 0.75,
  }) {}

  @override
  List<double> getSamplePeaks(String sampleName) => const <double>[];

  @override
  void pickAndUploadAudioFile(
    void Function(String fileName, double durationSec, List<double> peaks)
    onLoaded,
  ) {}
}

class _LaneWorkspaceRoom {
  _LaneWorkspaceRoom(this.sessionHash) {
    files['main.tona'] = kCompactSixTrackGrooveScript;
    files['tracks/kick.tona'] = _starterKick;
    files['tracks/bass.tona'] = _starterBass;
  }

  static const String _starterKick =
      'kick = Drum(#kick, punch: 0.70, decay: 180ms)\n\nmix {\n    kick  0db  pan: 0.0\n}\n\n#drop {\n    kick [x _ _ _  x _ _ _  x _ _ _  x _ _ _]\n}\n';
  static const String _starterBass =
      'bass = Saw(cutoff: 320hz, decay: 220ms)\n    .lpf(1200hz, res: 0.4)\n\nmix {\n    bass  -4db  pan: -0.1\n}\n\n#drop {\n    bass [C2 C2 Eb2 C2  F2 F2 G2 Bb1]\n}\n';

  final String sessionHash;
  final Set<WebSocket> sockets = <WebSocket>{};
  final Map<String, Map<String, dynamic>> peersById =
      <String, Map<String, dynamic>>{};
  final Map<String, String> files = <String, String>{};
  final List<Map<String, dynamic>> surgicalEditLog = <Map<String, dynamic>>[];
  int revision = 1;

  String get source => files['main.tona'] ?? '';

  Map<String, dynamic> toSessionViewJson() => <String, dynamic>{
    'session_hash': sessionHash,
    'share_url_fragment': '#s=$sessionHash',
    'title': 'M13.7 Lane Workspace Session',
    'revision': revision,
    'sha256_hex': 'sha_$revision',
    'source': source,
    'files': Map<String, String>.from(files),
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
        debugPrint('[_LaneWorkspaceRoom] broadcast send error: $err');
      }
    }
  }
}

class _LoopbackLaneCollabWsServer {
  _LoopbackLaneCollabWsServer._(this._server) {
    _server.listen(_handleHttpRequest);
  }

  final HttpServer _server;
  final Map<String, _LaneWorkspaceRoom> _rooms = <String, _LaneWorkspaceRoom>{};

  static Future<_LoopbackLaneCollabWsServer> start() async {
    final server = await HttpServer.bind(InternetAddress.loopbackIPv4, 0);
    return _LoopbackLaneCollabWsServer._(server);
  }

  int get port => _server.port;
  String get httpBaseUrl => 'http://127.0.0.1:$port';
  String get wsBaseUrl => 'ws://127.0.0.1:$port';

  _LaneWorkspaceRoom roomFor(String rawHash) {
    final clean = rawHash.trim().isEmpty ? 'default00001' : rawHash.trim();
    return _rooms.putIfAbsent(clean, () => _LaneWorkspaceRoom(clean));
  }

  Future<void> _handleHttpRequest(HttpRequest req) async {
    final path = req.uri.path;
    if (path.startsWith('/ws/session/') &&
        WebSocketTransformer.isUpgradeRequest(req)) {
      final sessionHash = path.substring('/ws/session/'.length);
      final room = roomFor(sessionHash);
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
    _LaneWorkspaceRoom room,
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
            'last_seen_unix_ms': DateTime.now().millisecondsSinceEpoch,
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
      case 'surgical_edit':
        final op =
            (decoded['op'] as Map<String, dynamic>?) ??
            const <String, dynamic>{};
        room.surgicalEditLog.add(Map<String, dynamic>.from(op));
        final peerId = (op['peer_id'] as String?) ?? 'peer';
        final relPath =
            ((op['relative_path'] as String?)?.trim().isNotEmpty == true)
                ? (op['relative_path'] as String).trim()
                : 'main.tona';
        final startByte = (op['start_byte'] as num?)?.toInt() ?? 0;
        final endByte = (op['end_byte'] as num?)?.toInt() ?? 0;
        final replacement = (op['replacement_text'] as String?) ?? '';
        final description =
            (op['description'] as String?) ?? 'Live surgical edit';
        final prevFileSource = room.files[relPath] ?? '';
        final oldBytes = utf8.encode(prevFileSource);
        final s = startByte.clamp(0, oldBytes.length);
        final e = endByte.clamp(s, oldBytes.length);
        final repBytes = utf8.encode(replacement);
        final newBytes = <int>[
          ...oldBytes.sublist(0, s),
          ...repBytes,
          ...oldBytes.sublist(e),
        ];
        final updatedSource = utf8.decode(newBytes, allowMalformed: true);
        room.files[relPath] = updatedSource;
        room.revision += 1;
        room.broadcast(<String, dynamic>{
          'type': 'edit_applied',
          'relative_path': relPath,
          'revision': room.revision,
          'sha256_hex': 'sha_${room.revision}',
          'author_peer_id': peerId,
          'description': description,
          'rebased_start_byte': s,
          'rebased_end_byte': e,
          'replacement_text': replacement,
          'source': updatedSource,
        });
    }
  }

  Future<void> close() async {
    for (final room in _rooms.values) {
      for (final ws in room.sockets.toList()) {
        try {
          await ws.close();
        } catch (err) {
          debugPrint('[_LoopbackLaneCollabWsServer] close socket error: $err');
        }
      }
      room.sockets.clear();
    }
    await _server.close(force: true);
  }
}

String? _resolveTonaLibPath() {
  for (final rel in AppConstants.desktopLibrarySearchPaths) {
    if (File(rel).existsSync()) return rel;
  }
  return null;
}

void _configureDesktopViewport(WidgetTester tester) {
  tester.view.physicalSize = const Size(2560, 1080);
  tester.view.devicePixelRatio = 1.0;
  addTearDown(() {
    tester.view.resetPhysicalSize();
    tester.view.resetDevicePixelRatio();
  });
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

  group('M13.7 Multi-User Lane Workspace Sync + Peer Highlighting', () {
    testWidgets(
      'M13.7: Two controllers over real loopback WebSocket exchange multi-file surgical_edit ops and typed PeerFocus presence frames for tabs, lanes, clips, device cards, pattern steps, and code lines',
      (WidgetTester tester) async {
        _configureDesktopViewport(tester);

        late _LoopbackLaneCollabWsServer wsServer;
        await tester.runAsync(() async {
          wsServer = await _LoopbackLaneCollabWsServer.start();
        });
        addTearDown(() async {
          await tester.runAsync(() async {
            await wsServer.close();
          });
        });

        final clientA = TonaStudioController(
          bridge: TonaRustBridge.open(
            explicitLibraryPath: _resolveTonaLibPath(),
            serverBaseUrl: wsServer.httpBaseUrl,
            wsBaseUrl: wsServer.wsBaseUrl,
          ),
          webAudioDriver: _SilentWebAudioDriver(),
          preferencesStore: StudioPreferencesStore(
            storage: DefaultPreferencesStorage(storageDir: ''),
          ),
          localPeerId: 'peer_alice',
          localDisplayName: '@alice',
          localColorHex: '#EC4899',
          initialIsPlaying: false,
        );
        final clientB = TonaStudioController(
          bridge: TonaRustBridge.open(
            explicitLibraryPath: _resolveTonaLibPath(),
            serverBaseUrl: wsServer.httpBaseUrl,
            wsBaseUrl: wsServer.wsBaseUrl,
          ),
          webAudioDriver: _SilentWebAudioDriver(),
          preferencesStore: StudioPreferencesStore(
            storage: DefaultPreferencesStorage(storageDir: ''),
          ),
          localPeerId: 'peer_bob',
          localDisplayName: '@bob',
          localColorHex: '#10B981',
          initialIsPlaying: false,
        );
        addTearDown(clientA.dispose);
        addTearDown(clientB.dispose);

        await clientA.initialize(
          startTelemetryLoop: false,
          restoreFromDisk: false,
        );
        await clientB.initialize(
          startTelemetryLoop: false,
          restoreFromDisk: false,
        );
        await clientB.preferencesVm.setUiScale(0.38);

        await clientA.joinSessionFromUrlOrFragment(
          '${wsServer.httpBaseUrl}/#s=m137session01',
        );
        await clientB.joinSessionFromUrlOrFragment(
          '${wsServer.httpBaseUrl}/#s=m137session01',
        );
        await _pumpWs(tester);

        // Both controllers receive the 3-file workspace from SessionState
        expect(
          clientA.trackFileSource('tracks/kick.tona'),
          contains('kick = Drum(#kick, punch: 0.70'),
        );
        expect(
          clientB.trackFileSource('tracks/bass.tona'),
          contains('bass = Saw(cutoff: 320hz'),
        );

        // 1. Controller A edits `tracks/kick.tona` while Controller B edits `tracks/bass.tona` over WS
        clientA.spawnTrackFile('tracks/kick.tona');
        final updatedKick = clientA
            .trackFileSource('tracks/kick.tona')
            .replaceFirst('punch: 0.70', 'punch: 0.92')
            .replaceFirst('punch: 0.7', 'punch: 0.92');
        clientA.broadcastLocalSourceEditOverWsIfNeeded(
          updatedKick,
          relativePath: 'tracks/kick.tona',
        );
        await _pumpWs(tester);

        expect(
          clientB.trackFileSource('tracks/kick.tona'),
          contains('punch: 0.92'),
        );

        clientB.spawnTrackFile('tracks/bass.tona');
        final updatedBass = clientB
            .trackFileSource('tracks/bass.tona')
            .replaceFirst('1200hz', '1850hz')
            .replaceFirst('1.2khz', '1850hz');
        clientB.broadcastLocalSourceEditOverWsIfNeeded(
          updatedBass,
          relativePath: 'tracks/bass.tona',
        );
        await _pumpWs(tester);

        expect(
          clientA.trackFileSource('tracks/bass.tona'),
          contains('.lpf(1850hz, res: 0.4)'),
        );
        final room = wsServer.roomFor('m137session01');
        expect(room.surgicalEditLog.length, greaterThanOrEqualTo(2));
        expect(
          room.surgicalEditLog.any(
            (op) => op['relative_path'] == 'tracks/kick.tona',
          ),
          isTrue,
        );
        expect(
          room.surgicalEditLog.any(
            (op) => op['relative_path'] == 'tracks/bass.tona',
          ),
          isTrue,
        );

        // 2. Controller A broadcasts presence frames with `file: 'tracks/bass.tona'`, selectionRange, and each PeerFocusState variant:
        //    (a) Lane focus on 'bass'
        final sentLane = clientA.broadcastLocalPresenceFrame(
          file: 'tracks/bass.tona',
          cursorLine: 2,
          cursorCol: 5,
          selectionRange: const (2, 4),
          focus: const PeerFocusState.lane('bass'),
          nowMs: 2000,
        );
        expect(sentLane, isTrue);
        await _pumpWs(tester);

        expect(clientB.peersInFile('tracks/bass.tona'), hasLength(1));
        expect(clientB.peersInFile('tracks/kick.tona'), isEmpty);
        expect(clientB.peersFocusingLane('bass'), hasLength(1));
        expect(clientB.peersOnCodeLine('tracks/bass.tona', 2), hasLength(1));
        expect(clientB.peersOnCodeLine('tracks/bass.tona', 3), hasLength(1));
        expect(clientB.peersOnCodeLine('tracks/bass.tona', 8), isEmpty);

        //    (b) Clip focus on ('bass', startBeat: 4.0)
        final sentClip = clientA.broadcastLocalPresenceFrame(
          file: 'tracks/bass.tona',
          cursorLine: 9,
          cursorCol: 1,
          focus: const PeerFocusState.clip('bass', 4.0),
          nowMs: 2050,
        );
        expect(sentClip, isTrue);
        await _pumpWs(tester);

        expect(clientB.peersFocusingClip('bass', startBeat: 4.0), hasLength(1));
        expect(clientB.peersFocusingClip('bass', startBeat: 8.0), isEmpty);

        //    (c) Device focus on ('bass', slot: 1) and Param focus on ('bass', slot: 1, 'cutoff')
        final sentDevice = clientA.broadcastLocalPresenceFrame(
          file: 'tracks/bass.tona',
          cursorLine: 2,
          cursorCol: 10,
          focus: const PeerFocusState.device('bass', 1),
          nowMs: 2100,
        );
        expect(sentDevice, isTrue);
        await _pumpWs(tester);

        expect(clientB.peersFocusingDevice('bass', 1), hasLength(1));
        expect(clientB.peersFocusingDevice('bass', 0), isEmpty);

        final sentParam = clientA.broadcastLocalPresenceFrame(
          file: 'tracks/bass.tona',
          cursorLine: 2,
          cursorCol: 10,
          focus: const PeerFocusState.param('bass', 1, 'cutoff'),
          activeKnobDrag: const ActiveKnobScrubState(
            trackId: 'lead',
            deviceIdx: 0,
            paramId: 'lpf.cutoff',
            normalizedValue: 0.76,
            formattedValue: '2400 Hz',
          ),
          nowMs: 2150,
        );
        expect(sentParam, isTrue);
        await _pumpWs(tester);

        expect(clientB.peersFocusingDevice('bass', 1), hasLength(1));
        expect(clientB.peersFocusingParam('bass', 1, 'cutoff'), hasLength(1));

        //    (d) PatternStep focus by Controller B on ('kick', 'drop', 4) in `tracks/kick.tona`
        final sentStep = clientB.broadcastLocalPresenceFrame(
          file: 'tracks/kick.tona',
          cursorLine: 8,
          cursorCol: 14,
          focus: const PeerFocusState.patternStep('kick', 'drop', 4),
          nowMs: 2200,
        );
        expect(sentStep, isTrue);
        await _pumpWs(tester);

        expect(clientA.peersInFile('tracks/kick.tona'), hasLength(1));
        expect(
          clientA.peersFocusingPatternStep('kick', 'drop', 4),
          hasLength(1),
        );
        expect(clientA.peersFocusingPatternStep('kick', 'drop', 5), isEmpty);

        // 3. Mount Controller B's studio shell and verify peer badge + ghost arc rendering
        clientA.broadcastLocalPresenceFrame(
          file: 'tracks/lead.tona',
          cursorLine: 1,
          cursorCol: 1,
          focus: const PeerFocusState.lane('lead'),
          selectedTrackId: 'lead',
          activeKnobDrag: const ActiveKnobScrubState(
            trackId: 'lead',
            deviceIdx: 0,
            paramId: 'lpf.cutoff',
            normalizedValue: 0.76,
            formattedValue: '2400 Hz',
          ),
          nowMs: 2300,
        );
        await _pumpWs(tester);

        clientB.spawnTrackFile('main.tona');
        clientB.setCodeDrawerVisible(false);
        clientB.selectInstrument('lead');
        await _pumpWs(tester);

        await tester.pumpWidget(TonaLiveStudioApp(controller: clientB));
        await tester.pumpAndSettle();

        expect(find.byKey(const Key('track_peer_badges_lead')), findsOneWidget);
        expect(
          find.byKey(const Key('track_peer_avatar_badge_lead_peer_alice')),
          findsOneWidget,
        );
        await tester.tap(find.byKey(BottomDetailTrayKeys.tabDevices));
        await tester.pumpAndSettle();
        final ghostArcFinder = find.byKey(
          const Key('peer_knob_ghost_arc_lead.lpf.cutoff'),
        );
        expect(ghostArcFinder, findsOneWidget);
        final customPaint = tester.widget<CustomPaint>(ghostArcFinder);
        final painter = customPaint.painter! as PeerKnobGhostArcPainter;
        expect(painter.peerGhostValue, closeTo(0.76, 1e-4));
        expect(painter.peerGhostColor, equals(const Color(0xFFEC4899)));
      },
    );
  });
}
