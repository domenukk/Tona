import 'dart:async';
import 'dart:convert';
import 'dart:io';

import 'package:flutter/foundation.dart' show debugPrint;
import 'package:flutter_test/flutter_test.dart';
import 'package:tona/main.dart';
import 'package:tona/src/core/bridge/studio_bridge_web.dart';
import 'package:tona/src/core/bridge/web_audio/web_audio_driver.dart';
import 'package:tona/src/core/protocol/studio_protocol.g.dart';

const String _kMissingNativeLibPath = '/nonexistent/libtonalang_missing.so';
const String _kUnusedServerUrl = 'http://127.0.0.1:1';
const String _kMainFile = 'main.tona';
const String _kLocalPeerId = 'peer_local_audit';
const String _kRemotePeerId = 'peer_remote_audit';
const String _kTestProjectId = 'proj_collab_rebase_audit';

class _SilentWebAudioDriver extends WebAudioDriver {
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
  @override
  void setMasterVolumeDb(double db) {}
  @override
  void setNodeParameter(String nodeName, String paramName, double value) {}
}

class _CapturedWorkerCommand {
  _CapturedWorkerCommand({
    required this.requestId,
    required this.cmd,
    required this.eventKind,
    required this.request,
    required this.sendResponse,
  });

  final String requestId;
  final String cmd;
  final String eventKind;
  final Map<String, Object?> request;
  final void Function(Map<String, Object?> response) sendResponse;
}

typedef _WorkerCommandInterceptor =
    bool Function(_CapturedWorkerCommand command);

class _ControlledWebWorkerTransport implements WebWorkerTransport {
  _ControlledWebWorkerTransport({this.onCommand, this.rustOracle});

  final StreamController<Object?> _incoming =
      StreamController<Object?>.broadcast();
  final _WorkerCommandInterceptor? onCommand;
  final TonaRustBridge? rustOracle;
  final List<String> dispatchedCmds = <String>[];
  final List<String> dispatchedEventKinds = <String>[];
  final List<Map<String, Object?>> postedEnvelopes = <Map<String, Object?>>[];
  bool _closed = false;

  @override
  Stream<Object?> get onMessage => _incoming.stream;

  void _emit(Map<String, Object?> message) {
    if (_closed || _incoming.isClosed) return;
    _incoming.add(message);
  }

  @override
  void postMessage(Object message) {
    if (_closed || message is! Map<Object?, Object?>) return;
    final type = message['type']?.toString() ?? '';
    if (type == 'init') {
      scheduleMicrotask(() {
        _emit(<String, Object?>{
          'type': 'wasm_ready',
          'projectId': message['projectId'] ?? _kTestProjectId,
          'hasWasm': true,
          'hasEnvelopeHandler': true,
        });
      });
      return;
    }
    if (type == 'client_envelope') {
      final rawEnv = message['envelope'];
      if (rawEnv is Map<Object?, Object?>) {
        postedEnvelopes.add(rawEnv.cast<String, Object?>());
      }
      return;
    }
    if (type != 'bridge_command') return;
    final requestId = message['requestId']?.toString() ?? '';
    final rawReq = message['request'];
    final req =
        rawReq is Map<Object?, Object?>
            ? rawReq.cast<String, Object?>()
            : const <String, Object?>{};
    final cmd = req['cmd']?.toString() ?? '';
    final rawEvent = req['event'];
    final eventKind =
        rawEvent is Map<Object?, Object?>
            ? (rawEvent['event_kind']?.toString() ?? '')
            : '';
    dispatchedCmds.add(cmd);
    if (eventKind.isNotEmpty) {
      dispatchedEventKinds.add(eventKind);
    }
    void reply(Map<String, Object?> response) {
      _emit(<String, Object?>{
        'type': 'bridge_response',
        'requestId': requestId,
        'response': response,
      });
    }

    final captured = _CapturedWorkerCommand(
      requestId: requestId,
      cmd: cmd,
      eventKind: eventKind,
      request: req,
      sendResponse: reply,
    );
    final interceptor = onCommand;
    if (interceptor != null && interceptor(captured)) {
      return;
    }
    scheduleMicrotask(() => reply(computeDefaultResponse(req, eventKind)));
  }

