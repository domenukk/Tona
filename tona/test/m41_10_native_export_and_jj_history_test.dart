import 'dart:io';
import 'dart:math' as math;
import 'dart:typed_data';

import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:tona/src/core/bridge/tona_native_executor.dart';
import 'package:tona/src/core/bridge/tona_rust_bridge.dart';
import 'package:tona/src/core/models/studio_collab_models.dart';
import 'package:tona/src/core/protocol/studio_protocol.g.dart';
import 'package:tona/src/features/export/export_studio_modal.dart';
import 'package:tona/src/features/preferences/theme_manager.dart';
import 'package:tona/src/features/studio/docking_layout_engine.dart';
import 'package:tona/src/features/studio/live_studio_right_inspector.dart';

import 'test_font_loader.dart';

double _rmsFromPcmWav(Uint8List wavBytes) {
  if (wavBytes.length <= 44) return 0.0;
  final decoded = decodeWavBytesForSampleBank(wavBytes);
  final pcm = decoded.interleavedPcm;
  if (pcm == null || pcm.isEmpty) return 0.0;
  double sumSq = 0.0;
  for (final double s in pcm) {
    sumSq += s * s;
  }
  return math.sqrt(sumSq / pcm.length);
}

int _wavFormatTag(Uint8List wavBytes) {
  if (wavBytes.length < 22) return 0;
  return wavBytes[20] | (wavBytes[21] << 8);
}

int _wavSampleRate(Uint8List wavBytes) {
  if (wavBytes.length < 28) return 0;
  return wavBytes[24] |
      (wavBytes[25] << 8) |
      (wavBytes[26] << 16) |
      (wavBytes[27] << 24);
}

int _countGifFrames(Uint8List gifBytes) {
  if (gifBytes.length < 14) return 0;
  if (String.fromCharCodes(gifBytes.sublist(0, 6)) != 'GIF89a') return 0;
  int pos = 13;
  final packed = gifBytes[10];
  if ((packed & 0x80) != 0) {
    pos += (1 << ((packed & 0x07) + 1)) * 3;
  }
  int frames = 0;
  while (pos < gifBytes.length) {
    final sentinel = gifBytes[pos++];
    if (sentinel == 0x3B) break;
    if (sentinel == 0x21) {
      if (pos >= gifBytes.length) break;
      final label = gifBytes[pos++];
      if (label == 0xF9) {
        pos += 6;
      } else {
        while (pos < gifBytes.length) {
          final bl = gifBytes[pos++];
          if (bl == 0) break;
          pos += bl;
        }
      }
    } else if (sentinel == 0x2C) {
      if (pos + 9 >= gifBytes.length) break;
      final ip = gifBytes[pos + 8];
      pos += 9;
      if ((ip & 0x80) != 0) {
        pos += (1 << ((ip & 0x07) + 1)) * 3;
      }
      pos += 1;
      while (pos < gifBytes.length) {
        final bl = gifBytes[pos++];
        if (bl == 0) break;
        pos += bl;
      }
      frames++;
    } else {
      break;
    }
  }
  return frames;
}

class _InterceptingNativeBridge implements TonaRustBridge {
  _InterceptingNativeBridge({required TonaRustBridge delegate})
    : _delegate = delegate;

  final TonaRustBridge _delegate;
  final List<Map<String, Object?>> capturedCommands = <Map<String, Object?>>[];

  @override
  TonaNativeExecutor get nativeExecutor => _delegate.nativeExecutor;

  @override
  String? get activeSessionHash => _delegate.activeSessionHash;

  @override
  set activeSessionHash(String? value) => _delegate.activeSessionHash = value;

  @override
  void Function(Map<String, dynamic> response)? get onMessage =>
      _delegate.onMessage;

  @override
  set onMessage(void Function(Map<String, dynamic> response)? cb) =>
      _delegate.onMessage = cb;

  @override
  Stream<ServerEnvelope> get serverEvents => _delegate.serverEvents;

  @override
  bool postIntent(
    StudioIntent intent, {
    ClientSeq clientSeq = const ClientSeq(0),
  }) => _delegate.postIntent(intent, clientSeq: clientSeq);

