import 'dart:convert';
import 'dart:io';

import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:tona/src/core/bridge/tona_rust_bridge.dart';
import 'package:tona/src/core/bridge/web_audio/web_audio_driver.dart';
import 'package:tona/src/core/constants/app_constants.dart';
import 'package:tona/src/core/icons/tona_icons.dart';
import 'package:tona/src/core/models/studio_preferences_models.dart';
import 'package:tona/src/core/store/studio_preferences_store.dart';
import 'package:tona/src/features/studio/live_studio_app_shell.dart';
import 'package:tona/src/features/visualizers_and_collab/inline_element_comment_popover.dart';
import 'package:tona/src/features/visualizers_and_collab/visualizers_collab_and_agent_panel.dart';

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

class _TestSessionRoom {
  _TestSessionRoom(this.sessionHash);

  final String sessionHash;
  final Set<WebSocket> sockets = <WebSocket>{};
  final Map<String, Map<String, dynamic>> peersById =
      <String, Map<String, dynamic>>{};
  final Map<String, Map<String, dynamic>> commentThreads =
      <String, Map<String, dynamic>>{};
  final List<Map<String, dynamic>> chatMessages = <Map<String, dynamic>>[];
  String source = kCompactSixTrackGrooveScript;
  int revision = 1;

  Map<String, dynamic> toSessionViewJson() => <String, dynamic>{
    'session_hash': sessionHash,
    'share_url_fragment': '#s=$sessionHash',
    'title': 'Live Studio Session',
    'revision': revision,
    'sha256_hex': 'sha_$revision',
    'source': source,
    'peers': peersById.values.toList(),
    'history': const <Map<String, dynamic>>[],
    'comment_threads': commentThreads.values.toList(),
    'chat_messages': chatMessages,
  };

  void broadcast(Map<String, dynamic> payload, {WebSocket? exclude}) {
    final encoded = jsonEncode(payload);
    for (final ws in sockets.toList()) {
      if (ws == exclude) continue;
      try {
        ws.add(encoded);
      } catch (err) {
        debugPrint('ws broadcast warning: $err');
      }
    }
  }

  List<Map<String, dynamic>> rebaseComments(
    List<int> oldBytes,
    int startByte,
    int endByte,
    String replacement,
  ) {
    int editEndLine = 1;
    for (int i = 0; i < endByte && i < oldBytes.length; i++) {
      if (oldBytes[i] == 0x0A) editEndLine++;
    }
    int removedNewlines = 0;
    for (int i = startByte; i < endByte && i < oldBytes.length; i++) {
      if (oldBytes[i] == 0x0A) removedNewlines++;
    }
    int addedNewlines = 0;
    for (int i = 0; i < replacement.length; i++) {
      if (replacement.codeUnitAt(i) == 0x0A) addedNewlines++;
    }
    final delta = addedNewlines - removedNewlines;
    if (delta == 0) return const <Map<String, dynamic>>[];
    final updated = <Map<String, dynamic>>[];
    for (final thread in commentThreads.values) {
      final line = (thread['line'] as num?)?.toInt();
      if (line != null && line > editEndLine) {
        final nextLine = (line + delta).clamp(1, 100000);
        thread['line'] = nextLine;
        final anchor = thread['anchor'];
        if (anchor is Map<String, dynamic> && anchor['type'] == 'code_span') {
          anchor['start_line'] = nextLine;
          anchor['end_line'] = nextLine;
        }
        updated.add(thread);
      }
    }
    return updated;
  }
}

