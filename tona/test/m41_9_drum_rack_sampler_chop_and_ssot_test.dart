import 'dart:async';
import 'dart:convert';
import 'dart:io';
import 'dart:math' as math;
import 'dart:typed_data';

import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:tona/main.dart';
import 'package:tona/src/core/bridge/sample_waveform_decoder.dart';
import 'package:tona/src/core/bridge/studio_bridge_web.dart';
import 'package:tona/src/core/bridge/web_audio/web_audio_driver.dart';
import 'package:tona/src/core/protocol/studio_protocol.g.dart';
import 'package:tona/src/features/sequencer/sampler_chop_widgets.dart';

import 'test_font_loader.dart';

ByteData _allocRiffWav(
  Uint8List buf, {
  required int formatTag,
  required int channels,
  required int bitsPerSample,
  required int dataBytes,
  int sampleRate = 48000,
}) {
  final blockAlign = channels * (bitsPerSample ~/ 8);
  final bd = ByteData.sublistView(buf);
  buf.setRange(0, 4, const <int>[0x52, 0x49, 0x46, 0x46]); // 'RIFF'
  bd.setUint32(4, 36 + dataBytes, Endian.little);
  buf.setRange(8, 12, const <int>[0x57, 0x41, 0x56, 0x45]); // 'WAVE'
  buf.setRange(12, 16, const <int>[0x66, 0x6D, 0x74, 0x20]); // 'fmt '
  bd.setUint32(16, 16, Endian.little);
  bd.setUint16(20, formatTag, Endian.little);
  bd.setUint16(22, channels, Endian.little);
  bd.setUint32(24, sampleRate, Endian.little);
  bd.setUint32(28, sampleRate * blockAlign, Endian.little);
  bd.setUint16(32, blockAlign, Endian.little);
  bd.setUint16(34, bitsPerSample, Endian.little);
  buf.setRange(36, 40, const <int>[0x64, 0x61, 0x74, 0x61]); // 'data'
  bd.setUint32(40, dataBytes, Endian.little);
  return bd;
}

Uint8List _encode16BitStereoRiffWav(List<double> left, List<double> right) {
  final frames = math.min(left.length, right.length);
  final total = Uint8List(44 + frames * 4);
  final bd = _allocRiffWav(
    total,
    formatTag: 1,
    channels: 2,
    bitsPerSample: 16,
    dataBytes: frames * 4,
  );
  for (int i = 0; i < frames; i++) {
    bd.setInt16(
      44 + i * 4,
      (left[i].clamp(-1.0, 1.0) * 32767.0).round().clamp(-32768, 32767),
      Endian.little,
    );
    bd.setInt16(
      44 + i * 4 + 2,
      (right[i].clamp(-1.0, 1.0) * 32767.0).round().clamp(-32768, 32767),
      Endian.little,
    );
  }
  return total;
}

Uint8List _encode24BitMonoRiffWav(List<double> samples) {
  final total = Uint8List(44 + samples.length * 3);
  _allocRiffWav(
    total,
    formatTag: 1,
    channels: 1,
    bitsPerSample: 24,
    dataBytes: samples.length * 3,
  );
  for (int i = 0; i < samples.length; i++) {
    final s24 =
        (samples[i].clamp(-1.0, 1.0) * 8388607.0).round().clamp(
          -8388608,
          8388607,
        ) &
        0xFFFFFF;
    total[44 + i * 3] = s24 & 0xFF;
    total[44 + i * 3 + 1] = (s24 >> 8) & 0xFF;
    total[44 + i * 3 + 2] = (s24 >> 16) & 0xFF;
  }
  return total;
}

Uint8List _encode32BitFloatMonoRiffWav(List<double> samples) {
  final total = Uint8List(44 + samples.length * 4);
  final bd = _allocRiffWav(
    total,
    formatTag: 3,
    channels: 1,
    bitsPerSample: 32,
    dataBytes: samples.length * 4,
  );
  for (int i = 0; i < samples.length; i++) {
    bd.setFloat32(44 + i * 4, samples[i], Endian.little);
  }
  return total;
}

class _RecordingSilentWebAudioDriver extends WebAudioDriver {
  final List<String> legacyPlayDrumCalls = <String>[];
  final List<({String noteName, String? waveform, double velocity})>
  playSynthNoteCalls =
      <({String noteName, String? waveform, double velocity})>[];
  final List<({String nodeName, String paramName, double value})>
  nodeParamCalls = <({String nodeName, String paramName, double value})>[];

  @override
  void init() {}

  @override
  void playSynthNote(
    String noteName, {
    double durationSec = 0.35,
    String waveform = 'sawtooth',
    double velocity = 0.85,
  }) {
    playSynthNoteCalls.add((
      noteName: noteName,
      waveform: waveform,
      velocity: velocity,
    ));
  }

  @override
  void playDrum(String drumType, {double velocity = 0.85}) {
    legacyPlayDrumCalls.add(drumType);
  }

  @override
  void setPlaying(bool playing, double bpm) {}

  @override
  void setBpm(double bpm) {}

  @override
  void setFilterCutoff(double hz) {}

  @override
  void setResonance(double q) {}

  @override
  void setNodeParameter(String nodeName, String paramName, double value) {
    nodeParamCalls.add((
      nodeName: nodeName,
      paramName: paramName,
      value: value,
    ));
  }
}

/// Real Rust-FFI-backed asynchronous [WebWorkerTransport] verifying Web Worker
/// `postMessage` round-trips when `controller.bridge.isNativeFfiBound == false` (`[R2-B2]`).
final class _AsyncRealRustWorkerTransport implements WebWorkerTransport {
  _AsyncRealRustWorkerTransport({required this.rustWorkerBridge});

  final TonaRustBridge rustWorkerBridge;
  Duration responseDelay = Duration.zero;
  final StreamController<Object?> _controller =
      StreamController<Object?>.broadcast();
  final List<Timer> _pendingTimers = <Timer>[];
  bool _terminated = false;
  String _projectId = 'default_project';

  @override
  Stream<Object?> get onMessage => _controller.stream;

  void _scheduleReply(void Function() emit) {
    if (responseDelay <= Duration.zero) {
      scheduleMicrotask(() {
        if (!_terminated) emit();
      });
      return;
    }
    late final Timer timer;
    timer = Timer(responseDelay, () {
      _pendingTimers.remove(timer);
      if (!_terminated) emit();
    });
    _pendingTimers.add(timer);
  }

