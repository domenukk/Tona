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

const String _kMultiSeqScript = '''
bpm: 132
root: D3
scale: #minor

sub_rumble = PolySynth(waveform: #sine, cutoff: 140hz, res: 0.22)
acid_303   = PolySynth(waveform: #saw, cutoff: 950hz, res: 0.72)
lead_arp   = PolySynth(waveform: #square, cutoff: 2400hz, res: 0.35)

#intro 4bars {
    sub_rumble [D2 _ D2 _  F2 _ A2 _]
    acid_303   [D3 F3 A3 C4  D4 C4 A3 F3]
}

#drop 4bars {
    lead_arp   [D4 F4 A4 D5  C5 A4 F4 D4]
}

song {
    #intro
    #drop
}
''';

Widget _buildPianoRollTestHost({
  required TonaStudioController controller,
  required double width,
  double height = 420.0,
}) {
  return MaterialApp(
    theme: ThemeData.dark(),
    home: Scaffold(
      body: Align(
        alignment: Alignment.topLeft,
        child: SizedBox(
          key: const Key('test_piano_roll_host_box'),
          width: width,
          height: height,
          child: ListenableBuilder(
            listenable: controller,
            builder:
                (BuildContext context, _) =>
                    PianoRollTouchStudio(controller: controller),
          ),
        ),
      ),
    ),
  );
}

void main() {
  setUpAll(() async {
    TestWidgetsFlutterBinding.ensureInitialized();
    await loadRealTestFonts();
  });

  group(
    'M14.5 Piano Roll Header Bar Unclipped Sequence Selector Pills & Chord Stamp Buttons',
    () {
      testWidgets(
        '1. Split-tray width (860px) and Tablet width (820x1180) render compact m9 chord stamp pill and unclipped sequence selector pills (sub_rumble, acid_303, lead_arp) within panel bounds',
        (WidgetTester tester) async {
          tester.view.physicalSize = const Size(1600, 1000);
          tester.view.devicePixelRatio = 1.0;
          addTearDown(() {
            tester.view.resetPhysicalSize();
            tester.view.resetDevicePixelRatio();
          });

          final controller = TonaStudioController(
            bridge: TonaRustBridge.open(),
            webAudioDriver: _SilentWebAudioDriver(),
            initialIsPlaying: false,
          );
          addTearDown(controller.dispose);
          await controller.initialize(
            startTelemetryLoop: false,
            restoreFromDisk: false,
          );
          controller.loadScript(_kMultiSeqScript, quantized: false);

          for (final double targetWidth in const <double>[860.0, 820.0]) {
            await tester.pumpWidget(
              _buildPianoRollTestHost(
                controller: controller,
                width: targetWidth,
              ),
            );
            await tester.pumpAndSettle();
            expect(tester.takeException(), isNull);

            final Rect panelRect = tester.getRect(
              find.byKey(const Key('test_piano_roll_host_box')),
            );
            expect(panelRect.width, closeTo(targetWidth, 0.1));

            // Verify all 3 sequence selector pills are present, display full track names without truncation,
            // and have their right edges strictly inside panelRect.right
            for (int i = 0; i < 3; i++) {
              final Finder seqSelector = find.byKey(
                Key('piano_roll_seq_selector_$i'),
              );
              expect(seqSelector, findsOneWidget);
              final Rect seqRect = tester.getRect(seqSelector);
              expect(
                seqRect.right,
                lessThanOrEqualTo(panelRect.right),
                reason:
                    'Sequence selector $i must fit inside $targetWidth px panel',
              );
            }
            expect(find.text('sub_rumble'), findsOneWidget);
            expect(find.text('acid_303'), findsOneWidget);
            expect(find.text('lead_arp'), findsOneWidget);

            // Verify compact 'm9' chord stamp label on < 1260px while maj7/sus4 declutter cleanly
            final Finder m9Btn = find.byKey(
              const Key('piano_roll_stamp_m9_btn'),
            );
            final Finder maj7Btn = find.byKey(
              const Key('piano_roll_stamp_maj7_btn'),
            );
            final Finder sus4Btn = find.byKey(
              const Key('piano_roll_stamp_sus4_btn'),
            );
            expect(m9Btn, findsOneWidget);
            expect(maj7Btn, findsNothing);
            expect(sus4Btn, findsNothing);
            expect(find.text('m9'), findsOneWidget);
            expect(find.text('Stamp m9'), findsNothing);

            // Verify the rightmost chord stamp button (m9) is strictly inside panelRect.right (0 right-edge clipping)
            final Rect m9Rect = tester.getRect(m9Btn);
            expect(
              m9Rect.right,
              lessThanOrEqualTo(panelRect.right),
              reason:
                  'Rightmost chord stamp button (m9) must not clip at $targetWidth px (m9Rect.right=${m9Rect.right}, panelRect.right=${panelRect.right})',
            );
          }

          // Verify tapping piano_roll_stamp_m9_btn stamps the m9 chord anchored on step 0's D2 root
          await tester.tap(find.byKey(const Key('piano_roll_stamp_m9_btn')));
          await tester.pumpAndSettle();
          expect(controller.sourceCode, contains('<D2 F2 A2 C3 E3>'));
          expect(controller.lens.diagnostics, isEmpty);
        },
      );

      testWidgets(
        '2. Wide viewport (>= 1100px) renders full Stamp m9 / Stamp maj7 / Stamp sus4 labels',
        (WidgetTester tester) async {
          tester.view.physicalSize = const Size(1600, 1000);
          tester.view.devicePixelRatio = 1.0;
          addTearDown(() {
            tester.view.resetPhysicalSize();
            tester.view.resetDevicePixelRatio();
          });

          final controller = TonaStudioController(
            bridge: TonaRustBridge.open(),
            webAudioDriver: _SilentWebAudioDriver(),
            initialIsPlaying: false,
          );
          addTearDown(controller.dispose);
          await controller.initialize(
            startTelemetryLoop: false,
            restoreFromDisk: false,
          );
          controller.loadScript(_kMultiSeqScript, quantized: false);

          await tester.pumpWidget(
            _buildPianoRollTestHost(controller: controller, width: 1280.0),
          );
          await tester.pumpAndSettle();
          expect(tester.takeException(), isNull);

          expect(
            find.byKey(const Key('piano_roll_stamp_m9_btn')),
            findsOneWidget,
          );
          expect(find.text('m9'), findsOneWidget);
          expect(find.text('maj7'), findsOneWidget);
          expect(find.text('sus4'), findsOneWidget);
        },
      );
    },
  );
}