  @override
  bool postCommand(
    StudioCommand command, {
    ClientSeq clientSeq = const ClientSeq(0),
    Rev baseRev = const Rev(0),
  }) => _delegate.postCommand(command, clientSeq: clientSeq, baseRev: baseRev);

  @override
  bool get hasExplicitStorageDir => _delegate.hasExplicitStorageDir;

  @override
  bool get hasExplicitServerBaseUrl => _delegate.hasExplicitServerBaseUrl;

  @override
  bool get hasExplicitWsBaseUrl => _delegate.hasExplicitWsBaseUrl;

  @override
  String get storageDirPath => _delegate.storageDirPath;

  @override
  String get serverBaseUrl => _delegate.serverBaseUrl;

  @override
  String get wsBaseUrl => _delegate.wsBaseUrl;

  @override
  String get authToken => _delegate.authToken;

  @override
  void applyCustomServerUrls({
    String? customHttpUrl,
    String? customWsUrl,
    String? authToken,
    bool forceOverrideExplicit = false,
  }) => _delegate.applyCustomServerUrls(
    customHttpUrl: customHttpUrl,
    customWsUrl: customWsUrl,
    authToken: authToken,
    forceOverrideExplicit: forceOverrideExplicit,
  );

  @override
  bool get isNativeFfiBound => _delegate.isNativeFfiBound;

  @override
  Map<String, dynamic> executeNativeCommandSync(Map<String, dynamic> request) =>
      _delegate.executeNativeCommandSync(request);

  @override
  Map<String, dynamic> sendCommand(Map<String, dynamic> payload) =>
      _delegate.sendCommand(payload);

  @override
  Map<String, dynamic> dispatchStudioEvent(Map<String, dynamic> eventPayload) =>
      _delegate.dispatchStudioEvent(eventPayload);

  @override
  Future<List<ModuleCatalogEntry>> getModuleCatalog() =>
      _delegate.getModuleCatalog();

  @override
  Future<Map<String, dynamic>> executeCommand(Map<String, dynamic> request) {
    capturedCommands.add(Map<String, Object?>.from(request));
    return _delegate.executeCommand(request);
  }

  @override
  void dispose() => _delegate.dispose();
}