  @override
  void postMessage(Object message) {
    if (_terminated) return;
    final Map<String, Object?> msgMap;
    if (message is String) {
      msgMap =
          (jsonDecode(message) as Map<String, Object?>?) ?? <String, Object?>{};
    } else if (message is Map<String, Object?>) {
      msgMap = message;
    } else if (message is Map) {
      msgMap = message.cast<String, Object?>();
    } else {
      return;
    }
    final type = msgMap['type'] as String?;
    final requestId = msgMap['requestId'];
    if (type == 'init') {
      _projectId = normalizeWebSessionProjectId(msgMap['projectId'] as String?);
      _controller.add(<String, Object?>{
        'type': 'wasm_ready',
        'projectId': _projectId,
        'hasWasm': true,
      });
      return;
    }
    if (type == 'bridge_command') {
      final rawReq = msgMap['request'];
      final reqMap =
          rawReq is Map<String, Object?>
              ? Map<String, dynamic>.from(rawReq)
              : (rawReq is Map
                  ? Map<String, dynamic>.from(rawReq.cast<String, Object?>())
                  : <String, dynamic>{});
      _scheduleReply(() {
        final resp = rustWorkerBridge.executeNativeCommandSync(reqMap);
        _controller.add(<String, Object?>{
          'type': 'bridge_response',
          'response': resp,
          'requestId': requestId,
        });
      });
      return;
    }
    if (type == 'client_envelope' || type == 'envelope') {
      _scheduleReply(() {
        _controller.add(<String, Object?>{
          'type': 'server_envelope',
          'envelope':
              const ServerEnvelopeStateDelta(
                delta: StateDelta(
                  rev: Rev(1),
                  lastAppliedClientSeq: ClientSeq(0),
                  changedSlices: <StudioSlice>[],
                ),
              ).toJson(),
          if (requestId != null) 'requestId': requestId,
        });
      });
      return;
    }
    if (type == 'save_project') {
      _scheduleReply(() {
        _controller.add(<String, Object?>{
          'type': 'save_complete',
          'success': true,
          if (requestId != null) 'requestId': requestId,
        });
      });
    }
  }

  @override
  void terminate() {
    _terminated = true;
    for (final timer in _pendingTimers) {
      timer.cancel();
    }
    _pendingTimers.clear();
    _controller.close();
  }
}

bool _isBorderlessBox(BoxDecoration? deco) {
  if (deco == null || deco.border == null) return true;
  final b = deco.border;
  if (b is Border) {
    return b.top.color.a == 0.0 &&
        b.bottom.color.a == 0.0 &&
        b.left.color.a == 0.0 &&
        b.right.color.a == 0.0;
  }
  return false;
}

Future<
  ({TonaStudioController controller, _RecordingSilentWebAudioDriver driver})
>
_mountStudioApp(
  WidgetTester tester, {
  required String script,
  required StudioWorkbenchTab initialTab,
}) async {
  tester.view.physicalSize = const Size(1600, 1120);
  tester.view.devicePixelRatio = 1.0;
  addTearDown(() {
    tester.view.resetPhysicalSize();
    tester.view.resetDevicePixelRatio();
  });

  final dir = Directory.systemTemp.createTempSync('tona_m41_9_dart_');
  addTearDown(() {
    if (dir.existsSync()) dir.deleteSync(recursive: true);
  });
  final bridge = TonaRustBridge.open(storageDirPath: dir.path);
  expect(
    bridge.isNativeFfiBound,
    isTrue,
    reason: 'M41.9 requires real compiled Rust FFI (libtonalang.so)',
  );

  final driver = _RecordingSilentWebAudioDriver();
  final controller = TonaStudioController(
    bridge: bridge,
    webAudioDriver: driver,
    initialScript: script,
    initialIsPlaying: false,
  );
  addTearDown(controller.dispose);
  await controller.initialize(
    startTelemetryLoop: false,
    restoreFromDisk: false,
  );
  controller.loadScript(script, quantized: false);
  controller.selectWorkbenchTab(initialTab);
  controller.dockingEngine.setLeftCollapsed(true);
  controller.dockingEngine.setRightCollapsed(true);
  await tester.pumpWidget(TonaLiveStudioApp(controller: controller));
  await tester.pumpAndSettle();
  return (controller: controller, driver: driver);
}

