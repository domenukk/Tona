import 'dart:convert';
import 'dart:io';

import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:tona/src/core/bridge/tona_rust_bridge.dart';
import 'package:tona/src/core/bridge/web_audio/web_audio_driver.dart';
import 'package:tona/src/core/constants/app_constants.dart';
import 'package:tona/src/core/store/studio_preferences_store.dart';
import 'package:tona/src/features/studio/live_studio_app_shell.dart';

import 'test_font_loader.dart';

class _RecordingWebAudioDriver extends WebAudioDriver
    implements WebAudioDriverNodeParameterSink {
  final Map<String, double> nodeParams = <String, double>{};
  double? lastFilterCutoffHz;
  double? lastResonanceQ;
  double? lastLoopStartBeat;
  double? lastLoopLengthBeats;
  double? lastAttackMs;
  double? lastDecayMs;
  double? lastSustain;
  double? lastReleaseMs;
  String? lastLoadedScript;

  @override
  bool get usesLookaheadScheduler => false;

  @override
  void init() {}

  @override
  void setLoop(double startBeat, double lengthBeats) {
    lastLoopStartBeat = startBeat;
    lastLoopLengthBeats = lengthBeats;
  }

  @override
  void loadScript(String source) {
    lastLoadedScript = source;
  }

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
  void setFilterCutoff(double hz) {
    lastFilterCutoffHz = hz;
  }

  @override
  void setResonance(double q) {
    lastResonanceQ = q;
  }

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
  }) {
    lastAttackMs = attackMs;
    lastDecayMs = decayMs;
    lastSustain = sustain;
    lastReleaseMs = releaseMs;
  }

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

  @override
  void setNodeParameter(String nodeName, String paramName, double value) {
    nodeParams['$nodeName.$paramName'] = value;
  }
}

class _M94SessionRoom {
  _M94SessionRoom(this.sessionHash);

  final String sessionHash;
  final Set<WebSocket> sockets = <WebSocket>{};
  final Map<String, Map<String, dynamic>> peersById =
      <String, Map<String, dynamic>>{};
  final List<Map<String, dynamic>> history = <Map<String, dynamic>>[];
  final List<Map<String, dynamic>> receivedUpdateCursors =
      <Map<String, dynamic>>[];
  final List<Map<String, dynamic>> receivedPresenceFrames =
      <Map<String, dynamic>>[];
  String source = AppConstants.defaultStarterScript;
  int revision = 1;

  Map<String, dynamic> toSessionViewJson() => <String, dynamic>{
    'session_hash': sessionHash,
    'share_url_fragment': '#s=$sessionHash',
    'title': 'M9.4 Studio Session',
    'revision': revision,
    'sha256_hex': 'sha_$revision',
    'source': source,
    'peers': peersById.values.toList(),
    'history': history,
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
        debugPrint('ws broadcast warning: $err');
      }
    }
  }
}

class _M94LoopbackWsHub {
  _M94LoopbackWsHub._(this._server) {
    _server.listen(_handleHttpRequest);
  }

  final HttpServer _server;
  final Map<String, _M94SessionRoom> _rooms = <String, _M94SessionRoom>{};

  static Future<_M94LoopbackWsHub> start() async {
    final server = await HttpServer.bind('127.0.0.1', 0);
    return _M94LoopbackWsHub._(server);
  }

  int get port => _server.port;
  String get httpBaseUrl => 'http://127.0.0.1:$port';
  String get wsBaseUrl => 'ws://127.0.0.1:$port';

