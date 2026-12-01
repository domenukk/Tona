import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:tona/main.dart';
import 'package:tona/src/core/bridge/web_audio/web_audio_driver.dart';
import 'package:tona/src/core/protocol/studio_protocol.g.dart';
import 'package:tona/src/features/browser/browser_models.dart';
import 'package:tona/src/features/browser/left_collapsible_browser.dart';

import 'test_font_loader.dart';

class _MockWebAudioDriver extends WebAudioDriver {
  final List<String> playedNotes = <String>[];
  final List<String> playedDrums = <String>[];

  @override
  void init() {}

  @override
  void playSynthNote(
    String noteName, {
    double durationSec = 0.35,
    String waveform = 'sawtooth',
    double velocity = 0.85,
  }) {
    playedNotes.add(noteName);
  }

  @override
  void playDrum(String drumType, {double velocity = 0.85}) {
    playedDrums.add(drumType);
  }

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

  group('M2.2 Left Collapsible Browser Tests', () {
    testWidgets(
      '1. Mounts collapsible Left Browser with width 260px, toggle button and Cmd/Ctrl+B shortcut',
      (WidgetTester tester) async {
        _configureViewport(tester, const Size(1280, 800));

        final mockAudio = _MockWebAudioDriver();
        final controller = TonaStudioController(
          bridge: TonaRustBridge.open(),
          webAudioDriver: mockAudio,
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
              body: Row(
                children: <Widget>[
                  LeftCollapsibleBrowser(controller: controller, width: 260.0),
                  const Expanded(child: SizedBox()),
                ],
              ),
            ),
          ),
        );
        await tester.pumpAndSettle();

        // Check browser mounts and root container is visible
        final browserFinder = find.byKey(LeftCollapsibleBrowserKeys.root);
        expect(browserFinder, findsOneWidget);

        // Verify initial width is 260 px
        final initialSize = tester.getSize(browserFinder);
        expect(initialSize.width, equals(260.0));

        // Verify header text "BROWSER"
        expect(
          find.byKey(LeftCollapsibleBrowserKeys.headerTitle),
          findsOneWidget,
        );

        // Verify toggle collapse button collapses width to 0 px
        final toggleBtn = find.byKey(
          LeftCollapsibleBrowserKeys.toggleCollapseButton,
        );
        expect(toggleBtn, findsOneWidget);
        await tester.tap(toggleBtn);
        await tester.pumpAndSettle();

        final collapsedSize = tester.getSize(browserFinder);
        expect(collapsedSize.width, equals(0.0));

        // Shortcut Cmd+B re-opens the browser
        await tester.sendKeyDownEvent(LogicalKeyboardKey.metaLeft);
        await tester.sendKeyEvent(LogicalKeyboardKey.keyB);
        await tester.sendKeyUpEvent(LogicalKeyboardKey.metaLeft);
        await tester.pumpAndSettle();

        final reopenedSize = tester.getSize(browserFinder);
        expect(reopenedSize.width, equals(260.0));

        // Shortcut Ctrl+B closes the browser
        await tester.sendKeyDownEvent(LogicalKeyboardKey.controlLeft);
        await tester.sendKeyEvent(LogicalKeyboardKey.keyB);
        await tester.sendKeyUpEvent(LogicalKeyboardKey.controlLeft);
        await tester.pumpAndSettle();

        final shortcutClosedSize = tester.getSize(browserFinder);
        expect(shortcutClosedSize.width, equals(0.0));

        // Shortcut Cmd+B re-opens the browser
        await tester.sendKeyDownEvent(LogicalKeyboardKey.metaLeft);
        await tester.sendKeyEvent(LogicalKeyboardKey.keyB);
        await tester.sendKeyUpEvent(LogicalKeyboardKey.metaLeft);
        await tester.pumpAndSettle();

        final shortcutReopenedSize = tester.getSize(browserFinder);
        expect(shortcutReopenedSize.width, equals(260.0));
      },
    );

    testWidgets(
      '2. Renders 4 tabs (Instruments, Effects, Samples, Presets / Templates) with category pills',
      (WidgetTester tester) async {
        _configureViewport(tester, const Size(1280, 800));

        final mockAudio = _MockWebAudioDriver();
        final controller = TonaStudioController(
          bridge: TonaRustBridge.open(),
          webAudioDriver: mockAudio,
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
              body: LeftCollapsibleBrowser(controller: controller),
            ),
          ),
        );
        await tester.pumpAndSettle();

        // 4 tabs exist
        final instTab = find.byKey(LeftCollapsibleBrowserKeys.tabInstruments);
        final fxTab = find.byKey(LeftCollapsibleBrowserKeys.tabEffects);
        final samplesTab = find.byKey(LeftCollapsibleBrowserKeys.tabSamples);
        final presetsTab = find.byKey(LeftCollapsibleBrowserKeys.tabPresets);

        expect(instTab, findsOneWidget);
        expect(fxTab, findsOneWidget);
        expect(samplesTab, findsOneWidget);
        expect(presetsTab, findsOneWidget);

