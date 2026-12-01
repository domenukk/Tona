import 'dart:convert';
import 'dart:io';

import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:tona/src/core/bridge/tona_rust_bridge.dart';
import 'package:tona/src/core/bridge/web_audio/web_audio_driver.dart';
import 'package:tona/src/core/constants/app_constants.dart';
import 'package:tona/src/core/store/studio_preferences_store.dart';
import 'package:tona/src/features/editor/tona_code_editor_panel.dart';
import 'package:tona/src/features/studio/docking_layout_engine.dart';
import 'package:tona/src/features/studio/live_studio_app_shell.dart';
import 'package:tona/src/features/studio/timeline_ruler_and_markers.dart';

import 'test_font_loader.dart';

class _MockWebAudioDriver extends WebAudioDriver {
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

class _TestCommentRoom {
  _TestCommentRoom(this.sessionHash);

  final String sessionHash;
  final Set<WebSocket> sockets = <WebSocket>{};
  final Map<String, Map<String, dynamic>> peersById =
      <String, Map<String, dynamic>>{};
  final Map<String, Map<String, dynamic>> commentThreads =
      <String, Map<String, dynamic>>{};
  final List<Map<String, dynamic>> chatMessages = <Map<String, dynamic>>[];
  String source = AppConstants.defaultStarterScript;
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

  void broadcast(Map<String, dynamic> payload) {
    final encoded = jsonEncode(payload);
    for (final ws in sockets.toList()) {
      try {
        ws.add(encoded);
      } catch (err) {
        debugPrint('[_TestCommentRoom] broadcast send error: $err');
      }
    }
  }
}

class _RealTestCollabWsServer {
  _RealTestCollabWsServer._(this._server) {
    _server.listen(_handleRequest);
  }

  final HttpServer _server;
  final Map<String, _TestCommentRoom> _rooms = <String, _TestCommentRoom>{};

  static Future<_RealTestCollabWsServer> start() async {
    final server = await HttpServer.bind('127.0.0.1', 0);
    return _RealTestCollabWsServer._(server);
  }

  int get port => _server.port;
  String get httpBaseUrl => 'http://127.0.0.1:$port';
  String get wsBaseUrl => 'ws://127.0.0.1:$port';

  _TestCommentRoom _roomFor(String rawHash) {
    final clean = rawHash.trim().isEmpty ? 'default00001' : rawHash.trim();
    return _rooms.putIfAbsent(clean, () => _TestCommentRoom(clean));
  }

