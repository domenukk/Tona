import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:tona/main.dart';
import 'package:tona/src/core/bridge/web_audio/web_audio_driver.dart';
import 'package:tona/src/features/studio/timeline_ruler_and_markers.dart';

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

void main() {
  setUpAll(() async {
    TestWidgetsFlutterBinding.ensureInitialized();
    await loadRealTestFonts();
  });

  group('M6.5: Command Palette Modal Unit & Component Tests', () {
    testWidgets(
      'CommandPaletteModal builds all 3 categories (Actions, DSP, Markers)',
      (WidgetTester tester) async {
        final controller = TonaStudioController(
          bridge: TonaRustBridge.open(),
          webAudioDriver: _SilentWebAudioDriver(),
          initialScript: '''
bpm: 128
section intro {
  duration: 16
}
section #drop {
  duration: 32
}
synth acid: PolySynth { waveform: #saw }
acid > master
''',
        );
        addTearDown(controller.dispose);
        await controller.initialize(
          startTelemetryLoop: false,
          restoreFromDisk: false,
        );
        controller.upsertMarker(16.0, '#drop');

        await tester.pumpWidget(
          MaterialApp(
            home: Scaffold(body: CommandPaletteModal(controller: controller)),
          ),
        );
        await tester.pumpAndSettle();

        // 1. Search field is rendered and auto-focused
        expect(
          find.byKey(const Key('command_palette_search_field')),
          findsOneWidget,
        );
        expect(find.byKey(const Key('command_palette_list')), findsOneWidget);

        // 2. Contains actions from StudioShortcutAction (e.g. Split Clip, Play/Stop)
        expect(find.text('Split Clip at Playhead'), findsOneWidget);
        expect(find.text('Play / Stop Transport'), findsOneWidget);

        // 3. Verify all 3 categories exist in the modal model
        final state = tester.state<CommandPaletteModalState>(
          find.byType(CommandPaletteModal),
        );
        expect(
          state.filteredItems.any(
            (i) => i.category == CommandPaletteCategory.action,
          ),
          isTrue,
        );
        expect(
          state.filteredItems.any(
            (i) => i.category == CommandPaletteCategory.dsp,
          ),
          isTrue,
        );
        expect(
          state.filteredItems.any(
            (i) => i.category == CommandPaletteCategory.marker,
          ),
          isTrue,
        );

        // 4. Verify specific DSP items and markers are present in items list
        expect(
          state.filteredItems.any((i) => i.title == 'Insert Synth'),
          isTrue,
        );
        expect(
          state.filteredItems.any((i) => i.title == 'Insert Delay'),
          isTrue,
        );
        expect(
          state.filteredItems.any((i) => i.title == 'Insert Reverb'),
          isTrue,
        );
        expect(
          state.filteredItems.any((i) => i.title == 'Insert ZDF Filter'),
          isTrue,
        );
        expect(
          state.filteredItems.any((i) => i.title == 'Jump to #drop'),
          isTrue,
        );
      },
    );

    testWidgets(
      'Real-time search filtering for "split", "reverb", and "#drop"',
      (WidgetTester tester) async {
        final controller = TonaStudioController(
          bridge: TonaRustBridge.open(),
          webAudioDriver: _SilentWebAudioDriver(),
          initialScript: '''
bpm: 128
section #intro { duration: 16 }
section #drop { duration: 32 }
''',
        );
        addTearDown(controller.dispose);
        await controller.initialize(
          startTelemetryLoop: false,
          restoreFromDisk: false,
        );
        controller.upsertMarker(16.0, '#drop');

        await tester.pumpWidget(
          MaterialApp(
            home: Scaffold(body: CommandPaletteModal(controller: controller)),
          ),
        );
        await tester.pumpAndSettle();

        final searchFinder = find.byKey(
          const Key('command_palette_search_field'),
        );

        // Search "split"
        await tester.enterText(searchFinder, 'split');
        await tester.pumpAndSettle();
        expect(find.text('Split Clip at Playhead'), findsOneWidget);
        expect(find.text('Insert Reverb'), findsNothing);
        expect(find.text('Jump to #drop'), findsNothing);

        // Search "reverb"
        await tester.enterText(searchFinder, 'reverb');
        await tester.pumpAndSettle();
        expect(find.text('Insert Reverb'), findsOneWidget);
        expect(find.text('Split Clip at Playhead'), findsNothing);
        expect(find.text('Jump to #drop'), findsNothing);

        // Search "#drop"
        await tester.enterText(searchFinder, '#drop');
        await tester.pumpAndSettle();
        expect(find.text('Jump to #drop'), findsOneWidget);
        expect(find.text('Split Clip at Playhead'), findsNothing);
        expect(find.text('Insert Reverb'), findsNothing);
      },
    );

    testWidgets(
      'Arrow Up/Down navigation moves selection and Enter executes highlighted command',
      (WidgetTester tester) async {
        final controller = TonaStudioController(
          bridge: TonaRustBridge.open(),
          webAudioDriver: _SilentWebAudioDriver(),
        );
        addTearDown(controller.dispose);
        await controller.initialize(
          startTelemetryLoop: false,
          restoreFromDisk: false,
        );

        CommandPaletteItem? executedItem;

        await tester.pumpWidget(
          MaterialApp(
            home: Scaffold(
              body: CommandPaletteModal(
                controller: controller,
                onActionExecuted: (item) {
                  executedItem = item;
                },
              ),
            ),
          ),
        );
        await tester.pumpAndSettle();

        final state = tester.state<CommandPaletteModalState>(
          find.byType(CommandPaletteModal),
        );
        expect(state.selectedIndex, 0);

        // Arrow down
        await tester.sendKeyEvent(LogicalKeyboardKey.arrowDown);
        await tester.pumpAndSettle();
        expect(state.selectedIndex, 1);

        // Arrow up
        await tester.sendKeyEvent(LogicalKeyboardKey.arrowUp);
        await tester.pumpAndSettle();
        expect(state.selectedIndex, 0);

        final expectedItem = state.filteredItems[0];

        // Press Enter
        await tester.sendKeyEvent(LogicalKeyboardKey.enter);
        await tester.pumpAndSettle();

        expect(executedItem?.id, equals(expectedItem.id));
      },
    );

    testWidgets(
      'M11.5 Gate R: CommandPaletteModal does not match #saw, #minor, or #kick as Arrangement Sections',
      (WidgetTester tester) async {
        final controller = TonaStudioController(
          bridge: TonaRustBridge.open(),
          webAudioDriver: _SilentWebAudioDriver(),
          initialScript: '''
bpm: 128
root: C
scale: #minor
section #intro {
  duration: 16
}
section #drop {
  duration: 32
}
synth acid: PolySynth { waveform: #saw }
drums kit: DrumMachine { kit: #kick }
acid > master
''',
        );
        addTearDown(controller.dispose);
        await controller.initialize(
          startTelemetryLoop: false,
          restoreFromDisk: false,
        );

        await tester.pumpWidget(
          MaterialApp(
            home: Scaffold(body: CommandPaletteModal(controller: controller)),
          ),
        );
        await tester.pumpAndSettle();

        final state = tester.state<CommandPaletteModalState>(
          find.byType(CommandPaletteModal),
        );
        final markerTitles =
            state.filteredItems
                .where((i) => i.category == CommandPaletteCategory.marker)
                .map((i) => i.title)
                .toList();

        expect(markerTitles, contains('Jump to #intro'));
        expect(markerTitles, contains('Jump to #drop'));
        expect(markerTitles, isNot(contains('Jump to #saw')));
        expect(markerTitles, isNot(contains('Jump to #minor')));
        expect(markerTitles, isNot(contains('Jump to #kick')));
      },
    );
  });

  group('M6.5: LiveStudioAppShell Command Palette Integration Tests', () {
    testWidgets('Opening palette with Cmd+K and closing with Escape', (
      WidgetTester tester,
    ) async {
      _configureDesktopViewport(tester);
      final controller = TonaStudioController(
        bridge: TonaRustBridge.open(),
        webAudioDriver: _SilentWebAudioDriver(),
      );
      addTearDown(controller.dispose);
      await controller.initialize(
        startTelemetryLoop: false,
        restoreFromDisk: false,
      );

      await tester.pumpWidget(LiveStudioAppShell(controller: controller));
      await tester.pumpAndSettle();

      expect(find.byKey(const Key('command_palette_modal')), findsNothing);

      // Trigger Cmd+K (Meta+KeyK)
      await tester.sendKeyDownEvent(LogicalKeyboardKey.meta);
      await tester.sendKeyEvent(LogicalKeyboardKey.keyK);
      await tester.sendKeyUpEvent(LogicalKeyboardKey.meta);
      await tester.pumpAndSettle();

      // Command palette modal is visible
      expect(find.byKey(const Key('command_palette_modal')), findsOneWidget);
      expect(
        find.byKey(const Key('command_palette_search_field')),
        findsOneWidget,
      );

      // Press Escape to dismiss
      await tester.sendKeyEvent(LogicalKeyboardKey.escape);
      await tester.pumpAndSettle();

      expect(find.byKey(const Key('command_palette_modal')), findsNothing);
    });

    testWidgets('Opening palette with "?" key when text input is not focused', (
      WidgetTester tester,
    ) async {
      _configureDesktopViewport(tester);
      final controller = TonaStudioController(
        bridge: TonaRustBridge.open(),
        webAudioDriver: _SilentWebAudioDriver(),
      );
      addTearDown(controller.dispose);
      await controller.initialize(
        startTelemetryLoop: false,
        restoreFromDisk: false,
      );

      await tester.pumpWidget(LiveStudioAppShell(controller: controller));
      await tester.pumpAndSettle();

      expect(find.byKey(const Key('command_palette_modal')), findsNothing);

      // Send Shift + Slash ('?')
      await tester.sendKeyDownEvent(LogicalKeyboardKey.shift);
      await tester.sendKeyEvent(LogicalKeyboardKey.slash);
      await tester.sendKeyUpEvent(LogicalKeyboardKey.shift);
      await tester.pumpAndSettle();

      // Command palette modal is opened
      expect(find.byKey(const Key('command_palette_modal')), findsOneWidget);

      // Press Escape to dismiss
      await tester.sendKeyEvent(LogicalKeyboardKey.escape);
      await tester.pumpAndSettle();
      expect(find.byKey(const Key('command_palette_modal')), findsNothing);
    });

    testWidgets(
      'Searching "split" and pressing Enter executes split clip at playhead on controller',
      (WidgetTester tester) async {
        _configureDesktopViewport(tester);
        final controller = TonaStudioController(
          bridge: TonaRustBridge.open(),
          webAudioDriver: _SilentWebAudioDriver(),
        );
        addTearDown(controller.dispose);
        await controller.initialize(
          startTelemetryLoop: false,
          restoreFromDisk: false,
        );

        await tester.pumpWidget(LiveStudioAppShell(controller: controller));
        final firstStrip = controller.arrangementTrackStrips.first;
        final firstClip = controller.clipsForTrack(firstStrip.trackId).first;
        controller.selectArrangementClip(
          firstClip.clipId,
          trackId: firstStrip.trackId,
        );
        controller.seekToBeat(firstClip.startBeat + 2.0);
        await tester.pumpAndSettle();

        // Initial edit tool is pointer
        expect(controller.activeEditTool, isNot('razor'));

        // Open palette with Cmd+K
        await tester.sendKeyDownEvent(LogicalKeyboardKey.meta);
        await tester.sendKeyEvent(LogicalKeyboardKey.keyK);
        await tester.sendKeyUpEvent(LogicalKeyboardKey.meta);
        await tester.pumpAndSettle();

        expect(find.byKey(const Key('command_palette_modal')), findsOneWidget);

        // Type "split"
        final searchField = find.byKey(
          const Key('command_palette_search_field'),
        );
        await tester.enterText(searchField, 'split');
        await tester.pumpAndSettle();

        expect(find.text('Split Clip at Playhead'), findsOneWidget);

        // Press Enter to execute "Split Clip at Playhead"
        await tester.sendKeyEvent(LogicalKeyboardKey.enter);
        await tester.pumpAndSettle();

        // Modal closed
        expect(find.byKey(const Key('command_palette_modal')), findsNothing);

        // Controller splits clip immediately without sticky-switching activeEditTool to razor (M40.8f)
        expect(controller.activeEditTool, equals('pointer'));
        expect(
          controller.studioEventLog.any(
            (e) =>
                e['event_kind'] == 'split_arrangement_clip' ||
                e['event_kind'] == 'batch_clip_mutations',
          ),
          isTrue,
        );
      },
    );

    testWidgets(
      'M12.3 Gate R: CommandPaletteItem.onExecute executes StudioShortcutAction directly on controller when onActionExecuted is null',
      (WidgetTester tester) async {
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
          MaterialApp(
            home: Scaffold(
              body: Builder(
                builder:
                    (context) => ElevatedButton(
                      key: const Key('open_standalone_palette_btn'),
                      onPressed: () {
                        CommandPaletteModal.show<void>(
                          context,
                          controller: controller,
                        );
                      },
                      child: const Text('Open'),
                    ),
              ),
            ),
          ),
        );
        await tester.pumpAndSettle();

        expect(controller.metronomeEnabled, isFalse);

        await tester.tap(find.byKey(const Key('open_standalone_palette_btn')));
        await tester.pumpAndSettle();

        final searchField = find.byKey(
          const Key('command_palette_search_field'),
        );
        await tester.enterText(searchField, 'Toggle Metronome Click');
        await tester.pumpAndSettle();

        await tester.sendKeyEvent(LogicalKeyboardKey.enter);
        await tester.pumpAndSettle();

        expect(controller.metronomeEnabled, isTrue);
      },
    );
  });
}