        // Tab 1: Instruments - check default category pills (Synths, Drums, Keys, Bass)
        expect(
          find.byKey(const Key('browser_category_pill_Synths')),
          findsOneWidget,
        );
        expect(
          find.byKey(const Key('browser_category_pill_Drums')),
          findsOneWidget,
        );
        expect(
          find.byKey(const Key('browser_category_pill_Keys')),
          findsOneWidget,
        );
        expect(
          find.byKey(const Key('browser_category_pill_Bass')),
          findsOneWidget,
        );

        // Tap Keys pill - shows Tine Piano
        await tester.tap(find.byKey(const Key('browser_category_pill_Keys')));
        await tester.pumpAndSettle();
        expect(
          find.byKey(const Key('browser_item_row_tine_piano')),
          findsOneWidget,
        );

        // Switch to Tab 2: Effects
        await tester.tap(fxTab);
        await tester.pumpAndSettle();

        // Category pills for Effects: EQ, Dynamics, Space, Color
        expect(
          find.byKey(const Key('browser_category_pill_EQ')),
          findsOneWidget,
        );
        expect(
          find.byKey(const Key('browser_category_pill_Dynamics')),
          findsOneWidget,
        );
        expect(
          find.byKey(const Key('browser_category_pill_Space')),
          findsOneWidget,
        );
        expect(
          find.byKey(const Key('browser_category_pill_Color')),
          findsOneWidget,
        );

        // Tap Space category pill
        await tester.tap(find.byKey(const Key('browser_category_pill_Space')));
        await tester.pumpAndSettle();
        expect(
          find.byKey(const Key('browser_item_row_space_reverb')),
          findsOneWidget,
        );

        // Switch to Tab 3: Samples
        await tester.tap(samplesTab);
        await tester.pumpAndSettle();
        expect(
          find.byKey(const Key('browser_item_row_amen_break')),
          findsOneWidget,
        );

