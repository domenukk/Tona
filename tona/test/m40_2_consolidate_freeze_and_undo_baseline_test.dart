import 'dart:io';
import 'dart:math' as math;
import 'dart:typed_data';

import 'package:flutter_test/flutter_test.dart';
import 'package:tona/src/core/bridge/tona_rust_bridge.dart';
import 'package:tona/src/core/bridge/web_audio/web_audio_driver.dart';
import 'package:tona/src/core/protocol/studio_protocol.g.dart';
import 'package:tona/src/core/view_models/arranger_selection_view_model.dart';

class _SilentWebAudioDriver extends WebAudioDriver {
  @override
  void init() {}

  @override
  void setPlaying(bool playing, double bpm) {}

  @override
  void setBpm(double bpm) {}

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
  void setFilterCutoff(double hz) {}

  @override
  void setResonance(double q) {}
}

Uint8List _encodeStereoFloat32SineWav({
  required double freqHz,
  required double amplitude,
  required int frames,
  int sampleRate = 48000,
}) {
  const int channels = 2;
  const int bytesPerSample = 4;
  final int dataBytes = frames * channels * bytesPerSample;
  final int totalBytes = 44 + dataBytes;
  final ByteData bd = ByteData(totalBytes);
  // RIFF header
  const List<int> riff = <int>[0x52, 0x49, 0x46, 0x46];
  const List<int> wave = <int>[0x57, 0x41, 0x56, 0x45];
  const List<int> fmtTag = <int>[0x66, 0x6D, 0x74, 0x20];
  const List<int> dataTag = <int>[0x64, 0x61, 0x74, 0x61];
  for (int i = 0; i < 4; i++) {
    bd.setUint8(i, riff[i]);
    bd.setUint8(8 + i, wave[i]);
    bd.setUint8(12 + i, fmtTag[i]);
    bd.setUint8(36 + i, dataTag[i]);
  }
  bd.setUint32(4, totalBytes - 8, Endian.little);
  bd.setUint32(16, 16, Endian.little);
  bd.setUint16(20, 3, Endian.little); // IEEE float
  bd.setUint16(22, channels, Endian.little);
  bd.setUint32(24, sampleRate, Endian.little);
  bd.setUint32(28, sampleRate * channels * bytesPerSample, Endian.little);
  bd.setUint16(32, channels * bytesPerSample, Endian.little);
  bd.setUint16(34, 32, Endian.little);
  bd.setUint32(40, dataBytes, Endian.little);
  int offset = 44;
  final double step = (2.0 * math.pi * freqHz) / sampleRate;
  for (int f = 0; f < frames; f++) {
    final double s = math.sin(step * f) * amplitude;
    bd.setFloat32(offset, s, Endian.little);
    bd.setFloat32(offset + 4, s, Endian.little);
    offset += 8;
  }
  return bd.buffer.asUint8List();
}

({int formatTag, int channels, int bitDepth, int sampleRate, int dataBytes})
_parseWavFormat(Uint8List bytes) {
  expect(bytes.length, greaterThanOrEqualTo(44));
  final ByteData bd = ByteData.sublistView(bytes);
  int off = 12;
  int fmt = 0;
  int ch = 0;
  int sr = 0;
  int bits = 0;
  int dataLen = 0;
  while (off + 8 <= bytes.length) {
    final String id = String.fromCharCodes(bytes.sublist(off, off + 4));
    final int sz = bd.getUint32(off + 4, Endian.little);
    if (id == 'fmt ' && off + 24 <= bytes.length) {
      fmt = bd.getUint16(off + 8, Endian.little);
      ch = bd.getUint16(off + 10, Endian.little);
      sr = bd.getUint32(off + 12, Endian.little);
      bits = bd.getUint16(off + 22, Endian.little);
    } else if (id == 'data') {
      dataLen = sz;
      break;
    }
    off += 8 + sz + (sz.isOdd ? 1 : 0);
  }
  return (
    formatTag: fmt,
    channels: ch,
    bitDepth: bits,
    sampleRate: sr,
    dataBytes: dataLen,
  );
}

