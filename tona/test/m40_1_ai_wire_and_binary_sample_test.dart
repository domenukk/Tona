import 'dart:async';
import 'dart:convert';
import 'dart:io';
import 'dart:typed_data';

import 'package:flutter_test/flutter_test.dart';
import 'package:http/http.dart' as http;
import 'package:http/testing.dart';
import 'package:tona/main.dart';
import 'package:tona/src/core/bridge/studio_bridge_web.dart';
import 'package:tona/src/core/bridge/web_audio/web_audio_driver.dart';

Uint8List _buildPcm16MonoWav({
  int sampleRate = 48000,
  int frames = 480,
  double amplitude = 0.5,
}) {
  final dataBytes = frames * 2;
  final buf = ByteData(44 + dataBytes);
  void tag(int offset, String s) {
    for (int i = 0; i < 4; i++) {
      buf.setUint8(offset + i, s.codeUnitAt(i));
    }
  }

  tag(0, 'RIFF');
  buf.setUint32(4, 36 + dataBytes, Endian.little);
  tag(8, 'WAVE');
  tag(12, 'fmt ');
  buf.setUint32(16, 16, Endian.little);
  buf.setUint16(20, 1, Endian.little);
  buf.setUint16(22, 1, Endian.little);
  buf.setUint32(24, sampleRate, Endian.little);
  buf.setUint32(28, sampleRate * 2, Endian.little);
  buf.setUint16(32, 2, Endian.little);
  buf.setUint16(34, 16, Endian.little);
  tag(36, 'data');
  buf.setUint32(40, dataBytes, Endian.little);
  for (int i = 0; i < frames; i++) {
    final s = (i.isEven ? amplitude : -amplitude) * 32767.0;
    buf.setInt16(44 + i * 2, s.round(), Endian.little);
  }
  return buf.buffer.asUint8List();
}

final class _InspectingWorkerTransport implements WebWorkerTransport {
  final List<Object> outbound = <Object>[];
  final StreamController<Object?> _incoming =
      StreamController<Object?>.broadcast();
  String activeCode = 'bpm: 120\nvox = Audio()\n';
  int activeRev = 1;

  void emitWorkerMessage(Map<String, Object?> payload) {
    _incoming.add(payload);
  }

  @override
  Stream<Object?> get onMessage => _incoming.stream;

  @override
  void postMessage(Object message) {
    outbound.add(message);
    if (message is Map<String, Object?> &&
        message['type'] == 'bridge_command') {
      final reqId = message['requestId'] as String?;
      final req = message['request'];
      if (reqId == null || req is! Map<Object?, Object?>) return;
      final cmd = req['cmd']?.toString() ?? '';
      scheduleMicrotask(() {
        if (cmd == 'load_custom_sample_wav') {
          _incoming.add(<String, Object?>{
            'type': 'bridge_response',
            'requestId': reqId,
            'response': <String, Object?>{
              'status': 'waveform_pyramid_ready',
              'track_id': req['sample_name'],
              'sha256_hex': 'a' * 64,
              'sample_rate': 48000,
              'total_frames': 480,
            },
          });
        } else if (cmd == 'dispatch_studio_event') {
          final ev = req['event'];
          final kind =
              ev is Map<Object?, Object?> ? ev['event_kind']?.toString() : '';
          if (kind == 'place_audio_clip_on_timeline' &&
              ev is Map<Object?, Object?>) {
            final track = (ev['track_id']?.toString() ?? 'vox').trim();
            final sample = ev['sample_path']?.toString() ?? 'drop.wav';
            final beat = (ev['start_beat'] as num?)?.toDouble() ?? 0.0;
            activeRev += 1;
            activeCode =
                'bpm: 120\n$track = Audio()\nsong {\n    $track ${(beat / 4.0).floor() + 1} "$sample"\n}\n';
          } else if (kind == 'place_multi_stem_audio_clips' &&
              ev is Map<Object?, Object?>) {
            final stems = ev['stems'];
            final buf = StringBuffer('bpm: 120\n');
            final song = StringBuffer('song {\n');
            if (stems is List<Object?>) {
              int idx = 1;
              for (final s in stems) {
                if (s is Map<Object?, Object?>) {
                  final path = s['sample_path']?.toString() ?? 'stem_$idx.wav';
                  final tid = 'stem_$idx';
                  buf.writeln('$tid = Audio()');
                  song.writeln('    $tid 1 "$path"');
                  idx += 1;
                }
              }
            }
            song.writeln('}');
            activeRev += 1;
            activeCode = '$buf$song';
          }
          _incoming.add(<String, Object?>{
            'type': 'bridge_response',
            'requestId': reqId,
            'response': <String, Object?>{
              'status': 'document_updated',
              'code': activeCode,
              'source': activeCode,
              'revision': activeRev,
            },
          });
        } else {
          _incoming.add(<String, Object?>{
            'type': 'bridge_response',
            'requestId': reqId,
            'response': <String, Object?>{
              'status': 'document_updated',
              'code': activeCode,
              'source': activeCode,
              'revision': activeRev,
            },
          });
        }
      });
    }
  }

