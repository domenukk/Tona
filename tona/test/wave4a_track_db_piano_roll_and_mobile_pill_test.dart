import 'dart:io';

import 'package:flutter/material.dart';
import 'package:flutter/rendering.dart';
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

TonaRustBridge _openIsolatedBridge(String prefix) {
  final dir = Directory.systemTemp.createTempSync('tona_${prefix}_');
  addTearDown(() {
    if (dir.existsSync()) {
      dir.deleteSync(recursive: true);
    }
  });
  return TonaRustBridge.open(storageDirPath: dir.path);
}

const String _kCompactSubPianoRollScript = '''
bpm: 126
root: C3
scale: #minor

kick = Drum(#kick, pitch: 49hz, gain: -1.5db)
snare = Drum(#clap, decay: 155ms, gain: -2.5db)
hat = Drum(#hat_closed, decay: 42ms, gain: -12.0db)
sub = PolySynth(voices: 1, waveform: #sine, cutoff: 240hz, res: 0.10)

#intro 4bars {
    kick [X _ _ _]
    hat [_ _ x _]
    sub [C2:2 _ C2 Eb2:2 _ Ab1:2 _ Ab1 Bb1:2 G1]
}

song {
    #intro
}
''';

const String _kNineTrackMobileBreakScript = '''
bpm: 120
root: F3
scale: #minor

kick = Drum(#kick, pitch: 52hz, gain: -2.0db)
snare = Drum(#snare, snap: 0.5, gain: -3.0db)
hat = Drum(#hat_closed, decay: 45ms, gain: -4.0db)
chop = Drum(#clap, decay: 95ms, gain: -1.8db)
bass = PolySynth(voices: 1, waveform: #sine, cutoff: 210hz)
rhodes = PolySynth(voices: 4, waveform: #triangle, cutoff: 1400hz)
arp = PolySynth(voices: 2, waveform: #saw, cutoff: 2200hz)
return_a = Reverb(room: 0.72, damp: 0.35, mix: 1.0)
return_b = Delay(time: 375ms, feedback: 0.36, mix: 1.0)

#groove 4bars {
    kick [X _ _ _]
    snare [_ _ X _]
    hat [x o x o]
    chop [X _ x _]
    bass [F1 _ _ F1]
    rhodes [F3 Db3 Bb2 C3]
    arp [C5 Ab4 F4 G4]
}

song {
    #groove
}
''';

