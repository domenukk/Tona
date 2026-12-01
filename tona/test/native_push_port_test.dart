import 'dart:async';

import 'package:flutter_test/flutter_test.dart';
import 'package:tona/src/core/bridge/tona_native_executor_io.dart';
import 'package:tona/src/core/protocol/studio_protocol.g.dart';

void main() {
  TestWidgetsFlutterBinding.ensureInitialized();

  group('Native Push Port & Async Dispatch Tests', () {
    test(
      'createNativePushPortExecutor loads libtona_studio_native successfully',
      () {
        final executor = createNativePushPortExecutor();
        expect(
          executor,
          isNotNull,
          reason: 'libtona_studio_native.so must be loadable from target/debug',
        );
        expect(executor!.isAvailable, isTrue);
        executor.dispose();
        expect(executor.isAvailable, isFalse);
      },
    );

    test(
      'Non-blocking async dispatch enqueues intents with 0 ms UI blocking and receives ordered deltas',
      () async {
        final executor = createNativePushPortExecutor();
        expect(executor, isNotNull);
        expect(executor!.isAvailable, isTrue);
        addTearDown(executor.dispose);

        final receivedDeltas = <ServerEnvelopeStateDelta>[];
        final receivedTelemetry = <ServerEnvelopeRealtimeTelemetry>[];
        final completer50 = Completer<void>();

        const totalIntents = 50;

        // Warm up FFI bridge and JIT caches
        executor.postIntent(const StudioIntentSetTempoBpm(bpm: 120.0));
        await Future<void>.delayed(const Duration(milliseconds: 30));

        final sub = executor.serverEvents.listen((event) {
          if (event is ServerEnvelopeStateDelta) {
            final seq = event.delta.lastAppliedClientSeq;
            if (seq != null && seq.value > 0) {
              receivedDeltas.add(event);
              if (receivedDeltas.length == totalIntents &&
                  !completer50.isCompleted) {
                completer50.complete();
              }
            }
          } else if (event is ServerEnvelopeRealtimeTelemetry) {
            receivedTelemetry.add(event);
          }
        });
        addTearDown(sub.cancel);

        // Rapid dispatch of 50 intents measuring synchronous execution time
        final stopwatch = Stopwatch()..start();
        for (int i = 0; i < totalIntents; i++) {
          final clientSeq = ClientSeq(i + 1);
          final intent = StudioIntentSetTempoBpm(bpm: 100.0 + i * 0.5);

          final singleCallSw = Stopwatch()..start();
          final enqueued = executor.postIntent(intent, clientSeq: clientSeq);
          singleCallSw.stop();

          expect(
            enqueued,
            isTrue,
            reason: 'Intent $i should be enqueued immediately',
          );
          expect(
            singleCallSw.elapsedMilliseconds,
            lessThan(50),
            reason: 'Dispatch must be non-blocking on caller isolate',
          );
        }
        stopwatch.stop();

        final totalUs = stopwatch.elapsedMicroseconds;
        final avgUs = totalUs / totalIntents;
        expect(
          avgUs,
          lessThan(2000),
          reason:
              'Average synchronous dispatch time should be sub-millisecond (0 ms blocking)',
        );

        // Wait for all 50 StateDelta responses to arrive over the push port
        await completer50.future.timeout(
          const Duration(seconds: 4),
          onTimeout: () {
            throw TimeoutException(
              'Timed out waiting for 50 StateDelta responses; received ${receivedDeltas.length}',
            );
          },
        );

        expect(receivedDeltas.length, totalIntents);

        // Verify responses arrive in strict sequential order
        for (int i = 0; i < totalIntents; i++) {
          final delta = receivedDeltas[i];
          final expectedSeq = ClientSeq(i + 1);
          expect(
            delta.delta.lastAppliedClientSeq,
            equals(expectedSeq),
            reason: 'StateDelta at index $i must match ClientSeq($expectedSeq)',
          );
        }

        // Wait briefly for at least a few 60 Hz telemetry frames
        final telemetryStart = DateTime.now();
        while (receivedTelemetry.length < 3 &&
            DateTime.now().difference(telemetryStart).inMilliseconds < 500) {
          await Future<void>.delayed(const Duration(milliseconds: 20));
        }

        expect(
          receivedTelemetry.isNotEmpty,
          isTrue,
          reason: 'Background worker must push 60 Hz RealtimeTelemetry frames',
        );
        final firstTelemetry = receivedTelemetry.first;
        expect(firstTelemetry.bpm, greaterThan(0.0));

        await sub.cancel();
        executor.dispose();
        await Future<void>.delayed(const Duration(milliseconds: 20));
        expect(executor.isAvailable, isFalse);
        expect(
          executor.inFlightBuffers,
          equals(0),
          reason: 'All C-ABI push buffers must be freed after disposal',
        );
        expect(
          executor.totalAllocatedBuffers,
          equals(executor.totalFreedBuffers),
          reason: 'Total allocated buffers must equal total freed buffers',
        );
      },
    );

    test(
      'postClientEnvelope supports typed ClientEnvelope dispatch and CompileDiagnostics delivery',
      () async {
        final executor = createNativePushPortExecutor();
        expect(executor, isNotNull);
        addTearDown(executor!.dispose);

        final deltaCompleter = Completer<ServerEnvelopeStateDelta>();
        final diagCompleter = Completer<ServerEnvelopeCompileDiagnostics>();
        final sub = executor.serverEvents.listen((event) {
          if (event is ServerEnvelopeStateDelta &&
              event.delta.lastAppliedClientSeq == const ClientSeq(999) &&
              !deltaCompleter.isCompleted) {
            deltaCompleter.complete(event);
          } else if (event is ServerEnvelopeCompileDiagnostics &&
              !diagCompleter.isCompleted) {
            diagCompleter.complete(event);
          }
        });
        addTearDown(sub.cancel);

        const envelope = ClientEnvelope(
          clientSeq: ClientSeq(999),
          baseRev: Rev(0),
          command: StudioCommandApplyIntent(
            StudioIntentEditCodeText(newText: 'bpm 140\nroot D3'),
          ),
        );

        final ok = executor.postClientEnvelope(envelope);
        expect(ok, isTrue);

        final resp = await deltaCompleter.future.timeout(
          const Duration(seconds: 2),
        );
        expect(resp.delta.lastAppliedClientSeq, equals(const ClientSeq(999)));

        final diag = await diagCompleter.future.timeout(
          const Duration(seconds: 2),
        );
        expect(diag.rev.value, greaterThan(0));

        await sub.cancel();
        executor.dispose();
        await Future<void>.delayed(const Duration(milliseconds: 20));
        expect(executor.inFlightBuffers, equals(0));
        expect(
          executor.totalAllocatedBuffers,
          equals(executor.totalFreedBuffers),
        );
      },
    );

    test(
      'High-burst 250-intent stress test and rapid subscribe/cancel/dispose leaves 0 leaked native buffers',
      () async {
        final executor = createNativePushPortExecutor();
        expect(executor, isNotNull);
        addTearDown(executor!.dispose);
        final allocBefore = executor.totalAllocatedBuffers;

        const burstCount = 250;
        final receivedSeqs = <int>[];
        final allArrived = Completer<void>();

        final sub = executor.serverEvents.listen((event) {
          if (event is ServerEnvelopeStateDelta) {
            final seq = event.delta.lastAppliedClientSeq;
            if (seq != null && seq.value >= 1 && seq.value <= burstCount) {
              receivedSeqs.add(seq.value);
              if (receivedSeqs.length == burstCount &&
                  !allArrived.isCompleted) {
                allArrived.complete();
              }
            }
          }
        });
        addTearDown(sub.cancel);

        // Fire all 250 intents synchronously in a single Dart event-loop turn so
        // 250+ native C-ABI buffers queue simultaneously in NativeCallable.listener
        for (int i = 0; i < burstCount; i++) {
          final ok = executor.postIntent(
            StudioIntentSetTempoBpm(bpm: 85.0 + i * 0.25),
            clientSeq: ClientSeq(i + 1),
          );
          expect(ok, isTrue);
        }

        await allArrived.future.timeout(const Duration(seconds: 5));
        expect(receivedSeqs.length, equals(burstCount));
        for (int i = 0; i < burstCount; i++) {
          expect(receivedSeqs[i], equals(i + 1));
        }

        // Rapidly cancel and re-subscribe twice while 60 Hz telemetry is active
        await sub.cancel();
        final sub2 = executor.serverEvents.listen((_) {});
        executor.postIntent(
          const StudioIntentSetTempoBpm(bpm: 128.0),
          clientSeq: const ClientSeq(5000),
        );
        await Future<void>.delayed(const Duration(milliseconds: 25));
        await sub2.cancel();

        executor.dispose();
        // Allow deferred Timer.run(callable.close) to drain any in-flight callbacks
        await Future<void>.delayed(const Duration(milliseconds: 25));

        expect(
          executor.inFlightBuffers,
          equals(0),
          reason:
              'Zero native buffers may remain in flight after burst + dispose',
        );
        expect(
          executor.totalAllocatedBuffers,
          equals(executor.totalFreedBuffers),
          reason:
              'Every allocated buffer across burst and teardown must be freed',
        );
        expect(
          executor.totalAllocatedBuffers - allocBefore,
          greaterThanOrEqualTo(burstCount),
        );
      },
    );
  });
}
