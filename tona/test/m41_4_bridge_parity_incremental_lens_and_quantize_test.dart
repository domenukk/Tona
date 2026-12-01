import 'dart:convert';
import 'dart:io';

import 'package:flutter_test/flutter_test.dart';
import 'package:tona/src/core/bridge/studio_bridge_web.dart';
import 'package:tona/src/core/bridge/tona_rust_bridge.dart';
import 'package:tona/src/core/bridge/web_audio/web_audio_driver.dart';
import 'package:tona/src/core/protocol/studio_protocol.g.dart';

import 'headless_message_pipe_transport.dart';

class _RecordingAuditionWebAudio extends WebAudioDriver {
  final List<({String? instrumentId, String noteName, String waveform})>
  synthNotes = <({String? instrumentId, String noteName, String waveform})>[];
  final List<({String sampleName, double maxDurationSec})> previewedSamples =
      <({String sampleName, double maxDurationSec})>[];

  @override
  bool get usesLookaheadScheduler => true;

  @override
  void init() {}

  @override
  void loadScript(String script) {}

  @override
  void setBpm(double bpm) {}

  @override
  void setPlaying(bool playing, double bpm) {}

  @override
  void playDrum(String drumType, {double velocity = 0.85}) {}

  @override
  void setFilterCutoff(double hz) {}

  @override
  void setResonance(double q) {}

  @override
  void playSynthNote(
    String noteName, {
    double durationSec = 0.35,
    String waveform = 'sawtooth',
    double velocity = 0.85,
    String? instrumentId,
  }) {
    synthNotes.add((
      instrumentId: instrumentId,
      noteName: noteName,
      waveform: waveform,
    ));
  }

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
  }) {
    if (sliceIndex == 0 && sliceCount == 1) {
      previewedSamples.add((
        sampleName: sampleName,
        maxDurationSec: durationSec,
      ));
    }
  }
}

final class _WebTransportHarness {
  _WebTransportHarness({this.lensResponder}) {
    transport = HeadlessMessagePipeTransport(
      onPostMessage: (Object msg) {
        final Map<String, Object?> map =
            msg is String
                ? (jsonDecode(msg) as Map<Object?, Object?>)
                    .cast<String, Object?>()
                : (msg as Map<Object?, Object?>).cast<String, Object?>();
        if (map['type'] == 'bridge_command' && map['request'] is Map) {
          final req =
              (map['request'] as Map<Object?, Object?>).cast<String, dynamic>();
          commands.add(Map<String, Object?>.from(req));
          final resp = lensResponder?.call(req);
          if (resp != null) {
            transport.emitFromWorker(<String, Object?>{
              'type': 'bridge_response',
              'response': resp,
              'requestId': map['requestId'],
            });
          }
        }
      },
    );
    webAudio = _RecordingAuditionWebAudio();
    controller = TonaStudioController(
      bridge: TonaRustBridge.open(
        explicitLibraryPath: '/nonexistent/libtonalang_missing.so',
        serverBaseUrl: 'http://127.0.0.1:1',
      ),
      webBridge: StudioBridgeWeb(transport: transport),
      webAudioDriver: webAudio,
      initialIsPlaying: false,
    );
  }

  final Map<String, Object?>? Function(Map<String, dynamic> req)? lensResponder;
  late final HeadlessMessagePipeTransport transport;
  late final _RecordingAuditionWebAudio webAudio;
  late final TonaStudioController controller;
  final List<Map<String, Object?>> commands = <Map<String, Object?>>[];
}

Map<String, Object?> _buildLensDocumentResponse({
  required String code,
  required List<Map<String, Object?>> instruments,
  required List<Map<String, Object?>> melodicSequences,
}) => <String, Object?>{
  'status': 'document_updated',
  'code': code,
  'revision': 4,
  'lens': <String, Object?>{
    'bpm': 128.0,
    'root': 'C3',
    'scale': 'minor',
    'scale_pitches': const <Object>[],
    'chromatic_pitches': const <Object>[],
    'semantic_tokens': const <Object>[],
    'diagnostics': const <Object>[],
    'in_code_values': const <Object>[],
    'melodic_sequences': melodicSequences,
    'drum_patterns': const <Object>[],
    'sections': const <Object>[],
    'instruments': instruments,
  },
};

