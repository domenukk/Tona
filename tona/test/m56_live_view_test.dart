import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:tona/main.dart';
import 'package:tona/src/core/bridge/web_audio/web_audio_driver.dart';
import 'package:tona/src/core/protocol/studio_protocol.g.dart';
import 'package:tona/src/core/view_models/live_view_model.dart';
import 'package:tona/src/features/live_arranger/live_command_parser.dart';
import 'package:tona/src/features/live_arranger/live_progress_ring.dart';
import 'package:tona/src/features/live_arranger/live_syntax_parser.dart';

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

class _RecordingLiveViewModel extends LiveViewModel {
  _RecordingLiveViewModel({
    required super.store,
    required super.dispatchIntent,
    required super.dispatchStudioEvent,
    required super.dispatchCommand,
  });

  int jumpToSectionCallCount = 0;

  @override
  void jumpToSection(String sectionName, {double quantizedBeats = 0.0}) {
    jumpToSectionCallCount++;
    super.jumpToSection(sectionName, quantizedBeats: quantizedBeats);
  }
}

class _RecordingStudioController extends TonaStudioController {
  _RecordingStudioController({
    required super.bridge,
    required super.webAudioDriver,
    super.initialIsPlaying,
    super.initialScript,
  });

  final List<StudioIntent> recordedIntents = <StudioIntent>[];
  late _RecordingLiveViewModel _recordingLive;

  @override
  LiveViewModel get live => _recordingLive;

  @override
  set live(LiveViewModel value) {
    _recordingLive = _RecordingLiveViewModel(
      store: value.store,
      dispatchIntent: value.dispatchIntent,
      dispatchStudioEvent: value.dispatchStudioEvent,
      dispatchCommand: value.dispatchCommand,
    );
  }

  int get jumpToSectionCallCount => _recordingLive.jumpToSectionCallCount;
  set jumpToSectionCallCount(int value) =>
      _recordingLive.jumpToSectionCallCount = value;

  @override
  bool postIntent(StudioIntent intent, {ClientSeq? clientSeq}) {
    recordedIntents.add(intent);
    return super.postIntent(intent, clientSeq: clientSeq);
  }
}

void _configureViewport(WidgetTester tester, Size size) {
  tester.view.physicalSize = size;
  tester.view.devicePixelRatio = 1.0;
  addTearDown(() {
    tester.view.resetPhysicalSize();
    tester.view.resetDevicePixelRatio();
  });
}

const String _kTestLiveScript = '''
bpm: 128
root: C3
scale: #minor

chorus = Chorus { rate: 0.8.hz, depth: 0.35, mix: 0.30 }
sub = PolySynth { waveform: #sine, cutoff: 140.hz, resonance: 0.15 }
lead = PolySynth { waveform: #saw, cutoff: 1450.hz, resonance: 0.45, detune: 0.18 }
lead > chorus
kick = DrumMachine { type: #kick, punch: 0.85 }
snare = DrumMachine { type: #snare, snap: 0.40 }
hat = DrumMachine { type: #hat_closed }

#intro 4.bars {
    kick [x . . . x . . . x . . . x . . .]
    sub [C2 . C2 . Eb2 . G2 .]
}

#verse 16.bars {
    kick [x . . . x . . . x . . . x . . .]
    sub [C2 . C2 . Eb2 . G2 .]
    lead [C4 Eb4 G4 Bb4 G4 Eb4 C4 G3]
}

#build 8.bars {
    kick [x . . . x . . . x . . . x . . .]
    hat [x o x o x o x . x o x o x o x .]
    lead [C4 Eb4 G4 Bb4 G4 Eb4 C4 G3]
}

#drop 16.bars {
    kick [X . . . X . . . X . . . X . x .]
    snare [. . . . X . . . . . . . X . x .]
    sub [C2 C2 Eb2 C2 F2 F2 G2 Bb1]
    lead [C5 Bb4 G4 Eb4 F4 G4 Eb4 C4]
}

#break 8.bars {
    sub [C2 . . . . . . . C2 . . . . . . .]
}

#outro 8.bars {
    lead [C4 Eb4 G4 Bb4 G4 Eb4 C4 G3]
}

live {
    launch: 1.bar
    #intro   then #verse
    #build   x2 then #drop
    #drop    x4 then #break
    #outro   then stop
}
''';

