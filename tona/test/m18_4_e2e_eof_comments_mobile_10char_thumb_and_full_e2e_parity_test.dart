import 'dart:io';

import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:tona/main.dart';
import 'package:tona/src/core/bridge/web_audio/web_audio_driver.dart';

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

void _configureViewport(WidgetTester tester, Size size) {
  tester.view.physicalSize = size;
  tester.view.devicePixelRatio = 1.0;
  addTearDown(() {
    tester.view.resetPhysicalSize();
    tester.view.resetDevicePixelRatio();
  });
}

void main() {
  setUpAll(() async {
    TestWidgetsFlutterBinding.ensureInitialized();
    await loadRealTestFonts();
  });

  group(
    'M18.4 E2E Round-4 Deep Regressions (EOF Comment Preservation + <= 10-Char Mobile Thumb Track Names)',
    () {
      testWidgets(
        '1. loadScript preserves trailing EOF comments (// SECOND_JJ_COMMIT_MARKER) and 390x844 mobile thumb mixer strip renders 10-char pad_chords and 9-char acid_bass unabbreviated',
        (WidgetTester tester) async {
          _configureViewport(tester, const Size(390, 844));
          final tempDir = Directory.systemTemp.createTempSync(
            'tona_m18_4_eof_and_mobile_thumb_',
          );
          addTearDown(() {
            if (tempDir.existsSync()) {
              tempDir.deleteSync(recursive: true);
            }
          });

          final bridge = TonaRustBridge.open(storageDirPath: tempDir.path);
          final controller = TonaStudioController(
            bridge: bridge,
            webAudioDriver: _SilentWebAudioDriver(),
            initialIsPlaying: false,
          );
          addTearDown(controller.dispose);
          await controller.initialize(
            startTelemetryLoop: false,
            restoreFromDisk: false,
          );

          await tester.pumpWidget(
            TonaLiveStudioApp(
              controller: controller,
              initialShowCodeEditor: false,
            ),
          );
          await tester.pumpAndSettle();

          // (a) Trailing EOF comment preservation across loadScript & canonical ordering
          final originalCode = controller.sourceCode;
          controller.loadScript(
            '$originalCode\n// SECOND_JJ_COMMIT_MARKER\n',
            quantized: false,
          );
          await tester.pumpAndSettle();
          expect(
            controller.sourceCode,
            contains('SECOND_JJ_COMMIT_MARKER'),
            reason:
                'parse_top_level_items and order_file_canonical must preserve trailing EOF comments',
          );

          // (b) 390x844 mobile thumb mixer strip keeps <= 10-character names (acid_bass, pad_chords) unabbreviated when colW >= 54.0
          const fiveTrackScript = '''
bpm: 136
root: D3
scale: #dorian

acid_bass  = Saw(cutoff: 480hz, res: 0.55)
pad_chords = PolySynth(waveform: #saw, cutoff: 2.2khz, attack: 45ms, release: 420ms)
amen_brk   = Sample("amen_break_168bpm.wav").slice(8, start: 0, end: 1, pitch: 0)
kick_909   = Drum(#kick, punch: 0.88, decay: 210ms)
hat_909    = Drum(#hat_closed, decay: 65ms)

#groove 4bars {
    kick_909   [X _ _ _  X _ _ _  X _ _ _  X _ x _]
    hat_909.euclid(5, 8)
    amen_brk   [0 1 2*2 3.rev  4 5 6 7]
    acid_bass  [D2 _ D2 F2  D2 _ F2 A2  G2 _ G2 Bb2  G2 _ A2 D3]@0.92
    pad_chords [Dm9:8  Gm7:8] * 4
}

song {
    #groove
}
''';
          controller.loadScript(fiveTrackScript, quantized: false);
          await tester.pumpAndSettle();

          expect(find.text('acid_bass'), findsOneWidget);
          expect(
            find.text('pad_chords'),
            findsOneWidget,
            reason:
                '10-character pad_chords must not be abbreviated to pad_chor on 390x844 mobile when colW >= 54.0',
          );
        },
      );
    },
  );
}
