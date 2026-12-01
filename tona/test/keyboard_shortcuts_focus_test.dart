import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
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

void _configureDesktopViewport(WidgetTester tester) {
  tester.view.physicalSize = const Size(1600, 1000);
  tester.view.devicePixelRatio = 1.0;
  addTearDown(() {
    tester.view.resetPhysicalSize();
    tester.view.resetDevicePixelRatio();
  });
}

Future<void> _sendSingleKeysWhileFocused(WidgetTester tester) async {
  const List<LogicalKeyboardKey> shortcutKeys = <LogicalKeyboardKey>[
    LogicalKeyboardKey.space,
    LogicalKeyboardKey.keyM,
    LogicalKeyboardKey.keyS,
    LogicalKeyboardKey.keyB,
    LogicalKeyboardKey.keyC,
    LogicalKeyboardKey.keyL,
    LogicalKeyboardKey.keyQ,
    LogicalKeyboardKey.slash, // '?' with shift
    LogicalKeyboardKey.bracketLeft,
    LogicalKeyboardKey.bracketRight,
    LogicalKeyboardKey.minus,
    LogicalKeyboardKey.equal,
  ];
  for (final LogicalKeyboardKey key in shortcutKeys) {
    await tester.sendKeyDownEvent(key);
    await tester.sendKeyUpEvent(key);
    await tester.pump();
  }
}