        // Switch to Tab 4: Presets / Templates
        await tester.tap(presetsTab);
        await tester.pumpAndSettle();
        expect(
          find.byKey(const Key('browser_item_row_dnb_starter')),
          findsOneWidget,
        );
      },
    );

    testWidgets(
      '3. Search field wrapped in StudioTextInputRegion filters items without triggering hotkeys',
      (WidgetTester tester) async {
        _configureViewport(tester, const Size(1280, 800));

        final mockAudio = _MockWebAudioDriver();
        final controller = TonaStudioController(
          bridge: TonaRustBridge.open(),
          webAudioDriver: mockAudio,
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
              body: LeftCollapsibleBrowser(controller: controller),
            ),
          ),
        );
        await tester.pumpAndSettle();

        final searchFinder = find.byKey(LeftCollapsibleBrowserKeys.searchField);
        expect(searchFinder, findsOneWidget);

        // Verify Search field is wrapped in StudioTextInputRegion
        final searchElement = tester.element(searchFinder);
        expect(
          StudioTextInputRegion.isWithin(searchElement),
          isTrue,
          reason:
              'Search field MUST be inside StudioTextInputRegion so M0.1 hotkeys yield',
        );

        // Type "Tine Piano" into search field
        await tester.enterText(searchFinder, 'Tine Piano');
        await tester.pumpAndSettle();

        // Tine Piano item row should be visible
        expect(
          find.byKey(const Key('browser_item_row_tine_piano')),
          findsOneWidget,
        );
        // Non-matching instruments should be filtered out
        expect(
          find.byKey(const Key('browser_item_row_drum_sub_core')),
          findsNothing,
        );
      },
    );

    testWidgets(
      '4. Audition-on-click plays preview note/sound through preview bus',
      (WidgetTester tester) async {
        _configureViewport(tester, const Size(1280, 800));

        final mockAudio = _MockWebAudioDriver();
        final controller = TonaStudioController(
          bridge: TonaRustBridge.open(),
          webAudioDriver: mockAudio,
          initialIsPlaying: false,
        );
        addTearDown(controller.dispose);
        await controller.initialize(
          startTelemetryLoop: false,
          restoreFromDisk: false,
        );

        BrowserItem? lastAuditioned;
        await tester.pumpWidget(
          MaterialApp(
            home: Scaffold(
              body: LeftCollapsibleBrowser(
                controller: controller,
                onAudition: (item) => lastAuditioned = item,
              ),
            ),
          ),
        );
        await tester.pumpAndSettle();

        // Search for Tine Piano
        await tester.enterText(
          find.byKey(LeftCollapsibleBrowserKeys.searchField),
          'Tine Piano',
        );
        await tester.pumpAndSettle();

        // Audition Tine Piano by clicking audition speaker button
        final auditionBtn = find.byKey(
          const Key('browser_audition_button_tine_piano'),
        );
        expect(auditionBtn, findsOneWidget);
        await tester.tap(auditionBtn);
        await tester.pump();

        // Verify callback or audio preview driver was triggered
        expect(lastAuditioned?.name, equals('Tine Piano'));
        expect(
          mockAudio.playedNotes.contains('E3') ||
              mockAudio.playedNotes.contains('C4') ||
              controller.transport.capturedMidiEvents.isNotEmpty,
          isTrue,
          reason: 'Audition must play a preview note',
        );

        // Allow audition reset timer to complete
        await tester.pump(const Duration(milliseconds: 400));
      },
    );

    testWidgets(
      '5. Searching Tine Piano and clicking + adds Tine Piano track to project and dispatches StudioIntentAddTrack',
      (WidgetTester tester) async {
        _configureViewport(tester, const Size(1280, 800));

        final mockAudio = _MockWebAudioDriver();
        final controller = TonaStudioController(
          bridge: TonaRustBridge.open(),
          webAudioDriver: mockAudio,
          initialIsPlaying: false,
        );
        addTearDown(controller.dispose);
        await controller.initialize(
          startTelemetryLoop: false,
          restoreFromDisk: false,
        );

        StudioIntent? dispatchedIntent;
        await tester.pumpWidget(
          MaterialApp(
            home: Scaffold(
              body: LeftCollapsibleBrowser(
                controller: controller,
                onIntentDispatched: (intent) => dispatchedIntent = intent,
              ),
            ),
          ),
        );
        await tester.pumpAndSettle();

        // Search "Tine Piano"
        await tester.enterText(
          find.byKey(LeftCollapsibleBrowserKeys.searchField),
          'Tine Piano',
        );
        await tester.pumpAndSettle();

        // Tap "+" button on Tine Piano item
        final addBtn = find.byKey(const Key('browser_add_button_tine_piano'));
        expect(addBtn, findsOneWidget);
        await tester.tap(addBtn);
        await tester.pumpAndSettle();

        // Verify StudioIntentAddTrack was posted
        expect(dispatchedIntent, isA<StudioIntentAddTrack>());
        final addTrackIntent = dispatchedIntent! as StudioIntentAddTrack;
        expect(addTrackIntent.name, equals('Tine Piano'));

        // Verify track is in controller's store / project tracks
        final tracks =
            controller.store.tracksMixerSlice?.tracks ?? <TrackMixerEntry>[];
        expect(tracks.any((t) => t.name == 'Tine Piano'), isTrue);
      },
    );

    testWidgets('6. Adding effect dispatches StudioIntentInsertDevice', (
      WidgetTester tester,
    ) async {
      _configureViewport(tester, const Size(1280, 800));

      final mockAudio = _MockWebAudioDriver();
      final controller = TonaStudioController(
        bridge: TonaRustBridge.open(),
        webAudioDriver: mockAudio,
        initialIsPlaying: false,
      );
      addTearDown(controller.dispose);
      await controller.initialize(
        startTelemetryLoop: false,
        restoreFromDisk: false,
      );

      StudioIntent? dispatchedIntent;
      await tester.pumpWidget(
        MaterialApp(
          home: Scaffold(
            body: LeftCollapsibleBrowser(
              controller: controller,
              onIntentDispatched: (intent) => dispatchedIntent = intent,
            ),
          ),
        ),
      );
      await tester.pumpAndSettle();

      // Switch to Effects tab
      await tester.tap(find.byKey(LeftCollapsibleBrowserKeys.tabEffects));
      await tester.pumpAndSettle();

      // Click "+" on Space Reverb
      final addBtn = find.byKey(const Key('browser_add_button_space_reverb'));
      expect(addBtn, findsOneWidget);
      await tester.tap(addBtn);
      await tester.pumpAndSettle();

      // Verify StudioIntentInsertDevice was posted
      expect(dispatchedIntent, isA<StudioIntentInsertDevice>());
      final insertIntent = dispatchedIntent! as StudioIntentInsertDevice;
      expect(insertIntent.deviceType, equals('SpaceReverb'));
    });

    testWidgets(
      '7. Drag-and-drop support: items provide Draggable<BrowserItem>',
      (WidgetTester tester) async {
        _configureViewport(tester, const Size(1280, 800));

        final mockAudio = _MockWebAudioDriver();
        final controller = TonaStudioController(
          bridge: TonaRustBridge.open(),
          webAudioDriver: mockAudio,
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
              body: LeftCollapsibleBrowser(controller: controller),
            ),
          ),
        );
        await tester.pumpAndSettle();

        // Search Tine Piano
        await tester.enterText(
          find.byKey(LeftCollapsibleBrowserKeys.searchField),
          'Tine Piano',
        );
        await tester.pumpAndSettle();

        // Find Draggable<BrowserItem>
        final draggableFinder = find.byType(typeOf<Draggable<BrowserItem>>());
        expect(draggableFinder, findsWidgets);

        final draggable = tester.widget<Draggable<BrowserItem>>(
          draggableFinder.first,
        );
        expect(draggable.data?.name, equals('Tine Piano'));
      },
    );
  });
}

Type typeOf<T>() => T;