void main() {
  setUpAll(() async {
    TestWidgetsFlutterBinding.ensureInitialized();
    await loadRealTestFonts();
  });

  group(
    'M41.9 — DrumRack Live Audition, Per-Pad/Row M+S, SamplerChop Fidelity & Rust SSOT',
    () {
      testWidgets(
        '1. [P0-5] DrumRackPadEditorView auditions live DrumRackNode MIDI pitches (respecting pad M/S) & _DrumPatternRow exposes borderless M/S toggles',
        (WidgetTester tester) async {
          const script = '''
bpm: 128

kick = Drum(#kick)
perc = Drum(#conga_hi)
rack = DrumRack(sample: "analog_kick_909", rim.pitch: 0.72, crash.pan: 0.35)

#main 4bars {
    kick [X*2?0.65 _ _ _  X _ _ _  X _ _ _  X _ _ _]
    perc [x(5, 16, 3)]
    rack.snare [_ _ X _  _ _ X _  _ _ X _  _ _ X _]
}
''';
          final mounted = await _mountStudioApp(
            tester,
            script: script,
            initialTab: StudioWorkbenchTab.drumMatrix,
          );
          final controller = mounted.controller;

          // 1A. Verify Euclidean rotation is projected from Rust DrumPatternLens (`Rot: 3`)
          expect(controller.lens.drumPatterns[1].euclideanRotation, equals(3));
          expect(find.text('Rot: 3'), findsOneWidget);

          // 1B. Verify _DrumPatternRow header M / S toggles are borderless, >= 24x24, and route
          // regular tracks to toggleTrackMute/Solo while dotted `rack.<voice>` rows route to pad `<voice>`!
          final kickMuteBtn = find.byKey(const Key('drum_row_mute_btn_kick'));
          final kickSoloBtn = find.byKey(const Key('drum_row_solo_btn_kick'));
          expect(kickMuteBtn, findsOneWidget);
          expect(kickSoloBtn, findsOneWidget);
          final kickMuteSize = tester.getSize(kickMuteBtn);
          expect(kickMuteSize.width, greaterThanOrEqualTo(24.0));
          expect(kickMuteSize.height, greaterThanOrEqualTo(24.0));
          final idleMuteContainer = tester.widget<Container>(
            find.descendant(of: kickMuteBtn, matching: find.byType(Container)),
          );
          expect(
            _isBorderlessBox(idleMuteContainer.decoration as BoxDecoration?),
            isTrue,
          );

          await tester.tap(kickMuteBtn);
          await tester.pumpAndSettle();
          expect(
            controller.arrangementTrackStrips
                .firstWhere((s) => s.trackId == 'kick')
                .isMuted,
            isTrue,
          );

          await tester.tap(kickSoloBtn);
          await tester.pumpAndSettle();
          expect(
            controller.arrangementTrackStrips
                .firstWhere((s) => s.trackId == 'kick')
                .isSoloed,
            isTrue,
          );
          // Restore kick unmuted/unsoloed
          await tester.tap(kickMuteBtn);
          await tester.tap(kickSoloBtn);
          await tester.pumpAndSettle();

          // Dotted `rack.snare` row M / S routes to pad 2 (`snare`) on `rack`, NOT whole-rack mute!
          final rackSnareMuteBtn = find.byKey(
            const Key('drum_row_mute_btn_rack.snare'),
          );
          final rackSnareSoloBtn = find.byKey(
            const Key('drum_row_solo_btn_rack.snare'),
          );
          expect(rackSnareMuteBtn, findsOneWidget);
          expect(rackSnareSoloBtn, findsOneWidget);
          await tester.tap(rackSnareMuteBtn);
          await tester.pumpAndSettle();
          expect(controller.lens.drumRacks.first.pads[2].muted, isTrue);
          expect(controller.sourceCode, contains('snare.gain: 0'));
          expect(
            controller.arrangementTrackStrips
                .where((s) => s.trackId == 'rack')
                .every((s) => !s.isMuted),
            isTrue,
          );
          await tester.tap(rackSnareMuteBtn);
          await tester.pumpAndSettle();
          expect(controller.lens.drumRacks.first.pads[2].muted, isFalse);

          // 1C. Vertical drag on step 0 (`X*2?0.65`) coalesces mid-drag (0 .vs commits) and preserves `*2` & `?0.65`!
          final sourceBeforeStepDrag = controller.sourceCode;
          final step0 = find.byKey(const Key('drum_step_cell_0_0'));
          expect(step0, findsOneWidget);
          final stepDrag = await tester.startGesture(tester.getCenter(step0));
          for (int k = 0; k < 5; k++) {
            await stepDrag.moveBy(const Offset(0.0, 6.0));
            await tester.pump(const Duration(milliseconds: 16));
            expect(
              controller.sourceCode,
              equals(sourceBeforeStepDrag),
              reason:
                  'Vertical step drag must NOT commit .vs on mid-drag frames',
            );
          }
          await stepDrag.up();
          await tester.pumpAndSettle();
          expect(controller.sourceCode, isNot(equals(sourceBeforeStepDrag)));
          final updatedCell0 = controller.lens.drumPatterns.first.steps.first;
          expect(updatedCell0.subdivision, equals(2));
          expect(updatedCell0.probability, closeTo(0.65, 0.02));
          expect(controller.lens.diagnostics.where((d) => d.isError), isEmpty);

          // 1D. Switch to 16-Pad DrumRack Editor and verify live DrumRackNode audition + per-pad M/S
          await tester.tap(find.byKey(const Key('drum_matrix_pads_tab_btn')));
          await tester.pumpAndSettle();
          expect(
            find.byKey(const Key('drum_rack_pad_editor_root')),
            findsOneWidget,
          );

          final inspectorBox =
              tester
                      .widget<Container>(
                        find.byKey(const Key('drum_rack_pad_inspector')),
                      )
                      .decoration
                  as BoxDecoration?;
          expect(_isBorderlessBox(inspectorBox), isTrue);

          mounted.driver.legacyPlayDrumCalls.clear();
          mounted.driver.playSynthNoteCalls.clear();
          controller.transport.drainCapturedMidiEvents();

          // Tap Pad 1 (`C#1 · rim`, MIDI 37 -> scientific C#2) -> routes via `playSynthNote('C#2', waveform: 'rack')`, NOT `playDrum`!
          await tester.tap(find.byKey(const Key('drum_rack_pad_1')));
          await tester.pumpAndSettle();
          expect(mounted.driver.legacyPlayDrumCalls, isEmpty);
          expect(mounted.driver.playSynthNoteCalls, hasLength(1));
          expect(
            mounted.driver.playSynthNoteCalls.last.noteName,
            equals('C#2'),
          );
          expect(
            mounted.driver.playSynthNoteCalls.last.waveform,
            equals('rack'),
          );
          expect(
            mounted.driver.playSynthNoteCalls.last.velocity,
            closeTo(0.90, 0.01),
          );
          expect(
            controller.transport.capturedMidiEvents.last.noteName,
            equals('C#2'),
          );
          expect(
            controller.transport.capturedMidiEvents.last.velocity,
            closeTo(0.90, 0.01),
          );

          // Tap Pad 13 (`C#2 · crash`, MIDI 49 -> scientific C#3) -> routes via `playSynthNote('C#3', waveform: 'rack')`, NOT `playDrum`!
          await tester.tap(find.byKey(const Key('drum_rack_pad_13')));
          await tester.pumpAndSettle();
          expect(mounted.driver.legacyPlayDrumCalls, isEmpty);
          expect(mounted.driver.playSynthNoteCalls, hasLength(2));
          expect(
            mounted.driver.playSynthNoteCalls.last.noteName,
            equals('C#3'),
          );
          expect(
            mounted.driver.playSynthNoteCalls.last.waveform,
            equals('rack'),
          );
          expect(
            controller.transport.capturedMidiEvents.last.noteName,
            equals('C#3'),
          );
          final unselectedSamplePadBox =
              tester
                      .widget<Container>(
                        find
                            .descendant(
                              of: find.byKey(const Key('drum_rack_pad_0')),
                              matching: find.byType(Container),
                            )
                            .first,
                      )
                      .decoration
                  as BoxDecoration?;
          expect(_isBorderlessBox(unselectedSamplePadBox), isTrue);

          // Tap `[Hit]` (`drum_rack_pad_audition_btn`) while Pad 13 is unmuted -> `playSynthNote('C#3', waveform: 'rack')`, `0` `playDrum`!
          mounted.driver.playSynthNoteCalls.clear();
          await tester.tap(find.byKey(const Key('drum_rack_pad_audition_btn')));
          await tester.pumpAndSettle();
          expect(mounted.driver.legacyPlayDrumCalls, isEmpty);
          expect(mounted.driver.playSynthNoteCalls, hasLength(1));
          expect(
            mounted.driver.playSynthNoteCalls.last.noteName,
            equals('C#3'),
          );
          expect(
            mounted.driver.playSynthNoteCalls.last.waveform,
            equals('rack'),
          );

          // Mute Pad 13 via inspector `M` button -> tapping Pad 13 or `[Hit]` must NOT audition!
          await tester.tap(find.byKey(const Key('drum_rack_pad_mute_btn')));
          await tester.pumpAndSettle();
          expect(controller.lens.drumRacks.first.pads[13].muted, isTrue);
          expect(controller.sourceCode, contains('crash.gain: 0'));
          expect(controller.lens.diagnostics.where((d) => d.isError), isEmpty);

          mounted.driver.playSynthNoteCalls.clear();
          controller.transport.drainCapturedMidiEvents();
          await tester.tap(find.byKey(const Key('drum_rack_pad_audition_btn')));
          await tester.pumpAndSettle();
          expect(mounted.driver.legacyPlayDrumCalls, isEmpty);
          expect(mounted.driver.playSynthNoteCalls, isEmpty);
          expect(controller.transport.capturedMidiEvents, isEmpty);

          // Unmute Pad 13, then Solo Pad 1 (`C#1`, MIDI 37) via grid micro-toggle -> Pad 13 is silenced by Solo, Pad 1 plays!
          await tester.tap(find.byKey(const Key('drum_rack_pad_mute_btn')));
          await tester.pumpAndSettle();
          await tester.tap(find.byKey(const Key('drum_rack_pad_solo_1')));
          await tester.pumpAndSettle();
          expect(controller.lens.drumRacks.first.pads[1].soloed, isTrue);

          mounted.driver.playSynthNoteCalls.clear();
          controller.transport.drainCapturedMidiEvents();
          await tester.tap(find.byKey(const Key('drum_rack_pad_13')));
          await tester.pumpAndSettle();
          expect(mounted.driver.legacyPlayDrumCalls, isEmpty);
          expect(mounted.driver.playSynthNoteCalls, isEmpty);
          expect(controller.transport.capturedMidiEvents, isEmpty);

          await tester.tap(find.byKey(const Key('drum_rack_pad_1')));
          await tester.pumpAndSettle();
          expect(mounted.driver.legacyPlayDrumCalls, isEmpty);
          expect(mounted.driver.playSynthNoteCalls, hasLength(1));
          expect(
            mounted.driver.playSynthNoteCalls.last.noteName,
            equals('C#2'),
          );
          expect(
            mounted.driver.playSynthNoteCalls.last.waveform,
            equals('rack'),
          );
          expect(
            controller.transport.capturedMidiEvents.last.noteName,
            equals('C#2'),
          );
        },
      );

      testWidgets(
        '2. [P1-2] SamplerChop zero-crossing snap (Shift bypass), commit-on-release, custom marker/fade preservation, & Slice to DrumRack',
        (WidgetTester tester) async {
          // 2A. Direct mathematical & RIFF WAV (16-bit, 24-bit PCM, & 32-bit IEEE float) verification of signed-PCM zero-crossing snap
          final sine201 = List<double>.generate(
            201,
            (int i) => math.sin((i - 50) * (math.pi / 25.0)),
            growable: false,
          );
          final decodedPcm24 = SampleWaveformDecoder.decodeSignedPcmWavBytes(
            _encode24BitMonoRiffWav(sine201),
          );
          expect(decodedPcm24, hasLength(201));
          expect(decodedPcm24.first, closeTo(0.0, 1e-4));
          expect(decodedPcm24[37], lessThan(-0.9));
          final decodedFloat32Pcm =
              SampleWaveformDecoder.decodeSignedPcmWavBytes(
                _encode32BitFloatMonoRiffWav(sine201),
              );
          expect(decodedFloat32Pcm, hasLength(201));
          expect(decodedFloat32Pcm.any((double s) => s < -0.9), isTrue);
          // Exact zero crossing at i = 50 -> ratio = 50 / 200 = 0.25
          final snapped = SamplerChopStudioPanel.snapRatioToNearestZeroCrossing(
            rawRatio: 0.241,
            samples: decodedFloat32Pcm,
            searchWindowRatio: 0.03,
            bypassSnap: false,
          );
          expect(snapped, closeTo(0.25, 1e-4));

          final bypassed =
              SamplerChopStudioPanel.snapRatioToNearestZeroCrossing(
                rawRatio: 0.241,
                samples: decodedFloat32Pcm,
                searchWindowRatio: 0.03,
                bypassSnap: true,
              );
          expect(bypassed, closeTo(0.241, 1e-6));

          // Build a 4,001-frame 16-bit stereo RIFF WAV whose UNIQUE signed zero-crossing in `[0.22, 0.30]`
          // is at frame 1000 (`ratio = 1000 / 4000 = 0.2500`), with a deceptive strictly-positive (`+0.03`)
          // envelope dip at frame 1032 (`ratio = 0.2580`) so unsigned peak fallback would snap to `0.258` instead of `0.25`!
          final pcmFrames = List<double>.generate(4001, (int i) {
            if (i < 880 || i > 1200) {
              return math.sin(i * 0.08) * 0.75;
            }
            if (i < 995) return -0.80;
            if (i <= 1005) return (i - 1000) * 0.16;
            final d = i - 1032;
            return 0.80 - 0.77 * math.exp(-(d * d) / 18.0);
          }, growable: false);
          final snareWavBytes = _encode16BitStereoRiffWav(pcmFrames, pcmFrames);

          // 2B. Mounted SamplerChopStudioPanel drag commit-on-release + Slice to Drum Pattern + Slice to DrumRack + 1-slice chop
          const samplerScript = '''
bpm: 128
// sampler_bounds: brk loop=0.08..0.94 fade=0.04..0.09
brk = Sample("@drums/snare.wav")
    .slice([0, 0.24, 0.53, 0.79], start: 0.08, end: 0.94)
    .lpf(4.8khz, res: 0.4)

#main 2bars {
    brk [0 _ 1 _]
}
''';
          final mounted = await _mountStudioApp(
            tester,
            script: samplerScript,
            initialTab: StudioWorkbenchTab.samplerChops,
          );
          final controller = mounted.controller;
          controller.sampleWaveformDecoder.registerSampleBytes(
            '@drums/snare.wav',
            snareWavBytes,
          );
          final resolvedPcm = controller.getDecodedPcmOrPeaksForSample(
            '@drums/snare.wav',
          );
          expect(resolvedPcm, hasLength(4001));
          expect(resolvedPcm.any((double s) => s < -0.75), isTrue);
          await tester.pumpAndSettle();

          // Idle step cell (`hasSlice == true`) is borderless, and default `'Beats'` warp badge uses monochrome secondaryText!
          final idleStep0Box =
              tester
                      .widget<Container>(
                        find.byKey(const Key('sampler_chop_step_0')),
                      )
                      .decoration
                  as BoxDecoration?;
          expect(_isBorderlessBox(idleStep0Box), isTrue);
          final warpBadgeText = tester.widget<Text>(
            find.descendant(
              of: find.byKey(const Key('sampler_warp_mode_badge')),
              matching: find.byType(Text),
            ),
          );
          expect(warpBadgeText.data, equals('Beats'));
          expect(
            warpBadgeText.style?.color,
            equals(controller.themeManager.theme.secondaryText),
          );

          final marker1 = find.byKey(const Key('slice_marker_1'));
          expect(marker1, findsOneWidget);
          final srcBeforeMarkerDrag = controller.sourceCode;

          final mDrag = await tester.startGesture(tester.getCenter(marker1));
          for (int step = 0; step < 6; step++) {
            await mDrag.moveBy(
              step == 0 ? const Offset(20.0, 0.0) : const Offset(1.5, 0.0),
            );
            await tester.pump(const Duration(milliseconds: 16));
            expect(
              controller.sourceCode,
              equals(srcBeforeMarkerDrag),
              reason:
                  'Dragging slice_marker_1 must pass persist: false until release',
            );
          }
          await mDrag.up();
          await tester.pumpAndSettle();
          expect(controller.sourceCode, isNot(equals(srcBeforeMarkerDrag)));
          expect(controller.sourceCode, contains('0.25'));
          expect(
            controller.lens.diagnostics.where((d) => d.isError),
            isEmpty,
            reason:
                '${controller.lens.diagnostics.map((d) => d.message).toList()}',
          );

          // Slice to Drum Pattern preserves custom .slice([...]) markers & fades and emits 4 steps (not clamped to 8!)
          await tester.tap(
            find.byKey(const Key('sampler_slice_to_drum_pattern_btn')),
          );
          await tester.pumpAndSettle();
          expect(controller.sourceCode, contains('[0, 0.25, 0.53, 0.79]'));
          expect(
            controller.sourceCode,
            contains('// sampler_bounds: brk loop=0.08..0.94 fade=0.04..0.09'),
          );
          expect(controller.sourceCode, contains('brk [0 1 2 3]'));

          // Slice to DrumRack button is borderless & generates `brk_rack` + chromatic MIDI sequence
          final sliceToMidiBox =
              tester
                      .widget<Container>(
                        find.byKey(const Key('sampler_slice_to_midi_btn')),
                      )
                      .decoration
                  as BoxDecoration?;
          expect(_isBorderlessBox(sliceToMidiBox), isTrue);

          final sliceToRackBtn = find.byKey(
            const Key('sampler_slice_to_drum_rack_btn'),
          );
          await tester.ensureVisible(sliceToRackBtn);
          await tester.pumpAndSettle();
          await tester.tap(sliceToRackBtn);
          await tester.pumpAndSettle();
          expect(
            controller.sourceCode,
            contains(
              'brk_rack = Sample("@drums/snare.wav").slice_to_drum_rack(4, choke_group: 1)',
            ),
          );
          expect(
            controller.lens.drumRacks.any((r) => r.instrumentId == 'brk_rack'),
            isTrue,
          );
          expect(
            controller.lens.melodicSequences.any(
              (m) => m.instrumentId == 'brk_rack',
            ),
            isTrue,
          );
          expect(
            controller.lens.diagnostics.where((d) => d.isError),
            isEmpty,
            reason:
                '${controller.lens.diagnostics.map((d) => d.message).toList()}',
          );

          // [R3-B4] 1-slice chop (`1..32` range) via updateActiveSampleParameters + mounted `Slice to Drum Pattern` tap
          // emits `.slice(1` and `brk [0]` (never clamped up to `.slice(2)` / `[0 1]`)!
          controller.clearCustomSliceMarkersForTrack('brk');
          controller.updateActiveSampleParameters(
            sliceCount: 1,
            startRatio: 0.0,
            endRatio: 1.0,
            fadeInRatio: 0.0,
            fadeOutRatio: 0.0,
          );
          await tester.pumpAndSettle();
          expect(controller.activeSampleChop?.sliceCount, equals(1));
          expect(controller.sourceCode, contains('.slice(1)'));

          final sliceToDrumBtn = find.byKey(
            const Key('sampler_slice_to_drum_pattern_btn'),
          );
          await tester.ensureVisible(sliceToDrumBtn);
          await tester.pumpAndSettle();
          await tester.tap(sliceToDrumBtn);
          await tester.pumpAndSettle();
          expect(controller.sourceCode, contains('.slice(1)'));
          expect(controller.sourceCode, contains('    brk      [0]\n'));
          expect(controller.sourceCode, isNot(contains('[0 1]')));
          expect(
            controller.lens.diagnostics.where((d) => d.isError),
            isEmpty,
            reason:
                '${controller.lens.diagnostics.map((d) => d.message).toList()}',
          );
        },
      );

      testWidgets(
        '3. [B1/B2/B3] Rust SSOT swap_track_generator, SampleChopLens customSliceMarkers/warpMode, & TonaVideoStageDeckPanel fromLens',
        (WidgetTester tester) async {
          const multiLineSrc =
              'bpm: 124\r\n'
              '// lead = PolySynth(waveform: #square, cutoff: 9999hz)\r\n'
              'lead = PolySynth(\r\n'
              '    waveform: #saw,\r\n'
              '    cutoff: 1.8khz,\r\n'
              '    res: 0.35\r\n'
              ')\r\n'
              '    .lpf(900hz, res: 0.4)\r\n'
              '    .reverb(mix: 0.25)\r\n'
              '// chop = Sample("@drums/kick.wav")\r\n'
              'chop = Sample(\r\n'
              '    "@drums/snare.wav",\r\n'
              '    warp: #complex_pro\r\n'
              ')\r\n'
              '    .hpf(3.4khz, res: 0.55)\r\n'
              '// VideoOut(scene: #minimal_scope, bloom: 0.99)\r\n'
              'stage = VideoOut(\r\n'
              '    scene: #synthwave_canyon,\r\n'
              '    spectrum_mode: #waterfall,\r\n'
              '    scope_mode: #orbital_ring,\r\n'
              '    color_theme: #outrun,\r\n'
              '    mirror_mode: #quad,\r\n'
              '    bloom: 0.82,\r\n'
              '    kaleidoscope: 0.44,\r\n'
              '    reactivity: 0.91,\r\n'
              '    zoom: 1.75,\r\n'
              '    aberration: 0.33,\r\n'
              '    strobe: 0.15\r\n'
              ')\r\n'
              '#main 4bars {\r\n'
              '    lead [C4 _ Eb4 _]\r\n'
              '    chop [0 1 2 3]\r\n'
              '}\r\n';
          final mounted = await _mountStudioApp(
            tester,
            script: multiLineSrc,
            initialTab: StudioWorkbenchTab.drumMatrix,
          );
          final controller = mounted.controller;

          // [B1] Swap multi-line `lead` generator via Rust SSOT (`swap_track_generator`) AND inspector tap
          controller.detailEditor.dispatchCommand(<String, dynamic>{
            'cmd': 'bake_punch_in_fx',
            'target_id': 'lead',
            'fx_method': 'swap_track_generator',
            'args_code': 'ModalSynth',
          });
          expect(
            controller.sourceCode,
            contains('lead = ModalSynth(cutoff: 1.8khz, res: 0.35)'),
          );
          expect(controller.sourceCode, contains('.lpf(900hz, res: 0.4)'));
          expect(controller.sourceCode, contains('.reverb(mix: 0.25)'));
          expect(
            controller.sourceCode,
            contains('// lead = PolySynth(waveform: #square, cutoff: 9999hz)'),
          );

          controller.selectInstrument('lead');
          controller.dockingEngine.openRightDock(RightDockTab.inspector);
          await tester.pumpWidget(
            MaterialApp(
              home: Scaffold(
                body: LiveStudioRightInspector(
                  controller: controller,
                  width: 340.0,
                  initialTab: RightDockTab.inspector,
                  initialInspectorContext: 'track',
                ),
              ),
            ),
          );
          await tester.pumpAndSettle();
          final typeSelector = find.byKey(
            const Key('inspector_track_type_selector'),
          );
          expect(typeSelector, findsOneWidget);
          // Cycle Track Type 3 steps ('Synth / MIDI' -> 'Drum Machine' -> 'Audio / Sampler' -> 'FM Synth')
          // so melodic `lead [C4 _ Eb4 _]` compiles with 0 diagnostics under Rust SSOT validation!
          for (int tap = 0; tap < 3; tap++) {
            await tester.tap(typeSelector);
            await tester.pumpAndSettle();
          }
          expect(controller.sourceCode, contains('lead = Fm('));

          // [B2] Set custom slice markers + cycle warp mode via unconditional Rust SSOT dispatch & verify SampleChopLens projection
          controller.setCustomSliceMarkersForTrack('chop', const <double>[
            0.0,
            0.22,
            0.51,
            0.78,
          ]);
          expect(
            controller.sourceCode,
            contains('.slice([0, 0.22, 0.51, 0.78])'),
          );
          expect(controller.sourceCode, contains('.hpf(3.4khz, res: 0.55)'));

          final projectedChop = controller.lens.sampleChops.firstWhere(
            (SampleChopLens c) => c.instrumentId == 'chop',
          );
          expect(
            projectedChop.customSliceMarkers,
            equals(const <double>[0.0, 0.22, 0.51, 0.78]),
          );
          expect(projectedChop.warpMode, equals(SampleWarpMode.texture));
          expect(
            controller.customSliceMarkersForTrack('chop'),
            equals(const <double>[0.0, 0.22, 0.51, 0.78]),
          );
          expect(controller.sampleWarpModeForTrack('chop'), equals('Texture'));

          final cycledWarp = controller.cycleSampleWarpModeForTrack('chop');
          expect(cycledWarp, equals('Re-Pitch'));
          expect(controller.sourceCode, contains('warp: #off'));
          expect(
            controller.lens.sampleChops
                .firstWhere((SampleChopLens c) => c.instrumentId == 'chop')
                .warpMode,
            equals(SampleWarpMode.rePitch),
          );

          // [R2-B1] StudioIntentSetTempoBpm (`_lens.copyWith(bpm: 130.0)`) must preserve
          // `controller.lens.sampleChops`, `customSliceMarkersForTrack('chop')`, and
          // `sampleWarpModeForTrack('chop')` without wiping `sampleChops` to `[]`!
          controller.postIntent(const StudioIntentSetTempoBpm(bpm: 130.0));
          expect(controller.lens.bpm, closeTo(130.0, 1e-4));
          expect(
            controller.lens.sampleChops.where(
              (SampleChopLens c) => c.instrumentId == 'chop',
            ),
            isNotEmpty,
          );
          final chopAfterBpm = controller.lens.sampleChops.firstWhere(
            (SampleChopLens c) => c.instrumentId == 'chop',
          );
          expect(
            chopAfterBpm.customSliceMarkers,
            equals(const <double>[0.0, 0.22, 0.51, 0.78]),
          );
          expect(chopAfterBpm.warpMode, equals(SampleWarpMode.rePitch));
          expect(
            controller.customSliceMarkersForTrack('chop'),
            equals(const <double>[0.0, 0.22, 0.51, 0.78]),
          );
          expect(controller.sampleWarpModeForTrack('chop'), equals('Re-Pitch'));
          final extractedChop = SampleChopLens.extractFromScript(
            controller.sourceCode,
          ).firstWhere((SampleChopLens c) => c.instrumentId == 'chop');
          expect(
            extractedChop.customSliceMarkers,
            equals(const <double>[0.0, 0.22, 0.51, 0.78]),
          );
          expect(extractedChop.warpMode, equals(SampleWarpMode.rePitch));
          final copiedChop = chopAfterBpm.copyWith(pitchSemitones: 2.0);
          expect(
            copiedChop.customSliceMarkers,
            equals(const <double>[0.0, 0.22, 0.51, 0.78]),
          );
          expect(copiedChop.warpMode, equals(SampleWarpMode.rePitch));

          // [R3-B2] DetailEditorViewModel / TonaStudioController parameter, preset, step, and reverse mutations
          // preserve `activeSampleChop!.customSliceMarkers` and `activeSampleChop!.warpMode` via `chop.copyWith(...)`!
          const expectedMarkers = <double>[0.0, 0.22, 0.51, 0.78];
          expect(controller.activeSampleChop?.instrumentId, equals('chop'));
          controller.updateActiveSampleParameters(
            filterMode: SampleFilterMode.highPass,
            pitchSemitones: 2.5,
            fadeInRatio: 0.06,
          );
          expect(
            controller.activeSampleChop?.filterMode,
            equals(SampleFilterMode.highPass),
          );
          expect(
            controller.activeSampleChop?.customSliceMarkers,
            equals(expectedMarkers),
          );
          expect(
            controller.activeSampleChop?.warpMode,
            equals(SampleWarpMode.rePitch),
          );

          controller.applySampleChopPresetPattern(
            SampleChopPresetPattern.stutterDrill,
          );
          expect(
            controller.activeSampleChop?.customSliceMarkers,
            equals(expectedMarkers),
          );
          expect(
            controller.activeSampleChop?.warpMode,
            equals(SampleWarpMode.rePitch),
          );

          controller.detailEditor.updateSampleChopStep(
            chopIndex: 0,
            stepIndex: 0,
            newStep: const SampleChopStep(
              stepIndex: 0,
              sliceIndex: 2,
              repeatCount: 2,
            ),
          );
          controller.reverseActiveSampleSlice();
          expect(
            controller.activeSampleChop?.customSliceMarkers,
            equals(expectedMarkers),
          );
          expect(
            controller.activeSampleChop?.warpMode,
            equals(SampleWarpMode.rePitch),
          );

          // [B3] Verify TonaVideoStageState.fromLens & mounted TonaVideoStageDeckPanel reflect all 11 Rust VideoStageLens fields!
          final stageLens = controller.lens.videoStage;
          expect(stageLens, isNotNull);
          final stage = TonaVideoStageState.fromLens(stageLens);
          expect(stage.scene, equals(TonaVideoScenePreset.synthwaveCanyon));
          expect(
            stage.spectrumMode,
            equals(TonaVideoSpectrumMode.horizonWaterfall),
          );
          expect(stage.scopeMode, equals(TonaVideoScopeMode.orbitalRing));
          expect(stage.colorTheme, equals(TonaVideoColorTheme.outrun));
          expect(stage.mirrorMode, equals(TonaVideoMirrorMode.quad));
          expect(stage.bloom, closeTo(0.82, 1e-4));
          expect(stage.kaleidoscope, closeTo(0.44, 1e-4));
          expect(stage.reactivity, closeTo(0.91, 1e-4));
          expect(stage.zoom, closeTo(1.75, 1e-4));
          expect(stage.aberration, closeTo(0.33, 1e-4));
          expect(stage.strobe, closeTo(0.15, 1e-4));

          controller.setVisualizerDeckExpanded(true);
          await tester.pumpWidget(
            MaterialApp(
              home: Scaffold(
                body: TonaVideoStageDeckPanel(controller: controller),
              ),
            ),
          );
          await tester.pumpAndSettle();
          expect(find.text('Video Stage · Synthwave'), findsOneWidget);
          expect(
            tester
                .widget<Slider>(
                  find.byKey(const Key('video_macro_slider_kaleidoscope')),
                )
                .value,
            closeTo(0.44, 1e-4),
          );
          expect(
            tester
                .widget<Slider>(
                  find.byKey(const Key('video_macro_slider_zoom')),
                )
                .value,
            closeTo(1.75, 1e-4),
          );
          expect(
            tester
                .widget<Slider>(
                  find.byKey(const Key('video_macro_slider_aberration')),
                )
                .value,
            closeTo(0.33, 1e-4),
          );
          // Surgical edit updates `controller.lens.videoStage` directly -> mounted deck updates immediately!
          final canyonIdx = controller.sourceCode.indexOf('#synthwave_canyon');
          expect(canyonIdx, greaterThan(0));
          controller.dispatchStudioEvent(<String, dynamic>{
            'event_kind': 'apply_surgical_edit',
            'start_byte': canyonIdx,
            'end_byte': canyonIdx + '#synthwave_canyon'.length,
            'replacement_text': '#solar_eclipse',
          });
          await tester.pumpAndSettle();
          expect(find.text('Video Stage · Solar Eclipse'), findsOneWidget);

          // Also verify legacy multi-line Sampler(...) upgrades cleanly to Sample(...).slice([...]) via Rust SSOT
          controller.loadScript(
            'bpm: 124\nchop = Sampler(\n    "@drums/snare.wav"\n)\n#main 1bar {\n    chop [0 1 2 3]\n}\n',
            quantized: false,
          );
          controller.setCustomSliceMarkersForTrack('chop', const <double>[
            0.0,
            0.25,
            0.5,
            0.75,
          ]);
          expect(controller.sourceCode, contains('chop = Sample('));
          expect(controller.sourceCode, isNot(contains('Sampler(')));
          expect(
            controller.sourceCode,
            contains('.slice([0, 0.25, 0.5, 0.75])'),
          );
          expect(controller.lens.diagnostics.where((d) => d.isError), isEmpty);
        },
      );

      testWidgets(
        '4. [R2-B2] Web async webBridge (!isNativeFfiBound) optimistically caches warp-mode cycle & reset until Rust lens update arrives',
        (WidgetTester tester) async {
          tester.view.physicalSize = const Size(1600, 1120);
          tester.view.devicePixelRatio = 1.0;
          addTearDown(() {
            tester.view.resetPhysicalSize();
            tester.view.resetDevicePixelRatio();
          });

          final workerDir = Directory.systemTemp.createTempSync(
            'tona_m41_9_worker_',
          );
          final clientDir = Directory.systemTemp.createTempSync(
            'tona_m41_9_web_client_',
          );
          addTearDown(() {
            if (workerDir.existsSync()) workerDir.deleteSync(recursive: true);
            if (clientDir.existsSync()) clientDir.deleteSync(recursive: true);
          });

          final workerRustBridge = TonaRustBridge.open(
            storageDirPath: workerDir.path,
          );
          addTearDown(workerRustBridge.dispose);
          expect(workerRustBridge.isNativeFfiBound, isTrue);

          final unboundClientBridge = TonaRustBridge.open(
            storageDirPath: clientDir.path,
            explicitLibraryPath: '${clientDir.path}/unbound_web_mode.so',
          );
          addTearDown(unboundClientBridge.dispose);
          expect(
            unboundClientBridge.isNativeFfiBound,
            isFalse,
            reason: 'Client bridge must simulate Web (!isNativeFfiBound) mode',
          );

          final asyncWorkerTransport = _AsyncRealRustWorkerTransport(
            rustWorkerBridge: workerRustBridge,
          );
          final webBridge = StudioBridgeWeb(
            transport: asyncWorkerTransport,
            projectId: 'm41_9_async_warp_test',
          );
          addTearDown(webBridge.dispose);

          const asyncScript = '''
bpm: 124
chop = Sample("@drums/snare.wav").slice([0, 0.25, 0.5, 0.75])
#main 2bars {
    chop [0 1 2 3]
}
''';
          final webDriver = _RecordingSilentWebAudioDriver();
          final webController = TonaStudioController(
            bridge: unboundClientBridge,
            webBridge: webBridge,
            webAudioDriver: webDriver,
            initialScript: asyncScript,
            initialIsPlaying: false,
          );
          addTearDown(webController.dispose);
          await webController.initialize(
            startTelemetryLoop: false,
            restoreFromDisk: false,
          );
          webController.loadScript(asyncScript, quantized: false);
          webController.selectWorkbenchTab(StudioWorkbenchTab.samplerChops);
          webController.dockingEngine.setLeftCollapsed(true);
          webController.dockingEngine.setRightCollapsed(true);

          await tester.pumpWidget(TonaLiveStudioApp(controller: webController));
          await tester.pumpAndSettle();

          // Enable 25 ms simulated Web Worker postMessage latency for warp-mode mutations!
          asyncWorkerTransport.responseDelay = const Duration(milliseconds: 25);

          expect(webController.bridge.isNativeFfiBound, isFalse);
          expect(
            webController.lens.deviceChains.any(
              (TrackDeviceChainLens c) => c.trackName == 'chop',
            ),
            isTrue,
            reason: 'chop must be a declared track (hasChain == true)',
          );
          expect(webController.sampleWarpModeForTrack('chop'), equals('Beats'));

          // Cycle 1 via mounted UI tap (`Beats` -> `Tones`): assert immediate optimistic
          // update BEFORE the 25 ms async worker response arrives!
          webDriver.nodeParamCalls.clear();
          final srcBeforeCycle1 = webController.sourceCode;
          final warpBtn = find.byKey(const Key('sampler_warp_mode_btn'));
          expect(warpBtn, findsOneWidget);

          await tester.tap(warpBtn);
          expect(
            webController.sourceCode,
            equals(srcBeforeCycle1),
            reason: 'Async webBridge has not yet resolved sourceCode',
          );
          expect(webController.sampleWarpModeForTrack('chop'), equals('Tones'));
          expect(
            webController.activeHoverInfo,
            equals('Warp Mode (chop): Tones'),
          );
          final immediateToneParam = webDriver.nodeParamCalls.lastWhere(
            (c) => c.nodeName == 'chop' && c.paramName == 'warp_mode',
          );
          expect(
            immediateToneParam.value,
            closeTo(SampleWarpMode.tones.engineIndex, 1e-6),
          );
          await tester.pump(const Duration(milliseconds: 1));
          expect(
            find.descendant(
              of: find.byKey(const Key('sampler_warp_mode_badge')),
              matching: find.text('Tones'),
            ),
            findsOneWidget,
          );

          // Flush async Rust worker response -> sourceCode & lens.sampleChops converge on `#complex` (`Tones`)!
          await tester.pump(const Duration(milliseconds: 60));
          await tester.pumpAndSettle();
          expect(webController.sourceCode, contains('warp: #complex'));
          expect(
            webController.lens.sampleChops
                .firstWhere((SampleChopLens c) => c.instrumentId == 'chop')
                .warpMode,
            equals(SampleWarpMode.tones),
          );
          expect(webController.sampleWarpModeForTrack('chop'), equals('Tones'));

          // Cycle 2 (`Tones` -> `Texture`) and flush async worker
          webDriver.nodeParamCalls.clear();
          final immediateCycle2 = webController.cycleSampleWarpModeForTrack(
            'chop',
          );
          expect(immediateCycle2, equals('Texture'));
          expect(
            webDriver.nodeParamCalls
                .lastWhere(
                  (c) => c.nodeName == 'chop' && c.paramName == 'warp_mode',
                )
                .value,
            closeTo(SampleWarpMode.texture.engineIndex, 1e-6),
          );
          await tester.pump(const Duration(milliseconds: 60));
          await tester.pumpAndSettle();
          expect(webController.sourceCode, contains('warp: #complex_pro'));

          // Reset (`Texture` -> `Beats`): assert immediate optimistic reset BEFORE async worker resolves!
          webDriver.nodeParamCalls.clear();
          final srcBeforeReset = webController.sourceCode;
          webController.resetSampleWarpModeForTrack('chop');
          expect(webController.sourceCode, equals(srcBeforeReset));
          expect(webController.sampleWarpModeForTrack('chop'), equals('Beats'));
          expect(
            webController.activeHoverInfo,
            equals('Warp Mode (chop): Beats'),
          );
          expect(
            webDriver.nodeParamCalls
                .lastWhere(
                  (c) => c.nodeName == 'chop' && c.paramName == 'warp_mode',
                )
                .value,
            closeTo(SampleWarpMode.beats.engineIndex, 1e-6),
          );
          await tester.pump(const Duration(milliseconds: 1));
          expect(
            find.descendant(
              of: find.byKey(const Key('sampler_warp_mode_badge')),
              matching: find.text('Beats'),
            ),
            findsOneWidget,
          );

          // Flush async Rust worker response -> sourceCode & lens.sampleChops converge on `#beats`!
          await tester.pump(const Duration(milliseconds: 60));
          await tester.pumpAndSettle();
          expect(webController.sourceCode, contains('warp: #beats'));
          expect(
            webController.lens.sampleChops
                .firstWhere((SampleChopLens c) => c.instrumentId == 'chop')
                .warpMode,
            equals(SampleWarpMode.beats),
          );
          expect(webController.sampleWarpModeForTrack('chop'), equals('Beats'));
        },
      );
    },
  );
}