void main() {
  setUpAll(() async {
    TestWidgetsFlutterBinding.ensureInitialized();
    await loadRealTestFonts();
  });

  group('Milestone M5.6: Dedicated Live View Tests', () {
    testWidgets(
      'Gate R1: Live view renders full scene/track clip launcher grid at 1280x800',
      (WidgetTester tester) async {
        _configureViewport(tester, const Size(1280, 800));

        final controller = _RecordingStudioController(
          bridge: TonaRustBridge.open(),
          webAudioDriver: _SilentWebAudioDriver(),
          initialIsPlaying: false,
          initialScript: _kTestLiveScript,
        );
        addTearDown(controller.dispose);
        await controller.initialize(
          startTelemetryLoop: false,
          restoreFromDisk: false,
        );
        controller.loadScript(_kTestLiveScript, quantized: false);

        controller.setViewMode(StudioViewMode.live);

        await tester.pumpWidget(
          MaterialApp(
            home: Scaffold(
              body: CenterPrimaryWorkspace(controller: controller),
            ),
          ),
        );
        await tester.pumpAndSettle();

        // 1. Root workspace and grid view
        expect(controller.viewMode, equals(StudioViewMode.live));
        expect(
          find.byKey(const Key('center_primary_live_view')),
          findsOneWidget,
        );
        expect(
          find.byKey(const Key('session_clip_matrix_view')),
          findsOneWidget,
        );
        expect(
          find.byKey(const Key('live_scene_clip_launcher_grid')),
          findsOneWidget,
        );

        // 2. Track columns header
        expect(find.text('Scene / Section'), findsOneWidget);
        expect(find.text('Scene Launch & Follow Action'), findsOneWidget);

        // 3. Clip slot progress rings rendered
        expect(find.byType(ClipSlotProgressRing), findsWidgets);

        // 4. Macro & XY performance strip + Bottom Live Command Bar visible by default, collapsible via Console toggle
        expect(find.byKey(const Key('live_macro_xy_strip')), findsOneWidget);
        expect(find.byKey(const Key('live_macro_knob_1')), findsOneWidget);
        expect(find.byKey(const Key('live_macro_knob_5')), findsOneWidget);
        expect(find.byKey(const Key('live_macro_knob_8')), findsOneWidget);
        expect(find.byKey(const Key('live_command_bar')), findsOneWidget);
        expect(find.byKey(const Key('live_xy_morph_pad')), findsOneWidget);

        // 5. Toggle Live Console OFF -> hides extended macros 6..8 and Bottom Live Command Bar, then toggle back ON
        final toggleConsoleBtn = find.byKey(
          const Key('live_toggle_console_btn'),
        );
        expect(toggleConsoleBtn, findsOneWidget);
        await tester.tap(toggleConsoleBtn);
        await tester.pumpAndSettle();

        expect(find.byKey(const Key('live_macro_knob_8')), findsNothing);
        expect(find.byKey(const Key('live_command_bar')), findsNothing);

        await tester.tap(toggleConsoleBtn);
        await tester.pumpAndSettle();

        expect(find.byKey(const Key('live_macro_knob_8')), findsOneWidget);
        expect(find.byKey(const Key('live_command_bar')), findsOneWidget);
        expect(find.byKey(const Key('live_command_input')), findsOneWidget);
        expect(
          find.byKey(const Key('live_command_execute_btn')),
          findsOneWidget,
        );
        expect(
          find.byKey(const Key('live_command_now_toggle')),
          findsOneWidget,
        );

        expect(tester.takeException(), isNull);
      },
    );

    testWidgets(
      'Gate R2: Scene launch dispatches StudioIntentLaunchScene with quantized trigger',
      (WidgetTester tester) async {
        _configureViewport(tester, const Size(1280, 800));

        final controller = _RecordingStudioController(
          bridge: TonaRustBridge.open(),
          webAudioDriver: _SilentWebAudioDriver(),
          initialIsPlaying: false,
          initialScript: _kTestLiveScript,
        );
        addTearDown(controller.dispose);
        await controller.initialize(
          startTelemetryLoop: false,
          restoreFromDisk: false,
        );
        controller.loadScript(_kTestLiveScript, quantized: false);

        controller.setViewMode(StudioViewMode.live);

        await tester.pumpWidget(
          MaterialApp(
            home: Scaffold(
              body: CenterPrimaryWorkspace(controller: controller),
            ),
          ),
        );
        await tester.pumpAndSettle();

        // Launch Scene 0 (#intro)
        final launchBtn0 = find.byKey(const Key('live_scene_launch_btn_0'));
        expect(launchBtn0, findsOneWidget);
        await tester.tap(launchBtn0);
        await tester.pumpAndSettle();

        // Assert StudioIntentLaunchScene dispatched
        final sceneIntents =
            controller.recordedIntents
                .whereType<StudioIntentLaunchScene>()
                .toList();
        expect(sceneIntents, isNotEmpty);
        expect(sceneIntents.first.sceneIndex, equals(0));

        // Click a clip slot cell
        final firstTrack = controller.arrangementTrackStrips.first;
        final clipSlotFinder = find.byKey(
          Key('matrix_clip_launch_1_${firstTrack.trackId}'),
        );
        if (clipSlotFinder.evaluate().isNotEmpty) {
          await tester.tap(clipSlotFinder);
          await tester.pumpAndSettle();

          final clipIntents =
              controller.recordedIntents
                  .whereType<StudioIntentLaunchClipSlot>()
                  .toList();
          expect(clipIntents, isNotEmpty);
          expect(clipIntents.first.slotIndex, equals(1));
        }

        expect(tester.takeException(), isNull);
      },
    );

    testWidgets(
      'Gate R3: Follow actions display correctly from live { } parsed state',
      (WidgetTester tester) async {
        _configureViewport(tester, const Size(1280, 800));

        final controller = _RecordingStudioController(
          bridge: TonaRustBridge.open(),
          webAudioDriver: _SilentWebAudioDriver(),
          initialIsPlaying: false,
          initialScript: _kTestLiveScript,
        );
        addTearDown(controller.dispose);
        await controller.initialize(
          startTelemetryLoop: false,
          restoreFromDisk: false,
        );
        controller.loadScript(_kTestLiveScript, quantized: false);

        controller.setViewMode(StudioViewMode.live);

        await tester.pumpWidget(
          MaterialApp(
            home: Scaffold(
              body: CenterPrimaryWorkspace(controller: controller),
            ),
          ),
        );
        await tester.pumpAndSettle();

        // 1. Follow action badges from parsed `live { }` block:
        // #intro then #verse -> badge `then #verse`
        expect(find.text('then #verse'), findsOneWidget);

        // #build x2 then #drop -> badge `x2 then #drop`
        expect(find.text('x2 then #drop'), findsOneWidget);

        // #drop x4 then #break -> badge `x4 then #break`
        expect(find.text('x4 then #break'), findsOneWidget);

        // #outro then stop -> badge `then stop`
        expect(find.text('then stop'), findsOneWidget);

        expect(tester.takeException(), isNull);
      },
    );

    testWidgets(
      'Gate R4: Live command bar executes commands (play #drop, go 17, loop 25..33, back)',
      (WidgetTester tester) async {
        _configureViewport(tester, const Size(1280, 800));

        final controller = _RecordingStudioController(
          bridge: TonaRustBridge.open(),
          webAudioDriver: _SilentWebAudioDriver(),
          initialIsPlaying: false,
          initialScript: _kTestLiveScript,
        );
        addTearDown(controller.dispose);
        await controller.initialize(
          startTelemetryLoop: false,
          restoreFromDisk: false,
        );
        controller.loadScript(_kTestLiveScript, quantized: false);

        controller.setViewMode(StudioViewMode.live);

        await tester.pumpWidget(
          MaterialApp(
            home: Scaffold(
              body: CenterPrimaryWorkspace(controller: controller),
            ),
          ),
        );
        await tester.pumpAndSettle();

        // Live Command Bar is visible by default (Console toggle remains available)
        expect(
          find.byKey(const Key('live_toggle_console_btn')),
          findsOneWidget,
        );

        // 1. Execute `play #drop`
        final inputFinder = find.byKey(const Key('live_command_input'));
        final runBtnFinder = find.byKey(const Key('live_command_execute_btn'));
        expect(inputFinder, findsOneWidget);
        expect(runBtnFinder, findsOneWidget);

        await tester.enterText(inputFinder, 'play #drop');
        await tester.tap(runBtnFinder);
        await tester.pumpAndSettle();

        final playDropIntents =
            controller.recordedIntents
                .whereType<StudioIntentExecuteLiveCommand>()
                .where((i) => i.command == 'play #drop')
                .toList();
        expect(playDropIntents, isNotEmpty);
        expect(find.textContaining('Executed: play #drop'), findsOneWidget);

        // 2. Execute `go 17` -> dispatches StudioIntentExecuteLiveCommand directly to Rust
        await tester.enterText(inputFinder, 'go 17');
        await tester.tap(runBtnFinder);
        await tester.pumpAndSettle();

        final go17Intents =
            controller.recordedIntents
                .whereType<StudioIntentExecuteLiveCommand>()
                .where((i) => i.command == 'go 17')
                .toList();
        expect(go17Intents, isNotEmpty);
        expect(find.textContaining('Executed: go 17'), findsOneWidget);

        // 3. Execute `go 33` -> dispatches StudioIntentExecuteLiveCommand directly to Rust
        await tester.enterText(inputFinder, 'go 33');
        await tester.tap(runBtnFinder);
        await tester.pumpAndSettle();

        final go33Intents =
            controller.recordedIntents
                .whereType<StudioIntentExecuteLiveCommand>()
                .where((i) => i.command == 'go 33')
                .toList();
        expect(go33Intents, isNotEmpty);
        expect(find.textContaining('Executed: go 33'), findsOneWidget);

        // 4. Execute `loop 25..33`
        await tester.enterText(inputFinder, 'loop 25..33');
        await tester.tap(runBtnFinder);
        await tester.pumpAndSettle();

        final loopIntents =
            controller.recordedIntents
                .whereType<StudioIntentExecuteLiveCommand>()
                .where((i) => i.command == 'loop 25..33')
                .toList();
        expect(loopIntents, isNotEmpty);
        expect(find.textContaining('Executed: loop 25..33'), findsOneWidget);

        // 5. Execute `back` -> Return to arrangement
        await tester.enterText(inputFinder, 'back');
        await tester.tap(runBtnFinder);
        await tester.pumpAndSettle();

        final backIntents =
            controller.recordedIntents
                .whereType<StudioIntentExecuteLiveCommand>()
                .where((i) => i.command == 'back')
                .toList();
        expect(backIntents, isNotEmpty);
        expect(find.textContaining('Executed: back'), findsOneWidget);

        // 6. Test with `now` modifier toggle
        final nowToggle = find.byKey(const Key('live_command_now_toggle'));
        expect(nowToggle, findsOneWidget);
        await tester.tap(nowToggle);
        await tester.pumpAndSettle();

        await tester.enterText(inputFinder, 'play #intro');
        await tester.tap(runBtnFinder);
        await tester.pumpAndSettle();

        final nowIntents =
            controller.recordedIntents
                .whereType<StudioIntentExecuteLiveCommand>()
                .where((i) => i.command == 'play #intro now')
                .toList();
        expect(nowIntents, isNotEmpty);
        expect(
          find.textContaining('Executed: play #intro now'),
          findsOneWidget,
        );

        // 7. Test unknown command sets failure feedback instead of hardcoded success
        await tester.enterText(inputFinder, 'unknown_invalid_command');
        await tester.tap(runBtnFinder);
        await tester.pumpAndSettle();
        expect(find.textContaining('Unknown command'), findsOneWidget);

        expect(tester.takeException(), isNull);
      },
    );

    testWidgets(
      'Gate R5 (M11.1): SessionClipMatrixView single slot tap launches clip slot without jumping entire scene',
      (WidgetTester tester) async {
        _configureViewport(tester, const Size(1440, 900));

        final controller = _RecordingStudioController(
          bridge: TonaRustBridge.open(),
          webAudioDriver: _SilentWebAudioDriver(),
          initialIsPlaying: false,
          initialScript: _kTestLiveScript,
        );
        addTearDown(controller.dispose);
        await controller.initialize(
          startTelemetryLoop: false,
          restoreFromDisk: false,
        );
        controller.loadScript(_kTestLiveScript, quantized: false);

        await tester.pumpWidget(
          MaterialApp(
            home: Scaffold(body: SessionClipMatrixView(controller: controller)),
          ),
        );
        await tester.pumpAndSettle();

        final firstTrackId = controller.arrangementTrackStrips.first.trackId;
        controller.recordedIntents.clear();
        controller.jumpToSectionCallCount = 0;

        await tester.tap(find.byKey(Key('session_clip_slot_1_$firstTrackId')));
        await tester.pumpAndSettle();

        expect(
          controller.recordedIntents.whereType<StudioIntentLaunchClipSlot>(),
          isNotEmpty,
        );
        expect(controller.jumpToSectionCallCount, equals(0));
      },
    );

    testWidgets(
      'Gate R6 (M12.1): LiveSceneClipLauncherGrid quantize pills update live { launch: ... } and StudioIntentSetSceneFollowAction / StudioIntentDeleteAutomationPoint lower cleanly',
      (WidgetTester tester) async {
        _configureViewport(tester, const Size(1440, 900));

        final controller = TonaStudioController(
          bridge: TonaRustBridge.open(),
          webAudioDriver: _SilentWebAudioDriver(),
          initialIsPlaying: false,
          initialScript: _kTestLiveScript,
        );
        addTearDown(controller.dispose);
        await controller.initialize(
          startTelemetryLoop: false,
          restoreFromDisk: false,
        );
        controller.loadScript(_kTestLiveScript, quantized: false);
        controller.setViewMode(StudioViewMode.live);

        await tester.pumpWidget(
          MaterialApp(
            home: Scaffold(
              body: CenterPrimaryWorkspace(controller: controller),
            ),
          ),
        );
        await tester.pumpAndSettle();

        // 1. Tap '2 Bars' quantize pill in LiveSceneClipLauncherGrid
        final bar2Pill = find.byKey(const Key('session_quantize_bar2'));
        expect(bar2Pill, findsOneWidget);
        await tester.tap(bar2Pill);
        await tester.pumpAndSettle();
        expect(controller.live.quantizeDivision, equals('2 Bars'));
        expect(
          controller.sourceCode,
          anyOf(contains('launch: 2bars'), contains('launch: 2.bars')),
        );

        // 2. Lower StudioIntentSetSceneFollowAction and verify live { } block updates
        controller.applyStudioIntentLocally(
          const StudioIntentSetSceneFollowAction(
            sceneIndex: 0,
            action: 'then #drop',
            durationBeats: Beat(16.0),
          ),
        );
        await tester.pump();
        expect(controller.live.sceneFollowActions[0], equals('then #drop'));
        expect(controller.sourceCode, contains('then #drop'));

        // 3. Lower StudioIntentUpsertAutomationPoint then StudioIntentDeleteAutomationPoint
        controller.applyStudioIntentLocally(
          const StudioIntentUpsertAutomationPoint(
            trackId: TrackId(1),
            laneId: 0,
            position: Beat(4.0),
            value: 0.75,
          ),
        );
        await tester.pump();
        controller.applyStudioIntentLocally(
          const StudioIntentDeleteAutomationPoint(
            trackId: TrackId(1),
            laneId: 0,
            pointIndex: 0,
          ),
        );
        await tester.pump();
        expect(tester.takeException(), isNull);
      },
    );

    test(
      'Unit tests: LiveSyntaxParser parses live { } blocks and follow actions',
      () {
        final parsed = LiveSyntaxParser.parse(_kTestLiveScript);

        expect(parsed.isLegacyPerform, isFalse);
        expect(parsed.launchQuantization, equals('1.bar'));
        expect(parsed.quantizedBeats, equals(4.0));
        expect(parsed.followActions.length, equals(4));

        // Row 1: #intro then #verse
        final introAction = parsed.getActionForSection('intro');
        expect(introAction, isNotNull);
        expect(introAction!.section, equals('intro'));
        expect(introAction.repeats, equals(1));
        expect(introAction.target, equals('#verse'));
        expect(introAction.badgeText, equals('then #verse'));

        // Row 2: #build x2 then #drop
        final buildAction = parsed.getActionForSection('build');
        expect(buildAction, isNotNull);
        expect(buildAction!.repeats, equals(2));
        expect(buildAction.target, equals('#drop'));
        expect(buildAction.badgeText, equals('x2 then #drop'));

        // Row 3: #drop x4 then #break
        final dropAction = parsed.getActionForSection('drop');
        expect(dropAction, isNotNull);
        expect(dropAction!.repeats, equals(4));
        expect(dropAction.target, equals('#break'));
        expect(dropAction.badgeText, equals('x4 then #break'));

        // Row 4: #outro then stop
        final outroAction = parsed.getActionForSection('outro');
        expect(outroAction, isNotNull);
        expect(outroAction!.repeats, equals(1));
        expect(outroAction.target, equals('stop'));
        expect(outroAction.badgeText, equals('then stop'));

        // Legacy perform { } syntax parsing
        const legacyScript = '''
perform {
    launch: 4.bars
    #verse then next
    #solo  then back
}
''';
        final legacyParsed = LiveSyntaxParser.parse(legacyScript);
        expect(legacyParsed.isLegacyPerform, isTrue);
        expect(legacyParsed.launchQuantization, equals('4.bars'));
        expect(legacyParsed.quantizedBeats, equals(16.0));
        expect(
          legacyParsed.getActionForSection('verse')?.badgeText,
          equals('then next'),
        );
        expect(
          legacyParsed.getActionForSection('solo')?.badgeText,
          equals('then back'),
        );
      },
    );

    test(
      'Unit tests: LiveSyntaxParser.fromProtocol projects follow actions from protocol LiveSlice',
      () {
        const slice = LiveSlice(
          sliceVersion: SliceVersion(1),
          scenes: <SceneEntry>[
            SceneEntry(
              index: 0,
              action: 'then #verse',
              durationBeats: Beat(16.0),
            ),
            SceneEntry(
              index: 1,
              action: 'x2 then #drop',
              durationBeats: Beat(32.0),
            ),
            SceneEntry(
              index: 2,
              action: 'then stop',
              durationBeats: Beat(16.0),
            ),
          ],
          tracksSlots: <TrackSlotsEntry>[],
        );
        final parsed = LiveSyntaxParser.fromProtocol(
          liveSlice: slice,
          sectionNames: <String>['intro', 'build', 'outro'],
        );
        expect(
          parsed.getActionForSection('intro')?.badgeText,
          equals('then #verse'),
        );
        expect(
          parsed.getActionForSection('build')?.badgeText,
          equals('x2 then #drop'),
        );
        expect(
          parsed.getActionForSection('outro')?.badgeText,
          equals('then stop'),
        );
      },
    );

    test(
      'Unit tests: LiveCommand tokenization and StudioIntentExecuteLiveCommand serde',
      () {
        final tokensQuoted = tokenizeLiveCommand('go "Last chorus" now');
        expect(tokensQuoted, equals(<String>['go', '"Last chorus"', 'now']));

        final tokensPlay = tokenizeLiveCommand(
          'play bass #acid now morph: 4.bars',
        );
        expect(
          tokensPlay,
          equals(<String>['play', 'bass', '#acid', 'now', 'morph:', '4.bars']),
        );

        final tokensLoop = tokenizeLiveCommand('loop 25..33');
        expect(tokensLoop, equals(<String>['loop', '25..33']));

        const intent = StudioIntentExecuteLiveCommand(
          command: 'play #drop now',
        );
        final json = intent.toJson();
        expect(
          json,
          equals(<String, Object?>{
            'execute_live_command': <String, Object?>{
              'command': 'play #drop now',
            },
          }),
        );
        final roundtrip = StudioIntent.fromJson(json);
        expect(roundtrip, equals(intent));
        expect(roundtrip, isA<StudioIntentExecuteLiveCommand>());
        expect(
          (roundtrip as StudioIntentExecuteLiveCommand).command,
          equals('play #drop now'),
        );
      },
    );
  });
}