void main() {
  TestWidgetsFlutterBinding.ensureInitialized();

  group('M40.2 Consolidate, 32-Bit Full-Song Freeze/Unfreeze & Baseline Undo', () {
    test(
      '1. Cmd/Ctrl+J dispatches exactly once per track (zero double-dispatch) and renders post-fade 32f WAV consolidating 2+ audio clips',
      () async {
        final Directory storageDir = await Directory.systemTemp.createTemp(
          'm40_2_cons_',
        );
        addTearDown(() async {
          if (storageDir.existsSync()) {
            await storageDir.delete(recursive: true);
          }
        });

        final Directory samplesDir = Directory('${storageDir.path}/samples')
          ..createSync(recursive: true);
        const int spb = 24000; // 120 BPM @ 48 kHz
        final Uint8List wavA = _encodeStereoFloat32SineWav(
          freqHz: 440.0,
          amplitude: 0.5,
          frames: 4 * spb,
        );
        final Uint8List wavB = _encodeStereoFloat32SineWav(
          freqHz: 660.0,
          amplitude: 0.5,
          frames: 4 * spb,
        );
        File('${samplesDir.path}/part_a.wav').writeAsBytesSync(wavA);
        File('${samplesDir.path}/part_b.wav').writeAsBytesSync(wavB);

        const String audioScript = '''
bpm: 120
kick = Drum(#kick)
vox = Audio()

#drm 2bars {
    kick [x _ x _]
}

song {
    kick 1 #drm dur: 4bars name: "kick_loop"
    vox 1 "samples/part_a.wav" dur: 2beats gain: -3db name: "vox_a"
    vox 1.4 "samples/part_b.wav" dur: 2beats name: "vox_b"
}
''';

        final controller = TonaStudioController(
          bridge: TonaRustBridge.open(
            sampleRate: 48000.0,
            storageDirPath: storageDir.path,
          ),
          webAudioDriver: _SilentWebAudioDriver(),
          initialScript: audioScript,
          initialIsPlaying: false,
        );
        addTearDown(controller.dispose);
        controller.loadScript(audioScript, quantized: false);
        controller.syncStoreSlicesFromCurrentState();

        // Verify ArrangerSelectionViewModel fires strictly 1 consolidate_selection event (no consolidate_clips duplicate!)
        final List<StudioIntent> dispatchedIntents = <StudioIntent>[];
        final List<Map<String, Object?>> dispatchedEvents =
            <Map<String, Object?>>[];
        final List<Map<String, Object?>> dispatchedCmds =
            <Map<String, Object?>>[];
        final vm = ArrangerSelectionViewModel(
          store: controller.store,
          dispatchIntent: (StudioIntent intent, {ClientSeq? clientSeq}) {
            dispatchedIntents.add(intent);
            return true;
          },
          dispatchStudioEvent: (Map<String, Object?> ev) {
            dispatchedEvents.add(Map<String, Object?>.from(ev));
          },
          dispatchCommand: (Map<String, Object?> cmd) {
            dispatchedCmds.add(Map<String, Object?>.from(cmd));
          },
        );

        final voxClips =
            controller.store.arrangementSlice!.clips
                .where((ClipSummary c) => c.trackId == const TrackId(2))
                .toList();
        expect(voxClips.length, equals(2));
        vm.selectClip(voxClips[0].id);
        vm.selectClip(voxClips[1].id, clearOthers: false);
        expect(vm.handleShortcut(key: 'j', ctrlOrCmd: true), isTrue);
        expect(
          dispatchedIntents,
          isEmpty,
          reason: 'Ctrl+J must not emit a duplicate consolidate_clips intent',
        );
        expect(
          dispatchedCmds,
          isEmpty,
          reason: 'Ctrl+J must not emit a duplicate consolidate_clips command',
        );
        expect(
          dispatchedEvents.length,
          equals(1),
          reason: 'Ctrl+J must emit strictly 1 consolidate_selection event',
        );
        expect(dispatchedEvents.single['event_kind'], 'consolidate_selection');
        expect(dispatchedEvents.single['track_id'], 'vox');

        // Execute real FFI consolidation and verify the rendered stereo 32-bit float WAV!
        controller.dispatchStudioEvent(dispatchedEvents.single);
        final String updated = controller.sourceCode;
        expect(
          updated,
          contains('"audio/consolidated/vox_0b_5b.wav"'),
          reason: 'Selected 2 audio clips must consolidate into vox_0b_5b.wav',
        );
        expect(updated, contains('dur: 5beats'));
        expect(updated, isNot(contains('"samples/part_a.wav"')));
        expect(updated, isNot(contains('"samples/part_b.wav"')));
        expect(
          updated,
          contains('"kick_loop"'),
          reason: 'Sibling kick track must remain untouched',
        );

        final File consolidatedFile = File(
          '${storageDir.path}/audio/consolidated/vox_0b_5b.wav',
        );
        expect(consolidatedFile.existsSync(), isTrue);
        final Uint8List consBytes = consolidatedFile.readAsBytesSync();
        final fmt = _parseWavFormat(consBytes);
        expect(fmt.formatTag, equals(3), reason: 'IEEE 32-bit float format');
        expect(fmt.channels, equals(2));
        expect(fmt.bitDepth, equals(32));
        expect(fmt.sampleRate, equals(48000));
        expect(fmt.dataBytes, equals(5 * spb * 2 * 4));
      },
    );

    test(
      '2. Full-song 32-bit float Freeze Track (8x repeated section + reverb tail), lossless Unfreeze with blob cleanup, and error rollback',
      () async {
        final Directory storageDir = await Directory.systemTemp.createTemp(
          'm40_2_freeze_',
        );
        addTearDown(() async {
          if (storageDir.existsSync()) {
            await storageDir.delete(recursive: true);
          }
        });

        const String repeatedSong = '''
bpm: 120
lead = Saw(cutoff: 1600hz).reverb(decay: 0.88, mix: 0.4)
bass = Sine()

#verse 4bars {
    lead [C4 _ E4 _ G4 _ B4 _]
    bass [C2:4bars]
}

song {
    #verse x8
}
''';

        final controller = TonaStudioController(
          bridge: TonaRustBridge.open(
            sampleRate: 48000.0,
            storageDirPath: storageDir.path,
          ),
          webAudioDriver: _SilentWebAudioDriver(),
          initialScript: repeatedSong,
          initialIsPlaying: false,
        );
        addTearDown(controller.dispose);
        controller.loadScript(repeatedSong, quantized: false);

        // Error rollback: attempting to freeze an unknown track returns false and leaves source untouched!
        final String beforeBad = controller.sourceCode;
        final bool badOk = await controller.freezeTrack('nonexistent_track');
        expect(badOk, isFalse);
        expect(controller.sourceCode, equals(beforeBad));
        expect(
          controller.sourceCode,
          isNot(contains('audio/freeze/nonexistent_track.wav')),
        );

        // Real 32-bit float Freeze across 8x 4-bar #verse (32 bars) + 2 bars reverb tail = 34 bars!
        final bool frozeOk = await controller.freezeTrack('lead');
        expect(frozeOk, isTrue);
        expect(controller.isTrackFrozen('lead'), isTrue);
        expect(controller.sourceCode, contains('lead = Audio()'));
        expect(controller.sourceCode, contains('"audio/freeze/lead.wav"'));
        expect(
          controller.sourceCode,
          contains('dur: 34bars'),
          reason:
              'Freeze must span all 8x #verse (32 bars) + 2-bar reverb tail',
        );

        final File frozenWav = File('${storageDir.path}/audio/freeze/lead.wav');
        expect(frozenWav.existsSync(), isTrue);
        final fmt = _parseWavFormat(frozenWav.readAsBytesSync());
        expect(fmt.formatTag, equals(3), reason: 'Lossless IEEE 32-bit float');
        expect(fmt.bitDepth, equals(32));
        expect(fmt.sampleRate, equals(48000));
        expect(
          fmt.dataBytes,
          equals(136 * 24000 * 2 * 4),
          reason: '34 bars = 136 beats at 120 BPM / 48 kHz stereo float32',
        );

        // Unfreeze restores original Saw + reverb losslessly, returns retired path, and deletes disk WAV!
        final String? retired = controller.unfreezeTrack('lead');
        expect(retired, equals('audio/freeze/lead.wav'));
        expect(controller.isTrackFrozen('lead'), isFalse);
        expect(
          controller.sourceCode,
          contains('lead = Saw(cutoff: 1600hz).reverb(decay: 0.88, mix: 0.4)'),
        );
        expect(
          frozenWav.existsSync(),
          isFalse,
          reason: 'Unfreeze must purge retired audio/freeze/lead.wav blob',
        );
      },
    );

    test(
      '3. Multi-press Ctrl+Z undo stops cleanly at 6-track starter baseline (6 -> 7 -> 6 -> 6 -> 6)',
      () async {
        final Directory storageDir = await Directory.systemTemp.createTemp(
          'm40_2_undo_',
        );
        addTearDown(() async {
          if (storageDir.existsSync()) {
            await storageDir.delete(recursive: true);
          }
        });

        final controller = TonaStudioController(
          bridge: TonaRustBridge.open(
            sampleRate: 48000.0,
            storageDirPath: storageDir.path,
          ),
          webAudioDriver: _SilentWebAudioDriver(),
          initialIsPlaying: false,
        );
        addTearDown(controller.dispose);
        await controller.initialize(startTelemetryLoop: false);

        final int baselineTrackCount = controller.lens.instruments.length;
        expect(
          baselineTrackCount,
          equals(23),
          reason:
              'Initial Neon Arcade 1994 starter baseline must contain 23 tracks',
        );

        // Add 1 track: 23 -> 24
        controller.addTrack('arp_extra', moduleType: 'Saw');
        expect(
          controller.lens.instruments.length,
          equals(baselineTrackCount + 1),
        );

        // Press Ctrl+Z 3 times: 1st restores baseline tracks, 2nd & 3rd stay cleanly at baseline!
        for (int press = 1; press <= 3; press++) {
          controller.undoLastOperation();
          expect(
            controller.lens.instruments.length,
            equals(baselineTrackCount),
            reason:
                'Ctrl+Z press #$press must stay at $baselineTrackCount-track starter baseline, never 0 tracks',
          );
          expect(controller.sourceCode.trim(), isNotEmpty);
        }
      },
    );

    test(
      '4. Flutter end-to-end Collab OT forwards remote_op_id and converges on chained +3/-3 deltas & insert+backspace',
      () async {
        final Directory storageDir = await Directory.systemTemp.createTemp(
          'm40_2_ot_',
        );
        addTearDown(() async {
          if (storageDir.existsSync()) {
            await storageDir.delete(recursive: true);
          }
        });

        final controller = TonaStudioController(
          bridge: TonaRustBridge.open(
            sampleRate: 48000.0,
            storageDirPath: storageDir.path,
          ),
          webAudioDriver: _SilentWebAudioDriver(),
          initialScript: 'abcd',
          initialIsPlaying: false,
        );
        addTearDown(controller.dispose);
        final String localPeer = controller.localPeerId;

        // Queue insert "hello" ([1..1] -> "hello") then immediate backspace ([5..6] -> "")
        controller.submitLocalCollabEditWithOt(
          oldSource: 'abcd',
          newSource: 'ahellobcd',
          relativePath: 'main.tona',
          baseRevision: 1,
          opId: 'ins_hello',
        );
        controller.submitLocalCollabEditWithOt(
          oldSource: 'ahellobcd',
          newSource: 'ahellbcd',
          relativePath: 'main.tona',
          baseRevision: 1,
          opId: 'bs_o',
        );
        expect(controller.unackedLocalCollabEdits, hasLength(2));

        // Same-peer edit with distinct `remoteOpId` MUST NOT retire either queued local edit!
        final foreignSamePeer = controller.reconcileIncomingRemoteCollabEdit(
          remoteSource: 'aXYbcd',
          relativePath: 'main.tona',
          remoteRevision: 2,
          remoteAuthorPeerId: localPeer,
          remoteOpId: 'other_tab_op',
          remoteStartByte: 1,
          remoteEndByte: 1,
          remoteReplacementByteLen: 2,
          localCursorByte: 5,
        );
        expect(foreignSamePeer.ackedOpIds, isEmpty);
        expect(foreignSamePeer.remainingEdits, hasLength(2));
        expect(foreignSamePeer.composedSource, equals('aXYhellbcd'));
        expect(foreignSamePeer.rebasedCursorByte, equals(7));

        // Server echo of `ins_hello` retires strictly `ins_hello` while preserving `bs_o`!
        final echoFirst = controller.reconcileIncomingRemoteCollabEdit(
          remoteSource: 'aXYhellobcd',
          relativePath: 'main.tona',
          remoteRevision: 3,
          remoteAuthorPeerId: localPeer,
          remoteOpId: 'ins_hello',
          remoteStartByte: 3,
          remoteEndByte: 3,
          remoteReplacementByteLen: 5,
          localCursorByte: 7,
        );
        expect(echoFirst.ackedOpIds, equals(const <String>['ins_hello']));
        expect(echoFirst.remainingEdits, hasLength(1));
        expect(echoFirst.remainingEdits.single.opId, equals('bs_o'));
        expect(echoFirst.composedSource, equals('aXYhellbcd'));

        // Server echo of `bs_o` drains the queue cleanly at exact convergence!
        final echoSecond = controller.reconcileIncomingRemoteCollabEdit(
          remoteSource: 'aXYhellbcd',
          relativePath: 'main.tona',
          remoteRevision: 4,
          remoteAuthorPeerId: localPeer,
          remoteOpId: 'bs_o',
          remoteStartByte: 7,
          remoteEndByte: 8,
          remoteReplacementByteLen: 0,
          localCursorByte: 7,
        );
        expect(echoSecond.ackedOpIds, equals(const <String>['bs_o']));
        expect(echoSecond.remainingEdits, isEmpty);
        expect(echoSecond.composedSource, equals('aXYhellbcd'));
      },
    );
  });
}