  _M94SessionRoom roomFor(String rawHash) {
    final clean = rawHash.trim().isEmpty ? 'default00001' : rawHash.trim();
    return _rooms.putIfAbsent(clean, () => _M94SessionRoom(clean));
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

  static String _buildUnifiedDiff(String oldSrc, String newSrc) {
    final oldLines = oldSrc.split('\n');
    final newLines = newSrc.split('\n');
    final buf = StringBuffer(
      '--- a/main.tona\n+++ b/main.tona\n@@ -1,${oldLines.length} +1,${newLines.length} @@\n',
    );
    for (final l in oldLines) {
      if (!newLines.contains(l)) buf.writeln('-$l');
    }
    for (final l in newLines) {
      if (!oldLines.contains(l)) buf.writeln('+$l');
    }
    return buf.toString().trimRight();
  }

  void _handleClientMessage(
    _M94SessionRoom room,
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
      case 'update_cursor':
        room.receivedUpdateCursors.add(Map<String, dynamic>.from(decoded));
        final peerId = (decoded['peer_id'] as String?) ?? '';
        final existing = room.peersById[peerId];
        if (existing != null) {
          existing['cursor_byte'] =
              (decoded['cursor_byte'] as num?)?.toInt() ?? 0;
          existing['active_section'] = decoded['active_section'];
          existing['active_instrument'] = decoded['active_instrument'];
          existing['last_seen_unix_ms'] = DateTime.now().millisecondsSinceEpoch;
        }
        room.broadcast(<String, dynamic>{
          'type': 'peer_presence_updated',
          'peers': room.peersById.values.toList(),
        });
      case 'presence_frame':
        final frame = decoded['frame'];
        if (frame is Map<String, dynamic>) {
          room.receivedPresenceFrames.add(Map<String, dynamic>.from(frame));
          room.broadcast(<String, dynamic>{
            'type': 'presence_frame_broadcast',
            'frame': frame,
          }, exclude: sender);
        }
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
        final oldSource = room.source;
        final oldBytes = utf8.encode(oldSource);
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
        final jjChangeId = 'jjchg_rev${room.revision}';
        final jjCommitId = 'jjcmt_sha256_${room.revision}';
        final jjDiff = _buildUnifiedDiff(oldSource, room.source);
        final histEntry = <String, dynamic>{
          'revision': room.revision,
          'sha256_hex': 'sha_${room.revision}',
          'author_peer_id': peerId,
          'timestamp_unix_ms': DateTime.now().millisecondsSinceEpoch,
          'description': description,
          'edit_start_byte': s,
          'edit_end_byte': e,
          'replacement_len': repBytes.length,
          'source_snapshot': room.source,
          'jj_change_id': jjChangeId,
          'jj_commit_id': jjCommitId,
          'jj_unified_diff': jjDiff,
        };
        room.history.add(histEntry);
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
          'jj_change_id': jjChangeId,
          'jj_commit_id': jjCommitId,
          'jj_unified_diff': jjDiff,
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
          debugPrint('clock_pong send warning: $err');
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
  final envPath = Platform.environment['TONALANG_LIB_PATH'];
  if (envPath != null && envPath.isNotEmpty && File(envPath).existsSync()) {
    return File(envPath).absolute.path;
  }
  final expectedExt =
      Platform.isWindows
          ? '.dll'
          : Platform.isMacOS
          ? '.dylib'
          : '.so';
  final candidates = <String>[
    if (Platform.isLinux) '/tmp/libtonalang_server.so',
    ...AppConstants.desktopLibrarySearchPaths.where(
      (p) => p.endsWith(expectedExt),
    ),
  ];
  for (final rel in candidates) {
    if (File(rel).existsSync()) return File(rel).absolute.path;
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

int _lineIndexContaining(String src, String needle) {
  final lines = src.split('\n');
  for (int i = 0; i < lines.length; i++) {
    if (lines[i].contains(needle)) return i + 1;
  }
  return 1;
}

int _byteOffsetOfLine(String src, int line1Based) {
  if (line1Based <= 1 || src.isEmpty) return 0;
  int currentLine = 1;
  for (int i = 0; i < src.length; i++) {
    if (src.codeUnitAt(i) == 0x0A && ++currentLine == line1Based) {
      return i + 1;
    }
  }
  return 0;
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
    'M9.4 — Bi-Directional UI <-> Script Cursor, WebSocket jj Diff Ingest & 2D Device Controls',
    () {
      testWidgets(
        '(1) & (2) Bi-directional selection between UI elements (Track, Clip, Melodic Sequence, Drum Pattern, Sample Chop) and TonaCodeEditorPanel cursor + WebSocket update_cursor & presence_frame broadcast',
        (WidgetTester tester) async {
          _configureDesktopViewport(tester);

          late _M94LoopbackWsHub wsHub;
          await tester.runAsync(() async {
            wsHub = await _M94LoopbackWsHub.start();
          });
          addTearDown(() async {
            await tester.runAsync(() async {
              await wsHub.close();
            });
          });

          const script = '''bpm: 128
root: C3
scale: #minor

kick = DrumMachine(kit: #909)
sub = PolySynth(waveform: #saw, cutoff: 420.hz, resonance: 0.45)
lead = PolySynth(waveform: #square, cutoff: 1800.hz, resonance: 0.35)
amen = Sample("amen_break_168bpm.wav").slice(16)

section #intro (bars: 4) {
  kick.euclid(hits: 4, steps: 16)
  sub.play([C2 _ C2 Eb2])
  lead.play([C4 Eb4 G4 Bb4])
  amen.play([0 1 2 3 4 5 6 7])
}
''';

          final room = wsHub.roomFor('m94cursor01');
          room.source = script;

          final clientA = TonaStudioController(
            bridge: TonaRustBridge.open(
              explicitLibraryPath: _resolveTonaLibPath(),
              serverBaseUrl: wsHub.httpBaseUrl,
              wsBaseUrl: wsHub.wsBaseUrl,
            ),
            webAudioDriver: _RecordingWebAudioDriver(),
            preferencesStore: StudioPreferencesStore(
              storage: DefaultPreferencesStorage(storageDir: ''),
            ),
            initialScript: script,
            localPeerId: 'peer_alice',
            localDisplayName: '@alice',
            localColorHex: '#EC4899',
            initialIsPlaying: false,
          );
          final clientB = TonaStudioController(
            bridge: TonaRustBridge.open(
              explicitLibraryPath: _resolveTonaLibPath(),
              serverBaseUrl: wsHub.httpBaseUrl,
              wsBaseUrl: wsHub.wsBaseUrl,
            ),
            webAudioDriver: _RecordingWebAudioDriver(),
            preferencesStore: StudioPreferencesStore(
              storage: DefaultPreferencesStorage(storageDir: ''),
            ),
            initialScript: script,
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
          await clientB.initialize(
            startTelemetryLoop: false,
            restoreFromDisk: false,
          );
          clientA.loadScript(script, quantized: false);
          clientB.loadScript(script, quantized: false);
          await clientA.preferencesVm.setUiScale(0.38);
          await clientB.preferencesVm.setUiScale(0.38);

          await clientA.joinSessionFromUrlOrFragment(
            '${wsHub.httpBaseUrl}/#s=m94cursor01',
          );
          await clientB.joinSessionFromUrlOrFragment(
            '${wsHub.httpBaseUrl}/#s=m94cursor01',
          );
          await _pumpWs(tester);

          await tester.pumpWidget(
            TonaLiveStudioApp(controller: clientA, initialShowCodeEditor: true),
          );
          await tester.pumpAndSettle();

          final textFieldFinder = find.byKey(
            AppConstants.codeEditorTextFieldKey,
          );
          expect(textFieldFinder, findsOneWidget);
          TextField editorTextField() =>
              tester.widget<TextField>(textFieldFinder);

          // 1a. Select Track ('lead') -> moves activeLineNumber, cursorByteOffset, TextField selection, and broadcasts to Peer B.
          final leadDeclLine = _lineIndexContaining(
            clientA.sourceCode,
            'lead = PolySynth',
          );
          clientA.selectInstrument('lead');
          await tester.pump();
          await _pumpWs(tester);

          expect(clientA.selectedInstrumentId, equals('lead'));
          expect(clientA.activeLineNumber, equals(leadDeclLine));
          expect(clientA.cursorByteOffset, greaterThan(0));
          expect(
            editorTextField().controller!.selection.baseOffset,
            equals(clientA.cursorByteOffset),
          );
          expect(room.receivedUpdateCursors, isNotEmpty);
          expect(
            room.receivedUpdateCursors.last['active_instrument'],
            equals('lead'),
          );
          expect(
            room.receivedUpdateCursors.last['cursor_byte'],
            equals(clientA.cursorByteOffset),
          );
          expect(
            clientB.peerPresenceFramesByPeer['peer_alice']?.cursorLine,
            equals(leadDeclLine),
          );
          expect(
            clientB.peerPresenceFramesByPeer['peer_alice']?.selectedTrackId,
            equals('lead'),
          );

          // 1b. Select Melodic Sequence -> moves cursor to sequence .play(...) line and broadcasts to Peer B.
          expect(clientA.lens.melodicSequences, isNotEmpty);
          final subSeqIdx = clientA.lens.melodicSequences.indexWhere(
            (s) => s.instrumentId == 'sub',
          );
          final targetSeqIdx = subSeqIdx >= 0 ? subSeqIdx : 0;
          final expectedSeq = clientA.lens.melodicSequences[targetSeqIdx];
          clientA.selectMelodicSequence(targetSeqIdx);
          await tester.pump();
          await _pumpWs(tester);

          expect(clientA.selectedMelodicSequenceIndex, equals(targetSeqIdx));
          expect(
            clientA.selectedInstrumentId,
            equals(expectedSeq.instrumentId),
          );
          expect(clientA.activeLineNumber, equals(expectedSeq.arraySpan.line));
          expect(
            editorTextField().controller!.selection.baseOffset,
            equals(clientA.cursorByteOffset),
          );
          expect(
            clientB.peerPresenceFramesByPeer['peer_alice']?.cursorLine,
            equals(expectedSeq.arraySpan.line),
          );

          // 1c. Select Drum Pattern -> moves cursor to kick.euclid(...) line and broadcasts to Peer B.
          expect(clientA.lens.drumPatterns, isNotEmpty);
          final expectedDrum = clientA.lens.drumPatterns.first;
          clientA.selectDrumPattern(0);
          await tester.pump();
          await _pumpWs(tester);

          expect(clientA.selectedDrumPatternIndex, equals(0));
          expect(
            clientA.selectedInstrumentId,
            equals(expectedDrum.instrumentId),
          );
          expect(clientA.activeLineNumber, equals(expectedDrum.callSpan.line));
          expect(
            editorTextField().controller!.selection.baseOffset,
            equals(clientA.cursorByteOffset),
          );
          expect(
            clientB.peerPresenceFramesByPeer['peer_alice']?.cursorLine,
            equals(expectedDrum.callSpan.line),
          );

          // 1d. Select Arrangement Clip -> moves cursor to section/clip line and broadcasts selectedClipId to Peer B.
          clientA.selectArrangementClip('clip_intro_sub', trackId: 'sub');
          await tester.pump();
          await _pumpWs(tester);

          expect(clientA.activeClipId, equals('clip_intro_sub'));
          expect(clientA.selectedInstrumentId, equals('sub'));
          expect(
            editorTextField().controller!.selection.baseOffset,
            equals(clientA.cursorByteOffset),
          );
          expect(
            clientB.peerPresenceFramesByPeer['peer_alice']?.selectedClipId,
            equals('clip_intro_sub'),
          );

          // 1e. Select Sample Chop -> moves cursor to amen sample line and broadcasts to Peer B.
          expect(clientA.sampleChops, isNotEmpty);
          final amenDeclLine = _lineIndexContaining(
            clientA.sourceCode,
            'amen = Sample',
          );
          clientA.selectSampleChop(0);
          await tester.pump();
          await _pumpWs(tester);

          expect(clientA.selectedSampleChopIndex, equals(0));
          expect(clientA.selectedInstrumentId, equals('amen'));
          expect(clientA.activeLineNumber, equals(amenDeclLine));
          expect(
            editorTextField().controller!.selection.baseOffset,
            equals(clientA.cursorByteOffset),
          );
          expect(
            clientB.peerPresenceFramesByPeer['peer_alice']?.selectedTrackId,
            equals('amen'),
          );

          // (2) Reverse direction: Moving cursor in TonaCodeEditorPanel (updateCursorOffset) to a track/sequence/drum line
          // automatically selects the corresponding selectedInstrumentId / selectedMelodicSequenceIndex / selectedDrumPatternIndex
          // and broadcasts update_cursor to Peer B.
          final leadPlayLine = _lineIndexContaining(
            clientA.sourceCode,
            'lead.play(',
          );
          final leadPlayOffset =
              _byteOffsetOfLine(clientA.sourceCode, leadPlayLine) + 4;
          clientA.updateCursorOffset(leadPlayOffset);
          await tester.pump();
          await _pumpWs(tester);

          expect(clientA.activeLineNumber, equals(leadPlayLine));
          expect(clientA.selectedInstrumentId, equals('lead'));
          final leadSeqIdx = clientA.lens.melodicSequences.indexWhere(
            (s) => s.instrumentId == 'lead',
          );
          if (leadSeqIdx >= 0) {
            expect(clientA.selectedMelodicSequenceIndex, equals(leadSeqIdx));
          }
          expect(
            room.receivedUpdateCursors.last['cursor_byte'],
            equals(leadPlayOffset),
          );
          expect(
            room.receivedUpdateCursors.last['active_instrument'],
            equals('lead'),
          );
          expect(
            clientB.remotePeers
                .firstWhere((p) => p.peerId == 'peer_alice')
                .cursorByte,
            equals(leadPlayOffset),
          );

          final kickEuclidLine = _lineIndexContaining(
            clientA.sourceCode,
            'kick.euclid(',
          );
          final kickEuclidOffset =
              _byteOffsetOfLine(clientA.sourceCode, kickEuclidLine) + 3;
          clientA.updateCursorOffset(kickEuclidOffset);
          await tester.pump();
          await _pumpWs(tester);

          expect(clientA.activeLineNumber, equals(kickEuclidLine));
          expect(clientA.selectedInstrumentId, equals('kick'));
          expect(clientA.selectedDrumPatternIndex, equals(0));
          expect(
            room.receivedUpdateCursors.last['active_instrument'],
            equals('kick'),
          );
        },
      );

      testWidgets(
        '(3) Editing .tona on Peer A broadcasts edit_applied with jj_change_id, jj_commit_id, and jj_unified_diff to Peer B, updating Peer B .tona source, UI slices, and computeUnifiedDiff()',
        (WidgetTester tester) async {
          _configureDesktopViewport(tester);

          late _M94LoopbackWsHub wsHub;
          await tester.runAsync(() async {
            wsHub = await _M94LoopbackWsHub.start();
          });
          addTearDown(() async {
            await tester.runAsync(() async {
              await wsHub.close();
            });
          });

          const initialVs = '''bpm: 124
root: C3
scale: #minor

lead = PolySynth(waveform: #saw, cutoff: 900hz, res: 0.35)

#main 1bar {
    lead [C4 Eb4 G4 Bb4]
}
''';
          final room = wsHub.roomFor('m94jjdiff02');
          room.source = initialVs;

          final clientA = TonaStudioController(
            bridge: TonaRustBridge.open(
              explicitLibraryPath: _resolveTonaLibPath(),
              serverBaseUrl: wsHub.httpBaseUrl,
              wsBaseUrl: wsHub.wsBaseUrl,
            ),
            webAudioDriver: _RecordingWebAudioDriver(),
            preferencesStore: StudioPreferencesStore(
              storage: DefaultPreferencesStorage(storageDir: ''),
            ),
            initialScript: initialVs,
            localPeerId: 'peer_alice',
            localDisplayName: '@alice',
            localColorHex: '#EC4899',
            initialIsPlaying: false,
          );
          final clientB = TonaStudioController(
            bridge: TonaRustBridge.open(
              explicitLibraryPath: _resolveTonaLibPath(),
              serverBaseUrl: wsHub.httpBaseUrl,
              wsBaseUrl: wsHub.wsBaseUrl,
            ),
            webAudioDriver: _RecordingWebAudioDriver(),
            preferencesStore: StudioPreferencesStore(
              storage: DefaultPreferencesStorage(storageDir: ''),
            ),
            initialScript: initialVs,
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
          await clientB.initialize(
            startTelemetryLoop: false,
            restoreFromDisk: false,
          );
          clientA.loadScript(initialVs, quantized: false);
          clientB.loadScript(initialVs, quantized: false);
          await clientA.preferencesVm.setUiScale(0.38);
          await clientB.preferencesVm.setUiScale(0.38);

          await clientA.joinSessionFromUrlOrFragment(
            '${wsHub.httpBaseUrl}/#s=m94jjdiff02',
          );
          await clientB.joinSessionFromUrlOrFragment(
            '${wsHub.httpBaseUrl}/#s=m94jjdiff02',
          );
          await _pumpWs(tester);

          // Peer A edits .tona script
          const updatedVs = '''bpm: 136
root: C3
scale: #minor

lead = PolySynth(waveform: #saw, cutoff: 2.4khz, res: 0.65)

#main 1bar {
    lead [C4 Eb4 G4 C5]
}
''';
          clientA.loadScript(updatedVs, quantized: true);
          await _pumpWs(tester);

          // Verify Peer B received edit_applied with jj_change_id, jj_commit_id, and jj_unified_diff
          expect(clientB.sourceCode, equals(updatedVs));
          expect(clientB.store.workspaceSlice?.codeText, equals(updatedVs));
          expect(clientB.jjSnapshots, isNotEmpty);

          final latestSnapB = clientB.jjSnapshots.last;
          expect(latestSnapB.changeId, equals('jjchg_rev2'));
          expect(latestSnapB.commitId, equals('jjcmt_sha256_2'));
          expect(latestSnapB.diffSummary, contains('-bpm: 124'));
          expect(latestSnapB.diffSummary, contains('+bpm: 136'));

          // Verify computeUnifiedDiff() on both Peer A and Peer B displays the live unified diff
          final diffB = clientB.computeUnifiedDiff();
          expect(diffB, contains('--- a/main.tona'));
          expect(diffB, contains('+++ b/main.tona'));
          expect(diffB, contains('-bpm: 124'));
          expect(diffB, contains('+bpm: 136'));

          final diffA = clientA.computeUnifiedDiff();
          expect(diffA, contains('-bpm: 124'));
          expect(diffA, contains('+bpm: 136'));

          // Mount Peer B's TonaCodeEditorPanel and place Peer B's cursor on `lead.play([C4 Eb4 G4 C5])`
          await tester.pumpWidget(
            TonaLiveStudioApp(controller: clientB, initialShowCodeEditor: true),
          );
          await tester.pumpAndSettle();

          final textFieldFinder = find.byKey(
            AppConstants.codeEditorTextFieldKey,
          );
          expect(textFieldFinder, findsOneWidget);
          TextField editorTextField() =>
              tester.widget<TextField>(textFieldFinder);

          final leadLineBefore = _lineIndexContaining(
            clientB.sourceCode,
            'lead [C4 Eb4 G4 C5]',
          );
          final leadOffsetBefore = clientB.sourceCode.indexOf(
            'lead [C4 Eb4 G4 C5]',
          );
          expect(leadOffsetBefore, greaterThan(0));
          clientB.updateCursorOffset(leadOffsetBefore);
          await tester.pump();

          expect(clientB.activeLineNumber, equals(leadLineBefore));
          expect(
            editorTextField().controller!.selection.baseOffset,
            equals(leadOffsetBefore),
          );

          // Peer A inserts 2 newline lines at the top of .tona via surgical_edit
          const insertedHeader = '// header line 1\n// header line 2\n';
          clientA.collab.sendWsMessage(<String, dynamic>{
            'type': 'surgical_edit',
            'op': <String, dynamic>{
              'peer_id': 'peer_alice',
              'base_revision': clientA.revision,
              'start_byte': 0,
              'end_byte': 0,
              'replacement_text': insertedHeader,
              'description': 'Insert 2 header lines at top',
            },
          });
          await _pumpWs(tester);
          await tester.pump();

          expect(
            clientB.cursorByteOffset,
            equals(leadOffsetBefore + insertedHeader.length),
          );
          expect(clientB.activeLineNumber, equals(leadLineBefore + 2));
          expect(
            editorTextField().controller!.selection.baseOffset,
            equals(leadOffsetBefore + insertedHeader.length),
          );
          expect(
            clientB.sourceCode.substring(
              clientB.cursorByteOffset,
              clientB.cursorByteOffset + 'lead [C4 Eb4 G4 C5]'.length,
            ),
            equals('lead [C4 Eb4 G4 C5]'),
          );
        },
      );

      testWidgets(
        '(4) All 6 device-chain 2D controls, 4-stage ADSR handle, per-step expression locks, setTimeSignature("3/4"), and StudioIntentExecuteLiveCommand("loop 4 12") update .tona source code and audio driver state',
        (WidgetTester tester) async {
          _configureDesktopViewport(tester);

          final audioDriver = _RecordingWebAudioDriver();
          const initialScript = '''bpm: 128
root: C3
scale: #minor
lead = PolySynth(waveform: #saw, cutoff: 1200hz, res: 0.35)
#intro 4bars {
    lead [C4 Eb4 G4 Bb4]
}
''';
          final controller = TonaStudioController(
            bridge: TonaRustBridge.open(
              explicitLibraryPath: _resolveTonaLibPath(),
            ),
            webAudioDriver: audioDriver,
            preferencesStore: StudioPreferencesStore(
              storage: DefaultPreferencesStorage(storageDir: ''),
            ),
            initialScript: initialScript,
            initialIsPlaying: false,
          );
          addTearDown(controller.dispose);

          await controller.initialize(
            startTelemetryLoop: false,
            restoreFromDisk: false,
          );
          controller.loadScript(initialScript, quantized: false);
          controller.selectInstrument('lead');
          await tester.pump();

          // 1. 4-Stage ADSR Handle (updateActiveAdsrHandle)
          controller.updateActiveAdsrHandle(1, const Offset(0.10, -0.08));
          expect(
            controller.sourceCode,
            contains(
              '    attack: ${controller.activeAdsrAttackMs}ms,\n'
              '    decay: ${controller.activeAdsrDecayMs}ms,\n'
              '    sustain: ${controller.activeAdsrSustainNorm.toStringAsFixed(2)},\n'
              '    release: ${controller.activeAdsrReleaseMs}ms,',
            ),
          );
          expect(audioDriver.nodeParams['lead.attack'], isNotNull);
          expect(audioDriver.nodeParams['lead.decay'], isNotNull);
          expect(audioDriver.nodeParams['lead.sustain'], isNotNull);
          expect(audioDriver.nodeParams['lead.release'], isNotNull);
          expect(
            audioDriver.lastAttackMs,
            equals(controller.activeAdsrAttackMs.toDouble()),
          );

          // 2. EQ Low Shelf 2D Node (updateActiveEqLowShelfNode & updateSelectedTrackEqLowShelf)
          controller.updateActiveEqLowShelfNode(const Offset(0.12, -0.10));
          expect(controller.sourceCode, contains('lead.eq(low_freq:'));
          expect(audioDriver.nodeParams['lead.low_freq'], isNotNull);
          expect(audioDriver.nodeParams['lead.low_gain'], isNotNull);

          controller.updateSelectedTrackEqLowShelf(freqHz: 220.0, gainDb: 4.5);
          expect(
            controller.sourceCode,
            contains('lead.eq(low_freq: 220hz, low_gain: 4.5db)'),
          );
          expect(audioDriver.nodeParams['lead.low_freq'], closeTo(220.0, 1e-3));
          expect(audioDriver.nodeParams['lead.low_gain'], closeTo(4.5, 1e-3));

          // 3. EQ Cutoff/Resonance 2D Node (updateActiveEqCutoffResonanceNode)
          controller.updateActiveEqCutoffResonanceNode(
            const Offset(0.15, -0.12),
          );
          expect(audioDriver.nodeParams['lead.cutoff'], isNotNull);
          expect(audioDriver.nodeParams['lead.resonance'], isNotNull);
          expect(
            audioDriver.lastFilterCutoffHz,
            closeTo(controller.activeTrackFilterCutoffHz, 1e-2),
          );

          // 4. Synth Waveform Cycle (cycleActiveSynthWaveform)
          final waveBefore = controller.activeSynthWaveform;
          controller.cycleActiveSynthWaveform();
          expect(controller.activeSynthWaveform, isNot(equals(waveBefore)));
          expect(
            controller.sourceCode,
            contains(controller.activeSynthWaveform),
          );
          expect(audioDriver.nodeParams['lead.waveform'], isNotNull);

          // 5. Wavetable 2D Pad (scrubActiveWavetable2D)
          controller.scrubActiveWavetable2D(const Offset(0.20, -0.15));
          expect(audioDriver.nodeParams['lead.wavetable_pos'], isNotNull);
          expect(audioDriver.nodeParams['lead.drive'], isNotNull);
          expect(
            controller.sourceCode.contains('drive') ||
                controller.sourceCode.contains('wavetable('),
            isTrue,
          );

          // 6. Reverb Spectrum 2D Pad (scrubActiveReverbSpectrum2D)
          controller.scrubActiveReverbSpectrum2D(const Offset(0.18, -0.10));
          expect(audioDriver.nodeParams['lead.decay'], isNotNull);
          expect(audioDriver.nodeParams['lead.mix'], isNotNull);
          expect(
            controller.sourceCode.contains('reverb(') ||
                controller.sourceCode.contains('mix'),
            isTrue,
          );

          // 7. Per-step Piano Roll Expression Locks (cutoff, pan, mpe_pitch)
          controller.updatePianoRollStepProperty(
            seqIndex: 0,
            stepIndex: 0,
            property: 'cutoff',
            value: 0.50,
          );
          expect(controller.sourceCode, contains('(cutoff:'));

          controller.updatePianoRollStepProperty(
            seqIndex: 0,
            stepIndex: 1,
            property: 'pan',
            value: 0.75,
          );
          expect(controller.sourceCode, contains('(pan:'));

          controller.updatePianoRollStepProperty(
            seqIndex: 0,
            stepIndex: 2,
            property: 'mpe_pitch',
            value: 0.75,
          );
          expect(controller.sourceCode, contains('(bend:'));

          // 8. setTimeSignature('3/4') -> writes meter: 3/4 to .tona and updates TransportSlice
          controller.setTimeSignature('3/4');
          expect(controller.transport.timeSignature, equals('3/4'));
          expect(controller.sourceCode, contains('meter: 3/4'));
          expect(
            controller.store.transportSlice?.timeSignatureNumerator,
            equals(3),
          );
          expect(
            controller.store.transportSlice?.timeSignatureDenominator,
            equals(4),
          );

          // 9. StudioIntentExecuteLiveCommand('loop 4 12') -> 1-indexed bars 4..12 in 3/4 meter (3 beats/bar => startBeat = 9.0, endBeat = 33.0, length = 24.0)
          controller.postIntent(
            const StudioIntentExecuteLiveCommand(command: 'loop 4 12'),
          );
          expect(controller.transport.loopStartBeat, closeTo(9.0, 1e-4));
          expect(controller.transport.loopEndBeat, closeTo(33.0, 1e-4));
          expect(audioDriver.lastLoopStartBeat, closeTo(9.0, 1e-4));
          expect(audioDriver.lastLoopLengthBeats, closeTo(24.0, 1e-4));

          // 10. Canonical `use "tracks/arp_stem.tona"` populates workspaceTrackFiles
          controller.loadScript(
            'use "tracks/arp_stem.tona"\n${controller.sourceCode}',
            quantized: true,
          );
          expect(
            controller.workspaceTrackFiles,
            contains('tracks/arp_stem.tona'),
          );
        },
      );
    },
  );
}