  @override
  void terminate() {
    unawaited(_incoming.close());
  }
}

void main() {
  group(
    'M40.1 AI Co-Producer Wire DTO, Zero-Copy Binary Samples & WHATWG OS File Drop',
    () {
      test(
        'AI Co-Producer sends canonical single-key code + session_id (zero duplicate 400s), renders clean config_required guidance, and routes configured endpoint_url',
        () async {
          final ctrl = TonaStudioController(
            bridge: TonaRustBridge.open(
              explicitLibraryPath: '/nonexistent/libtonalang_missing.so',
              serverBaseUrl: 'http://studio.local',
            ),
          );
          addTearDown(ctrl.dispose);
          ctrl.collab.setSessionHash('room_m40_live');
          final initialSource = ctrl.sourceCode;

          Map<String, Object?>? capturedJson;
          final unconfiguredClient = MockClient((http.Request req) async {
            expect(req.url.path, equals('/api/agent/chat'));
            capturedJson = jsonDecode(req.body) as Map<String, Object?>;
            return http.Response(
              jsonEncode(<String, Object?>{
                'status': 'config_required',
                'agent_status': 'config_required',
                'config_required': true,
                'is_error': false,
                'mode': 'Compose',
                'model': 'unconfigured',
                'reply': kAgentConfigRequiredGuidance,
                'agent_reply': kAgentConfigRequiredGuidance,
                'proposed_patches': const <Object>[],
                'tool_trace': const <Object>[],
              }),
              200,
              headers: const <String, String>{
                'content-type': 'application/json',
              },
            );
          });

          final unconfigRes = await ctrl.submitAgentPromptVerified(
            'write a warm Rhodes progression',
            mode: AgentTaskMode.compose,
            httpClientFactory: () => unconfiguredClient,
          );

          // Verify strictly canonical keys: default preferences omit BOTH `endpoint_url` & `model`,
          // AND never send duplicate `source` or `session_hash` fields (`M40.1` P0-2)!
          expect(capturedJson, isNotNull);
          expect(capturedJson?.containsKey('code'), isTrue);
          expect(capturedJson?.containsKey('source'), isFalse);
          expect(capturedJson?.containsKey('session_id'), isTrue);
          expect(capturedJson?.containsKey('session_hash'), isFalse);
          expect(capturedJson?.containsKey('endpoint_url'), isFalse);
          expect(capturedJson?.containsKey('model'), isFalse);
          expect(capturedJson?['code'], equals(initialSource));
          expect(capturedJson?['session_id'], equals('room_m40_live'));

          // Static-host 404 with default endpoint returns clean config_required (never calls 127.0.0.1:11434)
          final static404Calls = <String>[];
          final static404Res = await ctrl.submitAgentPromptVerified(
            'mix check',
            httpClientFactory:
                () => MockClient((http.Request req) async {
                  static404Calls.add(req.url.toString());
                  return http.Response('Not Found', 404);
                }),
          );
          expect(static404Res.isConfigRequired, isTrue);
          expect(static404Res.isError, isFalse);
          expect(
            static404Calls,
            equals(<String>['http://studio.local/api/agent/chat']),
          );

          // Verify friendly inline setup guidance with zero scary global error state & zero internal strings
          expect(unconfigRes.isConfigRequired, isTrue);
          expect(unconfigRes.isError, isFalse);
          expect(unconfigRes.diagnosticError, isNull);
          expect(ctrl.saveState, isNot(isA<SaveStateError>()));
          expect(unconfigRes.turn.reply, contains('Studio Settings'));
          expect(unconfigRes.turn.reply, contains('TONA_LLM_ENDPOINT'));
          expect(unconfigRes.turn.reply.contains('/home/'), isFalse);
          expect(ctrl.sourceCode, equals(initialSource));

          // Customizing ONLY endpointUrl (with trailing `/` and default `modelName: 'auto'`) sends trimmed
          // `endpoint_url` and NEVER sends literal `'model': 'auto'` to either /api/agent/chat or BYOK provider
          ctrl.updatePreferences(
            ctrl.preferences.copyWith(
              agent: ctrl.preferences.agent.copyWith(
                endpointUrl: 'https://llm.example.org/v1/',
                modelName: kAutoAgentModelSentinel,
              ),
            ),
          );
          final autoModelRes = await ctrl.submitAgentPromptVerified(
            'add warm sub bass',
            httpClientFactory:
                () => MockClient((http.Request req) async {
                  final body = jsonDecode(req.body) as Map<String, Object?>;
                  if (req.url.path == '/api/agent/chat') {
                    expect(
                      body['endpoint_url'],
                      equals('https://llm.example.org/v1'),
                    );
                    expect(body.containsKey('model'), isFalse);
                    return http.Response('Not Found', 404);
                  }
                  expect(body.containsKey('model'), isFalse);
                  return http.Response(
                    jsonEncode(<String, Object?>{
                      'model': 'provider-selected-v3',
                      'choices': <Map<String, Object?>>[
                        <String, Object?>{
                          'message': <String, Object?>{
                            'role': 'assistant',
                            'content': 'Sub bass at 55 Hz sounds tight.',
                          },
                        },
                      ],
                    }),
                    200,
                    headers: const <String, String>{
                      'content-type': 'application/json',
                    },
                  );
                }),
          );
          expect(autoModelRes.isError, isFalse);
          expect(autoModelRes.turn.model, equals('provider-selected-v3'));

          // Configure explicit BYOK endpoint_url + model and verify standalone static-host routing works cleanly
          ctrl.updatePreferences(
            ctrl.preferences.copyWith(
              agent: ctrl.preferences.agent.copyWith(
                endpointUrl: 'https://llm.example.org/v1',
                modelName: 'gemini-2.5-flash',
              ),
            ),
          );
          final routedUrls = <String>[];
          final configuredClient = MockClient((http.Request req) async {
            routedUrls.add(req.url.toString());
            if (req.url.path == '/api/agent/chat') {
              final body = jsonDecode(req.body) as Map<String, Object?>;
              expect(
                body['endpoint_url'],
                equals('https://llm.example.org/v1'),
              );
              expect(body['model'], equals('gemini-2.5-flash'));
              expect(body.containsKey('source'), isFalse);
              expect(body.containsKey('session_hash'), isFalse);
              return http.Response('Not Found', 404);
            }
            expect(
              req.url.toString(),
              equals('https://llm.example.org/v1/chat/completions'),
            );
            return http.Response(
              jsonEncode(<String, Object?>{
                'choices': <Map<String, Object?>>[
                  <String, Object?>{
                    'message': <String, Object?>{
                      'role': 'assistant',
                      'content': 'Try Fmaj9 -> Em7 -> Dm9 -> Cmaj9 at 92 BPM.',
                    },
                  },
                ],
              }),
              200,
              headers: const <String, String>{
                'content-type': 'application/json',
              },
            );
          });

          final byokRes = await ctrl.submitAgentPromptVerified(
            'suggest neo-soul chords',
            httpClientFactory: () => configuredClient,
          );
          expect(byokRes.isError, isFalse);
          expect(byokRes.isConfigRequired, isFalse);
          expect(byokRes.turn.model, equals('gemini-2.5-flash'));
          expect(byokRes.turn.reply, contains('Fmaj9'));
          expect(routedUrls.length, equals(2));
        },
      );

      test(
        'passes raw Uint8List binary buffers (zero List<int> copies), deduplicates sample registration, handles multi-stem OS drops, and applies worker take StateDelta on same tick',
        () async {
          final transport = _InspectingWorkerTransport();
          final webBridge = StudioBridgeWeb(
            transport: transport,
            projectId: '#s=collab_bin_01',
          );
          final ctrl = TonaStudioController(
            bridge: TonaRustBridge.open(
              explicitLibraryPath: '/nonexistent/libtonalang_missing.so',
              serverBaseUrl: 'http://studio.local',
            ),
            webBridge: webBridge,
          );
          addTearDown(ctrl.dispose);

          final stemA = _buildPcm16MonoWav(frames: 480, amplitude: 0.6);
          final stemB = _buildPcm16MonoWav(frames: 960, amplitude: 0.4);

          // Single-file OS drop onto (vox, beat 4.0) -> passes Uint8List directly, zero duplicate upload_collab_sample_cas
          final singleTracks = await ctrl.placeDroppedAudioFilesOnTimeline(
            files: <OsDroppedAudioFile>[
              OsDroppedAudioFile(fileName: 'vocal_hook.wav', bytes: stemA),
            ],
            targetTrackId: 'vox',
            dropBeat: 4.0,
          );
          expect(singleTracks, isNotEmpty);

          final loadCmds =
              transport.outbound
                  .whereType<Map<String, Object?>>()
                  .where((m) => m['type'] == 'bridge_command')
                  .map((m) => m['request'])
                  .whereType<Map<Object?, Object?>>()
                  .where((r) => r['cmd'] == 'load_custom_sample_wav')
                  .toList();
          expect(loadCmds, hasLength(1));
          expect(
            loadCmds.single['wav_bytes'],
            isA<Uint8List>(),
            reason: 'wav_bytes must remain a binary Uint8List, never .toList()',
          );
          final dupCollabUploads =
              transport.outbound
                  .whereType<Map<String, Object?>>()
                  .where((m) => m['type'] == 'upload_collab_sample_cas')
                  .toList();
          expect(
            dupCollabUploads,
            isEmpty,
            reason:
                'load_custom_sample_wav already persists & uploads once on webBridge',
          );

          // Multi-file OS drop onto beat 8.0
          final multiTracks = await ctrl.placeDroppedAudioFilesOnTimeline(
            files: <OsDroppedAudioFile>[
              OsDroppedAudioFile(fileName: 'kick_stem.wav', bytes: stemA),
              OsDroppedAudioFile(fileName: 'bass_stem.flac', bytes: stemB),
            ],
            dropBeat: 8.0,
          );
          expect(multiTracks.length, equals(2));

          // registerSampleAsset sends load_custom_sample_wav ONCE with binary Uint8List and ZERO duplicate byte_data event
          transport.outbound.clear();
          await ctrl.registerSampleAsset('audio/freeze/lead.wav', stemA);
          final freezeCmds =
              transport.outbound
                  .whereType<Map<String, Object?>>()
                  .where((m) => m['type'] == 'bridge_command')
                  .toList();
          expect(freezeCmds, hasLength(1));
          final freezeReq =
              freezeCmds.single['request'] as Map<Object?, Object?>;
          expect(freezeReq['cmd'], equals('load_custom_sample_wav'));
          expect(freezeReq['wav_bytes'], isA<Uint8List>());
          expect(
            ctrl.collabSampleCasRefs['audio/freeze/lead.wav'],
            equals('a' * 64),
          );

          // Worker take_recording_stopped emits server_envelope -> StudioBridgeWeb updates persistedCode immediately
          const recordedScript =
              'bpm: 120\nvox = Audio(in: 1)\nsong {\n    vox 1 "audio/rec/vox_take1.wav"\n}\n';
          transport.emitWorkerMessage(<String, Object?>{
            'type': 'server_envelope',
            'status': 'document_updated',
            'envelope': <String, Object?>{
              'state_delta': <String, Object?>{
                'rev': 19,
                'last_applied_client_seq': null,
                'changed_slices': <Object?>[
                  <String, Object?>{
                    'workspace': <String, Object?>{
                      'slice_version': 19,
                      'active_file': 'main.tona',
                      'code_text': recordedScript,
                    },
                  },
                ],
              },
            },
          });
          await Future<void>.delayed(Duration.zero);
          expect(webBridge.persistedCode, equals(recordedScript));
          expect(webBridge.persistedRev, equals(19));
        },
      );

      test(
        'WHATWG HTML5 OS file drop avoids @JS operator renames, ignores plain-text drags/drops, decodes encoded browser audio (.flac/.ogg/.mp3), and orders WS sample_cas_published strictly after PUT',
        () async {
          for (final name in <String>[
            'loop.wav',
            'stem.FLAC',
            'pad.ogg',
            'vox.mp3',
          ]) {
            expect(isSupportedOsAudioFileName(name), isTrue);
            expect(isSupportedOsDropFileName(name), isTrue);
          }
          expect(isSupportedOsMidiFileName('chords.mid'), isTrue);
          expect(isSupportedOsMidiFileName('lead.MIDI'), isTrue);
          expect(isSupportedOsDropFileName('chords.mid'), isTrue);
          expect(isSupportedOsAudioFileName('chords.mid'), isFalse);

          // 1. Static hygiene check on `web_os_file_drop_web.dart` (compiled end-to-end via `flutter build web --wasm`)
          final src =
              File(
                'lib/src/core/bridge/web_os_file_drop_web.dart',
              ).readAsStringSync();
          expect(src.contains('_JsStringList'), isFalse);
          expect(src.contains("@JS('[]')"), isFalse);
          expect(src.contains('JSArray<JSString>'), isTrue);
          expect(src.contains('application/x-moz-file'), isTrue);
          expect(src.contains("const String _kFileItemKind = 'file';"), isTrue);
          final dropIdx = src.indexOf('final dropFn =');
          final hasFilesIdx = src.indexOf('_dataTransferHasFiles(dt)', dropIdx);
          final extractIdx = src.indexOf(
            '_extractJsFilesFromDataTransfer(dt)',
            dropIdx,
          );
          final preventIdx = src.indexOf('ev.preventDefault();', dropIdx);
          expect(dropIdx, greaterThan(0));
          expect(hasFilesIdx, lessThan(preventIdx));
          expect(extractIdx, lessThan(preventIdx));

          // 2. Non-RIFF compressed `.flac`/`.ogg`/`.mp3` drop decodes to RIFF WAV + Float32List PCM
          //    AND collab WS `sample_cas_published` broadcasts strictly AFTER worker PUT succeeds!
          final prevOverrides = HttpOverrides.current;
          HttpOverrides.global = null;
          final wsServer = await HttpServer.bind(
            InternetAddress.loopbackIPv4,
            0,
          );
          final openSockets = <WebSocket>[];
          final wsSub = wsServer.listen((HttpRequest req) async {
            if (WebSocketTransformer.isUpgradeRequest(req)) {
              final ws = await WebSocketTransformer.upgrade(req);
              openSockets.add(ws);
              ws.listen((_) {});
            }
          });
          addTearDown(() async {
            for (final ws in openSockets) {
              await ws.close();
            }
            await wsSub.cancel();
            await wsServer.close(force: true);
            HttpOverrides.global = prevOverrides;
          });

          final decodedTargetWav = _buildPcm16MonoWav(
            sampleRate: 48000,
            frames: 2400,
            amplitude: 0.65,
          );
          final audioDriver = _TranscodingProbeWebAudioDriver(decodedTargetWav);
          final transport = _InspectingWorkerTransport();
          final webBridge = StudioBridgeWeb(
            transport: transport,
            projectId: '#s=collab_after_put',
          );
          final ctrl = TonaStudioController(
            bridge: TonaRustBridge.open(
              explicitLibraryPath: '/nonexistent/libtonalang_missing.so',
              serverBaseUrl: 'http://studio.local',
            ),
            webBridge: webBridge,
            webAudioDriver: audioDriver,
          );
          addTearDown(ctrl.dispose);

          ctrl.connectSessionWebSocket(
            'collab_after_put',
            customWsBaseUrl: 'ws://127.0.0.1:${wsServer.port}',
          );
          await Future<void>.delayed(const Duration(milliseconds: 40));
          expect(ctrl.isWsSessionConnected, isTrue);
          ctrl.collab.clearSentWsMessages();

          final fakeFlacHeader = Uint8List.fromList(<int>[
            0x66,
            0x4c,
            0x61,
            0x43,
            0x00,
            0x00,
            0x00,
            0x22,
            0x12,
            0x34,
          ]);
          final placed = await ctrl.placeDroppedAudioFilesOnTimeline(
            files: <OsDroppedAudioFile>[
              OsDroppedAudioFile(
                fileName: 'hook_riff.flac',
                bytes: fakeFlacHeader,
                mimeType: 'audio/flac',
              ),
            ],
            targetTrackId: 'vox',
            dropBeat: 0.0,
          );
          expect(placed, isNotEmpty);
          expect(audioDriver.decodeCalls, equals(1));
          expect(
            audioDriver.registeredPcmLengths['hook_riff.flac'],
            equals(4800),
          );
          expect(
            audioDriver.registeredWavBytes['hook_riff.flac'],
            equals(decodedTargetWav),
          );
          expect(ClipWaveformPyramidCache.lookup('hook_riff.flac'), isNotNull);

          // Also verify zero-copy `renderAudioOffline` preserves raw Uint8List & Float32List identity
          final rawRenderWav = _buildPcm16MonoWav(frames: 64);
          final rawRenderLeft = Float32List.fromList(<double>[0.25, -0.25]);
          final rawRenderRight = Float32List.fromList(<double>[-0.25, 0.25]);
          final rendered = parseOfflineAudioRenderResponse(<String, Object?>{
            'status': 'offline_audio_rendered',
            'wav_bytes': rawRenderWav,
            'left': rawRenderLeft,
            'right': rawRenderRight,
            'sample_rate': 48000,
            'bit_depth': 16,
            'duration_seconds': 0.1,
          });
          expect(identical(rendered.wavBytes, rawRenderWav), isTrue);
          expect(identical(rendered.left, rawRenderLeft), isTrue);
          expect(identical(rendered.right, rawRenderRight), isTrue);

          // Worker `bridge_response` resolved, HTTP `PUT` is still in flight -> ZERO WS announce yet!
          final prematureAnnounces =
              ctrl.collab.sentWsMessages
                  .where((m) => m['type'] == 'sample_cas_published')
                  .toList();
          expect(
            prematureAnnounces,
            isEmpty,
            reason:
                'WS sample_cas_published MUST NOT fire before worker PUT /api/vibe/blobs resolves',
          );

          // Now simulate worker HTTP `PUT` resolving 200 OK -> emits `collab_sample_cas_published`
          transport.emitWorkerMessage(<String, Object?>{
            'type': 'collab_sample_cas_published',
            'logicalPath': 'hook_riff.flac',
            'sha256': 'a' * 64,
            'byteLen': decodedTargetWav.length,
            'projectId': 'collab_after_put',
          });
          await Future<void>.delayed(const Duration(milliseconds: 20));
          final postPutAnnounces =
              ctrl.collab.sentWsMessages
                  .where((m) => m['type'] == 'sample_cas_published')
                  .toList();
          expect(postPutAnnounces, hasLength(1));
          expect(postPutAnnounces.single['logical_path'], 'hook_riff.flac');
          expect(postPutAnnounces.single['sha256_hex'], 'a' * 64);
          expect(
            postPutAnnounces.single['byte_len'],
            equals(decodedTargetWav.length),
          );
        },
      );
    },
  );
}