  Map<String, Object?> computeDefaultResponse(
    Map<String, Object?> req,
    String eventKind,
  ) {
    final oracle = rustOracle;
    if (eventKind == 'rebase_client_pending_edits' &&
        oracle != null &&
        oracle.isNativeFfiBound) {
      return oracle.executeNativeCommandSync(req).cast<String, Object?>();
    }
    return const <String, Object?>{'status': 'ok'};
  }

  @override
  void terminate() {
    if (_closed) return;
    _closed = true;
    unawaited(_incoming.close());
  }
}

class _ThrowingStudioBridgeWeb extends StudioBridgeWeb {
  _ThrowingStudioBridgeWeb({
    required super.transport,
    required this.shouldThrow,
  }) : super(projectId: _kTestProjectId);

  final bool Function(String cmd, String eventKind) shouldThrow;
  final List<String> seenCmds = <String>[];

  @override
  Future<Map<String, Object?>> executeCommand(
    Map<String, Object?> request,
  ) async {
    final cmd = request['cmd']?.toString() ?? '';
    final rawEv = request['event'];
    final kind =
        rawEv is Map<Object?, Object?>
            ? (rawEv['event_kind']?.toString() ?? '')
            : '';
    seenCmds.add(cmd);
    if (shouldThrow(cmd, kind)) {
      await Future<void>.delayed(Duration.zero);
      throw StateError('Simulated worker failure on $cmd/$kind');
    }
    final resp = await super.executeCommand(request);
    return resp.cast<String, Object?>();
  }
}

({
  TonaStudioController controller,
  _ControlledWebWorkerTransport transport,
  StudioBridgeWeb webBridge,
})
_makeWebController({
  required String script,
  _WorkerCommandInterceptor? onCommand,
  TonaRustBridge? rustOracle,
}) {
  final unbackedNative = TonaRustBridge.open(
    explicitLibraryPath: _kMissingNativeLibPath,
    serverBaseUrl: _kUnusedServerUrl,
  );
  final transport = _ControlledWebWorkerTransport(
    onCommand: onCommand,
    rustOracle: rustOracle,
  );
  final webBridge = StudioBridgeWeb(
    transport: transport,
    projectId: _kTestProjectId,
  );
  final controller = TonaStudioController(
    bridge: unbackedNative,
    webBridge: webBridge,
    initialScript: script,
    localPeerId: _kLocalPeerId,
    initialIsPlaying: false,
    webAudioDriver: _SilentWebAudioDriver(),
  );
  return (controller: controller, transport: transport, webBridge: webBridge);
}

Future<void> _pumpAsyncQueue([int turns = 8]) async {
  for (int i = 0; i < turns; i++) {
    await Future<void>.delayed(Duration.zero);
  }
}

EditAppliedBridgeEvent _remoteEditEvent({
  required int revision,
  required int startByte,
  required int endByte,
  required String replacementText,
  required String resultingSource,
  String authorPeerId = _kRemotePeerId,
  String description = 'remote_op',
}) => EditAppliedBridgeEvent(
  relativePath: _kMainFile,
  revision: revision,
  sha256Hex: '0' * 64,
  authorPeerId: authorPeerId,
  description: description,
  rebasedStartByte: startByte,
  rebasedEndByte: endByte,
  replacementText: replacementText,
  source: resultingSource,
  lens: TonaDocumentLens.empty,
);

