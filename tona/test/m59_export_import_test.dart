import 'dart:io' as io;
import 'dart:math' as math;
import 'dart:typed_data';

import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:tona/src/core/bridge/tona_rust_bridge.dart';
import 'package:tona/src/core/bridge/web_audio/web_audio_driver.dart';
import 'package:tona/src/core/models/studio_models.dart';
import 'package:tona/src/features/browser/browser_models.dart';
import 'package:tona/src/features/browser/left_collapsible_browser.dart';
import 'package:tona/src/features/export/export_studio_modal.dart';
import 'package:tona/src/features/live_performance/live_arranger_fx_and_library_panel.dart';
import 'package:tona/src/features/preferences/preferences_modal.dart';
import 'package:tona/src/features/preferences/theme_manager.dart';
import 'package:tona/src/features/studio/adaptive_studio_viewport.dart';
import 'package:tona/src/features/studio/center_arrangement_timeline.dart';

import 'test_font_loader.dart';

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
}

void _configureViewport(
  WidgetTester tester, [
  Size size = const Size(1280, 900),
]) {
  tester.view.physicalSize = size;
  tester.view.devicePixelRatio = 1.0;
  addTearDown(() {
    tester.view.resetPhysicalSize();
    tester.view.resetDevicePixelRatio();
  });
}

Widget _buildModalHarness({
  required TonaStudioController controller,
  void Function(String filename, List<int> bytes, String mimeType)?
  fileSaverOverride,
  Future<List<int>?> Function(String fileExtension)? importFileProvider,
  VoidCallback? onClose,
}) {
  return MaterialApp(
    theme: ThemeData.dark(),
    home: Scaffold(
      body: PreferencesModal(
        initialPreferences: controller.preferencesData,
        onSavePreferences: (_) {},
        controller: controller,
        fileSaverOverride: fileSaverOverride,
        importFileProvider: importFileProvider,
        onClose: onClose,
      ),
    ),
  );
}