void main() {
  setUpAll(() async {
    TestWidgetsFlutterBinding.ensureInitialized();
    await loadRealTestFonts();
  });

  group('Wave 4A Visual & Typography Regression Suite', () {
    testWidgets(
      '1. Arrangement track header dB readout renders -1.5dB, -12.0dB, and -infdB with tabular figures and zero ellipsis truncation',
      (WidgetTester tester) async {
        _configureViewport(tester, const Size(1440, 900));

        final controller = TonaStudioController(
          bridge: _openIsolatedBridge('wave4a_db_badge'),
          webAudioDriver: _SilentWebAudioDriver(),
          initialIsPlaying: false,
        );
        addTearDown(controller.dispose);
        await controller.initialize(
          startTelemetryLoop: false,
          restoreFromDisk: false,
        );
        controller.loadScript(_kCompactSubPianoRollScript, quantized: false);

        await tester.pumpWidget(TonaLiveStudioApp(controller: controller));
        await tester.pumpAndSettle();
        expect(tester.takeException(), isNull);

        final strips = controller.arrangementTrackStrips;
        expect(strips.length, greaterThanOrEqualTo(3));

        final testValues = <double>[-1.5, -2.5, -12.0, -36.0, -48.0, -60.0];
        final firstId = strips.first.trackId;
        final badgeFinder = find.byKey(Key('track_header_db_badge_$firstId'));
        expect(badgeFinder, findsOneWidget);
        expect(tester.getRect(badgeFinder).width, closeTo(48.0, 0.01));

        for (final db in testValues) {
          controller.updateTrackVolumeLive(firstId, db);
          controller.updateTrackVolume(firstId, db);
          await tester.pump();

          expect(badgeFinder, findsOneWidget);
          expect(tester.getRect(badgeFinder).width, closeTo(48.0, 0.01));
          final textFinder = find.descendant(
            of: badgeFinder,
            matching: find.byType(Text),
          );
          expect(textFinder, findsOneWidget);
          final textWidget = tester.widget<Text>(textFinder);
          final expectedLabel =
              db <= -60.0 ? '-infdB' : '${db.toStringAsFixed(1)}dB';
          expect(textWidget.data, equals(expectedLabel));
          expect(
            textWidget.style?.fontFeatures?.contains(
              const FontFeature.tabularFigures(),
            ),
            isTrue,
          );

          final renderPara = tester.renderObject<RenderParagraph>(textFinder);
          expect(
            renderPara.didExceedMaxLines,
            isFalse,
            reason:
                'Track header dB badge truncated at $expectedLabel (size=${renderPara.size})',
          );
        }
      },
    );

    testWidgets(
      '2. Compact 9-row Piano Roll note bars (Eb2..G1) render unclipped note names with tight TextHeightBehavior',
      (WidgetTester tester) async {
        _configureViewport(tester, const Size(1440, 900));

        final controller = TonaStudioController(
          bridge: _openIsolatedBridge('wave4a_piano_roll_notes'),
          webAudioDriver: _SilentWebAudioDriver(),
          initialIsPlaying: false,
        );
        addTearDown(controller.dispose);
        await controller.initialize(
          startTelemetryLoop: false,
          restoreFromDisk: false,
        );
        controller.loadScript(_kCompactSubPianoRollScript, quantized: false);

        // Select `sub` track and open Bottom Detail Tray -> Notes (Piano Roll)
        final subIdx = controller.arrangementTrackStrips.indexWhere(
          (s) => s.trackId == 'sub',
        );
        expect(subIdx, greaterThanOrEqualTo(0));
        controller.selectTrackByIndex(subIdx);

        await tester.pumpWidget(TonaLiveStudioApp(controller: controller));
        await tester.pumpAndSettle();

        final notesTab = find.byKey(const Key('workbench_tab_piano_roll'));
        if (notesTab.evaluate().isNotEmpty) {
          await tester.tap(notesTab.first);
          await tester.pumpAndSettle();
        }
        expect(tester.takeException(), isNull);

        final expectedNotes = <String>['Eb2', 'C2', 'Bb1', 'Ab1', 'G1'];
        for (final noteName in expectedNotes) {
          final pillFinder = find.byWidgetPredicate((Widget w) {
            final k = w.key;
            return k is ValueKey<String> &&
                k.value.startsWith('daw_active_note_pill_') &&
                k.value.endsWith('_$noteName');
          });
          expect(
            pillFinder,
            findsWidgets,
            reason: 'Expected active note pill for $noteName',
          );

          final badgeFinder = find.descendant(
            of: pillFinder.first,
            matching: find.byWidgetPredicate((Widget w) {
              final k = w.key;
              return k is ValueKey<String> &&
                  k.value.startsWith('piano_roll_note_pitch_badge_');
            }),
          );
          expect(badgeFinder, findsOneWidget);

          final textFinder = find.descendant(
            of: badgeFinder,
            matching: find.byType(Text),
          );
          expect(textFinder, findsOneWidget);

          final textWidget = tester.widget<Text>(textFinder);
          expect(textWidget.overflow, equals(TextOverflow.visible));
          expect(
            textWidget.textHeightBehavior,
            equals(
              const TextHeightBehavior(
                applyHeightToFirstAscent: false,
                applyHeightToLastDescent: false,
              ),
            ),
          );

          final pillRect = tester.getRect(pillFinder.first);
          final renderPara = tester.renderObject<RenderParagraph>(textFinder);
          final textRect = tester.getRect(textFinder);
          final fontSize = textWidget.style?.fontSize ?? 8.5;

          // RenderParagraph must lay out at its full un-clamped glyph height (never crushed to 5px)
          // and sit centered within the note bar bounds without bottom clipping.
          expect(
            renderPara.size.height,
            greaterThanOrEqualTo(fontSize * 0.90),
            reason:
                '$noteName RenderParagraph height was vertically clamped (${renderPara.size.height} < $fontSize)',
          );
          expect(
            textRect.top,
            greaterThanOrEqualTo(pillRect.top - 1.2),
            reason: '$noteName top clipped outside note bar',
          );
          expect(
            textRect.bottom,
            lessThanOrEqualTo(pillRect.bottom + 1.2),
            reason: '$noteName bottom clipped outside note bar',
          );
        }
      },
    );

    testWidgets(
      '3. Mobile 390x844 Live Pads mini-meter pills keep >= 5px symmetric horizontal padding and fit 6th column (rhodes) without ClipRect slicing',
      (WidgetTester tester) async {
        _configureViewport(tester, const Size(390, 844));

        final controller = TonaStudioController(
          bridge: _openIsolatedBridge('wave4a_mobile_pills'),
          webAudioDriver: _SilentWebAudioDriver(),
          initialIsPlaying: false,
        );
        addTearDown(controller.dispose);
        await controller.initialize(
          startTelemetryLoop: false,
          restoreFromDisk: false,
        );
        controller.loadScript(_kNineTrackMobileBreakScript, quantized: false);

        await tester.pumpWidget(TonaLiveStudioApp(controller: controller));
        await tester.pumpAndSettle();
        expect(tester.takeException(), isNull);

        final scrollRect = tester.getRect(
          find.byKey(const Key('mobile_thumb_mixer_scroll')),
        );
        final visibleSixIds = <String>[
          'kick',
          'snare',
          'hat',
          'chop',
          'bass',
          'rhodes',
        ];
        for (final id in visibleSixIds) {
          final pillFinder = find.byKey(Key('mobile_thumb_label_badge_$id'));
          expect(pillFinder, findsOneWidget);
          final container = tester.widget<Container>(pillFinder);
          final resolvedPad = container.padding!.resolve(TextDirection.ltr);
          expect(resolvedPad.left, greaterThanOrEqualTo(5.0));
          expect(resolvedPad.right, greaterThanOrEqualTo(5.0));
          expect(resolvedPad.left, closeTo(resolvedPad.right, 0.01));

          final pillRect = tester.getRect(pillFinder);
          expect(
            pillRect.left,
            greaterThanOrEqualTo(scrollRect.left - 0.1),
            reason: '$id pill clipped on left of thumb mixer strip',
          );
          expect(
            pillRect.right,
            lessThanOrEqualTo(scrollRect.right + 0.1),
            reason: '$id pill clipped on right of thumb mixer strip',
          );

          final labelFinder = find.byKey(Key('mobile_thumb_label_$id'));
          expect(labelFinder, findsOneWidget);
          final labelPara = tester.renderObject<RenderParagraph>(labelFinder);
          expect(
            labelPara.didExceedMaxLines,
            isFalse,
            reason: '$id pill label exceeded single line',
          );
        }
      },
    );
  });
}