void main() {
  TestWidgetsFlutterBinding.ensureInitialized();
  setUpAll(() async {
    await loadRealTestFonts();
  });

  group('M41.10 Native Export Parity & Off-UI-Thread Multi-File jj History', () {
    test(
      '1. Multi-file jj unified diff and restore run off-UI-thread via compute() across main.tona + tracks/*.tona',
      () async {
        final tempDir = Directory.systemTemp.createTempSync('tona_m41_10_jj_');
        addTearDown(() {
          if (tempDir.existsSync()) {
            tempDir.deleteSync(recursive: true);
          }
        });

        final bridge = TonaRustBridge.open(storageDirPath: tempDir.path);
        addTearDown(bridge.dispose);
        final controller = TonaStudioController(
          bridge: bridge,
          initialIsPlaying: false,
        );
        addTearDown(controller.dispose);
        controller.setJjTonaProjectDir(tempDir.path);

        const mainV1 = '''
bpm: 122
root: C3
scale: #minor

drums = Drum(#kick)
bass = PolySynth(waveform: #saw, cutoff: 420hz)

#groove 2bars {
    drums [X _ X _  X _ X _]
    bass [C2:4 Eb2:4 G2:4 Bb2:4]
}

song {
    #groove
}
''';
        controller.loadScript(mainV1, quantized: false, isProjectSwitch: true);
        controller.spawnTrackFile(
          'tracks/drums.tona',
          initialSource:
              'drums = Drum(#kick)\n\n#groove 2bars {\n    drums [X _ X _  X _ X _]\n}\n',
        );
        controller.spawnTrackFile(
          'tracks/bass.tona',
          initialSource:
              'bass = PolySynth(waveform: #saw, cutoff: 420hz)\n\n#groove 2bars {\n    bass [C2:4 Eb2:4 G2:4 Bb2:4]\n}\n',
        );
        controller.selectTrackFile('main.tona');

        final snapV1 = await controller.saveJjSnapshotAsync('v1-multifile');
        expect(File('${tempDir.path}/tracks/drums.tona').existsSync(), isTrue);
        expect(File('${tempDir.path}/tracks/bass.tona').existsSync(), isTrue);

        // Mutate `main.tona`, mutate `tracks/bass.tona`, and spawn a 3rd track `tracks/lead.tona`!
        controller.updateActiveFileSourceCode(
          'bass = PolySynth(waveform: #saw, cutoff: 1900hz)\n\n#groove 2bars {\n    bass [F2:4 Ab2:4 C3:4 Eb3:4]\n}\n',
          quantized: false,
          filePath: 'tracks/bass.tona',
        );
        controller.spawnTrackFile(
          'tracks/lead.tona',
          initialSource:
              'lead = PolySynth(waveform: #square, cutoff: 2400hz)\n\n#groove 2bars {\n    lead [C5:4 G4:4]\n}\n',
        );

        final asyncDiff = await controller.computeUnifiedDiffAsync(
          changeId: snapV1.changeId,
        );
        expect(asyncDiff, contains('--- a/tracks/bass.tona'));
        expect(asyncDiff, contains('+++ b/tracks/bass.tona'));
        expect(
          asyncDiff,
          contains('-bass = PolySynth(waveform: #saw, cutoff: 420hz)'),
        );
        expect(
          asyncDiff,
          contains('+bass = PolySynth(waveform: #saw, cutoff: 1900hz)'),
        );
        expect(asyncDiff, contains('--- /dev/null'));
        expect(asyncDiff, contains('+++ b/tracks/lead.tona'));

        // Restore `v1-multifile` asynchronously off-UI-thread:
        final ok = await controller.restoreJjSnapshotAsync(snapV1.changeId);
        expect(ok, isTrue);
        expect(
          controller.trackFileSources.containsKey('tracks/drums.tona'),
          isTrue,
        );
        expect(
          controller.trackFileSources.containsKey('tracks/bass.tona'),
          isTrue,
        );
        expect(
          controller.trackFileSources['tracks/bass.tona'],
          contains('cutoff: 420hz'),
        );
        expect(
          controller.trackFileSources.containsKey('tracks/lead.tona'),
          isFalse,
          reason: 'Tracks added after v1-multifile must be pruned on restore',
        );
        expect(
          File('${tempDir.path}/tracks/lead.tona').existsSync(),
          isFalse,
          reason: 'On-disk tracks/lead.tona must be removed when restoring v1',
        );
      },
    );

    testWidgets(
      '2. Right Inspector History panel renders multi-file unified diff headers and restores all files cleanly',
      (WidgetTester tester) async {
        await tester.binding.setSurfaceSize(const Size(1440, 900));
        addTearDown(() => tester.binding.setSurfaceSize(null));

        final tempDir = Directory.systemTemp.createTempSync('tona_m41_10_ui_');
        addTearDown(() {
          if (tempDir.existsSync()) {
            tempDir.deleteSync(recursive: true);
          }
        });

        final bridge = TonaRustBridge.open(storageDirPath: tempDir.path);
        addTearDown(bridge.dispose);
        final controller = TonaStudioController(
          bridge: bridge,
          initialIsPlaying: false,
        );
        addTearDown(controller.dispose);
        controller.setJjTonaProjectDir(tempDir.path);

        controller.loadScript(
          'bpm: 120\ndrums = Drum(#kick)\nbass = Saw(cutoff: 400hz)\n#g 1bar {\n    drums [X _ X _]\n    bass [C2 _ G2 _]\n}\nsong {\n    #g\n}\n',
          quantized: false,
          isProjectSwitch: true,
        );
        controller.spawnTrackFile(
          'tracks/drums.tona',
          initialSource:
              'drums = Drum(#kick)\n#g 1bar {\n    drums [X _ X _]\n}\n',
        );
        controller.spawnTrackFile(
          'tracks/bass.tona',
          initialSource:
              'bass = Saw(cutoff: 400hz)\n#g 1bar {\n    bass [C2 _ G2 _]\n}\n',
        );

        await tester.pumpWidget(
          MaterialApp(
            home: Scaffold(
              body: LiveStudioRightInspector(
                controller: controller,
                initialTab: RightDockTab.history,
                width: 360,
              ),
            ),
          ),
        );
        await tester.pumpAndSettle();

        final snap = controller.saveJjSnapshot('MultiFileBase');
        controller.updateActiveFileSourceCode(
          'bass = Saw(cutoff: 2100hz)\n#g 1bar {\n    bass [F2 _ C3 _]\n}\n',
          quantized: false,
          filePath: 'tracks/bass.tona',
        );
        controller.selectedHistoryChangeId = snap.changeId;
        await tester.pumpAndSettle();

        final previewFinder = find.byKey(
          RightDockKeys.historyUnifiedDiffPreview,
        );
        expect(previewFinder, findsOneWidget);
        final richTexts = tester.widgetList<RichText>(
          find.descendant(of: previewFinder, matching: find.byType(RichText)),
        );
        final renderedPreview = richTexts
            .map((RichText r) => r.text.toPlainText())
            .join('\n');
        expect(renderedPreview, contains('tracks/bass.tona'));

        final restoreBtn = find.byKey(Key('history_restore_${snap.changeId}'));
        await tester.ensureVisible(restoreBtn);
        await tester.tap(restoreBtn);
        await tester.pumpAndSettle();

        expect(
          controller.trackFileSources['tracks/bass.tona'],
          contains('400hz'),
        );
      },
    );

    test(
      '3. Native Desktop FFI exports honor 32f WAV, 96kHz sampleRate, 24-bit TPDF dither, mix-preserving Stems, loop scope, and WebM',
      () async {
        final tempDir = Directory.systemTemp.createTempSync('tona_m41_10_exp_');
        addTearDown(() {
          if (tempDir.existsSync()) {
            tempDir.deleteSync(recursive: true);
          }
        });

        final bridge = TonaRustBridge.open(storageDirPath: tempDir.path);
        addTearDown(bridge.dispose);
        if (!bridge.isNativeFfiBound) {
          return;
        }
        final controller = TonaStudioController(
          bridge: bridge,
          initialIsPlaying: false,
        );
        addTearDown(controller.dispose);

        const ritSong = '''
bpm: 120
automix: off

kick = Synth(waveform: #sine, attack: 2ms, decay: 220ms, sustain: 0.4, release: 40ms, gain: 0.80)
pad = Synth(waveform: #triangle, attack: 10ms, decay: 260ms, sustain: 0.65, release: 60ms, gain: 0.025)
viz = VideoOut(width: 96, height: 64, fps: 5)
kick > out
pad > out

#part1 2bars {
    kick [C2:2beats C2:2beats C2:2beats C2:2beats]
}

#part2 2bars {
    kick [C2:1beat C2:1beat C2:1beat C2:1beat  C2:1beat C2:1beat C2:1beat C2:1beat]
    pad [G4:2bars]
}

song {
    bpm 1: 120  5: 60
    #part1
    #part2
}
''';
        controller.loadScript(ritSong, quantized: false, isProjectSwitch: true);

        // 32f IEEE float WAV @ 96 kHz + tempo-ramp duration accuracy (> 10.5s vs naive 8.0s):
        final wav32 = await controller.exportWavMaster(
          bitDepth: 32,
          sampleRate: 96000,
        );
        expect(_wavFormatTag(wav32), equals(3));
        expect(_wavSampleRate(wav32), equals(96000));
        final decoded32 = decodeWavBytesForSampleBank(wav32);
        expect(decoded32.durationSec, greaterThan(10.5));

        // Scoped loop [8..16] + 24-bit TPDF dither:
        final loopOff = await controller.exportWavMaster(
          bitDepth: 24,
          sampleRate: 48000,
          startBeat: 8.0,
          endBeat: 16.0,
          trackId: 'pad',
          dither: StudioAudioDitherMode.off,
        );
        final loopDither = await controller.exportWavMaster(
          bitDepth: 24,
          sampleRate: 48000,
          startBeat: 8.0,
          endBeat: 16.0,
          trackId: 'pad',
          dither: StudioAudioDitherMode.tpdf16Bit,
        );
        expect(loopOff, isNot(equals(loopDither)));
        expect(
          decodeWavBytesForSampleBank(loopDither).durationSec,
          greaterThan(6.0),
        );

        // Mix-preserving Stems ZIP normalization:
        final stemsOff = await controller.exportWavStems(
          sampleRate: 24000,
          bitDepth: 24,
          startBeat: 8.0,
          endBeat: 16.0,
          normalize: StudioAudioNormalizationMode.off,
        );
        final rawRatioDb =
            20.0 *
            (math.log(
                  _rmsFromPcmWav(stemsOff['kick']!) /
                      _rmsFromPcmWav(stemsOff['pad']!),
                ) /
                math.ln10);
        expect(rawRatioDb, greaterThan(18.0));

        final zipNorm = await controller.exportStemsZipArchive(
          format: StudioAudioExportFormat.wav,
          bitDepth: 24,
          sampleRate: 24000,
          startBeat: 8.0,
          endBeat: 16.0,
          normalize: StudioAudioNormalizationMode.lufsMinus14Streaming,
        );
        expect(
          zipNorm.entryNames,
          containsAll(<String>['master.wav', 'kick.wav', 'pad.wav']),
        );

        // Native WebM video export via IoNativeExecutor:
        final webmBytes = await controller.exportVideo(
          format: 'webm',
          width: 96,
          height: 64,
          fps: 5.0,
          startBeat: 8.0,
          endBeat: 16.0,
        );
        expect(webmBytes.length, greaterThan(128));
        expect(webmBytes.sublist(0, 4), equals(<int>[0x1A, 0x45, 0xDF, 0xA3]));

        // Full-song GIF AND MP4 on `song { bpm 1: 120  5: 60 }` render >= 54 frames @ 5fps (~11.09s, never 40 frames / 8.0s):
        final gifFullBytes = await controller.exportVideo(
          format: 'gif',
          width: 96,
          height: 64,
          fps: 5.0,
        );
        expect(
          _countGifFrames(gifFullBytes),
          greaterThanOrEqualTo(54),
          reason:
              'Ritardando GIF @ 5fps must render >= 54 frames (~11.09s), never chopped at 40 frames (8.0s)',
        );

        final mp4RawResp = await bridge.executeCommand(<String, dynamic>{
          'cmd': 'export_video',
          'format': 'mp4',
          'width': 96,
          'height': 64,
          'fps': 5.0,
        });
        expect(mp4RawResp['status'], equals('video_exported'));
        expect(
          (mp4RawResp['duration_seconds'] as num).toDouble(),
          greaterThan(10.8),
        );
        expect(
          (mp4RawResp['frame_count'] as num).toInt(),
          greaterThanOrEqualTo(54),
        );
        final mp4FullBytes = await controller.exportVideo(
          format: 'mp4',
          width: 96,
          height: 64,
          fps: 5.0,
        );
        expect(mp4FullBytes.length, greaterThan(64));
        expect(
          String.fromCharCodes(mp4FullBytes.sublist(4, 8)),
          equals('ftyp'),
        );
      },
    );

    testWidgets(
      '4. Mounted ExportStudioModal on Native Desktop defaults to Video (WebM) and forwards sampleRate=96000 + lufs_minus_14 normalization',
      (WidgetTester tester) async {
        await tester.binding.setSurfaceSize(const Size(1440, 900));
        addTearDown(() => tester.binding.setSurfaceSize(null));

        final tempDir = Directory.systemTemp.createTempSync(
          'tona_m41_10_modal_webm_',
        );
        addTearDown(() {
          if (tempDir.existsSync()) {
            tempDir.deleteSync(recursive: true);
          }
        });

        final rawBridge = TonaRustBridge.open(storageDirPath: tempDir.path);
        addTearDown(rawBridge.dispose);
        if (!rawBridge.isNativeFfiBound) {
          return;
        }
        final spyBridge = _InterceptingNativeBridge(delegate: rawBridge);
        final controller = TonaStudioController(
          bridge: spyBridge,
          initialIsPlaying: false,
        );
        addTearDown(controller.dispose);

        controller.loadScript(
          'bpm: 120\nkick = Drum(#kick)\nviz = VideoOut(width: 96, height: 64, fps: 10)\n#g 1bar {\n    kick [X _ X _]\n}\nsong {\n    #g\n}\n',
          quantized: false,
          isProjectSwitch: true,
        );

        final savedFiles = <String, ({List<int> bytes, String mimeType})>{};
        await tester.pumpWidget(
          MaterialApp(
            home: Scaffold(
              body: StudioThemeScope(
                theme: controller.themeManager.theme,
                themeManager: controller.themeManager,
                child: ExportStudioModal(
                  controller: controller,
                  isWebOverride: false,
                  fileSaverOverride: (
                    String filename,
                    List<int> bytes,
                    String mimeType,
                  ) {
                    savedFiles[filename] = (bytes: bytes, mimeType: mimeType);
                  },
                ),
              ),
            ),
          ),
        );
        await tester.pumpAndSettle();

        // Default video tile on Native Desktop is `Video (WebM)`:
        expect(find.text('Video (WebM)'), findsOneWidget);

        await tester.tap(find.byKey(const Key('export_studio_sr_96000')));
        await tester.pump();
        await tester.tap(
          find.byKey(const Key('export_studio_norm_lufs_minus_14')),
        );
        await tester.pump();

        spyBridge.capturedCommands.clear();
        await tester.runAsync(() async {
          final tile = find.byKey(const Key('export_studio_video_btn'));
          await tester.tap(tile);
          for (int i = 0; i < 80 && savedFiles.isEmpty; i++) {
            await Future<void>.delayed(const Duration(milliseconds: 50));
          }
        });
        await tester.pumpAndSettle();

        expect(savedFiles, isNotEmpty);
        final savedEntry = savedFiles.entries.single;
        expect(savedEntry.key, endsWith('.webm'));
        expect(savedEntry.value.mimeType, equals('video/webm'));
        expect(
          savedEntry.value.bytes.sublist(0, 4),
          equals(<int>[0x1A, 0x45, 0xDF, 0xA3]),
        );

        final videoCmd = spyBridge.capturedCommands.firstWhere(
          (Map<String, Object?> c) => c['cmd'] == 'export_video',
        );
        expect(videoCmd['format'], equals('webm'));
        expect(videoCmd['sample_rate'], equals(96000));
        expect(videoCmd['mode'], equals('lufs_minus_14'));
        expect(videoCmd['normalize'], equals('lufs_minus_14'));
      },
    );

    test(
      '5. TonaStudioController forwards multi-file workspace_files on export commands and computes persisted jj diffs via diff_jj_commits',
      () async {
        final tempDir = Directory.systemTemp.createTempSync(
          'tona_m41_10_mf_bridge_',
        );
        addTearDown(() {
          if (tempDir.existsSync()) {
            tempDir.deleteSync(recursive: true);
          }
        });

        final rawBridge = TonaRustBridge.open(storageDirPath: tempDir.path);
        addTearDown(rawBridge.dispose);
        if (!rawBridge.isNativeFfiBound) {
          return;
        }
        final spyBridge = _InterceptingNativeBridge(delegate: rawBridge);
        final controller = TonaStudioController(
          bridge: spyBridge,
          initialIsPlaying: false,
        );

        const mainImports = '''
bpm: 120
automix: off

use "tracks/drums.tona"
use "tracks/bass.tona"

song {
    #groove
}
''';
        const drumsSrc = '''
drums = Synth(waveform: #sine, attack: 2ms, decay: 200ms, sustain: 0.4, release: 40ms, gain: 0.75)
drums > out

#groove 1bar {
    drums [C2:2beats C2:2beats]
}
''';
        const bassSrc = '''
bass = Synth(waveform: #saw, cutoff: 420hz, attack: 5ms, decay: 220ms, sustain: 0.6, release: 50ms, gain: 0.35)
bass > out

#groove 1bar {
    bass [C2:1bar]
}
''';
        controller.loadScript(
          mainImports,
          quantized: false,
          isProjectSwitch: true,
        );
        controller.spawnTrackFile('tracks/drums.tona', initialSource: drumsSrc);
        controller.spawnTrackFile('tracks/bass.tona', initialSource: bassSrc);
        controller.selectTrackFile('main.tona');

        // 1. Export BEFORE any explicit FFI track seeding to prove `_executeExportBridgeCommand`
        //    forwards `workspace_files` from `trackFileSources` and renders audible multi-file audio + GIF:
        spyBridge.capturedCommands.clear();
        final wavBytes = await controller.exportWavMaster(
          bitDepth: 24,
          sampleRate: 48000,
        );
        expect(_rmsFromPcmWav(wavBytes), greaterThan(0.02));
        final wavCmd = spyBridge.capturedCommands.firstWhere(
          (Map<String, Object?> c) => c['cmd'] == 'render_offline_audio',
        );
        final forwardedWs = wavCmd['workspace_files'] as Map<Object?, Object?>?;
        expect(forwardedWs, isNotNull);
        expect(forwardedWs!['tracks/drums.tona'], contains('waveform: #sine'));
        expect(forwardedWs['tracks/bass.tona'], contains('cutoff: 420hz'));

        final stemsZip = await controller.exportStemsZipArchive(
          sampleRate: 24000,
          bitDepth: 16,
        );
        expect(
          stemsZip.entryNames,
          containsAll(<String>['master.wav', 'drums.wav', 'bass.wav']),
        );

        final gifMf = await controller.exportVideo(
          format: 'gif',
          width: 64,
          height: 36,
          fps: 4.0,
        );
        expect(_countGifFrames(gifMf), greaterThanOrEqualTo(8));

        // 2. Persist a named multi-file `jj` snapshot in Rust `studio_state.json`:
        for (final entry in <(String, String, String)>[
          ('tracks/drums.tona', 'drums', drumsSrc),
          ('tracks/bass.tona', 'bass', bassSrc),
        ]) {
          rawBridge.executeNativeCommandSync(<String, dynamic>{
            'cmd': 'dispatch_studio_event',
            'event': <String, Object?>{
              'event_kind': 'spawn_track_file',
              'file_path': entry.$1,
              'track_id': entry.$2,
              'track_name': entry.$2,
              'color_hex': '#38BDF8',
              'initial_source': entry.$3,
            },
          });
        }
        rawBridge.executeNativeCommandSync(<String, dynamic>{
          'cmd': 'dispatch_studio_event',
          'event': <String, Object?>{
            'event_kind': 'jj_create_named_snapshot',
            'bookmark_name': 'persisted-mf-v1',
            'description': 'Persisted baseline multi-file',
          },
        });
        controller.dispose();

        // Re-open a fresh controller on the same `tempDir` so in-memory `jjHistoryStore.treeSnapshots`
        // is completely empty (`resolveJjSnapshotFileTree('persisted-mf-v1') == null`), and verify
        // `computeUnifiedDiffAsync` invokes `diff_jj_commits` over the bridge!
        final rawBridge2 = TonaRustBridge.open(storageDirPath: tempDir.path);
        addTearDown(rawBridge2.dispose);
        final spyBridge2 = _InterceptingNativeBridge(delegate: rawBridge2);
        final controller2 = TonaStudioController(
          bridge: spyBridge2,
          initialIsPlaying: false,
        );
        addTearDown(controller2.dispose);
        controller2.loadScript(
          mainImports,
          quantized: false,
          isProjectSwitch: true,
        );
        controller2.spawnTrackFile(
          'tracks/drums.tona',
          initialSource: drumsSrc,
        );
        controller2.spawnTrackFile(
          'tracks/bass.tona',
          initialSource: bassSrc.replaceAll('cutoff: 420hz', 'cutoff: 1850hz'),
        );
        expect(
          controller2.resolveJjSnapshotFileTree('persisted-mf-v1'),
          isNull,
          reason: 'Fresh controller must miss in-memory treeSnapshots cache',
        );

        spyBridge2.capturedCommands.clear();
        final persistedDiff = await controller2.computeUnifiedDiffAsync(
          changeId: 'persisted-mf-v1',
        );
        expect(
          spyBridge2.capturedCommands.any(
            (Map<String, Object?> c) => c['cmd'] == 'diff_jj_commits',
          ),
          isTrue,
          reason:
              'computeUnifiedDiffAsync must invoke diff_jj_commits when in-memory snapshot misses',
        );
        expect(persistedDiff, contains('--- a/tracks/bass.tona'));
        expect(persistedDiff, contains('+++ b/tracks/bass.tona'));
        expect(persistedDiff, contains('cutoff: 420hz'));
        expect(persistedDiff, contains('cutoff: 1850hz'));
      },
    );
  });
}