void main() {
  setUpAll(() async {
    TestWidgetsFlutterBinding.ensureInitialized();
    await loadRealTestFonts();
  });

  group('M0.1 & M0.2 Keyboard Shortcuts & Text Focus Yielding Tests', () {
    testWidgets(
      'Single-key shortcuts yield while typing in TonaCodeEditorPanel, AiCoProducerDrawer, and ModuleLibrary search',
      (WidgetTester tester) async {
        _configureDesktopViewport(tester);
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

        await tester.pumpWidget(
          TonaLiveStudioApp(
            controller: controller,
            initialShowCodeEditor: true,
          ),
        );
        await tester.pumpAndSettle();

        final initialTab = controller.activeTab;
        final initialBrowserVisible = controller.leftBrowserVisible;
        final initialEditTool = controller.activeEditTool;

        // (1) Focus TonaCodeEditorPanel TextField
        final editorFinder = find.byKey(AppConstants.codeEditorTextFieldKey);
        expect(editorFinder, findsOneWidget);
        await tester.tap(editorFinder);
        await tester.pump();
        expect(TextFocusPolicy.isTextInputFocused(), isTrue);

        await _sendSingleKeysWhileFocused(tester);
        await tester.enterText(editorFinder, 'kick solo mute ? [] -= 123');
        await tester.pump();

        expect(
          tester.widget<TextField>(editorFinder).controller?.text,
          equals('kick solo mute ? [] -= 123'),
        );
        expect(controller.isPlaying, isFalse);
        expect(controller.activeTab, equals(initialTab));
        expect(controller.leftBrowserVisible, equals(initialBrowserVisible));
        expect(controller.activeEditTool, equals(initialEditTool));
        expect(
          controller.arrangementTrackStrips.every(
            (ArrangementTrackStrip t) => !t.isMuted,
          ),
          isTrue,
        );
        expect(
          controller.arrangementTrackStrips.every(
            (ArrangementTrackStrip t) => !t.isSoloed,
          ),
          isTrue,
        );

        // (2) Open AI Co-Producer drawer and focus prompt TextField
        await tester.tap(find.byKey(const Key('top_bar_more_menu')));
        await tester.pumpAndSettle();
        await tester.tap(find.byKey(AppConstants.toggleCoProducerButtonKey));
        await tester.pumpAndSettle();
        final aiPromptFinder = find.byKey(
          AppConstants.coProducerPromptFieldKey,
        );
        expect(aiPromptFinder, findsOneWidget);
        await tester.tap(aiPromptFinder);
        await tester.pump();
        expect(TextFocusPolicy.isTextInputFocused(), isTrue);

        await _sendSingleKeysWhileFocused(tester);
        await tester.enterText(aiPromptFinder, 'kick solo mute ? [] -= 123');
        await tester.pump();

        expect(
          tester.widget<TextField>(aiPromptFinder).controller?.text,
          equals('kick solo mute ? [] -= 123'),
        );
        expect(controller.isPlaying, isFalse);
        expect(controller.activeTab, equals(initialTab));
        expect(controller.leftBrowserVisible, equals(initialBrowserVisible));
        expect(controller.activeEditTool, equals(initialEditTool));

        // (3) Switch to Module Library tab and focus search TextField
        await tester.tap(find.byKey(const Key('bottom_detail_more_menu')));
        await tester.pumpAndSettle();
        await tester.tap(find.byKey(const Key('workbench_tab_module_library')));
        await tester.pumpAndSettle();
        final searchTab = controller.activeTab;
        final searchFinder = find.byKey(AppConstants.moduleSearchFieldKey);
        expect(searchFinder, findsOneWidget);
        await tester.tap(searchFinder);
        await tester.pump();
        expect(TextFocusPolicy.isTextInputFocused(), isTrue);

        await _sendSingleKeysWhileFocused(tester);
        await tester.enterText(searchFinder, 'kick solo mute ? [] -= 123');
        await tester.pump();

        final searchEditable = tester.widget<EditableText>(
          find.descendant(
            of: searchFinder,
            matching: find.byType(EditableText),
          ),
        );
        expect(
          searchEditable.controller.text,
          equals('kick solo mute ? [] -= 123'),
        );
        expect(controller.isPlaying, isFalse);
        expect(controller.activeTab, equals(searchTab));
        expect(controller.leftBrowserVisible, equals(initialBrowserVisible));
        expect(controller.activeEditTool, equals(initialEditTool));
      },
    );

    testWidgets(
      'Escape and tapping outside on the timeline ruler restore canvas shortcut focus so Space toggles playback',
      (WidgetTester tester) async {
        _configureDesktopViewport(tester);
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

        await tester.pumpWidget(
          TonaLiveStudioApp(
            controller: controller,
            initialShowCodeEditor: true,
          ),
        );
        await tester.pumpAndSettle();

        // Dock code editor to the right zone so both TonaCodeEditorPanel and CenterArrangementTimeline are visible simultaneously
        controller.dockingEngine.dockPanel(
          StudioPanelId.tonaScriptCodeDrawer,
          DockZoneId.rightInspectorCollab,
        );
        await tester.pumpAndSettle();

        final editorFinder = find.byKey(AppConstants.codeEditorTextFieldKey);
        expect(editorFinder, findsOneWidget);
        expect(find.byType(CenterArrangementTimeline), findsOneWidget);

        // (a) Focus code editor -> Space does not start playback -> Escape unfocuses -> Space starts playback
        await tester.tap(editorFinder);
        await tester.pump();
        expect(TextFocusPolicy.isTextInputFocused(), isTrue);

        await tester.sendKeyDownEvent(LogicalKeyboardKey.space);
        await tester.sendKeyUpEvent(LogicalKeyboardKey.space);
        await tester.pump();
        expect(controller.isPlaying, isFalse);

        await tester.sendKeyDownEvent(LogicalKeyboardKey.escape);
        await tester.sendKeyUpEvent(LogicalKeyboardKey.escape);
        await tester.pump();
        expect(TextFocusPolicy.isTextInputFocused(), isFalse);

        await tester.sendKeyDownEvent(LogicalKeyboardKey.space);
        await tester.sendKeyUpEvent(LogicalKeyboardKey.space);
        await tester.pump();
        expect(controller.isPlaying, isTrue);

        // Stop playback before testing tap-outside on timeline ruler
        controller.togglePlayPause();
        await tester.pump();
        expect(controller.isPlaying, isFalse);

        // (b) Re-focus code editor, type text, tap timeline ruler outside editor, then press Space
        await tester.tap(editorFinder);
        await tester.pump();
        expect(TextFocusPolicy.isTextInputFocused(), isTrue);
        await tester.enterText(editorFinder, '// testing tap outside\n');
        await tester.pump();

        // Tap on the top-left of CenterArrangementTimeline (timeline ruler)
        final timelineTopLeft = tester.getTopLeft(
          find.byType(CenterArrangementTimeline),
        );
        await tester.tapAt(timelineTopLeft + const Offset(240.0, 48.0));
        await tester.pumpAndSettle();
        expect(TextFocusPolicy.isTextInputFocused(), isFalse);

        await tester.sendKeyDownEvent(LogicalKeyboardKey.space);
        await tester.sendKeyUpEvent(LogicalKeyboardKey.space);
        await tester.pump();
        expect(controller.isPlaying, isTrue);
      },
    );

    testWidgets(
      'StudioKeymapController resolves Alt+1..5 as StudioShortcutAction.workspacePreset1..5 when unfocused and yields when focused',
      (WidgetTester tester) async {
        _configureDesktopViewport(tester);
        final studioKeymap = StudioKeymapController();
        expect(
          studioKeymap.resolvePresetShortcut(
            'Alt+Digit1',
            isTextInputFocused: false,
          ),
          equals(StudioShortcutAction.workspacePreset1),
        );
        expect(
          studioKeymap.resolvePresetShortcut(
            'Alt+Digit5',
            isTextInputFocused: false,
          ),
          equals(StudioShortcutAction.workspacePreset5),
        );
        expect(
          studioKeymap.resolvePresetShortcut(
            'Alt+Digit3',
            isTextInputFocused: true,
          ),
          isNull,
        );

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

        await tester.pumpWidget(
          TonaLiveStudioApp(
            controller: controller,
            initialShowCodeEditor: false,
          ),
        );
        await tester.pumpAndSettle();

        await tester.sendKeyDownEvent(LogicalKeyboardKey.altLeft);
        await tester.sendKeyDownEvent(LogicalKeyboardKey.digit4);
        await tester.sendKeyUpEvent(LogicalKeyboardKey.digit4);
        await tester.sendKeyUpEvent(LogicalKeyboardKey.altLeft);
        await tester.pump();
        expect(
          controller.zoomController.pixelsPerBeat,
          closeTo(StudioShortcutAction.workspacePreset4.zoomPixelsPerBeat, 0.1),
        );
      },
    );
  });
}