final class _TranscodingProbeWebAudioDriver extends WebAudioDriver {
  _TranscodingProbeWebAudioDriver(this._transcodedWav);

  final Uint8List _transcodedWav;
  int decodeCalls = 0;
  final Map<String, Uint8List> registeredWavBytes = <String, Uint8List>{};
  final Map<String, int> registeredPcmLengths = <String, int>{};

  @override
  void init() {}
  @override
  void playDrum(String drumType, {double velocity = 0.85}) {}
  @override
  void playSynthNote(
    String noteName, {
    double durationSec = 0.35,
    String waveform = 'sawtooth',
    double velocity = 0.85,
  }) {}
  @override
  void setBpm(double bpm) {}
  @override
  void setFilterCutoff(double hz) {}
  @override
  void setPlaying(bool playing, double bpm) {}
  @override
  void setResonance(double q) {}

  @override
  Future<Uint8List?> decodeEncodedAudioToWav(Uint8List encodedBytes) async {
    decodeCalls += 1;
    return _transcodedWav;
  }

  @override
  void registerCustomSample(
    String sampleName,
    Uint8List wavBytes, {
    Float32List? interleavedPcm,
    int sampleRate = 44100,
    int channels = 1,
  }) {
    registeredWavBytes[sampleName] = wavBytes;
    registeredPcmLengths[sampleName] = interleavedPcm?.length ?? 0;
  }
}
