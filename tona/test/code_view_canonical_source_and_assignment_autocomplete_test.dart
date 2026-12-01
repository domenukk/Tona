import 'dart:convert';

import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:tona/main.dart';
import 'package:tona/src/core/bridge/web_audio/web_audio_driver.dart';
import 'package:tona/src/features/editor/autocomplete_trigger.dart';

import 'test_font_loader.dart';

class _SilentWebAudioDriver extends WebAudioDriver {
  @override
  void init() {}
  @override
  void loadScript(String sourceCode) {}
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

const Key _popupKey = Key('code_editor_autocomplete_popup');
const Key _popupListKey = Key('code_editor_autocomplete_list');
const String _assignmentLine = 'test = ';
const String _mainFile = TonaStudioController.mainWorkspaceFile;
const List<String> _requiredConstructors = <String>[
  'PolySynth',
  'Drum',
  'Sample',
  'Reverb',
];

/// Every registry module is offered on an assignment RHS, so the list is far
/// longer than the popup viewport.
const int _minAssignmentModuleCount = 50;

/// Arrow-down presses that move the selection past the popup viewport.
const int _keyboardScrollSteps = 10;

void _configureDesktopViewport(WidgetTester tester) {
  tester.view.physicalSize = const Size(1600, 900);
  tester.view.devicePixelRatio = 1.0;
  addTearDown(() {
    tester.view.resetPhysicalSize();
    tester.view.resetDevicePixelRatio();
  });
}

Future<TonaStudioController> _startNativeController() async {
  final controller = TonaStudioController(
    bridge: TonaRustBridge.open(),
    webAudioDriver: _SilentWebAudioDriver(),
    initialIsPlaying: false,
  );
  addTearDown(controller.dispose);
  expect(
    controller.bridge.isNativeFfiBound,
    isTrue,
    reason: 'requires the native tonalang library (TONALANG_LIB_PATH)',
  );
  await controller.initialize(
    startTelemetryLoop: false,
    restoreFromDisk: false,
  );
  return controller;
}

Future<void> _pumpStudioWithCodeEditor(
  WidgetTester tester,
  TonaStudioController controller,
) async {
  await tester.pumpWidget(
    TonaLiveStudioApp(controller: controller, initialShowCodeEditor: true),
  );
  await tester.pumpAndSettle();
}

Iterable<String> _lanePaths(TonaStudioController controller) => controller
    .workspaceTrackFiles
    .where((String p) => p.startsWith(TonaStudioController.laneFileDirPrefix));

void main() {
  setUpAll(() async {
    TestWidgetsFlutterBinding.ensureInitialized();
    await loadRealTestFonts();
  });

  group('AutocompleteTrigger', () {
    AutocompleteTriggerReason? reasonAtEnd(String text) =>
        AutocompleteTrigger.reasonAt(text, text.length);

    test('opens on assignment right-hand sides, with or without a prefix', () {
      expect(
        reasonAtEnd('bpm: 120\n$_assignmentLine'),
        AutocompleteTriggerReason.assignmentValue,
      );
      expect(
        reasonAtEnd('test = P'),
        AutocompleteTriggerReason.assignmentValue,
      );
      expect(
        reasonAtEnd('  let lead =  '),
        AutocompleteTriggerReason.assignmentValue,
      );
      expect(AutocompleteTrigger.assignmentBindingAt('x\ntest = ', 9), 'test');
    });

    test('opens after an argument separator inside an open call', () {
      expect(
        reasonAtEnd('lead = PolySynth('),
        AutocompleteTriggerReason.callArgument,
      );
      expect(
        reasonAtEnd('lead = PolySynth(cutoff: 2khz, '),
        AutocompleteTriggerReason.callArgument,
      );
      expect(reasonAtEnd('lead = PolySynth(cutoff: 2khz)'), isNull);
    });

    test('keeps word-prefix rules and ignores comparisons', () {
      expect(reasonAtEnd('test == '), isNull);
      expect(reasonAtEnd('x'), isNull);
      expect(reasonAtEnd('le'), AutocompleteTriggerReason.wordPrefix);
      expect(reasonAtEnd('waveform: #'), AutocompleteTriggerReason.wordPrefix);
      expect(reasonAtEnd('lead [C4 '), isNull);
    });
  });

  group('Completion cursor offsets', () {
    test('Rust receives UTF-8 byte offsets for non-ASCII sources', () {
      const source = '// — ünï\n$_assignmentLine';
      expect(
        TonaStudioControllerDelegates.utf8ByteOffsetOf(source, source.length),
        utf8.encode(source).length,
      );
      const emoji = 'a😀b';
      expect(TonaStudioControllerDelegates.utf8ByteOffsetOf(emoji, 2), 1);
      expect(TonaStudioControllerDelegates.utf8ByteOffsetOf(emoji, 3), 5);
    });

    test('instant completions list modules first on an assignment RHS', () {
      const source = 'lead = PolySynth()\n$_assignmentLine';
      final items = TonaStudioControllerDelegates.computeInstantCompletions(
        source,
        source.length,
      );
      expect(items.first.kind, 'module');
      final labels = items.map((TouchCompletionItem i) => i.label).toList();
      expect(labels, containsAll(<String>['PolySynth', 'Drum', 'Sample']));
      expect(labels, isNot(contains('DrumMachine')));
      expect(labels, isNot(contains('test')));
      expect(labels.indexOf('PolySynth'), lessThan(labels.indexOf('lead')));
    });
  });

  group('Code view shows the real song source', () {
    test(
      'the starter script has no synthetic per-instrument lane tabs',
      () async {
        final controller = await _startNativeController();
        expect(controller.lens.instruments, isNotEmpty);
        expect(controller.sourceCode.contains('use "tracks/'), isFalse);
        expect(controller.workspaceTrackFiles, <String>[_mainFile]);
        expect(controller.activeTrackFile, _mainFile);
        expect(controller.activeFileSourceCode, controller.sourceCode);
      },
    );

    test('selecting instruments never switches away from main.tona', () async {
      final controller = await _startNativeController();
      for (final inst in controller.lens.instruments) {
        controller.selectInstrument(inst.instrumentId);
        expect(controller.selectedInstrumentId, inst.instrumentId);
        expect(controller.activeTrackFile, _mainFile);
        expect(controller.activeFileSourceCode, controller.sourceCode);
      }
      for (var i = 0; i < controller.arrangementTrackStrips.length; i++) {
        controller.selectTrackByIndex(i);
        expect(controller.activeTrackFile, _mainFile);
      }
      expect(_lanePaths(controller), isEmpty);
    });

    test('lane tabs exist only for files main.tona actually uses', () async {
      final controller = await _startNativeController();
      const lanePath = 'tracks/bass.tona';
      controller.loadScript(
        'use "$lanePath"\n${controller.sourceCode}',
        quantized: false,
      );
      expect(controller.workspaceTrackFiles, contains(lanePath));
      final synthetic = _lanePaths(controller).where((p) => p != lanePath);
      expect(synthetic, isEmpty);
    });

    testWidgets('editor text equals main.tona after selecting a track', (
      WidgetTester tester,
    ) async {
      _configureDesktopViewport(tester);
      final controller = await _startNativeController();
      await _pumpStudioWithCodeEditor(tester, controller);
      final firstId = controller.lens.instruments.first.instrumentId;
      controller.selectInstrument(firstId);
      await tester.pumpAndSettle();
      final field = tester.widget<TextField>(
        find.byKey(AppConstants.codeEditorTextFieldKey),
      );
      expect(controller.activeTrackFile, _mainFile);
      expect(field.controller!.text, controller.sourceCode);
      expect(find.byKey(Key('track_file_tab_$firstId.tona')), findsNothing);
    });
  });

  group('Typing `name = ` lists every module', () {
    testWidgets('popup opens, lists all modules, scrolls, and inserts', (
      WidgetTester tester,
    ) async {
      _configureDesktopViewport(tester);
      final controller = await _startNativeController();
      await _pumpStudioWithCodeEditor(tester, controller);
      final editor = find.byKey(AppConstants.codeEditorTextFieldKey);
      await tester.tap(editor);
      await tester.pumpAndSettle();
      final typed = '${controller.sourceCode}\n$_assignmentLine';
      await tester.enterText(editor, typed);
      await tester.pumpAndSettle();

      expect(find.byKey(_popupKey), findsOneWidget);
      final labels =
          controller.completions
              .map((TouchCompletionItem i) => i.label)
              .toList();
      expect(labels, containsAll(_requiredConstructors));
      expect(controller.completions.first.kind, 'module');
      expect(labels, isNot(contains('test')));
      final moduleCount =
          controller.completions.where((i) => i.kind == 'module').length;
      expect(moduleCount, greaterThan(_minAssignmentModuleCount));

      final listView = tester.widget<ListView>(find.byKey(_popupListKey));
      final listScroll = listView.controller!;
      expect(listScroll.position.maxScrollExtent, greaterThan(0.0));
      for (var step = 0; step < _keyboardScrollSteps; step++) {
        await tester.sendKeyEvent(LogicalKeyboardKey.arrowDown);
        await tester.pump();
      }
      await tester.pumpAndSettle();
      expect(find.byKey(_popupKey), findsOneWidget);
      expect(
        listScroll.offset,
        greaterThan(0.0),
        reason: 'keyboard selection past the viewport must scroll the popup',
      );

      await tester.enterText(editor, '${typed}Po');
      await tester.pumpAndSettle();
      expect(find.byKey(_popupKey), findsOneWidget);
      expect(controller.completions.first.label, 'PolySynth');
      await tester.sendKeyEvent(LogicalKeyboardKey.enter);
      await tester.pumpAndSettle();

      expect(controller.activeTrackFile, _mainFile);
      expect(controller.sourceCode, contains('\n${_assignmentLine}PolySynth'));
      expect(find.byKey(_popupKey), findsNothing);
    });
  });
}
