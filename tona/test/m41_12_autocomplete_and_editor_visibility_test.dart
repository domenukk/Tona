import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:tona/src/core/bridge/tona_rust_bridge.dart';
import 'package:tona/src/core/models/studio_models.dart';
import 'package:tona/src/features/editor/autocomplete_trigger.dart';
import 'package:tona/src/features/editor/tona_code_editor_panel.dart';

void main() {
  group('M41.12 autocomplete variable-dot, ranking & double-colon guard', () {
    test('AutocompleteTrigger opens on trailing dot after identifier', () {
      expect(AutocompleteTrigger.shouldOpen('p.', 2), isTrue);
      expect(AutocompleteTrigger.shouldOpen('pad.lp', 6), isTrue);
      expect(AutocompleteTrigger.shouldOpen('1.5', 3), isFalse);
    });

    test('computeInstantCompletions resolves variable.prefix dot methods', () {
      const src = 'bpm: 128\npad = PolySynth()\npad.lp';
      final items = TonaStudioControllerDelegates.computeInstantCompletions(
        src,
        src.length,
      );
      expect(items, isNotEmpty);
      expect(items.first.label, equals('lpf'));
      expect(items.first.kind, equals('method'));
    });

    test(
      'applyCompletionItem never emits double colon when label ends with :',
      () {
        final controller = TonaStudioController(bridge: TonaRustBridge.open());
        addTearDown(controller.dispose);
        const src = 'bpm: 128\npad = PolySynth().reverb(dec)';
        controller.loadScript(src, quantized: false);
        controller.updateCursorOffset(src.indexOf('dec') + 3);
        controller.applyCompletionItem(
          const TouchCompletionItem(
            label: 'decay:',
            kind: 'parameter',
            detail: 'Parameter on Reverb',
          ),
        );
        expect(controller.sourceCode, contains('.reverb(decay: )'));
        expect(controller.sourceCode, isNot(contains('::')));

        const src2 = 'bpm: 128\npad = PolySynth().reverb(mi)';
        controller.loadScript(src2, quantized: false);
        controller.updateCursorOffset(src2.indexOf('mi') + 2);
        controller.applyCompletionItem(
          const TouchCompletionItem(
            label: 'mix',
            kind: 'parameter',
            detail: 'Wet/dry mix',
          ),
        );
        expect(controller.sourceCode, contains('.reverb(mix: )'));
        expect(controller.sourceCode, isNot(contains('::')));
      },
    );

    testWidgets(
      'floating popup stays open and ranks lpf first when typing pad.lp',
      (WidgetTester tester) async {
        final controller = TonaStudioController(bridge: TonaRustBridge.open());
        addTearDown(controller.dispose);
        controller.loadScript(
          'bpm: 128\npad = PolySynth()\n',
          quantized: false,
        );
        await tester.pumpWidget(
          MaterialApp(
            home: Scaffold(
              body: SizedBox(
                width: 680,
                height: 460,
                child: TonaCodeEditorPanel(controller: controller),
              ),
            ),
          ),
        );
        await tester.pumpAndSettle();

        final fieldFinder = find.byType(TextField);
        await tester.tap(fieldFinder);
        await tester.pump();
        final textField = tester.widget<TextField>(fieldFinder);
        final editable = textField.controller!;
        const next = 'bpm: 128\npad = PolySynth()\npad.lp';
        editable.value = const TextEditingValue(
          text: next,
          selection: TextSelection.collapsed(offset: next.length),
        );
        textField.onChanged?.call(next);
        await tester.pumpAndSettle();

        expect(
          find.byKey(const Key('code_editor_autocomplete_popup')),
          findsOneWidget,
        );
        expect(
          find.byKey(const Key('autocomplete_popup_item_lpf')),
          findsOneWidget,
        );

        await tester.sendKeyEvent(LogicalKeyboardKey.enter);
        await tester.pumpAndSettle();
        expect(editable.text, contains('pad.lpf'));
        expect(editable.text, isNot(contains('pad..lpf')));
      },
    );
  });
}
