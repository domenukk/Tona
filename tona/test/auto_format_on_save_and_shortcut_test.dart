import 'dart:io';

import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:tona/main.dart';
import 'package:tona/src/core/bridge/web_audio/web_audio_driver.dart';
import 'package:tona/src/core/keymap/keymap_controller.dart' as keymap_facade;

import 'test_font_loader.dart';

final class _SilentWebAudioDriver extends WebAudioDriver {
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

const String _kUnformattedValidScript =
    'bpm:124\n'
    'lead=PolySynth(waveform:#saw,cutoff:1500hz,res:0.4)\n'
    '#intro 4bars {\n'
    'lead [C4 _ E4 _  G4 _ E4 _]\n'
    '}\n'
    'song {\n'
    '#intro\n'
    '}\n';

const String _kInvalidDraftScript =
    'bpm:124\n'
    'lead=PolySynth(waveform:#saw,cutoff:1500hz\n'
    '#intro 4bars {\n'
    'lead [C4 _ E4 _\n';

const String _kFormatActionId = 'edit.format_script';
const String _kExpectedFormattedHeader = 'bpm: 124';
const String _kExpectedFormattedDecl = 'lead = PolySynth(';
const String _kExpectedCanonicalFreq = '1.5khz';

Future<void> _configureViewport(WidgetTester tester, Size size) async {
  await tester.binding.setSurfaceSize(size);
  tester.view.physicalSize = size;
  tester.view.devicePixelRatio = 1.0;
  addTearDown(() async {
    await tester.binding.setSurfaceSize(null);
    tester.view.resetPhysicalSize();
    tester.view.resetDevicePixelRatio();
  });
}

Future<TonaStudioController> _createInitializedNativeController(
  String tag, {
  String script = _kUnformattedValidScript,
}) async {
  final dir = Directory.systemTemp.createTempSync('tona_autofmt_${tag}_');
  addTearDown(() {
    if (dir.existsSync()) {
      dir.deleteSync(recursive: true);
    }
  });
  final controller = TonaStudioController(
    bridge: TonaRustBridge.open(storageDirPath: dir.path),
    webAudioDriver: _SilentWebAudioDriver(),
    initialScript: script,
    initialIsPlaying: false,
  );
  addTearDown(controller.dispose);
  expect(
    controller.bridge.isNativeFfiBound,
    isTrue,
    reason: 'requires native tonalang library',
  );
  await controller.initialize(
    startTelemetryLoop: false,
    restoreFromDisk: false,
  );
  controller.loadScript(script, quantized: false);
  return controller;
}

void main() {
  setUpAll(() async {
    TestWidgetsFlutterBinding.ensureInitialized();
    await loadRealTestFonts();
  });

  group('Auto-Format on Save & Format Shortcut UX', () {
    test(
      'saveProject() auto-formats clean scripts (0 compile errors) and preserves invalid drafts verbatim',
      () async {
        final controller = await _createInitializedNativeController(
          'save_valid_vs_invalid',
        );

        // 1. Clean script with 0 compile errors auto-formats before persisting.
        expect(controller.sourceCode, contains('lead=PolySynth('));
        expect(
          controller.lens.diagnostics.any((TonaDiagnostic d) => d.isError),
          isFalse,
        );
        controller.updateSaveState(
          const SaveState.offlinePending(rev: 1, outboxCount: 1),
        );

        await controller.saveProject('Auto-Format Valid Save');

        expect(controller.saveState, isA<SaveStateSavedLocal>());
        expect(controller.sourceCode, contains(_kExpectedFormattedHeader));
        expect(controller.sourceCode, contains(_kExpectedFormattedDecl));
        expect(controller.sourceCode, contains(_kExpectedCanonicalFreq));
        expect(controller.sourceCode, contains('    lead'));
        expect(
          controller.collab.jjSnapshots.any(
            (JjSnapshotEntry s) => s.description == 'Auto-Format Valid Save',
          ),
          isTrue,
        );
        final persistedState = controller.bridge.executeNativeCommandSync(
          const <String, Object?>{'cmd': 'get_studio_state'},
        );
        expect(
          persistedState['code']?.toString() ?? '',
          contains(_kExpectedFormattedDecl),
        );

        // 2. Invalid draft script with compile errors must NOT be mangled on save.
        controller.loadScript(_kInvalidDraftScript, quantized: false);
        expect(
          controller.lens.diagnostics.any((TonaDiagnostic d) => d.isError),
          isTrue,
        );
        final draftBeforeSave = controller.sourceCode;
        controller.updateSaveState(
          const SaveState.offlinePending(rev: 2, outboxCount: 1),
        );

        await controller.saveProject('Draft Save With Errors');

        expect(controller.saveState, isA<SaveStateSavedLocal>());
        expect(
          controller.sourceCode,
          equals(draftBeforeSave),
          reason:
              'Save must never run format_script on draft code with compile errors',
        );
      },
    );

    test(
      'KeymapController registers Shift+Alt+F and Cmd+Shift+F for edit.format_script without conflicts',
      () {
        final keymap = keymap_facade.KeymapController();
        expect(keymap.detectAllConflicts(), isEmpty);

        final altShiftAction = keymap.resolveShortcut(
          'Shift+Alt+KeyF',
          isTextInputFocused: true,
        );
        final metaShiftAction = keymap.resolveShortcut(
          'Meta+Shift+KeyF',
          isTextInputFocused: true,
        );
        expect(altShiftAction?.actionId, equals(_kFormatActionId));
        expect(metaShiftAction?.actionId, equals(_kFormatActionId));
      },
    );

    testWidgets(
      'Cmd+S in focused TonaCodeEditorPanel auto-formats valid code, saves snapshot, and never mangles broken drafts',
      (WidgetTester tester) async {
        await _configureViewport(tester, const Size(1440, 900));
        final controller = await _createInitializedNativeController(
          'editor_cmd_s',
        );

        await tester.pumpWidget(
          TonaLiveStudioApp(
            controller: controller,
            initialShowCodeEditor: true,
          ),
        );
        await tester.pumpAndSettle();

        final editorField = find.byKey(AppConstants.codeEditorTextFieldKey);
        expect(editorField, findsOneWidget);
        await tester.tap(editorField);
        await tester.pumpAndSettle();

        controller.updateSaveState(const SaveState.saving());
        final snapshotsBefore = controller.collab.jjSnapshots.length;

        // Press Cmd+S inside focused code editor -> formats AND saves project.
        await tester.sendKeyDownEvent(LogicalKeyboardKey.metaLeft);
        await tester.sendKeyDownEvent(LogicalKeyboardKey.keyS);
        await tester.sendKeyUpEvent(LogicalKeyboardKey.keyS);
        await tester.sendKeyUpEvent(LogicalKeyboardKey.metaLeft);
        await tester.pumpAndSettle();

        expect(controller.saveState, isA<SaveStateSavedLocal>());
        expect(
          controller.collab.jjSnapshots.length,
          greaterThan(snapshotsBefore),
        );
        expect(controller.sourceCode, contains(_kExpectedFormattedDecl));
        expect(
          tester.widget<TextField>(editorField).controller!.text,
          contains(_kExpectedFormattedDecl),
        );

        // Now type an invalid draft with compile errors and press Cmd+S -> saves without mangling.
        await tester.enterText(editorField, _kInvalidDraftScript);
        await tester.pump();

        controller.updateSaveState(const SaveState.saving());
        await tester.sendKeyDownEvent(LogicalKeyboardKey.metaLeft);
        await tester.sendKeyDownEvent(LogicalKeyboardKey.keyS);
        await tester.sendKeyUpEvent(LogicalKeyboardKey.keyS);
        await tester.sendKeyUpEvent(LogicalKeyboardKey.metaLeft);
        await tester.pumpAndSettle();

        expect(controller.saveState, isA<SaveStateSavedLocal>());
        expect(controller.sourceCode, equals(_kInvalidDraftScript));
        expect(
          tester.widget<TextField>(editorField).controller!.text,
          equals(_kInvalidDraftScript),
        );
      },
    );

    testWidgets(
      'Shift+Alt+F, Cmd+Shift+F, and editor Format button format cleanly (including pending debounced edits)',
      (WidgetTester tester) async {
        await _configureViewport(tester, const Size(1440, 900));
        final controller = await _createInitializedNativeController(
          'format_shortcuts',
        );

        await tester.pumpWidget(
          TonaLiveStudioApp(
            controller: controller,
            initialShowCodeEditor: true,
          ),
        );
        await tester.pumpAndSettle();

        // 1. Shift+Alt+F works globally even before focusing the editor TextField.
        await tester.sendKeyDownEvent(LogicalKeyboardKey.altLeft);
        await tester.sendKeyDownEvent(LogicalKeyboardKey.shiftLeft);
        await tester.sendKeyDownEvent(LogicalKeyboardKey.keyF);
        await tester.sendKeyUpEvent(LogicalKeyboardKey.keyF);
        await tester.sendKeyUpEvent(LogicalKeyboardKey.shiftLeft);
        await tester.sendKeyUpEvent(LogicalKeyboardKey.altLeft);
        await tester.pumpAndSettle();
        expect(controller.sourceCode, contains(_kExpectedFormattedDecl));

        // 2. Cmd+Shift+F inside focused editor formats without opening the Find bar.
        final editorField = find.byKey(AppConstants.codeEditorTextFieldKey);
        await tester.tap(editorField);
        await tester.pumpAndSettle();
        await tester.enterText(editorField, _kUnformattedValidScript);
        await tester.pump();

        await tester.sendKeyDownEvent(LogicalKeyboardKey.metaLeft);
        await tester.sendKeyDownEvent(LogicalKeyboardKey.shiftLeft);
        await tester.sendKeyDownEvent(LogicalKeyboardKey.keyF);
        await tester.sendKeyUpEvent(LogicalKeyboardKey.keyF);
        await tester.sendKeyUpEvent(LogicalKeyboardKey.shiftLeft);
        await tester.sendKeyUpEvent(LogicalKeyboardKey.metaLeft);
        await tester.pumpAndSettle();

        expect(controller.sourceCode, contains(_kExpectedFormattedDecl));
        expect(
          find.byKey(const Key('code_editor_find_replace_bar')),
          findsNothing,
        );

        // 3. Editor header Format button flushes pending debounced edits and formats immediately.
        const unformattedEdit =
            'bpm:132\n'
            'bass=Sub(cutoff:420hz,res:0.3)\n'
            '#intro 4bars {\n'
            'bass [C2 _ G1 _]\n'
            '}\n'
            'song {\n'
            '#intro\n'
            '}\n';
        await tester.enterText(editorField, unformattedEdit);
        // Intentionally do NOT wait for the 180ms compile debounce before tapping Format.
        await tester.pump(const Duration(milliseconds: 20));
        await tester.tap(find.byKey(AppConstants.formatCodeButtonKey));
        await tester.pumpAndSettle();

        expect(controller.sourceCode, contains('bpm: 132'));
        expect(controller.sourceCode, contains('bass = Sub('));
        expect(controller.sourceCode, contains('    bass'));
      },
    );
  });
}