void main() {
  TestWidgetsFlutterBinding.ensureInitialized();

  group('P0-1 — Web in-flight mutation tracking, drain wakeup & dispose safety', () {
    test(
      'postCommand and postIntent advance clientMutationSeq without wedging hasInFlightBridgeMutation or polling get_studio_state',
      () async {
        const base = 'bpm: 120\nlead = Saw()\n';
        final harness = _makeWebController(script: base);
        addTearDown(harness.controller.dispose);

        expect(harness.controller.hasInFlightBridgeMutation, isFalse);
        expect(harness.controller.inFlightBridgeMutationCount, equals(0));

        // First run a lowered intent that issues + settles a real RPC, then fire
        // one-way postCommand + non-lowered postIntent so clientMutationSeq strictly
        // exceeds acknowledgedMutationSeq with zero active RPCs.
        harness.controller.postIntent(
          const StudioIntentToggleLoop(enabled: true),
        );
        await _pumpAsyncQueue();
        final posted = harness.controller.postCommand(
          const StudioCommandSaveProject(force: true),
        );
        expect(posted, isTrue);
        harness.controller.postIntent(
          const StudioIntentDeleteMarker(markerId: MarkerId(999)),
        );
        await _pumpAsyncQueue();

        expect(
          harness.controller.clientMutationSeq,
          greaterThan(harness.controller.acknowledgedMutationSeq),
        );
        expect(harness.controller.hasInFlightBridgeMutation, isFalse);
        expect(harness.controller.inFlightBridgeMutationCount, equals(0));

        const updatedRemote = '// remote bar\nbpm: 120\nlead = Saw()\n';
        harness.controller.handleIncomingCollabBridgeEvent(
          _remoteEditEvent(
            revision: 2,
            startByte: 0,
            endByte: 0,
            replacementText: '// remote bar\n',
            resultingSource: updatedRemote,
          ),
        );
        await _pumpAsyncQueue();

        expect(harness.controller.sourceCode, equals(updatedRemote));
        expect(
          harness.transport.dispatchedCmds.where(
            (String cmd) => cmd == 'get_studio_state',
          ),
          isEmpty,
        );
      },
    );

    test(
      'out-of-order Web RPC completions keep hasInFlightBridgeMutation active until all RPCs finish and preserve monotonic acknowledgedMutationSeq',
      () async {
        const base = 'bpm: 120\nlead = Saw()\n';
        const olderCode = 'bpm: 124\nlead = Saw()\n';
        const newerCode = 'bpm: 132\nlead = Saw()\n';
        const remoteCode = 'bpm: 140\nlead = Saw()\n';
        final pendingMutations = <_CapturedWorkerCommand>[];

        final harness = _makeWebController(
          script: base,
          onCommand: (_CapturedWorkerCommand cmd) {
            if (cmd.cmd == 'dispatch_studio_event') {
              pendingMutations.add(cmd);
              return true;
            }
            return false;
          },
        );
        addTearDown(harness.controller.dispose);

        // Dispatch seq 1 and seq 2 concurrently.
        harness.controller.dispatchStudioEvent(<String, Object?>{
          'event_kind': 'set_bpm',
          'bpm': 124.0,
        });
        harness.controller.dispatchStudioEvent(<String, Object?>{
          'event_kind': 'set_bpm',
          'bpm': 132.0,
        });
        expect(pendingMutations, hasLength(2));
        expect(harness.controller.hasInFlightBridgeMutation, isTrue);
        expect(harness.controller.inFlightBridgeMutationCount, equals(2));

        // Incoming remote edit arrives while both mutations are in flight.
        harness.controller.handleIncomingCollabBridgeEvent(
          _remoteEditEvent(
            revision: 5,
            startByte: 5,
            endByte: 8,
            replacementText: '140',
            resultingSource: remoteCode,
          ),
        );
        await _pumpAsyncQueue(4);
        // Remote edit MUST wait until BOTH seq 1 and seq 2 drain.
        expect(harness.controller.sourceCode, equals(base));

        // Complete seq 2 FIRST (out of order!).
        pendingMutations[1].sendResponse(<String, Object?>{
          'status': 'document_updated',
          'code': newerCode,
          'revision': 3,
        });
        await _pumpAsyncQueue(4);

        final ackAfterSeq2 = harness.controller.acknowledgedMutationSeq;
        expect(ackAfterSeq2, equals(2));
        // seq 1 is STILL in flight, so drain must NOT have released yet!
        expect(harness.controller.hasInFlightBridgeMutation, isTrue);
        expect(harness.controller.inFlightBridgeMutationCount, equals(1));
        expect(harness.controller.sourceCode, equals(newerCode));

        // Complete stale seq 1 SECOND: must NOT regress acknowledgedMutationSeq
        // or overwrite seq 2, and MUST release the queued remote reconcile.
        pendingMutations[0].sendResponse(<String, Object?>{
          'status': 'document_updated',
          'code': olderCode,
          'revision': 2,
        });
        await _pumpAsyncQueue();

        expect(harness.controller.hasInFlightBridgeMutation, isFalse);
        expect(harness.controller.inFlightBridgeMutationCount, equals(0));
        expect(
          harness.controller.acknowledgedMutationSeq,
          equals(ackAfterSeq2),
        );
        expect(harness.controller.sourceCode, equals(remoteCode));
        expect(
          harness.transport.dispatchedCmds.where(
            (String cmd) => cmd == 'get_studio_state',
          ),
          isEmpty,
        );
      },
    );

    test(
      'throwing _dispatchCommand and throwing freezeTrack log errors without uncaught exceptions and never wedge Web OT reconcile',
      () async {
        const base =
            'bpm: 120\nlead = Saw()\n#main 1bars {\n  lead [C4]\n}\nsong {\n  #main\n}\n';
        final loggedLines = <String>[];
        final prevDebugPrint = debugPrint;
        debugPrint = (String? message, {int? wrapWidth}) {
          if (message != null) loggedLines.add(message);
        };
        addTearDown(() {
          debugPrint = prevDebugPrint;
        });

        final unbackedNative = TonaRustBridge.open(
          explicitLibraryPath: _kMissingNativeLibPath,
          serverBaseUrl: _kUnusedServerUrl,
        );
        final transport = _ControlledWebWorkerTransport();
        final throwingBridge = _ThrowingStudioBridgeWeb(
          transport: transport,
          shouldThrow:
              (String cmd, String kind) =>
                  kind == 'freeze_track' || kind == 'set_bpm',
        );
        final controller = TonaStudioController(
          bridge: unbackedNative,
          webBridge: throwingBridge,
          initialScript: base,
          localPeerId: _kLocalPeerId,
          initialIsPlaying: false,
          webAudioDriver: _SilentWebAudioDriver(),
        );
        addTearDown(controller.dispose);

        final uncaughtErrors = <Object>[];
        await runZonedGuarded<Future<void>>(() async {
          controller.dispatchStudioEvent(<String, Object?>{
            'event_kind': 'set_bpm',
            'bpm': 135.0,
          });
          expect(controller.hasInFlightBridgeMutation, isTrue);
          await _pumpAsyncQueue();
          expect(controller.hasInFlightBridgeMutation, isFalse);

          final froze = await controller.freezeTrack('lead');
          expect(froze, isFalse);
          expect(controller.hasInFlightBridgeMutation, isFalse);
          expect(controller.inFlightBridgeMutationCount, equals(0));
        }, (Object err, StackTrace _) => uncaughtErrors.add(err));

        expect(uncaughtErrors, isEmpty);
        expect(
          loggedLines.any((String l) => l.contains('Bridge command')),
          isTrue,
        );
        expect(
          loggedLines.any((String l) => l.contains('Freeze failed')),
          isTrue,
        );

        // Subsequent remote edit applies cleanly without busy-looping on get_studio_state.
        const remoteAfterError = '// recovered\n$base';
        controller.submitLocalCollabEditWithOt(
          oldSource: base,
          newSource: base.replaceFirst('Saw()', 'PolySynth()'),
          relativePath: _kMainFile,
          baseRevision: 1,
          opId: 'post_err_op',
        );
        controller.handleIncomingCollabBridgeEvent(
          _remoteEditEvent(
            revision: 2,
            startByte: 0,
            endByte: 0,
            replacementText: '// recovered\n',
            resultingSource: remoteAfterError,
          ),
        );
        await _pumpAsyncQueue();

        expect(
          controller.sourceCode,
          equals(remoteAfterError.replaceFirst('Saw()', 'PolySynth()')),
        );
        expect(
          throwingBridge.seenCmds.where((String c) => c == 'get_studio_state'),
          isEmpty,
        );
      },
    );

    test(
      'dispose during in-flight mutation drain and during async OT rebase exits cleanly without notifying listeners',
      () async {
        const base = 'bpm: 120\nlead = Saw()\n';

        // Phase A: dispose while suspended awaiting in-flight mutation drain.
        _CapturedWorkerCommand? heldMutation;
        final harnessA = _makeWebController(
          script: base,
          onCommand: (_CapturedWorkerCommand cmd) {
            if (cmd.eventKind == 'set_bpm') {
              heldMutation = cmd;
              return true;
            }
            return false;
          },
        );
        int notificationsAfterDisposeA = 0;
        bool disposedA = false;
        harnessA.controller.addListener(() {
          if (disposedA) notificationsAfterDisposeA += 1;
        });
        harnessA.controller.dispatchStudioEvent(<String, Object?>{
          'event_kind': 'set_bpm',
          'bpm': 128.0,
        });
        expect(heldMutation, isNotNull);
        harnessA.controller.handleIncomingCollabBridgeEvent(
          _remoteEditEvent(
            revision: 2,
            startByte: 0,
            endByte: 0,
            replacementText: '// a\n',
            resultingSource: '// a\n$base',
          ),
        );
        await _pumpAsyncQueue(2);

        disposedA = true;
        harnessA.controller.dispose();
        expect(harnessA.controller.isDisposed, isTrue);
        expect(harnessA.controller.hasInFlightBridgeMutation, isFalse);
        await _pumpAsyncQueue();
        expect(notificationsAfterDisposeA, equals(0));
        expect(harnessA.controller.sourceCode, equals(base));

        // Phase B: dispose while suspended awaiting rebase_client_pending_edits RPC.
        _CapturedWorkerCommand? heldRebase;
        final harnessB = _makeWebController(
          script: base,
          onCommand: (_CapturedWorkerCommand cmd) {
            if (cmd.eventKind == 'rebase_client_pending_edits') {
              heldRebase = cmd;
              return true;
            }
            return false;
          },
        );
        int notificationsAfterDisposeB = 0;
        bool disposedB = false;
        harnessB.controller.addListener(() {
          if (disposedB) notificationsAfterDisposeB += 1;
        });
        harnessB.controller.submitLocalCollabEditWithOt(
          oldSource: base,
          newSource: 'bpm: 120\nlead = PolySynth()\n',
          relativePath: _kMainFile,
          baseRevision: 1,
          opId: 'op_before_dispose',
        );
        harnessB.controller.handleIncomingCollabBridgeEvent(
          _remoteEditEvent(
            revision: 2,
            startByte: 0,
            endByte: 0,
            replacementText: '// b\n',
            resultingSource: '// b\n$base',
          ),
        );
        await _pumpAsyncQueue(3);
        expect(heldRebase, isNotNull);

        disposedB = true;
        harnessB.controller.dispose();
        await _pumpAsyncQueue();
        expect(notificationsAfterDisposeB, equals(0));
        expect(harnessB.controller.sourceCode, equals(base));
      },
    );
  });

  group('P0-2 — Multi-byte UTF-8 async rebase convergence & clearEpoch protection', () {
    late Directory tempDir;
    late TonaRustBridge rustOracle;

    setUpAll(() {
      tempDir = Directory(
        '${Directory.systemTemp.path}/tona_collab_rebase_${DateTime.now().microsecondsSinceEpoch}',
      )..createSync(recursive: true);
      rustOracle = TonaRustBridge.open(storageDirPath: tempDir.path);
      expect(
        rustOracle.isNativeFfiBound,
        isTrue,
        reason: 'Native Rust FFI oracle must be available for SSOT OT tests',
      );
    });

    tearDownAll(() {
      rustOracle.dispose();
      if (tempDir.existsSync()) {
        tempDir.deleteSync(recursive: true);
      }
    });

    test(
      'concurrent multi-byte UTF-8 local edit arriving mid-await re-invokes Rust SSOT without FormatException and transforms spans + cursor',
      () async {
        // Multi-byte UTF-8 characters (`🎹` = 4 bytes, `é` = 2 bytes) positioned so an
        // un-rebased pre-remote byte offset lands directly inside a multi-byte UTF-8 scalar
        // of the post-remote source (`0x80..0xBF` continuation byte!).
        const base = '// a\nbpm: 120\nlead = Saw()\n';
        const afterEdit1 = '// a\nbpm: 128\nlead = Saw()\n';
        const afterEdit2 = '// a\nbpm: 128\nlead = PolySynth()\n';
        const remotePrefix = '// 🎹🎹é ';
        final remotePrefixBytes = utf8.encode(remotePrefix).length;
        const remoteSource = '$remotePrefix$base';

        // Verify test precondition: edit2's pre-remote startByte lands inside a UTF-8
        // continuation byte in `remoteSource` (would throw FormatException if spliced raw).
        const preRemoteStart =
            2; // Lands inside 4-byte `🎹` (`// 🎹...` bytes 3..7) when shifted
        expect((utf8.encode(remoteSource)[4] & 0xC0), equals(0x80));
        expect(preRemoteStart, greaterThan(0));

        int rebaseCalls = 0;
        late TonaStudioController ctrl;
        final harness = _makeWebController(
          script: base,
          rustOracle: rustOracle,
          onCommand: (_CapturedWorkerCommand cmd) {
            if (cmd.eventKind != 'rebase_client_pending_edits') return false;
            rebaseCalls += 1;
            final oracleResp =
                rustOracle
                    .executeNativeCommandSync(cmd.request)
                    .cast<String, Object?>();
            if (rebaseCalls == 1) {
              // While pass 1 is suspended in the worker, enqueue a second local edit whose
              // raw pre-remote byte offset (4) falls right inside the first 4-byte `🎹`
              // scalar (bytes 3..7) of `remoteSource` AND a third edit modifying `Saw`.
              scheduleMicrotask(() {
                ctrl.submitLocalCollabEditWithOt(
                  oldSource: afterEdit1,
                  newSource: afterEdit2,
                  relativePath: _kMainFile,
                  baseRevision: 1,
                  opId: 'op_edit_2',
                );
                ctrl.submitLocalCollabEditWithOt(
                  oldSource: '// a\nbpm: 128\nlead = PolySynth()\n',
                  newSource: '// a🎹\nbpm: 128\nlead = PolySynth()\n',
                  relativePath: _kMainFile,
                  baseRevision: 1,
                  opId: 'op_mid_emoji_offset_4',
                );
                cmd.sendResponse(oracleResp);
              });
              return true;
            }
            scheduleMicrotask(() => cmd.sendResponse(oracleResp));
            return true;
          },
        );
        ctrl = harness.controller;
        addTearDown(ctrl.dispose);

        ctrl.submitLocalCollabEditWithOt(
          oldSource: base,
          newSource: afterEdit1,
          relativePath: _kMainFile,
          baseRevision: 1,
          opId: 'op_edit_1',
        );
        // Confirm op_mid_emoji_offset_4 has pre-remote startByte == 4 (continuation byte in remoteSource!).
        expect((utf8.encode(remoteSource)[4] & 0xC0), equals(0x80));

        final cursorAtEnd =
            utf8.encode('// a🎹\nbpm: 128\nlead = PolySynth()\n').length;
        final result = await ctrl.reconcileIncomingRemoteCollabEditAsync(
          remoteSource: remoteSource,
          relativePath: _kMainFile,
          remoteRevision: 2,
          remoteAuthorPeerId: _kRemotePeerId,
          remoteOpId: 'remote_prepend_utf8',
          remoteStartByte: 0,
          remoteEndByte: 0,
          remoteReplacementByteLen: remotePrefixBytes,
          localCursorByte: cursorAtEnd,
        );

        const expectedComposed =
            '$remotePrefix// a🎹\nbpm: 128\nlead = PolySynth()\n';
        expect(rebaseCalls, equals(2));
        expect(result.composedSource, equals(expectedComposed));
        expect(result.remainingEdits, hasLength(3));
        for (final edit in result.remainingEdits) {
          expect(edit.baseRevision, equals(2));
        }
        // `op_mid_emoji_offset_4` was shifted from byte 4 -> `4 + remotePrefixBytes`.
        final thirdEdit = result.remainingEdits.last;
        expect(thirdEdit.opId, equals('op_mid_emoji_offset_4'));
        expect(thirdEdit.startByte, equals(4 + remotePrefixBytes));
        expect(thirdEdit.endByte, equals(4 + remotePrefixBytes));
        expect(
          result.rebasedCursorByte,
          equals(utf8.encode(expectedComposed).length),
        );
      },
    );

    test(
      'clearUnackedLocalCollabEdits during async rebase never resurrects cleared edits and preserves strictly post-clear edits',
      () async {
        const base = 'bpm: 120\nlead = Saw()\n';
        const rejectedEdit = 'bpm: 999\nlead = Saw()\n';
        const remotePrefix = '// café 🎵\n';
        final remotePrefixLen = utf8.encode(remotePrefix).length;
        const remoteSource = '$remotePrefix$base';

        // Case A: Server rejection clears queue mid-await with NO subsequent local edits.
        late TonaStudioController ctrlA;
        final harnessA = _makeWebController(
          script: base,
          rustOracle: rustOracle,
          onCommand: (_CapturedWorkerCommand cmd) {
            if (cmd.eventKind != 'rebase_client_pending_edits') return false;
            final oracleResp =
                rustOracle
                    .executeNativeCommandSync(cmd.request)
                    .cast<String, Object?>();
            scheduleMicrotask(() {
              ctrlA.handleIncomingCollabBridgeEvent(
                const BridgeErrorEvent('Read-only viewer permission denied'),
              );
              cmd.sendResponse(oracleResp);
            });
            return true;
          },
        );
        ctrlA = harnessA.controller;
        addTearDown(ctrlA.dispose);

        ctrlA.submitLocalCollabEditWithOt(
          oldSource: base,
          newSource: rejectedEdit,
          relativePath: _kMainFile,
          baseRevision: 1,
          opId: 'rejected_op_1',
        );
        expect(ctrlA.unackedLocalCollabEdits, hasLength(1));

        final resA = await ctrlA.reconcileIncomingRemoteCollabEditAsync(
          remoteSource: remoteSource,
          relativePath: _kMainFile,
          remoteRevision: 2,
          remoteAuthorPeerId: _kRemotePeerId,
          remoteOpId: 'remote_op_a',
          remoteStartByte: 0,
          remoteEndByte: 0,
          remoteReplacementByteLen: remotePrefixLen,
          localCursorByte: 4,
        );

        expect(resA.remainingEdits, isEmpty);
        expect(ctrlA.unackedLocalCollabEdits, isEmpty);
        expect(resA.composedSource, equals(remoteSource));
        expect(resA.rebasedCursorByte, equals(4 + remotePrefixLen));

        // Case B: Queue cleared mid-await, followed by a strictly post-clear local edit.
        int rebaseCallsB = 0;
        late TonaStudioController ctrlB;
        final harnessB = _makeWebController(
          script: base,
          rustOracle: rustOracle,
          onCommand: (_CapturedWorkerCommand cmd) {
            if (cmd.eventKind != 'rebase_client_pending_edits') return false;
            rebaseCallsB += 1;
            final oracleResp =
                rustOracle
                    .executeNativeCommandSync(cmd.request)
                    .cast<String, Object?>();
            if (rebaseCallsB == 1) {
              scheduleMicrotask(() {
                ctrlB.clearUnackedLocalCollabEdits();
                ctrlB.submitLocalCollabEditWithOt(
                  oldSource: base,
                  newSource: 'bpm: 120\nlead = FM()\n',
                  relativePath: _kMainFile,
                  baseRevision: 1,
                  opId: 'post_clear_op',
                );
                cmd.sendResponse(oracleResp);
              });
              return true;
            }
            scheduleMicrotask(() => cmd.sendResponse(oracleResp));
            return true;
          },
        );
        ctrlB = harnessB.controller;
        addTearDown(ctrlB.dispose);

        ctrlB.submitLocalCollabEditWithOt(
          oldSource: base,
          newSource: rejectedEdit,
          relativePath: _kMainFile,
          baseRevision: 1,
          opId: 'stale_pre_clear_op',
        );

        final resB = await ctrlB.reconcileIncomingRemoteCollabEditAsync(
          remoteSource: remoteSource,
          relativePath: _kMainFile,
          remoteRevision: 2,
          remoteAuthorPeerId: _kRemotePeerId,
          remoteOpId: 'remote_op_b',
          remoteStartByte: 0,
          remoteEndByte: 0,
          remoteReplacementByteLen: remotePrefixLen,
          localCursorByte: utf8.encode('bpm: 120\nlead = FM()\n').length,
        );

        expect(rebaseCallsB, equals(2));
        expect(
          resB.remainingEdits.map((PendingLocalCollabEdit e) => e.opId),
          equals(const <String>['post_clear_op']),
        );
        expect(
          ctrlB.unackedLocalCollabEdits.any(
            (PendingLocalCollabEdit e) => e.opId == 'stale_pre_clear_op',
          ),
          isFalse,
        );
        expect(
          resB.composedSource,
          equals('${remotePrefix}bpm: 120\nlead = FM()\n'),
        );
      },
    );

    test(
      'sustained contention bounds async Rust retries to kMaxAsyncCollabRebaseConvergencePasses and falls back cleanly',
      () async {
        const base = 'bpm: 120\n// notes: ';
        const remotePrefix = '// 🎻\n';
        final remotePrefixLen = utf8.encode(remotePrefix).length;
        const remoteSource = '$remotePrefix$base';

        var workingLocal = '${base}0';
        int rebaseCalls = 0;
        late TonaStudioController ctrl;
        final harness = _makeWebController(
          script: base,
          rustOracle: rustOracle,
          onCommand: (_CapturedWorkerCommand cmd) {
            if (cmd.eventKind != 'rebase_client_pending_edits') return false;
            rebaseCalls += 1;
            final oracleResp =
                rustOracle
                    .executeNativeCommandSync(cmd.request)
                    .cast<String, Object?>();
            scheduleMicrotask(() {
              // Append a new edit on EVERY async pass so convergence never settles async.
              final nextLocal = '$workingLocal$rebaseCalls';
              ctrl.submitLocalCollabEditWithOt(
                oldSource: workingLocal,
                newSource: nextLocal,
                relativePath: _kMainFile,
                baseRevision: 1,
                opId: 'contended_op_$rebaseCalls',
              );
              workingLocal = nextLocal;
              cmd.sendResponse(oracleResp);
            });
            return true;
          },
        );
        ctrl = harness.controller;
        addTearDown(ctrl.dispose);

        ctrl.submitLocalCollabEditWithOt(
          oldSource: base,
          newSource: workingLocal,
          relativePath: _kMainFile,
          baseRevision: 1,
          opId: 'contended_op_0',
        );

        final res = await ctrl.reconcileIncomingRemoteCollabEditAsync(
          remoteSource: remoteSource,
          relativePath: _kMainFile,
          remoteRevision: 2,
          remoteAuthorPeerId: _kRemotePeerId,
          remoteOpId: 'remote_contended',
          remoteStartByte: 0,
          remoteEndByte: 0,
          remoteReplacementByteLen: remotePrefixLen,
          localCursorByte: utf8.encode(base).length,
        );

        expect(rebaseCalls, equals(kMaxAsyncCollabRebaseConvergencePasses));
        expect(
          res.remainingEdits,
          hasLength(kMaxAsyncCollabRebaseConvergencePasses + 1),
        );
        expect(res.composedSource, equals('$remotePrefix$workingLocal'));
        expect(
          res.remainingEdits.every(
            (PendingLocalCollabEdit e) => e.baseRevision == 2,
          ),
          isTrue,
        );
      },
    );
  });
}