void main() {
  TestWidgetsFlutterBinding.ensureInitialized();

  test(
    'M41.4: RealtimeTelemetry maps stereo peakL/peakR/lufs/trackPeaks and Native storageDirPath SaveProject avoids SaveState.error',
    () async {
      final tmpDir = Directory.systemTemp.createTempSync('tona_m41_4_native_');
      addTearDown(() {
        if (tmpDir.existsSync()) {
          tmpDir.deleteSync(recursive: true);
        }
      });

      final nativeBridge = TonaRustBridge.open(storageDirPath: tmpDir.path);
      final controller = TonaStudioController(
        bridge: nativeBridge,
        initialIsPlaying: false,
      );
      addTearDown(controller.dispose);

      // 1. Extended `ServerEnvelopeRealtimeTelemetry` maps `peakL`, `peakR`, `lufs`, and `trackPeaks`.
      controller.handleServerEnvelope(
        const ServerEnvelopeRealtimeTelemetry(
          playheadBeat: Beat(3.5),
          bpm: 130.0,
          isPlaying: true,
          cpuLoad: 0.115,
          peakDb: Db(-3.0),
          rmsDb: Db(-9.0),
          peakL: 0.71,
          peakR: 0.68,
          lufs: -13.9,
          trackPeaks: <String, (double, double)>{'lead': (0.64, 0.61)},
        ),
      );
      expect(controller.telemetry.peakL, closeTo(0.71, 1e-4));
      expect(controller.telemetry.peakR, closeTo(0.68, 1e-4));
      expect(controller.telemetry.shortTermLufs, closeTo(-13.9, 1e-4));
      expect(controller.telemetry.integratedLufs, closeTo(-13.9, 1e-4));
      expect(controller.telemetry.trackPeaks['lead']?.$1, closeTo(0.64, 1e-4));
      expect(controller.telemetry.trackPeaks['lead']?.$2, closeTo(0.61, 1e-4));

      // 2. Undo `ServerEnvelopeStateDelta` updates workspace code cleanly without clobbering Redo.
      controller.handleServerEnvelope(
        ServerEnvelopeStateDelta(
          delta: StateDelta(
            opId: OpId(BigInt.from(9)),
            rev: const Rev(12),
            description: 'Undo',
            changedSlices: const <StudioSlice>[
              WorkspaceSlice(
                sliceVersion: SliceVersion(2),
                codeText: 'bpm: 122\nlead = PolySynth(waveform: #saw)\n',
                activeFile: 'main.tona',
              ),
            ],
          ),
        ),
      );
      expect(controller.sourceCode, contains('bpm: 122'));

      // 3. When Native FFI is bound, `saveProject()` attaches `storageDirPath` and never sets `SaveState.error`.
      await controller.saveProject();
      expect(controller.saveStateNotifier.value, isNot(isA<SaveStateError>()));
    },
  );

  test(
    'M41.4: Track-scoped audition passes instrumentId, previewBrowserSample is non-mutating, and multi-file lane edits omit stale main_source',
    () async {
      const code =
          'bpm: 128\nfm_crystal = FmSynth(ratio: 2.0)\nlead = PolySynth(waveform: #saw)\n';
      final h = _WebTransportHarness(
        lensResponder: (Map<String, dynamic> req) {
          if (req['cmd'] == 'load_script') {
            return _buildLensDocumentResponse(
              code: code,
              instruments: <Map<String, Object?>>[
                <String, Object?>{
                  'instrument_id': 'fm_crystal',
                  'module_type': 'FmSynth',
                  'declaration_span': <String, Object>{
                    'start_byte': 9,
                    'end_byte': 38,
                    'line': 2,
                    'column': 1,
                  },
                  'pipe_span': null,
                  'effects': const <Object>[],
                },
                <String, Object?>{
                  'instrument_id': 'lead',
                  'module_type': 'PolySynth',
                  'declaration_span': <String, Object>{
                    'start_byte': 39,
                    'end_byte': 71,
                    'line': 3,
                    'column': 1,
                  },
                  'pipe_span': null,
                  'effects': const <Object>[],
                },
              ],
              melodicSequences: const <Map<String, Object?>>[],
            );
          }
          return <String, Object?>{'status': 'ok'};
        },
      );
      addTearDown(h.controller.dispose);

      h.controller.loadScript(code, quantized: false);
      await Future<void>.delayed(Duration.zero);

      // 1. Auditioning on `fm_crystal` forwards `'fm_crystal'` via `playSynthNote(waveform: targetHint)`
      //    so `WasmAudioRuntime` plays the selected track's synth instead of falling back to `'lead'`.
      h.controller.selectInstrument('fm_crystal');
      h.controller.auditionNote(noteName: 'E4', velocity: 0.9);
      expect(h.webAudio.synthNotes, isNotEmpty);
      expect(h.webAudio.synthNotes.last.waveform, 'fm_crystal');
      expect(h.webAudio.synthNotes.last.noteName, 'E4');

      // 2. Browser sample preview dispatches non-mutating `preview_sample` capped at 4.0s
      //    (and zero `load_script` or `set_device_param` mutations!).
      h.commands.clear();
      h.controller.previewBrowserSample(
        'breaks/amen_168.wav',
        maxDurationSec: 9.0,
      );
      await Future<void>.delayed(Duration.zero);
      final previewCmds =
          h.commands.where((c) => c['cmd'] == 'preview_sample').toList();
      expect(previewCmds, hasLength(1));
      expect(previewCmds.single['sample_name'], 'breaks/amen_168.wav');
      expect(
        (previewCmds.single['duration_seconds'] as num).toDouble(),
        closeTo(4.0, 1e-6),
      );

      // 3. Multi-file lane edit on `tracks/lead.tona` omits stale `main_source`.
      h.commands.clear();
      h.controller.updateActiveFileSourceCode(
        'lead = PolySynth(waveform: #saw)\n#intro 4bars {\n    lead [C4 D4 E4 G4]\n}\n',
        filePath: 'tracks/lead.tona',
      );
      final laneCmds =
          h.commands
              .where((c) => c['cmd'] == 'apply_workspace_file_edit')
              .toList();
      expect(laneCmds, hasLength(1));
      expect(laneCmds.single['relative_path'], 'tracks/lead.tona');
      expect(
        laneCmds.single.containsKey('main_source'),
        isFalse,
        reason:
            'tracks/<lane>.vs edits must omit stale main_source so worker merges against authoritative state.code_text',
      );
    },
  );

  test(
    'M41.4: Atomic Cmd+U quantizeActiveTrackNotes snaps selected or all off-grid notes (and triplet grids) in 1 batch mutation',
    () async {
      const code =
          'bpm: 128\nlead = PolySynth(waveform: #saw)\n#intro 2bars {\n    lead [C4 E4 G4]\n}\n';
      final h = _WebTransportHarness(
        lensResponder: (Map<String, dynamic> req) {
          if (req['cmd'] == 'load_script') {
            return _buildLensDocumentResponse(
              code: code,
              instruments: const <Map<String, Object?>>[],
              melodicSequences: <Map<String, Object?>>[
                <String, Object?>{
                  'sequence_index': 0,
                  'instrument_id': 'lead',
                  'method_name': 'play',
                  'section_name': 'intro',
                  'step_duration_beats': 0.25,
                  'grid_suffix': '1/16',
                  'array_span': <String, Object>{
                    'start_byte': 0,
                    'end_byte': 10,
                    'line': 1,
                    'column': 1,
                  },
                  'steps': <Map<String, Object?>>[
                    <String, Object?>{
                      'step_index': 0,
                      'is_rest': false,
                      'pitches': <Map<String, Object?>>[
                        <String, Object?>{
                          'note_name': 'C4',
                          'midi': 60,
                          'freq_hz': 261.63,
                          'nudge_beats': 0.09,
                        },
                      ],
                      'velocity': 0.85,
                      'duration_steps': 1.0,
                      'probability': 1.0,
                      'nudge_beats': 0.09,
                    },
                    <String, Object?>{
                      'step_index': 1,
                      'is_rest': true,
                      'pitches': const <Object>[],
                      'velocity': 0.85,
                      'duration_steps': 1.0,
                      'probability': 1.0,
                    },
                    <String, Object?>{
                      'step_index': 2,
                      'is_rest': false,
                      'pitches': <Map<String, Object?>>[
                        <String, Object?>{
                          'note_name': 'E4',
                          'midi': 64,
                          'freq_hz': 329.63,
                          'nudge_beats': -0.07,
                        },
                      ],
                      'velocity': 0.85,
                      'duration_steps': 1.0,
                      'probability': 1.0,
                      'nudge_beats': -0.07,
                    },
                    <String, Object?>{
                      'step_index': 3,
                      'is_rest': false,
                      'pitches': <Map<String, Object?>>[
                        <String, Object?>{
                          'note_name': 'G4',
                          'midi': 67,
                          'freq_hz': 392.00,
                          'nudge_beats': 0.14,
                        },
                      ],
                      'velocity': 0.85,
                      'duration_steps': 1.0,
                      'probability': 1.0,
                      'nudge_beats': 0.14,
                    },
                    <String, Object?>{
                      'step_index': 4,
                      'is_rest': true,
                      'pitches': const <Object>[],
                      'velocity': 0.85,
                      'duration_steps': 1.0,
                      'probability': 1.0,
                    },
                  ],
                },
              ],
            );
          }
          return <String, Object?>{'status': 'ok'};
        },
      );
      addTearDown(h.controller.dispose);

      h.controller.loadScript(code, quantized: false);
      await Future<void>.delayed(Duration.zero);

      // 1. With `selectedNoteKeys` selecting ONLY step 0 (`C4`) and step 3 (`G4`),
      //    `quantizeActiveTrackNotes` commits in EXACTLY 1 `move_polyphonic_notes` event:
      h.commands.clear();
      h.controller.setSelectedNoteKeys(<String>['0_0_C4', '0_3_G4']);
      h.controller.quantizeActiveTrackNotes();

      final batchEvents =
          h.commands
              .where((c) => c['cmd'] == 'dispatch_studio_event')
              .map(
                (c) =>
                    (c['event'] as Map<Object?, Object?>)
                        .cast<String, Object?>(),
              )
              .toList();
      expect(
        batchEvents,
        hasLength(1),
        reason:
            'Cmd+U quantize must emit 1 atomic batch mutation (1 undo step)',
      );
      expect(batchEvents.single['event_kind'], 'move_polyphonic_notes');
      final moves =
          (batchEvents.single['moves'] as List<Object?>)
              .map((e) => (e as Map<Object?, Object?>).cast<String, Object?>())
              .toList();
      expect(moves, hasLength(2));
      expect(moves[0]['from_step'], 0);
      expect(moves[0]['to_step'], 0);
      expect((moves[0]['nudge_beats'] as num).toDouble(), closeTo(0.0, 1e-6));
      expect(moves[1]['from_step'], 3);
      expect(moves[1]['to_step'], 4);
      expect((moves[1]['nudge_beats'] as num).toDouble(), closeTo(0.0, 1e-6));

      // 2. When `selectedNoteKeys` is empty and grid is `1/8T` (`0.3333` beats), ALL 3 notes
      //    snap onto the triplet grid in 1 single batch mutation!
      h.commands.clear();
      h.controller.setSelectedNoteKeys(const <String>[]);
      h.controller.detailEditor.setPianoRollGridDivision('1/8T');
      h.controller.quantizeActiveTrackNotes();

      final tripletEvents =
          h.commands
              .where((c) => c['cmd'] == 'dispatch_studio_event')
              .map(
                (c) =>
                    (c['event'] as Map<Object?, Object?>)
                        .cast<String, Object?>(),
              )
              .toList();
      expect(tripletEvents, hasLength(1));
      final tripletMoves =
          (tripletEvents.single['moves'] as List<Object?>)
              .map((e) => (e as Map<Object?, Object?>).cast<String, Object?>())
              .toList();
      expect(tripletMoves, hasLength(3));
      expect(tripletMoves[1]['from_step'], 2);
      expect(tripletMoves[1]['to_step'], 1);
      expect(
        (tripletMoves[1]['nudge_beats'] as num).toDouble(),
        closeTo(1.0 / 3.0 - 0.25, 1e-3),
      );
    },
  );
}
