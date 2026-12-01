import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:tona/src/core/bridge/tona_rust_bridge.dart';
import 'package:tona/src/core/constants/app_constants.dart';
import 'package:tona/src/core/models/studio_models.dart';
import 'package:tona/src/features/editor/tona_code_editor_panel.dart';

List<String> _collectHighlightedTokenTexts(InlineSpan rootSpan) {
  final tokens = <String>[];
  rootSpan.visitChildren((InlineSpan span) {
    if (span is TextSpan &&
        span.style?.backgroundColor ==
            AppConstants.accentCyan.withValues(alpha: 0.38) &&
        span.style?.fontWeight == FontWeight.w800) {
      tokens.add(span.text ?? '');
    }
    return true;
  });
  return tokens;
}

void main() {
  group('M20.1 Engine-Driven Active-Event source_spans Highlighting', () {
    test(
      '1. RuntimeTelemetryFrame.fromJson and copyWith parse and preserve active_source_spans',
      () {
        final frame = RuntimeTelemetryFrame.fromJson(<String, dynamic>{
          'current_beat': 1.5,
          'bpm': 128.0,
          'is_running': true,
          'loop_length_beats': 4.0,
          'active_section': 'intro',
          'peak_l': 0.5,
          'peak_r': 0.5,
          'rms_l': 0.25,
          'rms_r': 0.25,
          'phase_correlation': 1.0,
          'scope_samples': <double>[0.0],
          'spectrum_bins': <double>[0.0],
          'active_source_spans': <dynamic>[
            <String, dynamic>{
              'start_byte': 10,
              'end_byte': 14,
              'until_beat': 2.0,
            },
            <dynamic>[24, 33, 2.0],
          ],
        });
        expect(
          frame.activeSourceSpans,
          equals(const <(int, int, double)>[(10, 14, 2.0), (24, 33, 2.0)]),
        );

        final updated = frame.copyWith(
          activeSourceSpans: const <(int, int, double)>[(40, 42, 1.75)],
        );
        expect(
          updated.activeSourceSpans,
          equals(const <(int, int, double)>[(40, 42, 1.75)]),
        );
      },
    );

    testWidgets(
      '2. TonaCodeEditorPanel & TonaSyntaxTextController highlight :4 lengths, ~ ties, [a b] sub-step groups, 5-step polymeters, named patterns, and instrument constructors',
      (WidgetTester tester) async {
        const script = '''
bpm: 128
acid = Saw(cutoff: 800hz)
acid_riff = [C2:4 D2 ~ [E2 G2]]

#intro 1bars {
  acid acid_riff
}
''';
        final bridge = TonaRustBridge.open();
        final controller = TonaStudioController(
          bridge: bridge,
          initialIsPlaying: true,
        );
        addTearDown(controller.dispose);
        await controller.initialize(
          startTelemetryLoop: false,
          restoreFromDisk: false,
        );
        controller.loadScript(script, quantized: false);

        await tester.pumpWidget(
          MaterialApp(
            home: Scaffold(
              body: SizedBox(
                width: 900.0,
                height: 640.0,
                child: TonaCodeEditorPanel(controller: controller),
              ),
            ),
          ),
        );
        await tester.pump();

        final textFieldFinder = find.byKey(AppConstants.codeEditorTextFieldKey);
        final textField = tester.widget<TextField>(textFieldFinder);
        final syntaxCtrl = textField.controller as TonaSyntaxTextController;
        final editorCtx = tester.element(textFieldFinder);

        // a) TonaCodeEditorPanel stays calm on live telemetry ticks (no 64th-note token strobing),
        // while TonaSyntaxTextController preserves full activeSourceSpans / :4 / ~ / sub-step resolution.
        final c2Start = script.indexOf('C2:4');
        final riffRefStart = script.lastIndexOf('acid_riff');
        final instDeclStart = script.indexOf('acid =');
        controller.telemetryNotifier.value = RuntimeTelemetryFrame.idle
            .copyWith(
              currentBeat: 0.25,
              activeSection: 'intro',
              isRunning: true,
              activeSourceSpans: <(int, int, double)>[
                (c2Start, c2Start + 4, 1.0),
                (riffRefStart, riffRefStart + 9, 1.0),
                (instDeclStart, instDeclStart + 4, 1.0),
              ],
            );
        await tester.pump();

        final calmPanelSpan = syntaxCtrl.buildTextSpan(
          context: editorCtx,
          style: textField.style,
          withComposing: false,
        );
        expect(_collectHighlightedTokenTexts(calmPanelSpan), isEmpty);

        // Drive TonaSyntaxTextController directly with engine-provided activeSourceSpans
        syntaxCtrl.updateLivePlaybackHighlight(
          activeSectionLines: (5, 7),
          activeSixteenthStep: 1,
          activeSectionBeat: 0.25,
          activeSourceSpans: <(int, int, double)>[
            (c2Start, c2Start + 4, 1.0),
            (riffRefStart, riffRefStart + 9, 1.0),
            (instDeclStart, instDeclStart + 4, 1.0),
          ],
          isPlaying: true,
        );
        final engineSpan = syntaxCtrl.buildTextSpan(
          context: editorCtx,
          style: textField.style,
          withComposing: false,
        );
        expect(
          _collectHighlightedTokenTexts(engineSpan),
          containsAll(<String>['acid', 'C2:4', 'acid_riff']),
        );

        // b) Tied note `D2 ~` across steps 4 (beat 1.0) and 5 (beat 1.25)
        for (final beat in <double>[1.0, 1.25]) {
          syntaxCtrl.updateLivePlaybackHighlight(
            activeSectionLines: (5, 7),
            activeSixteenthStep: (beat * 4).floor(),
            activeSectionBeat: beat,
            activeSourceSpans: const <(int, int, double)>[],
            isPlaying: true,
          );
          final tieSpan = syntaxCtrl.buildTextSpan(
            context: editorCtx,
            style: textField.style,
            withComposing: false,
          );
          final tieHighlighted = _collectHighlightedTokenTexts(tieSpan);
          expect(
            tieHighlighted,
            containsAll(<String>['acid', 'D2', 'acid_riff']),
            reason: 'Expected D2, acid_riff, and acid active at beat $beat',
          );
          expect(tieHighlighted, isNot(contains('C2:4')));
        }

        // c) Sub-step group `[E2 G2]` at beat 1.50 ('E2') and beat 1.625 ('G2')
        syntaxCtrl.updateLivePlaybackHighlight(
          activeSectionLines: (5, 7),
          activeSixteenthStep: 6,
          activeSectionBeat: 1.50,
          activeSourceSpans: const <(int, int, double)>[],
          isPlaying: true,
        );
        final subE2Span = syntaxCtrl.buildTextSpan(
          context: editorCtx,
          style: textField.style,
          withComposing: false,
        );
        final subE2Highlighted = _collectHighlightedTokenTexts(subE2Span);
        expect(
          subE2Highlighted,
          containsAll(<String>['acid', 'E2', 'acid_riff']),
        );
        expect(subE2Highlighted, isNot(contains('G2')));
        expect(subE2Highlighted, isNot(contains('[E2')));

        syntaxCtrl.updateLivePlaybackHighlight(
          activeSectionLines: (5, 7),
          activeSixteenthStep: 6,
          activeSectionBeat: 1.625,
          activeSourceSpans: const <(int, int, double)>[],
          isPlaying: true,
        );
        final subG2Span = syntaxCtrl.buildTextSpan(
          context: editorCtx,
          style: textField.style,
          withComposing: false,
        );
        final subG2Highlighted = _collectHighlightedTokenTexts(subG2Span);
        expect(
          subG2Highlighted,
          containsAll(<String>['acid', 'G2', 'acid_riff']),
        );
        expect(subG2Highlighted, isNot(contains('E2')));
        expect(subG2Highlighted, isNot(contains('G2]')));

        // d) 5-step polymeter `[C2 D2 Eb2 F2 G2]` advances every 16th step (0.25 beats)
        final polyCtrl = TonaSyntaxTextController(
          text: 'lead = Saw()\n#intro {\n  lead [C2 D2 Eb2 F2 G2]\n}\n',
        );
        addTearDown(polyCtrl.dispose);
        const expectedPolyNotes = <String>[
          'C2',
          'D2',
          'Eb2',
          'F2',
          'G2',
          'C2',
          'D2',
        ];
        for (int step = 0; step < expectedPolyNotes.length; step++) {
          polyCtrl.updateLivePlaybackHighlight(
            activeSectionLines: (2, 4),
            activeSixteenthStep: step,
            isPlaying: true,
          );
          final polySpan = polyCtrl.buildTextSpan(
            context: editorCtx,
            style: textField.style,
            withComposing: false,
          );
          expect(
            _collectHighlightedTokenTexts(polySpan),
            equals(<String>['lead', expectedPolyNotes[step]]),
          );
        }
      },
    );
  });
}