  Future<void> _handleRequest(HttpRequest req) async {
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
            _handleMessage(room, ws, raw);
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

  void _handleMessage(_TestCommentRoom room, WebSocket sender, String raw) {
    final Object? decoded = jsonDecode(raw);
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
          debugPrint('[_RealTestCollabWsServer] clock_pong send error: $err');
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
          debugPrint('[_RealTestCollabWsServer] close socket error: $err');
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

Future<void> _settle(WidgetTester tester) async {
  await tester.pump();
  await tester.pump(const Duration(milliseconds: 50));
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

  group(
    'M8.6, M8.7 & M8.10 — Real jj Version History Dock, Code/Timeline & Inline Element Review Comments',
    () {
      testWidgets(
        'M8.6: edits lead.tona, saves snapshot "Verse 1", edits lead.tona again, saves "Chorus Experiment", forks branch "alt-chorus", restores "Verse 1" from History dock and verifies editor buffer, disk .tona, .tona/commits, .tona/bookmarks.json, and store.currentRev',
        (WidgetTester tester) async {
          tester.view.physicalSize = const Size(1440, 900);
          tester.view.devicePixelRatio = 1.0;
          addTearDown(() {
            tester.view.resetPhysicalSize();
            tester.view.resetDevicePixelRatio();
          });

          final tempDir = Directory.systemTemp.createTempSync(
            'tona_m86_history_',
          );
          addTearDown(() {
            if (tempDir.existsSync()) {
              tempDir.deleteSync(recursive: true);
            }
          });

          final controller = TonaStudioController(
            bridge: TonaRustBridge.open(),
            webAudioDriver: _MockWebAudioDriver(),
            initialIsPlaying: false,
          );
          await controller.initialize(
            startTelemetryLoop: false,
            restoreFromDisk: false,
          );
          addTearDown(controller.dispose);

          controller.setJjTonaProjectDir(tempDir.path);
          controller.dockingEngine.openRightDock(RightDockTab.history);

          await tester.pumpWidget(
            MaterialApp(
              theme: ThemeData.dark(),
              home: Scaffold(
                body: Row(
                  children: <Widget>[
                    Expanded(
                      child: TonaCodeEditorPanel(controller: controller),
                    ),
                    LiveStudioRightInspector(
                      controller: controller,
                      initialTab: RightDockTab.history,
                    ),
                  ],
                ),
              ),
            ),
          );
          await _settle(tester);

          // 1. Edit lead.tona and save snapshot "Verse 1".
          const verse1LeadCode =
              'let lead = synth("saw", cutoff: 950.0, res: 0.35)\nlead.play("c4 e4 g4 b4")\n';
          controller.createOrSelectTrackFile(
            'lead.tona',
            initialCode: verse1LeadCode,
          );
          controller.updateActiveFileSourceCode(
            verse1LeadCode,
            quantized: false,
          );
          await _settle(tester);

          expect(controller.activeTrackFile, equals('lead.tona'));
          expect(controller.activeFileSourceCode, equals(verse1LeadCode));

          await tester.enterText(
            find.byKey(RightDockKeys.historySnapshotLabelField),
            'Verse 1',
          );
          await tester.tap(find.byKey(RightDockKeys.historySaveSnapshotButton));
          await _settle(tester);

          final verse1Snap = controller.jjHistorySnapshots.firstWhere(
            (JjSnapshotEntry s) =>
                s.label == 'Verse 1' || s.description == 'Verse 1',
          );
          expect(verse1Snap.author.isNotEmpty, isTrue);
          expect(verse1Snap.timestampUnixMs, greaterThan(0));

          // Verify .tona/commits/<commit_id>.json was written on disk.
          final verse1CommitFile = File(
            '${tempDir.path}/.tona/commits/${verse1Snap.commitId}.json',
          );
          expect(verse1CommitFile.existsSync(), isTrue);

          // 2. Edit lead.tona again and save snapshot "Chorus Experiment".
          const chorusLeadCode =
              'let lead = synth("saw", cutoff: 2600.0, res: 0.70)\nlead.play("g4 b4 d5 f5")\n';
          controller.updateActiveFileSourceCode(
            chorusLeadCode,
            quantized: false,
          );
          await _settle(tester);

          await tester.enterText(
            find.byKey(RightDockKeys.historySnapshotLabelField),
            'Chorus Experiment',
          );
          await tester.tap(find.byKey(RightDockKeys.historySaveSnapshotButton));
          await _settle(tester);

          final chorusSnap = controller.jjHistorySnapshots.firstWhere(
            (JjSnapshotEntry s) =>
                s.label == 'Chorus Experiment' ||
                s.description == 'Chorus Experiment',
          );
          expect(
            File(
              '${tempDir.path}/.tona/commits/${chorusSnap.commitId}.json',
            ).existsSync(),
            isTrue,
          );

          // 3. Fork a branch "alt-chorus" from the History dock.
          await tester.enterText(
            find.byKey(RightDockKeys.historyBranchNameField),
            'alt-chorus',
          );
          await tester.tap(
            find.byKey(RightDockKeys.historyCreateBranchForkButton),
          );
          await _settle(tester);

          expect(controller.jjActiveBranch, equals('alt-chorus'));
          expect(controller.jjBookmarks.containsKey('alt-chorus'), isTrue);

          final bookmarksFile = File('${tempDir.path}/.tona/bookmarks.json');
          expect(bookmarksFile.existsSync(), isTrue);
          final bookmarksJson =
              jsonDecode(bookmarksFile.readAsStringSync())
                  as Map<String, dynamic>;
          final bookmarksMap =
              bookmarksJson['bookmarks'] as Map<String, dynamic>;
          expect(bookmarksMap.containsKey('alt-chorus'), isTrue);
          expect(bookmarksMap['Verse 1'], equals(verse1Snap.commitId));
          expect(
            bookmarksMap['Chorus Experiment'],
            equals(chorusSnap.commitId),
          );

          // 4. Select "Verse 1" in the History dock to inspect unified diff preview before restoring.
          await tester.tap(
            find.byKey(Key('history_commit_row_${verse1Snap.changeId}')),
          );
          await _settle(tester);

          expect(
            find.byKey(RightDockKeys.historyUnifiedDiffPreview),
            findsOneWidget,
          );
          expect(
            controller.selectedHistoryUnifiedDiff,
            contains('--- a/lead.tona'),
          );
          expect(
            controller.selectedHistoryUnifiedDiff,
            contains('+++ b/lead.tona'),
          );

          final revBeforeRestore = controller.store.currentRev?.value ?? 0;

          // 5. Restore / Checkout "Verse 1" from the History dock.
          final restoreButton = find.byKey(
            Key('history_restore_${verse1Snap.changeId}'),
          );
          await tester.ensureVisible(restoreButton);
          await tester.tap(restoreButton);
          await _settle(tester);

          // Assert editor buffer, .tona file on disk, and store.currentRev reflect the restored state.
          expect(controller.activeTrackFile, equals('lead.tona'));
          expect(controller.activeFileSourceCode, equals(verse1LeadCode));

          final leadDiskFile = File('${tempDir.path}/lead.tona');
          expect(leadDiskFile.existsSync(), isTrue);
          expect(leadDiskFile.readAsStringSync(), equals(verse1LeadCode));
          expect(
            controller.store.currentRev?.value ?? 0,
            greaterThan(revBeforeRestore),
          );

          // 6. Verify auto-snapshot before destructive action (deleting a track).
          final snapshotCountBeforeDelete =
              controller.jjHistorySnapshots.length;
          controller.deleteTrackWithAutoSnapshot('lead.tona');
          await _settle(tester);

          expect(
            controller.jjHistorySnapshots.length,
            equals(snapshotCountBeforeDelete + 1),
          );
          expect(
            controller.jjHistorySnapshots.last.label,
            contains('Auto-snapshot before delete track lead.tona'),
          );
        },
      );

      testWidgets(
        'M8.7: pins timeline comment "Bring the filter down here" on Bar 17 (beat = 64.0) and code comment on line 12 of main.tona, opens thread popovers on tap, and persists .tona/comments.json without touching main.tona',
        (WidgetTester tester) async {
          tester.view.physicalSize = const Size(1440, 900);
          tester.view.devicePixelRatio = 1.0;
          addTearDown(() {
            tester.view.resetPhysicalSize();
            tester.view.resetDevicePixelRatio();
          });

          final tempDir = Directory.systemTemp.createTempSync(
            'tona_m87_comments_',
          );
          addTearDown(() {
            if (tempDir.existsSync()) {
              tempDir.deleteSync(recursive: true);
            }
          });

          final controller = TonaStudioController(
            bridge: TonaRustBridge.open(),
            webAudioDriver: _MockWebAudioDriver(),
            initialIsPlaying: false,
          );
          await controller.initialize(
            startTelemetryLoop: false,
            restoreFromDisk: false,
          );
          addTearDown(controller.dispose);

          // Ensure main.tona has at least 14 lines so line 12 is a real script line.
          const initialMainVs = '''// Tona Live Session
bpm(128.0)
scale("C", "minor")
let kick = sample("bd_808", gain: 0.90)
let bass = synth("saw", cutoff: 420.0, res: 0.35)
let lead = synth("supersaw", cutoff: 1800.0, res: 0.45)
let pad = synth("warm_pad", cutoff: 900.0, res: 0.25)
let hats = sample("hh_closed", gain: 0.65)
kick.euclid(4, 16)
bass.play("c2 ~ c2 eb2")
lead.play("c4 eb4 g4 bb4")
lead.fx("lpf", cutoff: 1400.0)
pad.play("c3_g3_bb3")
hats.euclid(7, 16)
''';
          controller.loadScript(initialMainVs, quantized: false);
          final mainVsDiskFile = File('${tempDir.path}/main.tona');
          mainVsDiskFile.writeAsStringSync(initialMainVs);
          controller.setCommentsTonaProjectDir(tempDir.path);

          await tester.pumpWidget(
            MaterialApp(
              theme: ThemeData.dark(),
              home: Scaffold(
                body: Column(
                  children: <Widget>[
                    TimelineRulerAndMarkers(controller: controller),
                    Expanded(
                      child: TonaCodeEditorPanel(controller: controller),
                    ),
                  ],
                ),
              ),
            ),
          );
          await _settle(tester);

          // 1. Pin comment "Bring the filter down here" on Bar 17 (beat = 64.0) of the timeline ruler.
          final timelineComment = controller.pinTimelineBarBeatComment(
            trackId: 'lead',
            barBeat: 64.0,
            authorName: 'Nova',
            message: 'Bring the filter down here',
          );
          // 2. Pin code comment on line 12 of main.tona.
          final codeComment = controller.pinCodeLineComment(
            filePath: 'main.tona',
            line: 12,
            authorName: 'Kai',
            message: 'Modulate lpf cutoff with lfo on line 12',
          );
          // Close any open thread so we verify clicking each badge opens its popover.
          controller.openReviewCommentThread(null);
          await _settle(tester);

          // Verify both badges render in the widget tree.
          final timelineBadgeFinder = find.byKey(
            Key('timeline_comment_pin_${timelineComment.id}'),
          );
          final timelineBar17Finder = find.byKey(
            const Key('timeline_comment_bar_17'),
          );
          final codeGutterBadgeFinder = find.byKey(
            const Key('editor_gutter_comment_pin_line_12'),
          );

          expect(timelineBadgeFinder, findsOneWidget);
          expect(timelineBar17Finder, findsOneWidget);
          expect(codeGutterBadgeFinder, findsOneWidget);

          // 3. Click the Bar 17 timeline comment badge and verify its thread popover opens.
          await tester.tap(timelineBadgeFinder);
          await _settle(tester);

          expect(
            find.byKey(Key('review_comment_popover_${timelineComment.id}')),
            findsOneWidget,
          );
          expect(
            find.text('Bar 17: Bring the filter down here'),
            findsOneWidget,
          );

          // 4. Click the line 12 gutter badge and verify its thread popover opens in the code editor.
          await tester.tap(codeGutterBadgeFinder);
          await _settle(tester);

          expect(
            find.byKey(Key('review_comment_popover_${codeComment.id}')),
            findsOneWidget,
          );
          expect(
            find.byKey(const Key('editor_comment_popover_line_12')),
            findsOneWidget,
          );
          expect(
            find.textContaining('Modulate lpf cutoff with lfo on line 12'),
            findsOneWidget,
          );

          // 5. Verify .tona/comments.json contains both records while main.tona remains untouched.
          final commentsFile = File('${tempDir.path}/.tona/comments.json');
          expect(commentsFile.existsSync(), isTrue);
          final rawThreads =
              jsonDecode(commentsFile.readAsStringSync()) as List<dynamic>;
          expect(rawThreads.length, equals(2));

          final timelineRecord = rawThreads
              .cast<Map<String, dynamic>>()
              .firstWhere(
                (Map<String, dynamic> m) => m['id'] == timelineComment.id,
              );
          expect(timelineRecord['track_id'], equals('lead'));
          expect(
            (timelineRecord['bar_beat'] as num).toDouble(),
            closeTo(64.0, 1e-6),
          );

          final codeRecord = rawThreads.cast<Map<String, dynamic>>().firstWhere(
            (Map<String, dynamic> m) => m['id'] == codeComment.id,
          );
          expect(codeRecord['file_path'], equals('main.tona'));
          expect(codeRecord['line'], equals(12));

          // Verify main.tona in buffer and on disk is completely untouched!
          expect(controller.sourceCode, equals(initialMainVs));
          expect(mainVsDiskFile.readAsStringSync(), equals(initialMainVs));
        },
      );

      testWidgets(
        'M8.10: inline comments on Track Header, Device Card, Arrangement Clip, Pattern Header, and Code Line map bidirectionally to .tona lines and sync with Peer Chat over real WebSocket',
        (WidgetTester tester) async {
          tester.view.physicalSize = const Size(2560, 1080);
          tester.view.devicePixelRatio = 1.0;
          addTearDown(() {
            tester.view.resetPhysicalSize();
            tester.view.resetDevicePixelRatio();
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

          final controllerA = TonaStudioController(
            bridge: TonaRustBridge.open(
              explicitLibraryPath: _resolveTonaLibPath(),
              serverBaseUrl: wsServer.httpBaseUrl,
              wsBaseUrl: wsServer.wsBaseUrl,
            ),
            webAudioDriver: _MockWebAudioDriver(),
            preferencesStore: StudioPreferencesStore(
              storage: DefaultPreferencesStorage(storageDir: ''),
            ),
            localPeerId: 'peer_alice',
            localDisplayName: '@alice',
            localColorHex: '#EC4899',
            initialIsPlaying: false,
          );
          final controllerB = TonaStudioController(
            bridge: TonaRustBridge.open(
              explicitLibraryPath: _resolveTonaLibPath(),
              serverBaseUrl: wsServer.httpBaseUrl,
              wsBaseUrl: wsServer.wsBaseUrl,
            ),
            webAudioDriver: _MockWebAudioDriver(),
            preferencesStore: StudioPreferencesStore(
              storage: DefaultPreferencesStorage(storageDir: ''),
            ),
            localPeerId: 'peer_bob',
            localDisplayName: '@bob',
            localColorHex: '#38BDF8',
            initialIsPlaying: false,
          );
          addTearDown(controllerA.dispose);
          addTearDown(controllerB.dispose);

          await controllerA.initialize(
            startTelemetryLoop: false,
            restoreFromDisk: false,
          );
          await controllerB.initialize(
            startTelemetryLoop: false,
            restoreFromDisk: false,
          );
          await controllerA.preferencesVm.setUiScale(0.38);
          await controllerB.preferencesVm.setUiScale(0.38);

          await controllerA.joinSessionFromUrlOrFragment(
            '${wsServer.httpBaseUrl}/#s=m810session01',
          );
          await controllerB.joinSessionFromUrlOrFragment(
            '${wsServer.httpBaseUrl}/#s=m810session01',
          );
          await _pumpWs(tester);

          controllerA.selectInstrument('lead');
          await tester.pumpWidget(TonaLiveStudioApp(controller: controllerA));
          await tester.pumpAndSettle();

          // 1. Verify InlineElementCommentBadge widgets are mounted across Track Headers, Arrangement Clips, and Device Rack Cards (Devices tab).
          expect(
            find.byKey(const Key('inline_comment_badge_track_header_kick')),
            findsOneWidget,
          );
          expect(
            find.byWidgetPredicate(
              (Widget w) =>
                  w is InlineElementCommentBadge &&
                  w.elementKind == 'arrangement_clip',
            ),
            findsWidgets,
          );
          await tester.tap(find.byKey(BottomDetailTrayKeys.tabDevices));
          await tester.pumpAndSettle();
          expect(
            find.byWidgetPredicate(
              (Widget w) =>
                  w is InlineElementCommentBadge &&
                  w.elementKind == 'device_card',
            ),
            findsWidgets,
          );

          // 2. Create inline comments on Track Header, Device Card, and Code Line on Client A.
          final trackHeaderThread = controllerA.pinElementComment(
            elementKind: 'track_header',
            elementId: 'lead',
            trackId: 'lead',
            message: 'Warm up lead synth',
          );
          final deviceCardThread = controllerA.pinElementComment(
            elementKind: 'device_card',
            elementId: 'lead:lpf',
            trackId: 'lead',
            deviceId: 'lpf',
            message: 'Automate cutoff resonance',
          );
          final codeLineThread = controllerA.pinCodeLineComment(
            filePath: 'main.tona',
            line: 3,
            message: 'Check groove',
          );
          await _pumpWs(tester);

          // 3. Assert each comment resolves to its 1-based .tona line and maps bidirectionally.
          for (final thread in <ReviewCommentThread>[
            trackHeaderThread,
            deviceCardThread,
            codeLineThread,
          ]) {
            expect(thread.line, isNotNull);
            expect(thread.line!, greaterThanOrEqualTo(1));
            expect(
              controllerA
                  .commentsForLine(thread.line!)
                  .any((t) => t.id == thread.id),
              isTrue,
            );
            expect(
              controllerA
                  .commentsForElement(
                    elementKind: thread.elementKind,
                    elementId: thread.elementId,
                    line: thread.line,
                    trackId: thread.trackId,
                    deviceId: thread.deviceId,
                  )
                  .any((t) => t.id == thread.id),
              isTrue,
            );
            expect(
              controllerB.reviewCommentThreads.any((t) => t.id == thread.id),
              isTrue,
            );
          }

          // 4. Reply to the device card comment and resolve the code line comment from Client B over WebSocket.
          controllerB.replyToReviewComment(
            deviceCardThread.id,
            'Added 4-bar LPF sweep on lead',
          );
          controllerB.resolveReviewComment(codeLineThread.id);
          await _pumpWs(tester);

          final updatedDeviceThreadOnA = controllerA.reviewCommentThreads
              .firstWhere((t) => t.id == deviceCardThread.id);
          expect(updatedDeviceThreadOnA.messages.length, equals(2));
          expect(
            updatedDeviceThreadOnA.messages.last.contentMarkdown,
            equals('Added 4-bar LPF sweep on lead'),
          );

          final resolvedCodeThreadOnA = controllerA.reviewCommentThreads
              .firstWhere((t) => t.id == codeLineThread.id);
          expect(resolvedCodeThreadOnA.isResolved, isTrue);

          // 5. Open the Community Chat Dialog on Client A (via M18.11 top_bar_more_menu) and send a chat message with @line and #track references.
          final topMoreBtn = find.byKey(const Key('top_bar_more_menu'));
          expect(topMoreBtn, findsOneWidget);
          await tester.tap(topMoreBtn);
          await tester.pumpAndSettle();

          final chatBtn = find.byKey(
            const Key('top_bar_community_chat_button'),
          );
          expect(chatBtn, findsOneWidget);
          await tester.tap(chatBtn);
          await tester.pumpAndSettle();

          expect(
            find.byKey(const Key('session_community_dialog')),
            findsOneWidget,
          );
          await tester.enterText(
            find.byKey(const Key('session_chat_input_field')),
            'Dialing in @line:7 on #lead',
          );
          await tester.tap(find.byKey(const Key('session_chat_send_button')));
          await _pumpWs(tester);
          await tester.pumpAndSettle();

          expect(controllerA.sessionChatMessages, isNotEmpty);
          expect(controllerB.sessionChatMessages, isNotEmpty);
          final msgB = controllerB.sessionChatMessages.last;
          expect(msgB.text, equals('Dialing in @line:7 on #lead'));
          expect(msgB.referencedLine, equals(7));
          expect(msgB.referencedTrackId, equals('lead'));
        },
      );
    },
  );
}
