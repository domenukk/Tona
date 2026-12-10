import 'dart:convert' show utf8;

import 'package:flutter_test/flutter_test.dart';
import 'package:tona/src/core/bridge/tona_rust_bridge.dart';
import 'package:tona/src/core/models/studio_models.dart';

void main() {
  TestWidgetsFlutterBinding.ensureInitialized();
  group('TonaCodeMap UTF-8 <-> UTF-16 conversion', () {
    test(
      'roundtrips ASCII, 2-byte, 3-byte, and 4-byte surrogate pairs safely',
      () {
        const sample = '// 🎹 Café — ♪ あ\nlead = Saw()\n';
        for (int u16 = 0; u16 <= sample.length; u16++) {
          final cuBefore = u16 > 0 ? sample.codeUnitAt(u16 - 1) : 0;
          final splitsSurrogate =
              u16 > 0 &&
              u16 < sample.length &&
              cuBefore >= 0xD800 &&
              cuBefore <= 0xDBFF;
          final b = TonaCodeMap.utf8ByteOffsetOf(sample, u16);
          final back = TonaCodeMap.utf16OffsetFromUtf8Byte(sample, b);
          if (splitsSurrogate) {
            expect(back, equals(u16 - 1));
          } else {
            expect(back, equals(u16));
          }
        }

        // Mid-sequence UTF-8 byte indices floor cleanly without splitting surrogates.
        final emojiStartU16 = sample.indexOf('🎹');
        final emojiStartUtf8 =
            utf8.encode(sample.substring(0, emojiStartU16)).length;
        expect(
          TonaCodeMap.utf16OffsetFromUtf8Byte(sample, emojiStartUtf8 + 1),
          equals(emojiStartU16),
        );
        expect(
          TonaCodeMap.utf16OffsetFromUtf8Byte(sample, emojiStartUtf8 + 3),
          equals(emojiStartU16),
        );
        expect(
          TonaCodeMap.utf16OffsetFromUtf8Byte(sample, emojiStartUtf8 + 4),
          equals(emojiStartU16 + 2),
        );
      },
    );
  });

  group('TonaCodeMap bracket step scanning', () {
    test(
      'handles chords, parameter locks, sub-brackets, ties, and comments',
      () {
        const src = 'lead [C4(cutoff: 2khz) ~ <E4 G4> // comment\n [A4 B4] _]';
        final open = src.indexOf('[');
        final close = TonaCodeMap.findCloseBracket(src, open, src.length);
        expect(close, equals(src.length - 1));

        final ranges = TonaCodeMap.scanBracketStepRanges(src, open, close!);
        final slices = ranges
            .map((r) => src.substring(r.utf16Start, r.utf16End))
            .toList(growable: false);
        expect(
          slices,
          equals(<String>['C4(cutoff: 2khz)', '~', '<E4 G4>', '[A4 B4]', '_']),
        );
        expect(ranges[1].isTie, isTrue);
        expect(ranges[0].isTie, isFalse);
        expect(ranges[2].isTie, isFalse);
      },
    );
  });

  group('TonaCodeMap bidirectional resolution with real Rust lens', () {
    const unicodeSong = '''// 🎹 Midnight — Café ♪ あいう
bpm: 120

lead = PolySynth(waveform: #saw, cutoff: 1.8khz)
    .reverb(mix: 0.25)

kick = Drum(#kick)

#intro 2bars {
    kick [x _ _ _ x _ _ _]
}

#drop 2bars {
    lead [C4:1/4 E4:1/4 G4:1/4 B4:1/4]
    kick [x _ _ _ x _ _ _]
}

song {
    #intro
    #drop
}
''';

    late TonaStudioController controller;

    setUp(() async {
      controller = TonaStudioController(bridge: TonaRustBridge.open());
      await controller.initialize(startTelemetryLoop: false);
      controller.loadScript(unicodeSong);
    });

    tearDown(() {
      controller.dispose();
    });

    test(
      'cursor on melodic note after multi-byte UTF-8 syncs track, step, anchor, and device chain',
      () {
        expect(controller.lens.melodicSequences, isNotEmpty);
        final g4Offset = unicodeSong.indexOf('G4:1/4');
        expect(g4Offset, greaterThan(0));

        controller.updateCursorOffset(g4Offset + 1);
        final anchor = controller.activeCodeAnchor;
        expect(anchor, isNotNull);
        expect(anchor!.kind, equals(TonaCodeTargetKind.melodicStep));
        expect(anchor.trackId, equals('lead'));
        expect(anchor.sectionName?.toLowerCase(), equals('drop'));
        expect(anchor.stepIndex, isNotNull);
        expect(
          unicodeSong.substring(anchor.utf16Start, anchor.utf16End),
          equals('G4:1/4'),
        );
        expect(
          anchor.utf8Start,
          equals(utf8.encode(unicodeSong.substring(0, g4Offset)).length),
        );
        expect(controller.selectedInstrumentId, equals('lead'));
        expect(
          controller.detailEditor.selectedPianoRollStepIndex,
          equals(anchor.stepIndex),
        );
        expect(anchor.beatInSong, isNotNull);
        expect(anchor.beatInSong!, greaterThanOrEqualTo(8.0));
      },
    );

    test('cursor on drum step syncs kick track and drum pattern', () {
      final secondKick = unicodeSong.indexOf('x _ _ _ x _ _ _');
      expect(secondKick, greaterThan(0));
      final fifthHit = unicodeSong.indexOf('x', secondKick + 1);

      controller.updateCursorOffset(fifthHit);
      final anchor = controller.activeCodeAnchor;
      expect(anchor, isNotNull);
      expect(anchor!.kind, equals(TonaCodeTargetKind.drumStep));
      expect(anchor.trackId, equals('kick'));
      expect(controller.selectedInstrumentId, equals('kick'));
      expect(
        unicodeSong.substring(anchor.utf16Start, anchor.utf16End),
        equals('x'),
      );
    });

    test(
      'cursor on chained effect hop identifies both effect and owning track',
      () {
        final reverbOffset = unicodeSong.indexOf('.reverb(');
        expect(reverbOffset, greaterThan(0));

        controller.updateCursorOffset(reverbOffset + 2);
        final anchor = controller.activeCodeAnchor;
        expect(anchor, isNotNull);
        expect(anchor!.trackId, equals('lead'));
        expect(anchor.kind, equals(TonaCodeTargetKind.effectHop));
        expect(anchor.effectModuleType?.toLowerCase(), contains('reverb'));
        expect(controller.selectedInstrumentId, equals('lead'));
      },
    );

    test(
      'selectInstrument maps Rust UTF-8 startByte back to exact UTF-16 cursor offset',
      () {
        final expectedLeadU16 = unicodeSong.indexOf('lead = PolySynth');
        expect(expectedLeadU16, greaterThan(0));
        final leadUtf8 =
            utf8.encode(unicodeSong.substring(0, expectedLeadU16)).length;
        // Sanity check that the multi-byte header actually creates a UTF-8 vs UTF-16 delta.
        expect(leadUtf8, greaterThan(expectedLeadU16));

        controller.selectInstrument('lead');
        expect(controller.cursorByteOffset, equals(expectedLeadU16));
      },
    );

    test(
      'focusCodeForMelodicStep & focusCodeForDrumStep jump directly to exact tokens',
      () {
        final seq = controller.lens.melodicSequences.first;
        // Regression guard: fractional `:1/4` durations must not produce phantom steps.
        expect(seq.steps.length, equals(4));
        expect(seq.steps.first.durationSteps, closeTo(4.0, 1e-4));
        final e4Step = seq.steps.firstWhere(
          (s) => s.noteNames.any((n) => n.startsWith('E4')),
        );
        expect(e4Step.stepIndex, equals(1));
        final melAnchor = controller.focusCodeForMelodicStep(
          0,
          e4Step.stepIndex,
        );
        expect(melAnchor, isNotNull);
        expect(
          unicodeSong.substring(melAnchor!.utf16Start, melAnchor.utf16End),
          equals('E4:1/4'),
        );
        expect(controller.cursorByteOffset, equals(melAnchor.utf16Start));

        final drum = controller.lens.drumPatterns.first;
        final drumAnchor = controller.focusCodeForDrumStep(
          0,
          drum.steps.first.stepIndex,
        );
        expect(drumAnchor, isNotNull);
        expect(
          unicodeSong.substring(drumAnchor!.utf16Start, drumAnchor.utf16End),
          equals('x'),
        );
        expect(controller.cursorByteOffset, equals(drumAnchor.utf16Start));
      },
    );

    test(
      'seekPlayheadToCodeCursor and resolveCodeAnchorForPlayhead roundtrip beats',
      () {
        final b4Offset = unicodeSong.indexOf('B4:1/4');
        controller.updateCursorOffset(b4Offset);
        final soughtBeat = controller.seekPlayheadToCodeCursor();
        expect(soughtBeat, isNotNull);
        expect(controller.transport.playheadBeat, closeTo(soughtBeat!, 1e-4));

        final playheadAnchor = controller.resolveCodeAnchorForPlayhead(
          beat: soughtBeat,
          preferredTrackId: 'lead',
        );
        expect(playheadAnchor, isNotNull);
        expect(
          unicodeSong.substring(
            playheadAnchor!.utf16Start,
            playheadAnchor.utf16End,
          ),
          equals('B4:1/4'),
        );

        // Invalid/negative beats return null cleanly.
        expect(
          TonaCodeMap.resolveSpanForPlayheadBeat(
            source: unicodeSong,
            lens: controller.lens,
            beat: -1.0,
          ),
          isNull,
        );
        expect(
          TonaCodeMap.resolveSpanForPlayheadBeat(
            source: unicodeSong,
            lens: controller.lens,
            beat: double.nan,
          ),
          isNull,
        );
      },
    );
  });
}
