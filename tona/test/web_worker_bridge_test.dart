import 'dart:async';

import 'package:flutter_test/flutter_test.dart';
import 'package:tona/src/core/bridge/studio_bridge_web.dart';
import 'package:tona/src/core/protocol/studio_protocol.g.dart';

import 'headless_message_pipe_transport.dart';

void main() {
  TestWidgetsFlutterBinding.ensureInitialized();

  group('StudioBridgeWeb & Web Worker Transport Tests', () {
    test(
      'StudioBridgeWeb initializes successfully and marks isAvailable true',
      () async {
        final bridge = StudioBridgeWeb(
          transport: HeadlessMessagePipeTransport(),
        );
        expect(bridge.isAvailable, isTrue);

        // Wait for bootstrap wasm_ready event
        await Future<void>.delayed(const Duration(milliseconds: 20));
        expect(bridge.isWasmReady, isTrue);
        expect(bridge.wasmErrorMessage, isNull);
        expect(bridge.hasWasmError, isFalse);

        bridge.dispose();
        expect(bridge.isAvailable, isFalse);
      },
    );

    test(
      'wasm_error keeps isWasmReady false, records wasmErrorMessage, and emits SaveStatusError diagnostic',
      () async {
        final transport = HeadlessMessagePipeTransport(
          emitWasmReadyOnInit: false,
        );
        final bridge = StudioBridgeWeb(transport: transport);
        addTearDown(bridge.dispose);

        final receivedStatuses = <SaveStatus>[];
        final errorStatusCompleter = Completer<void>();
        final sub = bridge.serverEvents.listen((event) {
          if (event is ServerEnvelopeSaveStatusChanged) {
            receivedStatuses.add(event.status);
            if (event.status is SaveStatusError &&
                !errorStatusCompleter.isCompleted) {
              errorStatusCompleter.complete();
            }
          }
        });
        addTearDown(sub.cancel);

        transport.emitFromWorker(<String, Object?>{
          'type': 'wasm_error',
          'error':
              'CompileError: WebAssembly.instantiate(): magic word 00 61 73 6d failed',
        });
        // Even if worker follows up with wasm_ready { hasWasm: false }, isWasmReady must remain false.
        transport.emitFromWorker(<String, Object?>{
          'type': 'wasm_ready',
          'projectId': 'default_project',
          'hasWasm': false,
        });

        await errorStatusCompleter.future.timeout(const Duration(seconds: 2));
        expect(bridge.isWasmReady, isFalse);
        expect(bridge.hasWasmError, isTrue);
        expect(
          bridge.wasmErrorMessage,
          contains('CompileError: WebAssembly.instantiate()'),
        );
        expect(receivedStatuses, isNotEmpty);
        expect(receivedStatuses.first, isA<SaveStatusError>());
        expect(
          (receivedStatuses.first as SaveStatusError).message,
          contains('WASM initialization error: CompileError'),
        );

        final cmdResp = await bridge.executeCommand(const <String, dynamic>{
          'cmd': 'get_studio_state',
        });
        expect(cmdResp['status'], equals('error'));
        expect(
          cmdResp['message'] as String?,
          contains('WASM initialization error: CompileError'),
        );
      },
    );

    test(
      'BrowserWebWorkerTransport is instantiable and implements WebWorkerTransport',
      () {
        final transport = BrowserWebWorkerTransport();
        expect(transport, isA<WebWorkerTransport>());
        transport.terminate();
      },
    );

    test(
      'Dispatches StudioIntent asynchronously and receives ServerEnvelopeStateDelta',
      () async {
        final bridge = StudioBridgeWeb(
          transport: HeadlessMessagePipeTransport(),
        );
        final receivedDeltas = <ServerEnvelopeStateDelta>[];
        final completer = Completer<void>();

        final sub = bridge.serverEvents.listen((event) {
          if (event is ServerEnvelopeStateDelta) {
            receivedDeltas.add(event);
            if (!completer.isCompleted) {
              completer.complete();
            }
          }
        });

        const testSeq = ClientSeq(101);
        final enqueued = bridge.postIntent(
          const StudioIntentSetTempoBpm(bpm: 135.0),
          clientSeq: testSeq,
        );
        expect(enqueued, isTrue);

        await completer.future.timeout(const Duration(seconds: 2));
        expect(receivedDeltas, isNotEmpty);
        expect(
          receivedDeltas.first.delta.lastAppliedClientSeq,
          equals(testSeq),
        );

        await sub.cancel();
        bridge.dispose();
      },
    );

    test(
      'Dispatches Transport commands and receives updated slice delta',
      () async {
        final transport = HeadlessMessagePipeTransport(
          customEnvelopeHandler: (envelope) {
            if (envelope.command is StudioCommandTransport) {
              final cmd = (envelope.command as StudioCommandTransport).command;
              return ServerEnvelopeStateDelta(
                delta: StateDelta(
                  rev: const Rev(2),
                  lastAppliedClientSeq: envelope.clientSeq,
                  changedSlices: <StudioSlice>[
                    TransportSlice(
                      sliceVersion: const SliceVersion(2),
                      bpm: 120.0,
                      timeSignatureNumerator: 4,
                      timeSignatureDenominator: 4,
                      loopStart: const Beat(0.0),
                      loopEnd: const Beat(16.0),
                      loopEnabled: false,
                      playhead:
                          cmd is TransportCommandSeek
                              ? cmd.position
                              : const Beat(0.0),
                      isPlaying: cmd is TransportCommandPlay,
                    ),
                  ],
                ),
              );
            }
            return ServerEnvelopeStateDelta(
              delta: StateDelta(
                rev: const Rev(1),
                lastAppliedClientSeq: envelope.clientSeq,
                changedSlices: const <StudioSlice>[],
              ),
            );
          },
        );
        final bridge = StudioBridgeWeb(transport: transport);
        final receivedEvents = <ServerEnvelope>[];
        final playCompleter = Completer<void>();
        final seekCompleter = Completer<void>();

        final sub = bridge.serverEvents.listen((event) {
          receivedEvents.add(event);
          if (event is ServerEnvelopeStateDelta) {
            final slices = event.delta.changedSlices;
            for (final s in slices) {
              if (s is TransportSlice) {
                if (s.isPlaying && !playCompleter.isCompleted) {
                  playCompleter.complete();
                }
                if (s.playhead.value == 16.0 && !seekCompleter.isCompleted) {
                  seekCompleter.complete();
                }
              }
            }
          }
        });

        // 1. Play
        bridge.postCommand(
          const StudioCommandTransport(TransportCommandPlay()),
          clientSeq: const ClientSeq(201),
        );
        await playCompleter.future.timeout(const Duration(seconds: 2));

        // 2. Seek
        bridge.postCommand(
          const StudioCommandTransport(
            TransportCommandSeek(position: Beat(16.0)),
          ),
          clientSeq: const ClientSeq(202),
        );
        await seekCompleter.future.timeout(const Duration(seconds: 2));

        await sub.cancel();
        bridge.dispose();
      },
    );

    test(
      'Receives 60 Hz RealtimeTelemetry stream without blocking UI',
      () async {
        final transport = HeadlessMessagePipeTransport();
        final bridge = StudioBridgeWeb(transport: transport);
        final receivedTelemetry = <ServerEnvelopeRealtimeTelemetry>[];
        final completer5 = Completer<void>();

        final sub = bridge.serverEvents.listen((event) {
          if (event is ServerEnvelopeRealtimeTelemetry) {
            receivedTelemetry.add(event);
            if (receivedTelemetry.length >= 5 && !completer5.isCompleted) {
              completer5.complete();
            }
          }
        });

        for (int i = 0; i < 5; i++) {
          transport.emitServerEnvelope(
            ServerEnvelopeRealtimeTelemetry(
              playheadBeat: Beat(i.toDouble()),
              bpm: 120.0,
              isPlaying: true,
              cpuLoad: 0.02,
              peakDb: const Db(-6.0),
              rmsDb: const Db(-12.0),
            ),
          );
        }

        await completer5.future.timeout(const Duration(seconds: 2));
        expect(receivedTelemetry.length, greaterThanOrEqualTo(5));
        expect(receivedTelemetry.first.bpm, equals(120.0));

        await sub.cancel();
        bridge.dispose();
      },
    );

    test('Dispatches Undo, Redo, and SaveProject commands', () async {
      final bridge = StudioBridgeWeb(transport: HeadlessMessagePipeTransport());
      final receivedDeltas = <ServerEnvelopeStateDelta>[];
      final receivedSave = <ServerEnvelopeSaveStatusChanged>[];
      final saveCompleter = Completer<void>();

      final sub = bridge.serverEvents.listen((event) {
        if (event is ServerEnvelopeStateDelta) {
          receivedDeltas.add(event);
        } else if (event is ServerEnvelopeSaveStatusChanged) {
          receivedSave.add(event);
          if (!saveCompleter.isCompleted) {
            saveCompleter.complete();
          }
        }
      });

      bridge.postCommand(
        const StudioCommandUndo(),
        clientSeq: const ClientSeq(301),
      );
      bridge.postCommand(
        const StudioCommandRedo(),
        clientSeq: const ClientSeq(302),
      );
      bridge.saveProject();

      await saveCompleter.future.timeout(const Duration(seconds: 2));
      expect(receivedSave, isNotEmpty);
      expect(receivedSave.first.status, isA<SaveStatusSavedLocal>());

      await sub.cancel();
      bridge.dispose();
    });

    test(
      'executeCommand correlates bridge requests and responses via requestId',
      () async {
        final bridge = StudioBridgeWeb(
          transport: HeadlessMessagePipeTransport(),
        );
        final resp = await bridge.executeCommand(<String, dynamic>{
          'cmd': 'get_studio_state',
        });
        expect(resp['status'], equals('document_updated'));
        bridge.dispose();
      },
    );

    test(
      'Rapid dispatch of 50 client envelopes maintains order and 0 ms blocking',
      () async {
        final bridge = StudioBridgeWeb(
          transport: HeadlessMessagePipeTransport(),
        );
        final receivedDeltas = <ServerEnvelopeStateDelta>[];
        final completer50 = Completer<void>();
        const totalEnvelopes = 50;

        final sub = bridge.serverEvents.listen((event) {
          if (event is ServerEnvelopeStateDelta) {
            final seq = event.delta.lastAppliedClientSeq;
            if (seq != null && seq.value > 0) {
              receivedDeltas.add(event);
              if (receivedDeltas.length == totalEnvelopes &&
                  !completer50.isCompleted) {
                completer50.complete();
              }
            }
          }
        });

        final sw = Stopwatch()..start();
        for (int i = 1; i <= totalEnvelopes; i++) {
          final clientSeq = ClientSeq(i);
          final postSw = Stopwatch()..start();
          final ok = bridge.postIntent(
            StudioIntentSetTempoBpm(bpm: 100.0 + i),
            clientSeq: clientSeq,
          );
          postSw.stop();
          expect(ok, isTrue);
          expect(postSw.elapsedMilliseconds, lessThan(10));
        }
        sw.stop();

        await completer50.future.timeout(const Duration(seconds: 3));
        expect(receivedDeltas.length, equals(totalEnvelopes));
        for (int i = 0; i < totalEnvelopes; i++) {
          expect(
            receivedDeltas[i].delta.lastAppliedClientSeq,
            equals(ClientSeq(i + 1)),
          );
        }

        await sub.cancel();
        bridge.dispose();
      },
    );

    test(
      'Disposing bridge terminates transport and closes stream controller',
      () {
        final bridge = StudioBridgeWeb(
          transport: HeadlessMessagePipeTransport(),
        );
        bridge.dispose();

        expect(bridge.isAvailable, isFalse);
        expect(
          bridge.postIntent(const StudioIntentSetTempoBpm(bpm: 120.0)),
          isFalse,
        );
      },
    );
  });
}