/// Real loopback `HttpServer` + RFC 6455 `WebSocketTransformer` session hub (`M8.11`).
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
      case 'clock_ping':
        final t0 = (decoded['t0_client_ms'] as num?)?.toInt() ?? 0;
        final now = DateTime.now().millisecondsSinceEpoch;
        try {
          sender.add(
            jsonEncode(<String, dynamic>{
              'type': 'clock_pong',
              't0_client_ms': t0,
              'server_ts_ms': now,
              't1_client_ms': now,
            }),
          );
        } catch (err) {
          debugPrint('clock_pong send warning: $err');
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
      case 'surgical_edit':
        final op =
            (decoded['op'] as Map<String, dynamic>?) ??
            const <String, dynamic>{};
        final peerId = (op['peer_id'] as String?) ?? 'peer';
        final startByte = (op['start_byte'] as num?)?.toInt() ?? 0;
        final endByte = (op['end_byte'] as num?)?.toInt() ?? 0;
        final replacement = (op['replacement_text'] as String?) ?? '';
        final description =
            (op['description'] as String?) ?? 'Live surgical edit';
        final oldBytes = utf8.encode(room.source);
        final s = startByte.clamp(0, oldBytes.length);
        final e = endByte.clamp(s, oldBytes.length);
        final repBytes = utf8.encode(replacement);
        final newBytes = <int>[
          ...oldBytes.sublist(0, s),
          ...repBytes,
          ...oldBytes.sublist(e),
        ];
        room.source = utf8.decode(newBytes, allowMalformed: true);
        room.revision += 1;
        final rebasedThreads = room.rebaseComments(oldBytes, s, e, replacement);
        room.broadcast(<String, dynamic>{
          'type': 'edit_applied',
          'revision': room.revision,
          'sha256_hex': 'sha_${room.revision}',
          'author_peer_id': peerId,
          'description': description,
          'rebased_start_byte': s,
          'rebased_end_byte': e,
          'replacement_text': replacement,
          'source': room.source,
        });
        for (final thread in rebasedThreads) {
          room.broadcast(<String, dynamic>{
            'type': 'comment_thread_updated',
            'thread': thread,
          });
        }
      case 'create_comment_pin':
        final thread = decoded['thread'];
        if (thread is Map<String, dynamic>) {
          final id = (thread['id'] as String?) ?? '';
          if (id.isNotEmpty) {
            final copy = Map<String, dynamic>.from(thread);
            room.commentThreads[id] = copy;
            room.broadcast(<String, dynamic>{
              'type': 'comment_thread_updated',
              'thread': copy,
            });
          }
        }
      case 'reply_comment_thread':
        final threadId = (decoded['thread_id'] as String?) ?? '';
        final existing = room.commentThreads[threadId];
        if (existing != null) {
          final msgs =
              ((existing['messages'] as List<dynamic>?) ?? <dynamic>[])
                  .toList();
          msgs.add(<String, dynamic>{
            'id': (decoded['reply_id'] as String?) ?? 'reply_1',
            'author_peer_id': (decoded['author_peer_id'] as String?) ?? '',
            'author_name': (decoded['author_name'] as String?) ?? 'Peer',
            'content_markdown': (decoded['content_markdown'] as String?) ?? '',
            'timestamp_ms': (decoded['timestamp_ms'] as num?)?.toInt() ?? 0,
            'mentioned_peer_ids': const <String>[],
          });
          existing['messages'] = msgs;
          room.broadcast(<String, dynamic>{
            'type': 'comment_thread_updated',
            'thread': existing,
          });
        }
      case 'resolve_comment_thread':
        final threadId = (decoded['thread_id'] as String?) ?? '';
        final existing = room.commentThreads[threadId];
        if (existing != null) {
          existing['status'] = 'resolved';
          room.broadcast(<String, dynamic>{
            'type': 'comment_thread_updated',
            'thread': existing,
          });
        }
      case 'send_chat_message':
        final message = decoded['message'];
        if (message is Map<String, dynamic>) {
          final copy = Map<String, dynamic>.from(message);
          room.chatMessages.add(copy);
          room.broadcast(<String, dynamic>{
            'type': 'chat_message_broadcast',
            'message': copy,
          });
        }
    }
  }

  Future<void> close() async {
    for (final room in _rooms.values) {
      for (final ws in room.sockets.toList()) {
        try {
          await ws.close();
        } catch (err) {
          debugPrint('ws close warning: $err');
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

  group('M8.1, M8.3, M8.4 & M8.9/M8.10 Real Multi-Client WebSocket Sync', () {
    testWidgets(
      'M8.1: Clicking Share connects /ws/session/<id>, creates http://<host>:<port>/#s=<id>, and joining shows 2 peers in both top bars over real WebSocket',
      (WidgetTester tester) async {
        _configureDesktopViewport(tester);

        late _RealTestCollabWsServer wsServer;
        await tester.runAsync(() async {
          wsServer = await _RealTestCollabWsServer.start();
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
          localPeerId: 'peer_alice',
          localDisplayName: '@alice',
          localColorHex: '#38BDF8',
          initialIsPlaying: false,
        );
        final clientB = TonaStudioController(
          bridge: TonaRustBridge.open(
            explicitLibraryPath: _resolveTonaLibPath(),
            serverBaseUrl: wsServer.httpBaseUrl,
            wsBaseUrl: wsServer.wsBaseUrl,
          ),
          webAudioDriver: _SilentWebAudioDriver(),
          localPeerId: 'peer_bob',
          localDisplayName: '@bob',
          localColorHex: '#F59E0B',
          initialIsPlaying: false,
        );
        addTearDown(clientA.dispose);
        addTearDown(clientB.dispose);

        await clientA.initialize(
          startTelemetryLoop: false,
          restoreFromDisk: false,
        );
        clientA.loadScript(kCompactSixTrackGrooveScript, quantized: false);
        await clientB.initialize(
          startTelemetryLoop: false,
          restoreFromDisk: false,
        );
        clientB.loadScript(kCompactSixTrackGrooveScript, quantized: false);
        clientA.createOrJoinSession(sessionHash: 'm81session01');

        await tester.pumpWidget(TonaLiveStudioApp(controller: clientA));
        await tester.pumpAndSettle();

        // Tap Share in Client A's top bar More menu
        await tester.tap(find.byKey(const Key('top_bar_more_menu')));
        await tester.pumpAndSettle();
        final shareBtn = find.byKey(AppConstants.sessionHashPillKey);
        expect(shareBtn, findsOneWidget);
        await tester.tap(shareBtn);
        await tester.pumpAndSettle();

        expect(clientA.isWsSessionConnected, isTrue);
        expect(
          clientA.connectedWsSessionPath,
          equals('/ws/session/m81session01'),
        );
        expect(
          clientA.lastCopiedShareUrl,
          equals('${wsServer.httpBaseUrl}/#s=m81session01'),
        );
        expect(
          clientA.preferences.collab.backendMode,
          isNot(equals(StudioBackendMode.localOfflineOnly)),
        );

        // Close the modal dialog on Client A
        Navigator.of(tester.element(find.byType(CollabSessionDialog))).pop();
        await tester.pumpAndSettle();

        // Client B opens the copied #s=<session_id> URL and connects over real WebSocket
        final joinedId = await clientB.joinSessionFromUrlOrFragment(
          clientA.lastCopiedShareUrl!,
        );
        await _pumpWs(tester);

        expect(joinedId, equals('m81session01'));
        expect(
          clientB.connectedWsSessionPath,
          equals('/ws/session/m81session01'),
        );
        expect(clientA.activeSessionPeerCount, equals(2));
        expect(clientB.activeSessionPeerCount, equals(2));

        // Open Community Chat via Client A's top bar More menu and verify both synced peers & remote avatar
        await tester.tap(find.byKey(const Key('top_bar_more_menu')));
        await tester.pumpAndSettle();
        await tester.tap(
          find.byKey(const Key('top_bar_community_chat_button')),
        );
        await tester.pumpAndSettle();
        expect(
          find.byKey(const Key('session_peer_avatar_peer_alice')),
          findsOneWidget,
        );
        expect(
          find.byKey(const Key('session_peer_avatar_peer_bob')),
          findsOneWidget,
        );
        expect(find.textContaining('@bob'), findsWidgets);
        Navigator.of(
          tester.element(find.byKey(const Key('session_community_dialog'))),
        ).pop();
        await tester.pumpAndSettle();

        // Pump Client B's studio and verify its Community Chat shows both peers + @alice avatar
        await tester.pumpWidget(TonaLiveStudioApp(controller: clientB));
        await tester.pumpAndSettle();
        await tester.tap(find.byKey(const Key('top_bar_more_menu')));
        await tester.pumpAndSettle();
        await tester.tap(
          find.byKey(const Key('top_bar_community_chat_button')),
        );
        await tester.pumpAndSettle();
        expect(
          find.byKey(const Key('session_peer_avatar_peer_alice')),
          findsOneWidget,
        );
        expect(
          find.byKey(const Key('session_peer_avatar_peer_bob')),
          findsOneWidget,
        );
        expect(find.textContaining('@alice'), findsWidgets);
      },
    );

    testWidgets(
      'M8.3: Ephemeral 30 Hz presence renders peer avatar badges on TrackHeaderColumn and colored PeerKnobGhostArc on lead.lpf.cutoff over real WebSocket',
      (WidgetTester tester) async {
        _configureDesktopViewport(tester);

        late _RealTestCollabWsServer wsServer;
        await tester.runAsync(() async {
          wsServer = await _RealTestCollabWsServer.start();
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
        clientA.loadScript(kCompactSixTrackGrooveScript, quantized: false);
        await clientB.initialize(
          startTelemetryLoop: false,
          restoreFromDisk: false,
        );
        clientB.loadScript(kCompactSixTrackGrooveScript, quantized: false);
        await clientB.preferencesVm.setUiScale(0.38);
        await clientA.joinSessionFromUrlOrFragment(
          '${wsServer.httpBaseUrl}/#s=m83session02',
        );
        await clientB.joinSessionFromUrlOrFragment(
          '${wsServer.httpBaseUrl}/#s=m83session02',
        );
        await _pumpWs(tester);

        final walBefore = clientA.localWalRevision;

        // Client A scrubs lead.lpf.cutoff at t = 1000 ms (emitted immediately)
        final emitted1 = clientA.scrubTrackDeviceKnobLive(
          trackId: 'lead',
          deviceIdx: 0,
          paramId: 'lpf.cutoff',
          normalizedValue: 0.78,
          formattedValue: '2400 Hz',
          nowMs: 1000,
        );
        expect(emitted1, isTrue);

        // Sub-33ms frame at t = 1010 ms is throttled (30 Hz cap)
        final emitted2 = clientA.scrubTrackDeviceKnobLive(
          trackId: 'lead',
          deviceIdx: 0,
          paramId: 'lpf.cutoff',
          normalizedValue: 0.80,
          formattedValue: '2500 Hz',
          nowMs: 1010,
        );
        expect(emitted2, isFalse);

        // Frame after 33ms window at t = 1035 ms is emitted over WebSocket
        final emitted3 = clientA.scrubTrackDeviceKnobLive(
          trackId: 'lead',
          deviceIdx: 0,
          paramId: 'lpf.cutoff',
          normalizedValue: 0.82,
          formattedValue: '2640 Hz',
          nowMs: 1035,
        );
        expect(emitted3, isTrue);
        await _pumpWs(tester);

        expect(
          clientA.localWalRevision,
          equals(walBefore),
          reason:
              'Ephemeral 30 Hz presence frames must never advance durable WAL revisions',
        );

        clientB.setCodeDrawerVisible(false);
        clientB.selectInstrument('lead');
        await _pumpWs(tester);

        await tester.pumpWidget(TonaLiveStudioApp(controller: clientB));
        await tester.pumpAndSettle();

        // Verify peer avatar badge on 'lead' track header inside mounted TonaLiveStudioApp
        expect(find.byKey(const Key('track_peer_badges_lead')), findsOneWidget);
        expect(
          find.byKey(const Key('track_peer_avatar_badge_lead_peer_alice')),
          findsOneWidget,
        );
        expect(find.byKey(const Key('track_peer_badges_kick')), findsNothing);

        // Switch bottom detail tray to Devices tab to inspect HardwareDeviceRackStrip knobs
        await tester.tap(find.byKey(BottomDetailTrayKeys.tabDevices));
        await tester.pumpAndSettle();

        // Verify colored ghost arc and peer badge on Client B's lead.lpf.cutoff knob in HardwareDeviceRackStrip
        final ghostArcFinder = find.byKey(
          const Key('peer_knob_ghost_arc_lead.lpf.cutoff'),
        );
        final ghostBadgeFinder = find.byKey(
          const Key('peer_knob_ghost_badge_lead.lpf.cutoff'),
        );
        expect(ghostArcFinder, findsOneWidget);
        expect(ghostBadgeFinder, findsOneWidget);
        expect(find.text('@alice · 2640 Hz'), findsOneWidget);

        final customPaint = tester.widget<CustomPaint>(ghostArcFinder);
        final painter = customPaint.painter! as PeerKnobGhostArcPainter;
        expect(painter.peerGhostValue, closeTo(0.82, 1e-4));
        expect(painter.peerGhostColor, equals(const Color(0xFFEC4899)));
      },
    );

    testWidgets(
      'M8.4: NTP clock offset compensation (< 10 ms skew) and 1-click Independent Audition toggle in top header over real WebSocket',
      (WidgetTester tester) async {
        _configureDesktopViewport(tester);

        late _RealTestCollabWsServer wsServer;
        await tester.runAsync(() async {
          wsServer = await _RealTestCollabWsServer.start();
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
          localPeerId: 'peer_alice',
          localDisplayName: '@alice',
          localColorHex: '#38BDF8',
          initialIsPlaying: false,
        );
        final clientB = TonaStudioController(
          bridge: TonaRustBridge.open(
            explicitLibraryPath: _resolveTonaLibPath(),
            serverBaseUrl: wsServer.httpBaseUrl,
            wsBaseUrl: wsServer.wsBaseUrl,
          ),
          webAudioDriver: _SilentWebAudioDriver(),
          localPeerId: 'peer_bob',
          localDisplayName: '@bob',
          localColorHex: '#F59E0B',
          initialIsPlaying: false,
        );
        addTearDown(clientA.dispose);
        addTearDown(clientB.dispose);

        await clientA.initialize(
          startTelemetryLoop: false,
          restoreFromDisk: false,
        );
        clientA.loadScript(kCompactSixTrackGrooveScript, quantized: false);
        await clientB.initialize(
          startTelemetryLoop: false,
          restoreFromDisk: false,
        );
        clientB.loadScript(kCompactSixTrackGrooveScript, quantized: false);
        await clientA.joinSessionFromUrlOrFragment(
          '${wsServer.httpBaseUrl}/#s=m84session03',
        );
        await clientB.joinSessionFromUrlOrFragment(
          '${wsServer.httpBaseUrl}/#s=m84session03',
        );
        await _pumpWs(tester);

        // Calibrate 8-sample NTP clock offset estimators:
        // Client A has +40 ms offset; Client B has -60 ms offset (with 1 outlier spike).
        for (int i = 0; i < 8; i++) {
          final spikeA = i == 3 ? 400 : 0;
          clientA.recordClockPongSample(
            t0ClientMs: 1000 + i * 100,
            serverTsMs: 1050 + i * 100 + spikeA,
            t1ClientMs: 1020 + i * 100,
          );
          final spikeB = i == 5 ? -500 : 0;
          clientB.recordClockPongSample(
            t0ClientMs: 1000 + i * 100,
            serverTsMs: 950 + i * 100 + spikeB,
            t1ClientMs: 1020 + i * 100,
          );
        }
        expect(clientA.ntpClockEstimator.medianOffsetMs, closeTo(40.0, 1e-6));
        expect(clientB.ntpClockEstimator.medianOffsetMs, closeTo(-60.0, 1e-6));

        // Mount Client A and verify pressing Space triggers synchronized transport on Client B over WebSocket
        await tester.pumpWidget(TonaLiveStudioApp(controller: clientA));
        await tester.pumpAndSettle();
        await tester.sendKeyEvent(LogicalKeyboardKey.space);
        await _pumpWs(tester);
        expect(clientA.isPlaying, isTrue);
        expect(clientB.isPlaying, isTrue);

        // At true server time T_server = 5000 ms (Client A local = 4960 ms), Client A starts playback at beat 4.0 (120 BPM).
        final kf = clientA.triggerSynchronizedTransport(
          state: CollabTransportSyncState.playing,
          anchorBeat: 4.0,
          localNowMs: 4960,
          bpmOverride: 120.0,
        );
        expect(kf, isNotNull);
        expect(kf!.anchorServerMs, equals(5000));
        await _pumpWs(tester);

        // Client B receives the keyframe 20 ms later at T_server = 5020 ms (Client B local = 5080 ms).
        final applied = clientB.receiveRoomTransportKeyframe(
          kf,
          localNowMs: 5080,
        );
        expect(applied, isTrue);
        expect(clientB.isPlaying, isTrue);

        // Expected beat at T_server = 5020 ms is 4.0 + (20 / 60000) * 120 = 4.04 beats.
        final skewMs = CollabTransportKeyframe.beatSkewMs(
          clientB.transport.playheadBeat,
          4.04,
          120.0,
        );
        expect(skewMs, lessThan(10.0));

        // Render Client B's studio top header and toggle 1-click Independent Audition inside More menu
        await tester.pumpWidget(TonaLiveStudioApp(controller: clientB));
        await tester.pumpAndSettle();

        await tester.tap(find.byKey(const Key('top_bar_more_menu')));
        await tester.pumpAndSettle();
        final auditionToggle = find.byKey(
          const Key('top_bar_independent_audition_toggle'),
        );
        expect(auditionToggle, findsOneWidget);
        expect(
          find.descendant(
            of: auditionToggle,
            matching: find.byWidgetPredicate(
              (Widget w) => w is TonaSvgIcon && w.icon == TonaIcon.link,
            ),
          ),
          findsOneWidget,
        );

        await tester.tap(auditionToggle);
        await _pumpWs(tester);
        await tester.pumpAndSettle();

        expect(clientB.isIndependentAudition, isTrue);
        await tester.tap(find.byKey(const Key('top_bar_more_menu')));
        await tester.pumpAndSettle();
        expect(
          find.descendant(
            of: auditionToggle,
            matching: find.byWidgetPredicate(
              (Widget w) => w is TonaSvgIcon && w.icon == TonaIcon.headphones,
            ),
          ),
          findsOneWidget,
        );
        await tester.tapAt(const Offset(10, 10));
        await tester.pumpAndSettle();

        // Client B stops and seeks locally while in Independent Audition; Client A must keep playing unaffected
        final stopBtn = find.byKey(AppConstants.stopButtonKey);
        await tester.tap(stopBtn);
        await tester.pump();

        expect(clientB.isPlaying, isFalse);
        expect(clientA.isPlaying, isTrue);

        // Room keyframe from Client A transmitted over WebSocket is ignored by Client B while in Independent Audition
        final roomSeekKf = clientA.triggerSynchronizedTransport(
          state: CollabTransportSyncState.playing,
          anchorBeat: 12.0,
          localNowMs: 6000,
          bpmOverride: 120.0,
        );
        await _pumpWs(tester);
        expect(roomSeekKf, isNotNull);
        expect(clientB.isPlaying, isFalse);
        expect(clientB.transport.playheadBeat, closeTo(0.0, 1e-4));

        // Clicking Independent Audition toggle again re-locks Client B to the session transport
        await tester.tap(find.byKey(const Key('top_bar_more_menu')));
        await tester.pumpAndSettle();
        await tester.tap(auditionToggle);
        await tester.pumpAndSettle();
        expect(clientB.isIndependentAudition, isFalse);
        expect(clientB.isPlaying, isTrue);
        expect(clientB.transport.playheadBeat, greaterThanOrEqualTo(12.0));

        // Direct calls to pause(), play(), seekToBeat(), and stop() on Client A automatically broadcast
        // CollabTransportKeyframe over WebSocket to Client B when connected and not in Independent Audition.
        clientA.pause();
        await _pumpWs(tester);
        expect(clientB.isPlaying, isFalse);

        clientA.seekToBeat(8.0);
        await _pumpWs(tester);
        expect(clientB.transport.playheadBeat, closeTo(8.0, 0.25));

        clientA.play();
        await _pumpWs(tester);
        expect(clientB.isPlaying, isTrue);

        clientA.stop();
        await _pumpWs(tester);
        expect(clientB.isPlaying, isFalse);
        expect(clientB.transport.playheadBeat, closeTo(0.0, 1e-4));
      },
    );

    testWidgets(
      'M8.9 & M8.10: Real-time surgical_edit code sync, RemoteActiveEditPill highlight, and live Peer Chat sync over real WebSocket',
      (WidgetTester tester) async {
        _configureDesktopViewport(tester);

        late _RealTestCollabWsServer wsServer;
        await tester.runAsync(() async {
          wsServer = await _RealTestCollabWsServer.start();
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
          localColorHex: '#38BDF8',
          initialIsPlaying: false,
        );
        addTearDown(clientA.dispose);
        addTearDown(clientB.dispose);

        await clientA.initialize(
          startTelemetryLoop: false,
          restoreFromDisk: false,
        );
        clientA.loadScript(kCompactSixTrackGrooveScript, quantized: false);
        await clientB.initialize(
          startTelemetryLoop: false,
          restoreFromDisk: false,
        );
        clientB.loadScript(kCompactSixTrackGrooveScript, quantized: false);
        await clientB.preferencesVm.setUiScale(0.38);
        await clientA.joinSessionFromUrlOrFragment(
          '${wsServer.httpBaseUrl}/#s=m89session04',
        );
        await clientB.joinSessionFromUrlOrFragment(
          '${wsServer.httpBaseUrl}/#s=m89session04',
        );
        await _pumpWs(tester);

        await tester.pumpWidget(TonaLiveStudioApp(controller: clientB));
        await tester.pumpAndSettle();

        // Client A edits main.tona via loadScript -> transmits surgical_edit over real WebSocket -> Client B receives edit_applied
        final editedScript = clientA.sourceCode.replaceFirst(
          clientA.sourceCode.contains('cutoff: 7.4khz')
              ? 'cutoff: 7.4khz'
              : (clientA.sourceCode.contains('cutoff: 12.5khz')
                  ? 'cutoff: 12.5khz'
                  : (clientA.sourceCode.contains('cutoff: 8.8khz')
                      ? 'cutoff: 8.8khz'
                      : (clientA.sourceCode.contains('cutoff: 2.3khz')
                          ? 'cutoff: 2.3khz'
                          : (clientA.sourceCode.contains('cutoff: 18khz')
                              ? 'cutoff: 18khz'
                              : (clientA.sourceCode.contains('cutoff: 1.45khz')
                                  ? 'cutoff: 1.45khz'
                                  : 'cutoff: 1450.hz'))))),
          'cutoff: 2.48khz',
        );
        clientA.loadScript(editedScript, quantized: false);
        await _pumpWs(tester);
        await tester.pumpAndSettle();

        expect(clientB.sourceCode, contains('2.48khz'));
        expect(clientB.lastRemoteEdit, isNotNull);
        expect(clientB.lastRemoteEdit!.peerId, equals('peer_alice'));
        expect(find.byType(RemoteActiveEditPill), findsWidgets);
        expect(
          find.byKey(const Key('remote_active_edit_pill_lead')),
          findsOneWidget,
        );

        // Client A sends a live peer chat message referencing @line:7 and #lead over WebSocket
        final sentMsg = clientA.sendSessionChatMessage(
          'Check @line:7 on #lead',
        );
        expect(sentMsg.referencedLine, equals(7));
        expect(sentMsg.referencedTrackId, equals('lead'));
        await _pumpWs(tester);

        expect(clientB.sessionChatMessages, isNotEmpty);
        final receivedMsg = clientB.sessionChatMessages.last;
        expect(receivedMsg.text, equals('Check @line:7 on #lead'));
        expect(receivedMsg.authorPeerId, equals('peer_alice'));
        expect(receivedMsg.referencedLine, equals(7));
        expect(receivedMsg.referencedTrackId, equals('lead'));
      },
    );
  });
}