void main() {
  setUpAll(() async {
    TestWidgetsFlutterBinding.ensureInitialized();
    await loadRealTestFonts();
  });

  group('Milestone M5.9 Export & Import Tests', () {
    late TonaStudioController controller;
    late io.Directory tempDir;

    setUp(() async {
      tempDir = io.Directory.systemTemp.createTempSync('m59_export_test_');
      controller = TonaStudioController(
        bridge: TonaRustBridge.open(storageDirPath: tempDir.path),
        webAudioDriver: _SilentWebAudioDriver(),
      );
      await controller.initialize(startTelemetryLoop: false);
      controller.loadScript('''
bpm: 120
root: C3
scale: #minor
automix: off

kick = Drum(#kick, punch: 0.5, gain: 0.2)
snare = Drum(#snare, snap: 0.3, gain: 0.2)
lead = PolySynth(waveform: #saw, cutoff: 1450hz, gain: 0.2)

#intro 4bars {
    kick [x _ x _ x _ x _]@0.5
    snare [_ _ x _ _ _ x _]@0.5
    lead [C3 _ Eb3 _ G3 _ Bb3 _]@0.5
}
''');
      StudioExportFileSaver.clearHistoryForTesting();
    });

    tearDown(() {
      controller.dispose();
      try {
        if (tempDir.existsSync()) {
          tempDir.deleteSync(recursive: true);
        }
      } catch (err) {
        debugPrint('tempDir cleanup warning: $err');
      }
    });

    // ------------------------------------------------------------------------
    // Group 1: WAV Master & Stems Offline Rendering and Mathematical Summation
    // ------------------------------------------------------------------------
    group('WAV Master & Stems Offline Rendering', () {
      test(
        'exportWavMaster 16-bit generates valid non-silent stereo WAV',
        () async {
          final wavBytes = await controller.exportWavMaster(
            bitDepth: 16,
            durationSeconds: 1.0,
            sampleRate: 44100,
          );

          expect(wavBytes.length, greaterThan(44));
          final header = String.fromCharCodes(wavBytes.sublist(0, 4));
          final format = String.fromCharCodes(wavBytes.sublist(8, 12));
          expect(header, equals('RIFF'));
          expect(format, equals('WAVE'));

          final decoded = DecodedWavAudio.fromBytes(wavBytes);
          expect(decoded.sampleRate, equals(44100));
          expect(decoded.channels, equals(2));
          expect(decoded.bitDepth, equals(16));
          expect(decoded.left.isNotEmpty, isTrue);
          expect(decoded.right.isNotEmpty, isTrue);
          expect(decoded.left.length, equals(44100));
          expect(decoded.right.length, equals(44100));
          expect(decoded.isNonSilent, isTrue);
          expect(decoded.rmsLeft, greaterThan(0.001));
          expect(decoded.peakLeft, greaterThan(0.01));
        },
      );

      test(
        'exportWavMaster 24-bit generates valid non-silent stereo WAV',
        () async {
          final wavBytes = await controller.exportWavMaster(
            bitDepth: 24,
            durationSeconds: 1.0,
            sampleRate: 44100,
          );

          final decoded = DecodedWavAudio.fromBytes(wavBytes);
          expect(decoded.sampleRate, equals(44100));
          expect(decoded.channels, equals(2));
          expect(decoded.bitDepth, equals(24));
          expect(decoded.left.length, equals(44100));
          expect(decoded.right.length, equals(44100));
          expect(decoded.isNonSilent, isTrue);
          expect(decoded.rmsLeft, greaterThan(0.001));
          expect(decoded.peakLeft, greaterThan(0.01));
        },
      );

      test('exportWavStems renders non-silent WAV per active track', () async {
        final stems = await controller.exportWavStems(
          bitDepth: 16,
          durationSeconds: 1.0,
          sampleRate: 44100,
        );

        final trackIds = controller.getTrackIdentifiers();
        expect(stems.length, equals(trackIds.length));
        expect(stems.length, greaterThanOrEqualTo(2));

        for (final trackId in trackIds) {
          expect(stems.containsKey(trackId), isTrue);
          final stemBytes = stems[trackId]!;
          final decoded = DecodedWavAudio.fromBytes(stemBytes);
          expect(decoded.sampleRate, equals(44100));
          expect(decoded.channels, equals(2));
          expect(decoded.bitDepth, equals(16));
          expect(decoded.isNonSilent, isTrue);
        }
      });

      test(
        'summed stems match master render within float tolerance (16-bit and 24-bit)',
        () async {
          for (final bitDepth in <int>[16, 24]) {
            const duration = 1.0;
            const sampleRate = 44100;

            final masterBytes = await controller.exportWavMaster(
              bitDepth: bitDepth,
              durationSeconds: duration,
              sampleRate: sampleRate,
            );
            final stemsMap = await controller.exportWavStems(
              bitDepth: bitDepth,
              durationSeconds: duration,
              sampleRate: sampleRate,
            );

            final masterDecoded = DecodedWavAudio.fromBytes(masterBytes);
            final stemsDecoded =
                stemsMap.values.map(DecodedWavAudio.fromBytes).toList();

            final frameCount = masterDecoded.left.length;
            expect(frameCount, equals((duration * sampleRate).toInt()));

            var maxDiffLeft = 0.0;
            var maxDiffRight = 0.0;
            var sumSquareErrorLeft = 0.0;
            var sumSquareErrorRight = 0.0;

            for (var i = 0; i < frameCount; i++) {
              var sumLeft = 0.0;
              var sumRight = 0.0;
              for (final stem in stemsDecoded) {
                sumLeft += stem.left[i];
                sumRight += stem.right[i];
              }

              final diffLeft = (masterDecoded.left[i] - sumLeft).abs();
              final diffRight = (masterDecoded.right[i] - sumRight).abs();

              if (diffLeft > maxDiffLeft) maxDiffLeft = diffLeft;
              if (diffRight > maxDiffRight) maxDiffRight = diffRight;

              sumSquareErrorLeft += diffLeft * diffLeft;
              sumSquareErrorRight += diffRight * diffRight;
            }

            final rmsErrorLeft = math.sqrt(sumSquareErrorLeft / frameCount);
            final rmsErrorRight = math.sqrt(sumSquareErrorRight / frameCount);

            // PCM quantization noise for 16-bit is ~ 1 / 32767 ≈ 0.00003, for 24-bit ~ 1 / 8388607.
            // Summing ~3 tracks accumulates at most ~ 0.0002.
            expect(
              maxDiffLeft,
              lessThan(0.001),
              reason:
                  'Max sample difference on Left channel ($bitDepth-bit) must be within 0.001 float tolerance',
            );
            expect(
              maxDiffRight,
              lessThan(0.001),
              reason:
                  'Max sample difference on Right channel ($bitDepth-bit) must be within 0.001 float tolerance',
            );
            expect(
              rmsErrorLeft,
              lessThan(0.0005),
              reason:
                  'RMS error on Left channel ($bitDepth-bit) must be within 0.0005',
            );
            expect(
              rmsErrorRight,
              lessThan(0.0005),
              reason:
                  'RMS error on Right channel ($bitDepth-bit) must be within 0.0005',
            );
          }
        },
      );
    });

    // ------------------------------------------------------------------------
    // Group 2: MIDI, ALS, and .tona Bundle Export and Import
    // ------------------------------------------------------------------------
    group('DAW Interchange & Bundle Export/Import', () {
      test(
        'exportMidiSmf generates valid Standard MIDI File bytes and import succeeds',
        () async {
          final midiBytes = await controller.exportMidiSmf(bpm: 124.0);
          expect(midiBytes.length, greaterThanOrEqualTo(14));

          // SMF Header Chunk: 'MThd' (0x4D, 0x54, 0x68, 0x64)
          expect(midiBytes[0], equals(0x4D));
          expect(midiBytes[1], equals(0x54));
          expect(midiBytes[2], equals(0x68));
          expect(midiBytes[3], equals(0x64));

          final importResult = await controller.importMidiSmf(midiBytes);
          expect(importResult, isTrue);
        },
      );

      test(
        'exportAbletonAls generates valid gzip-compressed ALS and import succeeds',
        () async {
          final alsBytes = await controller.exportAbletonAls(bpm: 120.0);
          expect(alsBytes.length, greaterThan(20));

          // Gzip magic header: 0x1F, 0x8B
          expect(alsBytes[0], equals(0x1F));
          expect(alsBytes[1], equals(0x8B));

          final importResult = await controller.importAbletonAls(alsBytes);
          expect(importResult, isTrue);
        },
      );

      test(
        'exportTonaBundleV3 produces valid .tona bundle and import succeeds',
        () async {
          final bundleBytes = await controller.exportTonaBundleV3();
          expect(bundleBytes.length, greaterThan(16));

          final importResult = await controller.importTonaBundleV3(bundleBytes);
          expect(importResult, isTrue);
        },
      );
    });

    // ------------------------------------------------------------------------
    // ------------------------------------------------------------------------
    // Group 3: PreferencesModal Widget UI & User Interactions
    // ------------------------------------------------------------------------
    group('PreferencesModal Widget Interactions', () {
      testWidgets('renders all preferences tabs and default export controls', (
        WidgetTester tester,
      ) async {
        _configureViewport(tester);

        await tester.pumpWidget(_buildModalHarness(controller: controller));
        await tester.pumpAndSettle();

        expect(find.text('Preferences'), findsOneWidget);
        expect(find.byKey(const Key('pref_tab_audio')), findsOneWidget);
        expect(find.byKey(const Key('pref_tab_workspace')), findsOneWidget);

        // Switch to Workspace tab
        await tester.tap(find.byKey(const Key('pref_tab_workspace')));
        await tester.pumpAndSettle();

        expect(find.text('Export & Interchange'), findsOneWidget);

        // Bit depth chips
        expect(find.byKey(const Key('pref_wav_bit_depth_16')), findsOneWidget);
        expect(find.byKey(const Key('pref_wav_bit_depth_24')), findsOneWidget);

        // Export buttons
        expect(
          find.byKey(const Key('pref_export_wav_master_btn')),
          findsOneWidget,
        );
        expect(
          find.byKey(const Key('pref_export_wav_stems_btn')),
          findsOneWidget,
        );
        expect(find.byKey(const Key('pref_export_midi_btn')), findsOneWidget);
        expect(find.byKey(const Key('pref_export_als_btn')), findsOneWidget);
        expect(
          find.byKey(const Key('pref_export_tona_v3_btn')),
          findsOneWidget,
        );

        // Import buttons
        expect(
          find.byKey(const Key('pref_import_tona_v3_btn')),
          findsOneWidget,
        );
        expect(find.byKey(const Key('pref_import_midi_btn')), findsOneWidget);
        expect(find.byKey(const Key('pref_import_als_btn')), findsOneWidget);
      });

      testWidgets('allows selecting 16-bit vs 24-bit WAV depth', (
        WidgetTester tester,
      ) async {
        _configureViewport(tester);

        await tester.pumpWidget(_buildModalHarness(controller: controller));
        await tester.pumpAndSettle();

        // Switch to Workspace tab
        await tester.tap(find.byKey(const Key('pref_tab_workspace')));
        await tester.pumpAndSettle();

        final chip16Finder = find.byKey(const Key('pref_wav_bit_depth_16'));
        final chip24Finder = find.byKey(const Key('pref_wav_bit_depth_24'));

        // Initially 16 is selected
        ChoiceChip chip16 = tester.widget<ChoiceChip>(chip16Finder);
        ChoiceChip chip24 = tester.widget<ChoiceChip>(chip24Finder);
        expect(chip16.selected, isTrue);
        expect(chip24.selected, isFalse);

        // Tap 24-bit chip
        await tester.tap(chip24Finder);
        await tester.pumpAndSettle();

        chip16 = tester.widget<ChoiceChip>(chip16Finder);
        chip24 = tester.widget<ChoiceChip>(chip24Finder);
        expect(chip16.selected, isFalse);
        expect(chip24.selected, isTrue);
      });

      testWidgets(
        'export WAV master button triggers file save and status feedback',
        (WidgetTester tester) async {
          _configureViewport(tester);
          final savedFiles = <String, List<int>>{};

          await tester.pumpWidget(
            _buildModalHarness(
              controller: controller,
              fileSaverOverride: (filename, bytes, mimeType) {
                savedFiles[filename] = bytes;
              },
            ),
          );
          await tester.pumpAndSettle();

          // Switch to Workspace tab
          await tester.tap(find.byKey(const Key('pref_tab_workspace')));
          await tester.pumpAndSettle();

          final exportMasterFinder = find.byKey(
            const Key('pref_export_wav_master_btn'),
          );
          await tester.tap(exportMasterFinder);
          await tester.pumpAndSettle();

          expect(savedFiles.length, equals(1));
          final filename = savedFiles.keys.first;
          expect(filename, contains('_master.wav'));

          final decoded = DecodedWavAudio.fromBytes(savedFiles[filename]!);
          expect(decoded.bitDepth, equals(16));
          expect(decoded.isNonSilent, isTrue);

          expect(
            find.textContaining('Exported WAV Master (16-bit'),
            findsOneWidget,
          );
        },
      );

      testWidgets('export WAV stems button triggers per-track file saves', (
        WidgetTester tester,
      ) async {
        _configureViewport(tester);
        final savedStems = <String, List<int>>{};

        await tester.pumpWidget(
          _buildModalHarness(
            controller: controller,
            fileSaverOverride: (filename, bytes, mimeType) {
              savedStems[filename] = bytes;
            },
          ),
        );
        await tester.pumpAndSettle();

        // Switch to Workspace tab
        await tester.tap(find.byKey(const Key('pref_tab_workspace')));
        await tester.pumpAndSettle();

        final exportStemsFinder = find.byKey(
          const Key('pref_export_wav_stems_btn'),
        );
        await tester.tap(exportStemsFinder);
        await tester.pumpAndSettle();

        final trackCount = controller.getTrackIdentifiers().length;
        expect(savedStems.length, equals(trackCount));
        for (final entry in savedStems.entries) {
          expect(entry.key, contains('_stem_'));
          final decoded = DecodedWavAudio.fromBytes(entry.value);
          expect(decoded.isNonSilent, isTrue);
        }

        expect(find.textContaining('Exported WAV Stems'), findsOneWidget);
      });

      testWidgets('export MIDI, ALS, and .tona buttons invoke file saver', (
        WidgetTester tester,
      ) async {
        _configureViewport(tester);
        final savedFiles = <String, List<int>>{};

        await tester.pumpWidget(
          _buildModalHarness(
            controller: controller,
            fileSaverOverride: (filename, bytes, mimeType) {
              savedFiles[filename] = bytes;
            },
          ),
        );
        await tester.pumpAndSettle();

        // Switch to Workspace tab
        await tester.tap(find.byKey(const Key('pref_tab_workspace')));
        await tester.pumpAndSettle();

        // MIDI export
        await tester.tap(find.byKey(const Key('pref_export_midi_btn')));
        await tester.pumpAndSettle();
        expect(savedFiles.keys.any((name) => name.endsWith('.mid')), isTrue);
        expect(
          find.textContaining('Exported Standard MIDI File'),
          findsOneWidget,
        );

        // ALS export
        await tester.tap(find.byKey(const Key('pref_export_als_btn')));
        await tester.pumpAndSettle();
        expect(savedFiles.keys.any((name) => name.endsWith('.als')), isTrue);
        expect(find.textContaining('Exported Live Set (.als)'), findsOneWidget);

        // VIBE export
        await tester.tap(find.byKey(const Key('pref_export_tona_v3_btn')));
        await tester.pumpAndSettle();
        expect(savedFiles.keys.any((name) => name.endsWith('.tona')), isTrue);
        expect(find.textContaining('Exported .tona Bundle'), findsOneWidget);
      });

      testWidgets(
        'import buttons trigger real file intake and update status banner',
        (WidgetTester tester) async {
          _configureViewport(tester);

          final realMidiBytes = await controller.exportMidiSmf();
          final realAlsBytes = await controller.exportAbletonAls();
          final realTonaBytes = await controller.exportTonaBundleV3();

          await tester.pumpWidget(
            _buildModalHarness(
              controller: controller,
              importFileProvider:
                  (ext) async => switch (ext) {
                    'tona' || 'vibe' => realTonaBytes,
                    'mid' => realMidiBytes,
                    'als' => realAlsBytes,
                    _ => null,
                  },
            ),
          );
          await tester.pumpAndSettle();

          // Switch to Workspace tab
          await tester.tap(find.byKey(const Key('pref_tab_workspace')));
          await tester.pumpAndSettle();

          // Import Vibe
          await tester.tap(find.byKey(const Key('pref_import_tona_v3_btn')));
          await tester.pumpAndSettle();
          expect(find.textContaining('Imported .tona Bundle'), findsOneWidget);

          // Import MIDI
          await tester.tap(find.byKey(const Key('pref_import_midi_btn')));
          await tester.pumpAndSettle();
          expect(
            find.textContaining('Imported Standard MIDI File'),
            findsOneWidget,
          );

          // Import ALS
          await tester.tap(find.byKey(const Key('pref_import_als_btn')));
          await tester.pumpAndSettle();
          expect(
            find.textContaining('Imported Live Set (.als)'),
            findsOneWidget,
          );
        },
      );

      testWidgets(
        'import corrupt ALS displays error banner and propagates failure',
        (WidgetTester tester) async {
          _configureViewport(tester);

          await tester.pumpWidget(
            _buildModalHarness(
              controller: controller,
              importFileProvider:
                  (ext) async => <int>[
                    0x1f,
                    0x8b,
                    0x00,
                    0x12,
                    0x34,
                  ], // corrupt Gzip
            ),
          );
          await tester.pumpAndSettle();

          // Switch to Workspace tab
          await tester.tap(find.byKey(const Key('pref_tab_workspace')));
          await tester.pumpAndSettle();

          await tester.tap(find.byKey(const Key('pref_import_als_btn')));
          await tester.pumpAndSettle();

          expect(
            find.byKey(const Key('pref_import_error_banner')),
            findsOneWidget,
          );
          expect(
            find.textContaining('Failed to import Live Set (.als)'),
            findsOneWidget,
          );
        },
      );

      testWidgets('audio engine tab controls calibration test tone', (
        WidgetTester tester,
      ) async {
        _configureViewport(tester);

        await tester.pumpWidget(_buildModalHarness(controller: controller));
        await tester.pumpAndSettle();

        // Audio Engine tab is active by default
        final toneBtnFinder = find.byKey(const Key('pref_test_tone_btn'));
        expect(toneBtnFinder, findsOneWidget);
        expect(controller.calibrationTestToneActive, isFalse);
        expect(find.text('Calibration Test Tone: OFF'), findsOneWidget);

        // Tap to activate test tone
        await tester.tap(toneBtnFinder);
        await tester.pumpAndSettle();
        expect(controller.calibrationTestToneActive, isTrue);
        expect(find.text('Calibration Test Tone: ACTIVE'), findsOneWidget);

        // Tap again to deactivate test tone
        await tester.tap(toneBtnFinder);
        await tester.pumpAndSettle();
        expect(controller.calibrationTestToneActive, isFalse);
        expect(find.text('Calibration Test Tone: OFF'), findsOneWidget);
      });

      testWidgets('workspace tab displays project information', (
        WidgetTester tester,
      ) async {
        _configureViewport(tester);

        await tester.pumpWidget(_buildModalHarness(controller: controller));
        await tester.pumpAndSettle();

        // Switch to Workspace tab
        await tester.tap(find.byKey(const Key('pref_tab_workspace')));
        await tester.pumpAndSettle();

        expect(find.text('Persistent Project Workspace'), findsOneWidget);
        expect(find.text('Project Session'), findsOneWidget);
        expect(find.text('Storage Path'), findsOneWidget);
      });

      testWidgets('close icon calls onClose callback', (
        WidgetTester tester,
      ) async {
        _configureViewport(tester);
        var closed = false;

        await tester.pumpWidget(
          _buildModalHarness(
            controller: controller,
            onClose: () => closed = true,
          ),
        );
        await tester.pumpAndSettle();

        await tester.tap(find.byKey(const Key('pref_modal_close_btn')));
        await tester.pumpAndSettle();

        expect(closed, isTrue);
      });
    });

    // ------------------------------------------------------------------------
    // Group 4: StudioExportFileSaver Native and History Tests
    // ------------------------------------------------------------------------
    group('StudioExportFileSaver Native Operations', () {
      test(
        'saveOrDownload writes native file and records export history',
        () async {
          final dummyBytes = Uint8List.fromList(<int>[
            0x52,
            0x49,
            0x46,
            0x46,
            0x01,
            0x02,
            0x03,
          ]);
          final savedPath = await StudioExportFileSaver.saveOrDownload(
            filename: 'unit_test_export.bin',
            bytes: dummyBytes,
            mimeType: 'application/octet-stream',
            desktopStorageDir: tempDir.path,
          );

          expect(savedPath, isNotNull);
          final file = io.File(savedPath!);
          expect(file.existsSync(), isTrue);
          expect(file.readAsBytesSync(), equals(dummyBytes));

          expect(
            StudioExportFileSaver.exportHistoryForTesting.length,
            equals(1),
          );
          final record = StudioExportFileSaver.exportHistoryForTesting.first;
          expect(record['filename'], equals('unit_test_export.bin'));
          expect(record['bytes'], equals(dummyBytes));
        },
      );
    });

    // ------------------------------------------------------------------------
    // Group 5: Partial Song Export (Loop Region, #Section, Track Stem & .tona)
    //          and Phone / Browser File Manager Sample Import
    // ------------------------------------------------------------------------
    group('Partial Song Export & Phone/Browser Sample Import', () {
      test(
        'exports loop region, individual #section, single track stem WAV, and .tona track script',
        () async {
          controller.loadScript('''
bpm: 120
root: C3
scale: #minor
automix: off

kick = Drum(#kick, punch: 0.6, gain: 0.25)
lead = PolySynth(waveform: #saw, cutoff: 1800hz, gain: 0.25)

#intro 2bars {
    kick [x _ x _ x _ x _]@0.5
}

#drop 2bars {
    kick [x x x x x x x x]@0.5
    lead [C3 Eb3 G3 Bb3 C4 Bb3 G3 Eb3]@0.5
}
''');

          // 1. Export #intro section (2 bars at 120 BPM = 8 beats = 4.0 seconds)
          final introWav = await controller.exportSectionWav(
            '#intro',
            bitDepth: 16,
            sampleRate: 22050,
          );
          final decodedIntro = DecodedWavAudio.fromBytes(introWav);
          expect(decodedIntro.sampleRate, equals(22050));
          expect(decodedIntro.left.length, equals(22050 * 4));
          expect(decodedIntro.isNonSilent, isTrue);

          // 2. Export #drop section for single track 'lead' (silent in #intro, active in #drop)
          final introLeadWav = await controller.exportSectionWav(
            'intro',
            bitDepth: 16,
            sampleRate: 22050,
            trackId: 'lead',
          );
          final dropLeadWav = await controller.exportSectionWav(
            'drop',
            bitDepth: 16,
            sampleRate: 22050,
            trackId: 'lead',
          );
          final decodedIntroLead = DecodedWavAudio.fromBytes(introLeadWav);
          final decodedDropLead = DecodedWavAudio.fromBytes(dropLeadWav);
          expect(decodedDropLead.isNonSilent, isTrue);
          expect(
            decodedDropLead.rmsLeft,
            greaterThan(decodedIntroLead.rmsLeft * 3.0),
          );

          // 3. Export Active Loop Region (set loop start=8, length=4 -> beats 8..12 = 1 bar in #drop = 2.0s)
          controller.transport.setLoopRegion(8.0, 4.0);
          final loopWav = await controller.exportLoopRegionWav(
            bitDepth: 16,
            sampleRate: 22050,
          );
          final decodedLoop = DecodedWavAudio.fromBytes(loopWav);
          expect(decodedLoop.left.length, equals(22050 * 2));
          expect(decodedLoop.isNonSilent, isTrue);

          // 4. Export single track .tona script
          final vsBytes = controller.exportTrackScriptVs('tracks/lead.tona');
          final vsText = String.fromCharCodes(vsBytes);
          expect(vsText, contains('lead'));
          expect(vsText, contains('PolySynth'));
        },
      );

      test(
        'picks audio sample from phone/browser file manager and imports into project and .tona bundle',
        () async {
          // Generate a real 16-bit WAV sample buffer via exportWavMaster
          final sampleWavBytes = await controller.exportWavMaster(
            bitDepth: 16,
            durationSeconds: 0.5,
            sampleRate: 22050,
          );

          StudioExportFileSaver.filePickerOverrideForTesting = (accept) async {
            return PickedStudioFile(
              name: 'phone_field_recording.wav',
              bytes: sampleWavBytes,
            );
          };

          final importedName = await controller.uploadAndLoadSampleFile(
            spawnIfNone: true,
          );
          expect(importedName, equals('phone_field_recording.wav'));

          // Verify sample is registered in catalog & waveform decoder
          expect(
            controller.uploadedSamples.any(
              (s) => s.fileName == 'phone_field_recording.wav',
            ),
            isTrue,
          );
          final peaks = controller.getWaveformPeaksForSample(
            'phone_field_recording.wav',
          );
          expect(peaks.length, equals(64));
          expect(peaks.any((p) => p > 0.01), isTrue);

          // Verify .tona script has the Sampler instrument referencing the imported sample
          expect(controller.sourceCode, contains('phone_field_recording.wav'));

          // Verify .tona v3 bundle includes the imported custom sample
          final bundleBytes = await controller.exportTonaBundleV3();
          expect(bundleBytes.length, greaterThan(sampleWavBytes.length));
        },
      );

      testWidgets(
        'Left Browser Samples tab imports sample, updates list live, and switches to Sampler Chop',
        (WidgetTester tester) async {
          _configureViewport(tester);
          final sampleWavBytes = await controller.exportWavMaster(
            bitDepth: 16,
            durationSeconds: 0.4,
            sampleRate: 22050,
          );
          StudioExportFileSaver.filePickerOverrideForTesting = (accept) async {
            return PickedStudioFile(
              name: 'browser_imported_loop.wav',
              bytes: sampleWavBytes,
            );
          };

          await tester.pumpWidget(
            MaterialApp(
              theme: ThemeData.dark(),
              home: Scaffold(
                body: LeftCollapsibleBrowser(controller: controller),
              ),
            ),
          );
          await tester.pumpAndSettle();

          // Switch to Samples tab
          await tester.tap(find.byKey(LeftCollapsibleBrowserKeys.tabSamples));
          await tester.pumpAndSettle();

          final importBtn = find.byKey(
            LeftCollapsibleBrowserKeys.importSampleButton,
          );
          expect(importBtn, findsOneWidget);

          await tester.tap(importBtn);
          await tester.pumpAndSettle();

          expect(controller.activeTab, equals(StudioWorkbenchTab.samplerChops));
          expect(find.text('browser_imported_loop.wav'), findsWidgets);
        },
      );

      testWidgets(
        'Timeline Loop Brace, Section Ruler & Live Arranger Section export WAV directly',
        (WidgetTester tester) async {
          _configureViewport(tester);
          StudioExportFileSaver.clearHistoryForTesting();

          await tester.pumpWidget(
            MaterialApp(
              theme: ThemeData.dark(),
              home: Scaffold(
                body: Column(
                  children: <Widget>[
                    Expanded(
                      child: CenterArrangementTimeline(
                        controller: controller,
                        studioTheme: StudioThemeData.abletonDark,
                      ),
                    ),
                    Expanded(
                      child: LiveSectionArrangerPanel(controller: controller),
                    ),
                  ],
                ),
              ),
            ),
          );
          await tester.pumpAndSettle();

          // 1. Long-press Timeline Loop Brace to export Loop Region WAV
          final loopBrace = find.byKey(const Key('timeline_loop_brace_body'));
          expect(loopBrace, findsOneWidget);
          await tester.longPress(loopBrace);
          await tester.pumpAndSettle();
          expect(
            StudioExportFileSaver.exportHistoryForTesting.any(
              (e) => (e['filename'] as String).contains('_loop_'),
            ),
            isTrue,
          );

          // 2. Tap Live Arranger Section WAV export button
          final sectionWavBtn = find.byKey(const Key('section_export_wav_0'));
          expect(sectionWavBtn, findsOneWidget);
          await tester.tap(sectionWavBtn);
          await tester.pumpAndSettle();
          expect(
            StudioExportFileSaver.exportHistoryForTesting.any(
              (e) => (e['filename'] as String).contains('_section_intro.wav'),
            ),
            isTrue,
          );
        },
      );

      testWidgets(
        'Mobile Phone (390x844) AppBar Sample Import, Pattern Sampler Mode & Export button work end-to-end',
        (WidgetTester tester) async {
          _configureViewport(tester, const Size(390, 844));
          final sampleWavBytes = await controller.exportWavMaster(
            bitDepth: 16,
            durationSeconds: 0.4,
            sampleRate: 22050,
          );
          StudioExportFileSaver.filePickerOverrideForTesting = (accept) async {
            return PickedStudioFile(
              name: 'mobile_pocket_chop.wav',
              bytes: sampleWavBytes,
            );
          };

          await tester.pumpWidget(
            MaterialApp(
              theme: ThemeData.dark(),
              home: AdaptiveStudioViewport(controller: controller),
            ),
          );
          await tester.pumpAndSettle();

          // 1. Open Mobile More sheet -> Sample Import imports sample and opens Pattern -> Sampler mode
          await tester.tap(find.byKey(const Key('mobile_app_bar_more_button')));
          await tester.pumpAndSettle();
          final mobileImportBtn = find.byKey(
            const Key('mobile_more_sheet_import_sample'),
          );
          expect(mobileImportBtn, findsOneWidget);
          await tester.tap(mobileImportBtn);
          await tester.pumpAndSettle();

          expect(controller.sourceCode, contains('mobile_pocket_chop.wav'));
          expect(
            find.byKey(const Key('piano_roll_pattern_mode_sampler_btn')),
            findsOneWidget,
          );
          expect(
            find.byKey(const Key('sampler_chop_studio_panel')),
            findsOneWidget,
          );

          // 2. Tap Mobile AppBar Export button -> opens ExportStudioModal directly
          final mobileExportBtn = find.byKey(
            const Key('mobile_app_bar_export_button'),
          );
          expect(mobileExportBtn, findsOneWidget);
          await tester.tap(mobileExportBtn);
          await tester.pumpAndSettle();

          expect(find.byType(ExportStudioModal), findsOneWidget);
          expect(find.byType(PreferencesModal), findsNothing);
          Navigator.of(tester.element(find.byType(ExportStudioModal))).pop();
          await tester.pumpAndSettle();

          // 3. Open PreferencesModal via Mobile More button -> Preferences item and verify Workspace/Export tab controls
          final mobileMoreBtn = find.byKey(
            const Key('mobile_app_bar_more_button'),
          );
          expect(mobileMoreBtn, findsOneWidget);
          await tester.tap(mobileMoreBtn);
          await tester.pumpAndSettle();

          final morePrefsItem = find.byKey(
            const Key('mobile_more_sheet_preferences'),
          );
          expect(morePrefsItem, findsOneWidget);
          await Scrollable.ensureVisible(tester.element(morePrefsItem));
          await tester.pumpAndSettle();
          await tester.tap(morePrefsItem);
          await tester.pumpAndSettle();

          expect(find.byType(PreferencesModal), findsOneWidget);
          final workspaceTab = find.byKey(const Key('pref_tab_workspace'));
          await Scrollable.ensureVisible(tester.element(workspaceTab));
          await tester.pumpAndSettle();
          await tester.tap(workspaceTab);
          await tester.pumpAndSettle();

          expect(workspaceTab, findsOneWidget);
          expect(
            find.byKey(const Key('pref_export_wav_master_btn')),
            findsOneWidget,
          );
          expect(
            find.byKey(const Key('pref_export_range_loop')),
            findsOneWidget,
          );
          await tester.ensureVisible(
            find.byKey(const Key('pref_import_sample_wav_btn')),
          );
          await tester.pumpAndSettle();
          expect(
            find.byKey(const Key('pref_import_sample_wav_btn')),
            findsOneWidget,
          );
        },
      );
    });
  });
}
