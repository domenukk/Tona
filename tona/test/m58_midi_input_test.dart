import 'dart:io' as io;

import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:tona/main.dart';
import 'package:tona/src/core/bridge/web_audio/web_audio_driver.dart';
import 'package:tona/src/core/widgets/tactile_rotary_knob.dart';
import 'package:tona/src/features/midi/midi.dart';

import 'test_font_loader.dart';

class _TestAudioDriver extends WebAudioDriver {
  final List<String> playedNotes = <String>[];
  final List<String> playedDrums = <String>[];
  double? lastCutoff;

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
  void setFilterCutoff(double hz) {
    lastCutoff = hz;
  }

  @override
  void setResonance(double q) {}
}

class _TestStudioController extends TonaStudioController {
  _TestStudioController({
    required super.bridge,
    required super.webAudioDriver,
    super.initialScript,
    super.initialIsPlaying,
  });

  final List<Map<String, dynamic>> recordedPreviewNotes =
      <Map<String, dynamic>>[];
  final List<Map<String, dynamic>> stoppedPreviewNotes =
      <Map<String, dynamic>>[];
  final List<int> recordedPads = <int>[];
  final List<Map<String, dynamic>> dispatchedStudioEvents =
      <Map<String, dynamic>>[];

  @override
  void dispatchStudioEvent(Map<String, dynamic> eventPayload) {
    dispatchedStudioEvents.add(Map<String, dynamic>.from(eventPayload));
    super.dispatchStudioEvent(eventPayload);
  }

  @override
  void playPreviewNote({
    required int pitch,
    double velocity = 0.85,
    String? noteName,
    double? freqHz,
  }) {
    recordedPreviewNotes.add(<String, dynamic>{
      'pitch': pitch,
      'velocity': velocity,
      'noteName': noteName ?? MidiNote.midiToNoteName(pitch),
      'freqHz': freqHz ?? MidiNote.midiToFrequency(pitch),
    });
    TonaStudioMidiExtension(this).playPreviewNote(
      pitch: pitch,
      velocity: velocity,
      noteName: noteName,
      freqHz: freqHz,
    );
  }

  @override
  void stopPreviewNote({required int pitch, String? noteName}) {
    stoppedPreviewNotes.add(<String, dynamic>{
      'pitch': pitch,
      'noteName': noteName ?? MidiNote.midiToNoteName(pitch),
    });
    TonaStudioMidiExtension(
      this,
    ).stopPreviewNote(pitch: pitch, noteName: noteName);
  }

  @override
  void triggerLivePad(int padIndex, {double velocity = 0.85}) {
    recordedPads.add(padIndex);
    TonaStudioMidiExtension(this).triggerLivePad(padIndex, velocity: velocity);
  }
}

io.Directory _createM58TestDir(String prefix) {
  final root = io.Directory('../target/m58_test_storage')
    ..createSync(recursive: true);
  final dir = root.createTempSync(prefix);
  addTearDown(() {
    if (dir.existsSync()) {
      dir.deleteSync(recursive: true);
    }
  });
  return dir;
}

Future<_TestStudioController> _createTestController({String? script}) async {
  final tempDir = _createM58TestDir('m58_test_');
  final audioDriver = _TestAudioDriver();
  final targetScript = script ?? AppConstants.defaultStarterScript;
  final controller = _TestStudioController(
    bridge: TonaRustBridge.open(storageDirPath: tempDir.path),
    webAudioDriver: audioDriver,
    initialScript: targetScript,
    initialIsPlaying: false,
  );
  await controller.initialize(
    startTelemetryLoop: false,
    restoreFromDisk: false,
  );
  controller.loadScript(targetScript, quantized: false);
  controller.registerStandardMidiLearnTargets();
  return controller;
}

void main() {
  setUpAll(() async {
    TestWidgetsFlutterBinding.ensureInitialized();
    await loadRealTestFonts();
  });

  tearDownAll(() {
    final root = io.Directory('../target/m58_test_storage');
    if (root.existsSync()) {
      root.deleteSync(recursive: true);
    }
  });

  setUp(() {
    KeyboardMidiInputRouter.resetInstance();
    MidiLearnManager.resetInstance();
    MidiHardwareService.resetInstance();
  });

  group('Milestone M5.8: MIDI Input & Musical Typing & MIDI Learn Tests', () {
    testWidgets(
      'Gate R1: Keyboard musical typing plays correct note frequencies and note names when armed',
      (WidgetTester tester) async {
        final controller = await _createTestController();
        addTearDown(controller.dispose);

        final router = KeyboardMidiInputRouter(
          controller: controller,
          initiallyArmed: true,
          initialBaseOctave: 4,
        );
        addTearDown(router.dispose);

        final dispatchedNotes = <Map<String, dynamic>>[];
        router.onNoteOn = (int note, double vel, String name, double freq) {
          dispatchedNotes.add(<String, dynamic>{
            'note': note,
            'velocity': vel,
            'name': name,
            'freq': freq,
          });
        };

        // Standard QWERTY musical typing mapping verification
        final testKeys = <LogicalKeyboardKey, Map<String, dynamic>>{
          LogicalKeyboardKey.keyA: <String, dynamic>{
            'note': 60,
            'name': 'C4',
            'freq': 261.63,
          },
          LogicalKeyboardKey.keyW: <String, dynamic>{
            'note': 61,
            'name': 'C#4',
            'freq': 277.18,
          },
          LogicalKeyboardKey.keyS: <String, dynamic>{
            'note': 62,
            'name': 'D4',
            'freq': 293.66,
          },
          LogicalKeyboardKey.keyE: <String, dynamic>{
            'note': 63,
            'name': 'D#4',
            'freq': 311.13,
          },
          LogicalKeyboardKey.keyD: <String, dynamic>{
            'note': 64,
            'name': 'E4',
            'freq': 329.63,
          },
          LogicalKeyboardKey.keyF: <String, dynamic>{
            'note': 65,
            'name': 'F4',
            'freq': 349.23,
          },
          LogicalKeyboardKey.keyT: <String, dynamic>{
            'note': 66,
            'name': 'F#4',
            'freq': 369.99,
          },
          LogicalKeyboardKey.keyG: <String, dynamic>{
            'note': 67,
            'name': 'G4',
            'freq': 392.00,
          },
          LogicalKeyboardKey.keyY: <String, dynamic>{
            'note': 68,
            'name': 'G#4',
            'freq': 415.30,
          },
          LogicalKeyboardKey.keyH: <String, dynamic>{
            'note': 69,
            'name': 'A4',
            'freq': 440.00,
          },
          LogicalKeyboardKey.keyU: <String, dynamic>{
            'note': 70,
            'name': 'A#4',
            'freq': 466.16,
          },
          LogicalKeyboardKey.keyJ: <String, dynamic>{
            'note': 71,
            'name': 'B4',
            'freq': 493.88,
          },
          LogicalKeyboardKey.keyK: <String, dynamic>{
            'note': 72,
            'name': 'C5',
            'freq': 523.25,
          },
        };

        for (final entry in testKeys.entries) {
          dispatchedNotes.clear();
          controller.recordedPreviewNotes.clear();

          // Press KeyDown
          final downResult = router.handleKeyEvent(
            KeyDownEvent(
              physicalKey: PhysicalKeyboardKey.keyA,
              logicalKey: entry.key,
              timeStamp: Duration.zero,
            ),
          );
          expect(downResult, KeyEventResult.handled);
          expect(dispatchedNotes, hasLength(1));

          final event = dispatchedNotes.first;
          expect(event['note'], equals(entry.value['note']));
          expect(event['name'], equals(entry.value['name']));
          expect(
            (event['freq'] as double),
            closeTo(entry.value['freq'] as double, 0.1),
          );

          // Voice allocator should have allocated the note
          expect(
            router.voiceAllocator.isNoteActive(entry.value['note'] as int),
            isTrue,
          );

          // Controller should have received playPreviewNote
          expect(controller.recordedPreviewNotes, hasLength(1));
          expect(
            controller.recordedPreviewNotes.first['pitch'],
            equals(entry.value['note']),
          );

          // Release KeyUp
          final upResult = router.handleKeyEvent(
            KeyUpEvent(
              physicalKey: PhysicalKeyboardKey.keyA,
              logicalKey: entry.key,
              timeStamp: Duration.zero,
            ),
          );
          expect(upResult, KeyEventResult.handled);
          expect(
            router.voiceAllocator.isNoteActive(entry.value['note'] as int),
            isFalse,
          );
        }
      },
    );

    testWidgets(
      'Gate R2: Z and X octave shifts transpose keyboard notes down and up by 12 semitones',
      (WidgetTester tester) async {
        final controller = await _createTestController();
        addTearDown(controller.dispose);

        final router = KeyboardMidiInputRouter(
          controller: controller,
          initiallyArmed: true,
          initialBaseOctave: 4,
        );
        addTearDown(router.dispose);

        final notes = <Map<String, dynamic>>[];
        router.onNoteOn = (int note, double vel, String name, double freq) {
          notes.add(<String, dynamic>{
            'note': note,
            'name': name,
            'freq': freq,
          });
        };

        // 1. Initial base octave 4: A key plays C4 (MIDI 60)
        router.handleKeyEvent(
          const KeyDownEvent(
            physicalKey: PhysicalKeyboardKey.keyA,
            logicalKey: LogicalKeyboardKey.keyA,
            timeStamp: Duration.zero,
          ),
        );
        expect(notes.last['note'], equals(60));
        expect(notes.last['name'], equals('C4'));
        expect((notes.last['freq'] as double), closeTo(261.63, 0.1));

        router.handleKeyEvent(
          const KeyUpEvent(
            physicalKey: PhysicalKeyboardKey.keyA,
            logicalKey: LogicalKeyboardKey.keyA,
            timeStamp: Duration.zero,
          ),
        );

        // 2. Press Z to shift down 1 octave (-12 semitones)
        final zResult = router.handleKeyEvent(
          const KeyDownEvent(
            physicalKey: PhysicalKeyboardKey.keyZ,
            logicalKey: LogicalKeyboardKey.keyZ,
            timeStamp: Duration.zero,
          ),
        );
        expect(zResult, KeyEventResult.handled);
        expect(router.octaveShift, equals(-1));
        expect(router.currentOctave, equals(3));

        // Now A key plays C3 (MIDI 48, ~130.81 Hz)
        router.handleKeyEvent(
          const KeyDownEvent(
            physicalKey: PhysicalKeyboardKey.keyA,
            logicalKey: LogicalKeyboardKey.keyA,
            timeStamp: Duration.zero,
          ),
        );
        expect(notes.last['note'], equals(48));
        expect(notes.last['name'], equals('C3'));
        expect((notes.last['freq'] as double), closeTo(130.81, 0.1));

        // And K key plays C4 (MIDI 60)
        router.handleKeyEvent(
          const KeyUpEvent(
            physicalKey: PhysicalKeyboardKey.keyA,
            logicalKey: LogicalKeyboardKey.keyA,
            timeStamp: Duration.zero,
          ),
        );
        router.handleKeyEvent(
          const KeyDownEvent(
            physicalKey: PhysicalKeyboardKey.keyK,
            logicalKey: LogicalKeyboardKey.keyK,
            timeStamp: Duration.zero,
          ),
        );
        expect(notes.last['note'], equals(60));
        expect(notes.last['name'], equals('C4'));
        router.handleKeyEvent(
          const KeyUpEvent(
            physicalKey: PhysicalKeyboardKey.keyK,
            logicalKey: LogicalKeyboardKey.keyK,
            timeStamp: Duration.zero,
          ),
        );

        // 3. Press X twice to shift up to octave 5 (+12 semitones from base)
        router.handleKeyEvent(
          const KeyDownEvent(
            physicalKey: PhysicalKeyboardKey.keyX,
            logicalKey: LogicalKeyboardKey.keyX,
            timeStamp: Duration.zero,
          ),
        );
        expect(router.octaveShift, equals(0));

        final xResult = router.handleKeyEvent(
          const KeyDownEvent(
            physicalKey: PhysicalKeyboardKey.keyX,
            logicalKey: LogicalKeyboardKey.keyX,
            timeStamp: Duration.zero,
          ),
        );
        expect(xResult, KeyEventResult.handled);
        expect(router.octaveShift, equals(1));
        expect(router.currentOctave, equals(5));

        // Now A key plays C5 (MIDI 72, ~523.25 Hz)
        router.handleKeyEvent(
          const KeyDownEvent(
            physicalKey: PhysicalKeyboardKey.keyA,
            logicalKey: LogicalKeyboardKey.keyA,
            timeStamp: Duration.zero,
          ),
        );
        expect(notes.last['note'], equals(72));
        expect(notes.last['name'], equals('C5'));
        expect((notes.last['freq'] as double), closeTo(523.25, 0.1));

        // And K key plays C6 (MIDI 84, ~1046.50 Hz)
        router.handleKeyEvent(
          const KeyUpEvent(
            physicalKey: PhysicalKeyboardKey.keyA,
            logicalKey: LogicalKeyboardKey.keyA,
            timeStamp: Duration.zero,
          ),
        );
        router.handleKeyEvent(
          const KeyDownEvent(
            physicalKey: PhysicalKeyboardKey.keyK,
            logicalKey: LogicalKeyboardKey.keyK,
            timeStamp: Duration.zero,
          ),
        );
        expect(notes.last['note'], equals(84));
        expect(notes.last['name'], equals('C6'));
        expect((notes.last['freq'] as double), closeTo(1046.50, 0.1));
      },
    );

    testWidgets(
      'Gate R3: Musical typing yields keystrokes when text input has focus or when disarmed',
      (WidgetTester tester) async {
        final controller = await _createTestController();
        addTearDown(controller.dispose);

        bool mockIsTextFocused = false;
        final router = KeyboardMidiInputRouter(
          controller: controller,
          initiallyArmed: true,
          initialBaseOctave: 4,
          textInputFocusPredicate: () => mockIsTextFocused,
        );
        addTearDown(router.dispose);

        int triggerCount = 0;
        router.onNoteOn = (_, _, _, _) => triggerCount++;

        // 1. Armed and no text focus -> handles keystroke
        var res = router.handleKeyEvent(
          const KeyDownEvent(
            physicalKey: PhysicalKeyboardKey.keyA,
            logicalKey: LogicalKeyboardKey.keyA,
            timeStamp: Duration.zero,
          ),
        );
        expect(res, equals(KeyEventResult.handled));
        expect(triggerCount, equals(1));
        router.handleKeyEvent(
          const KeyUpEvent(
            physicalKey: PhysicalKeyboardKey.keyA,
            logicalKey: LogicalKeyboardKey.keyA,
            timeStamp: Duration.zero,
          ),
        );

        // 2. Text input focused -> yields keystroke (returns ignored)
        mockIsTextFocused = true;
        res = router.handleKeyEvent(
          const KeyDownEvent(
            physicalKey: PhysicalKeyboardKey.keyA,
            logicalKey: LogicalKeyboardKey.keyA,
            timeStamp: Duration.zero,
          ),
        );
        expect(res, equals(KeyEventResult.ignored));
        expect(triggerCount, equals(1)); // Count remains unchanged!

        mockIsTextFocused = false;

        // 3. CapsLock toggles armed status
        final capsRes = router.handleKeyEvent(
          const KeyDownEvent(
            physicalKey: PhysicalKeyboardKey.capsLock,
            logicalKey: LogicalKeyboardKey.capsLock,
            timeStamp: Duration.zero,
          ),
        );
        expect(capsRes, equals(KeyEventResult.handled));
        expect(router.isArmed, isFalse);

        // When disarmed -> yields keystroke
        res = router.handleKeyEvent(
          const KeyDownEvent(
            physicalKey: PhysicalKeyboardKey.keyA,
            logicalKey: LogicalKeyboardKey.keyA,
            timeStamp: Duration.zero,
          ),
        );
        expect(res, equals(KeyEventResult.ignored));
        expect(triggerCount, equals(1));

        // Press CapsLock again -> re-arms
        router.handleKeyEvent(
          const KeyDownEvent(
            physicalKey: PhysicalKeyboardKey.capsLock,
            logicalKey: LogicalKeyboardKey.capsLock,
            timeStamp: Duration.zero,
          ),
        );
        expect(router.isArmed, isTrue);

        res = router.handleKeyEvent(
          const KeyDownEvent(
            physicalKey: PhysicalKeyboardKey.keyA,
            logicalKey: LogicalKeyboardKey.keyA,
            timeStamp: Duration.zero,
          ),
        );
        expect(res, equals(KeyEventResult.handled));
        expect(triggerCount, equals(2));
      },
    );

    testWidgets(
      'Gate R4: MIDI Learn mode binds CC to target parameter and incoming CC changes parameter value',
      (WidgetTester tester) async {
        final controller = await _createTestController();
        addTearDown(controller.dispose);

        final hardware = MidiHardwareService();
        addTearDown(hardware.dispose);

        final learnManager = MidiLearnManager(hardwareService: hardware);
        addTearDown(learnManager.dispose);

        double targetCutoffValue = 2000.0;
        final cutoffTarget = MidiLearnTarget(
          id: 'lead_synth_cutoff',
          label: 'Lead Synth Cutoff',
          category: 'Synth',
          minValue: 20.0,
          maxValue: 20000.0,
          defaultValue: 2000.0,
          currentValueGetter: () => targetCutoffValue,
          onValueChanged: (double val) {
            targetCutoffValue = val;
          },
        );
        learnManager.registerTarget(cutoffTarget);

        // 1. Initially MIDI Learn is inactive
        expect(learnManager.isLearnModeActive, isFalse);

        // 2. Toggle learn mode active
        learnManager.toggleLearnMode(true);
        expect(learnManager.isLearnModeActive, isTrue);

        // 3. User selects the cutoff parameter in the UI
        learnManager.selectTarget(cutoffTarget);
        expect(learnManager.selectedTarget, equals(cutoffTarget));

        // 4. Hardware controller sends CC 74 on channel 1 with value 64 (midpoint)
        MidiBinding? learnedBinding;
        learnManager.onBindingCreated = (b, t) {
          learnedBinding = b;
        };

        hardware.injectMessage(
          MidiMessage.controlChange(channel: 1, controller: 74, value: 64),
        );

        // Verification: binding successfully established
        expect(learnedBinding, isNotNull);
        expect(learnedBinding!.channel, equals(1));
        expect(learnedBinding!.cc, equals(74));
        expect(learnedBinding!.targetId, equals('lead_synth_cutoff'));

        // Selected target has completed learning
        expect(learnManager.selectedTarget, isNull);

        // Value was updated by CC 64 (~50% of 20..20000 range)
        const expectedMidCutoff = 20.0 + (64.0 / 127.0) * (20000.0 - 20.0);
        expect(targetCutoffValue, closeTo(expectedMidCutoff, 1.0));

        // 5. Exit learn mode: normal runtime CC operation
        learnManager.setLearnMode(false);
        expect(learnManager.isLearnModeActive, isFalse);

        // Send CC 74 with value 0 (minimum)
        hardware.injectMessage(
          MidiMessage.controlChange(channel: 1, controller: 74, value: 0),
        );
        expect(targetCutoffValue, closeTo(20.0, 0.01));

        // Send CC 74 with value 127 (maximum)
        hardware.injectMessage(
          MidiMessage.controlChange(channel: 1, controller: 74, value: 127),
        );
        expect(targetCutoffValue, closeTo(20000.0, 0.01));

        // Send CC 10 (unmapped controller): cutoff remains unchanged
        hardware.injectMessage(
          MidiMessage.controlChange(channel: 1, controller: 10, value: 30),
        );
        expect(targetCutoffValue, closeTo(20000.0, 0.01));
      },
    );

    testWidgets(
      'Gate R5: Musical typing widget and MIDI Learn UI overlay interaction',
      (WidgetTester tester) async {
        final controller = await _createTestController();
        addTearDown(controller.dispose);

        final hardware = MidiHardwareService();
        addTearDown(hardware.dispose);

        final learnManager = MidiLearnManager(hardwareService: hardware);
        addTearDown(learnManager.dispose);

        final router = KeyboardMidiInputRouter(
          controller: controller,
          initiallyArmed: true,
          initialBaseOctave: 4,
        );
        addTearDown(router.dispose);

        double testVolume = 0.0;
        final volTarget = MidiLearnTarget(
          id: 'test_track_vol',
          label: 'Test Track Volume',
          minValue: -60.0,
          maxValue: 6.0,
          currentValueGetter: () => testVolume,
          onValueChanged: (double v) => testVolume = v,
        );

        await tester.pumpWidget(
          MaterialApp(
            home: Scaffold(
              body: Column(
                children: <Widget>[
                  MidiLearnBanner(learnManager: learnManager),
                  MusicalTypingKeyboardWidget(router: router),
                  MidiLearnTargetWidget(
                    target: volTarget,
                    learnManager: learnManager,
                    child: Container(
                      key: const Key('volume_fader_container'),
                      width: 100,
                      height: 40,
                      color: Colors.blueGrey,
                    ),
                  ),
                ],
              ),
            ),
          ),
        );
        await tester.pumpAndSettle();

        // 1. Musical Typing keyboard is rendered
        expect(find.byType(MusicalTypingKeyboardWidget), findsOneWidget);
        expect(
          find.byKey(const Key('musical_typing_arm_toggle')),
          findsOneWidget,
        );
        expect(find.textContaining('Range: C4 - C5'), findsOneWidget);

        // 2. Click Octave Down button
        await tester.tap(
          find.byKey(const Key('musical_typing_octave_down_btn')),
        );
        await tester.pumpAndSettle();
        expect(find.textContaining('Range: C3 - C4'), findsOneWidget);

        // 3. Click Arm Toggle
        await tester.tap(find.byKey(const Key('musical_typing_arm_toggle')));
        await tester.pumpAndSettle();
        expect(find.text('TYPING MUTED'), findsOneWidget);
        expect(router.isArmed, isFalse);

        // 4. Activate MIDI Learn mode
        learnManager.setLearnMode(true);
        await tester.pumpAndSettle();

        expect(
          find.byKey(const Key('midi_learn_active_banner')),
          findsOneWidget,
        );

        // 5. Tap the volume fader target widget in learn mode
        await tester.tap(
          find.byKey(const Key('volume_fader_container')),
          warnIfMissed: false,
        );
        await tester.pumpAndSettle();

        expect(
          find.byKey(Key('midi_learn_target_selected_${volTarget.id}')),
          findsOneWidget,
        );
        expect(find.text('LEARNING...'), findsOneWidget);

        // 6. Receive incoming hardware CC 7 on channel 1
        hardware.injectMessage(
          MidiMessage.controlChange(channel: 1, controller: 7, value: 127),
        );
        await tester.pumpAndSettle();

        // Bound badge displayed: 'CC 7'
        expect(
          find.byKey(Key('midi_learn_bound_badge_${volTarget.id}')),
          findsOneWidget,
        );
        expect(find.text('CC 7'), findsOneWidget);
        expect(testVolume, closeTo(6.0, 0.01));

        // 7. Click Done to exit MIDI Learn
        await tester.tap(find.byKey(const Key('midi_learn_exit_btn')));
        await tester.pumpAndSettle();

        expect(learnManager.isLearnModeActive, isFalse);
        expect(find.byKey(const Key('midi_learn_active_banner')), findsNothing);
      },
    );

    testWidgets(
      'Gate R6: TonaStudioController MIDI extension and live pad routing',
      (WidgetTester tester) async {
        final controller = await _createTestController();
        addTearDown(controller.dispose);

        // Test controller.midiLearnActive extension
        expect(controller.midiLearnActive, isFalse);
        controller.midiLearnActive = true;
        expect(controller.midiLearnActive, isTrue);
        expect(MidiLearnManager.instance.isLearnModeActive, isTrue);
        controller.toggleMidiLearn();
        expect(controller.midiLearnActive, isFalse);

        // Test controller.playPreviewNote extension
        controller.playPreviewNote(pitch: 60, velocity: 0.9);
        expect(controller.recordedPreviewNotes, hasLength(1));
        expect(controller.recordedPreviewNotes.first['pitch'], equals(60));
        expect(controller.recordedPreviewNotes.first['noteName'], equals('C4'));

        // Test controller.triggerLivePad extension
        controller.triggerLivePad(0, velocity: 0.88);
        expect(controller.recordedPads, contains(0));

        controller.triggerLivePad(5, velocity: 0.75);
        expect(controller.recordedPads, contains(5));
      },
    );

    testWidgets(
      'Gate R7: Mounted Live Studio App Shell integration (musical typing, toggleMidiLearn action, and MidiLearnBanner overlay)',
      (WidgetTester tester) async {
        tester.view.physicalSize = const Size(1600, 1000);
        tester.view.devicePixelRatio = 1.0;
        addTearDown(() {
          tester.view.resetPhysicalSize();
          tester.view.resetDevicePixelRatio();
        });

        final controller = await _createTestController();
        addTearDown(controller.dispose);

        await tester.pumpWidget(TonaLiveStudioApp(controller: controller));
        await tester.pumpAndSettle();

        // 1. Arm computer MIDI keyboard via KeyM (M41.3 disarmed by default), then send KeyA down -> C4 = 60
        await tester.sendKeyEvent(LogicalKeyboardKey.keyM);
        await tester.pump();
        await tester.sendKeyDownEvent(LogicalKeyboardKey.keyA);
        await tester.pump();
        expect(controller.recordedPreviewNotes, isNotEmpty);
        expect(controller.recordedPreviewNotes.last['pitch'], equals(60));

        // 2. Send KeyA up: triggers sustained note release (C4 = 60)
        await tester.sendKeyUpEvent(LogicalKeyboardKey.keyA);
        await tester.pump();
        expect(controller.stoppedPreviewNotes, isNotEmpty);
        expect(controller.stoppedPreviewNotes.last['pitch'], equals(60));

        // 3. Toggle MIDI Learn mode on controller
        controller.toggleMidiLearn();
        await tester.pumpAndSettle();

        // Verify MidiLearnBanner overlay is mounted
        expect(
          find.byKey(const Key('midi_learn_active_banner')),
          findsOneWidget,
        );

        // 4. Toggle MIDI Learn mode off
        controller.toggleMidiLearn();
        await tester.pumpAndSettle();

        // Verify banner unmounted
        expect(find.byKey(const Key('midi_learn_active_banner')), findsNothing);
      },
    );

    testWidgets(
      'Gate R8: TactileRotaryKnob MIDI Learn overlay, interactive target selection, and CC mapping',
      (WidgetTester tester) async {
        final hardware = MidiHardwareService.instance;
        final learnManager = MidiLearnManager.instance;
        learnManager.clearAllBindings();
        learnManager.setLearnMode(false);

        double knobValue = 1000.0;

        await tester.pumpWidget(
          MaterialApp(
            home: Scaffold(
              body: Center(
                child: StatefulBuilder(
                  builder: (context, setState) {
                    return TactileRotaryKnob(
                      label: 'CUTOFF',
                      value: knobValue,
                      min: 20.0,
                      max: 20000.0,
                      defaultValue: 1000.0,
                      unit: 'Hz',
                      midiTargetId: 'cutoff_knob',
                      learnManager: learnManager,
                      onChanged: (newVal) {
                        setState(() {
                          knobValue = newVal;
                        });
                      },
                    );
                  },
                ),
              ),
            ),
          ),
        );
        await tester.pumpAndSettle();

        // 1. Verify normal state: knob is rendered with no learn overlay
        expect(find.text('CUTOFF'), findsOneWidget);
        expect(find.text('LEARNING...'), findsNothing);
        expect(
          find.byKey(const Key('midi_learn_bound_badge_cutoff_knob')),
          findsNothing,
        );

        // 2. Activate MIDI Learn mode
        learnManager.setLearnMode(true);
        await tester.pumpAndSettle();

        // 3. Tap the knob to select it as learning target
        await tester.tap(find.byType(TactileRotaryKnob));
        await tester.pumpAndSettle();

        expect(learnManager.selectedTarget?.id, equals('cutoff_knob'));
        expect(
          find.byKey(const Key('midi_learn_target_selected_cutoff_knob')),
          findsOneWidget,
        );
        expect(find.text('LEARNING...'), findsOneWidget);

        // 4. Inject hardware CC 14 with midpoint value 64
        hardware.injectMessage(
          MidiMessage.controlChange(channel: 1, controller: 14, value: 64),
        );
        await tester.pumpAndSettle();

        // 5. Verify bound badge 'CC 14' is displayed and value updated toward midpoint
        expect(
          find.byKey(const Key('midi_learn_bound_badge_cutoff_knob')),
          findsOneWidget,
        );
        expect(find.text('CC 14'), findsOneWidget);
        expect(knobValue, greaterThan(20.0));
        expect(knobValue, lessThan(20000.0));
        expect(knobValue, closeTo(10088.6, 200.0));

        // 6. Exit MIDI Learn mode
        learnManager.setLearnMode(false);
        await tester.pumpAndSettle();

        expect(find.text('LEARNING...'), findsNothing);
        expect(
          find.byKey(const Key('midi_learn_bound_badge_cutoff_knob')),
          findsNothing,
        );

        // 7. Inject hardware CC 14 with max value 127
        hardware.injectMessage(
          MidiMessage.controlChange(channel: 1, controller: 14, value: 127),
        );
        await tester.pumpAndSettle();

        // Value updates to max (20000.0)
        expect(knobValue, closeTo(20000.0, 0.01));
      },
    );

    testWidgets(
      'Gate R9: Live quantized pattern recording and sustained note release with stopPreviewNote',
      (WidgetTester tester) async {
        // 1. Standard controller with poly synth and drum machine instruments
        final controller = await _createTestController();
        addTearDown(controller.dispose);

        // Start playback, select melodic track, and arm live recording
        controller.selectInstrument('lead');
        controller.transport.setPlaying(true);
        controller.setXyMorphRecordArmed(true);
        expect(controller.isLiveRecordingActive, isTrue);

        // Seek playhead to beat 1.0 and play preview note 60 (C4)
        controller.transport.seekToBeat(1.0);
        controller.playPreviewNote(pitch: 60, velocity: 0.9);

        // Verify live_midi_recorded_step event dispatched with quantized step index
        final recordedSteps =
            controller.dispatchedStudioEvents
                .where((e) => e['event_kind'] == 'live_midi_recorded_step')
                .toList();
        expect(recordedSteps, isNotEmpty);
        final stepEvent = recordedSteps.last;
        expect(stepEvent['pitch'], equals(60));
        expect(stepEvent['note_name'], equals('C4'));
        expect(stepEvent['velocity'], equals(0.9));
        final stepDur =
            controller.activeMelodicSequence?.stepDurationBeats ?? 0.25;
        final seqLen = controller.activeMelodicSequence?.steps.length ?? 16;
        final expectedStep =
            (((stepEvent['beat'] as num).toDouble() / stepDur).round()) %
            seqLen;
        expect(stepEvent['step_index'], equals(expectedStep));

        // Advance beat to 2.5 and release sustained note
        controller.transport.seekToBeat(2.5);
        controller.stopPreviewNote(pitch: 60);

        // Verify note_off event dispatched with duration >= 1.0 beats
        final noteOffEvents =
            controller.dispatchedStudioEvents
                .where((e) => e['event_kind'] == 'note_off')
                .toList();
        expect(noteOffEvents, isNotEmpty);
        final offEvent = noteOffEvents.last;
        expect(offEvent['pitch'], equals(60));
        expect(offEvent['note_name'], equals('C4'));
        expect(
          (offEvent['duration_beats'] as num).toDouble(),
          greaterThan(0.8),
        );

        // Trigger drum pad 0 (kick)
        controller.triggerLivePad(0, velocity: 0.85);

        // Verify live_drum_recorded_step event dispatched with quantized step index
        final drumSteps =
            controller.dispatchedStudioEvents
                .where((e) => e['event_kind'] == 'live_drum_recorded_step')
                .toList();
        expect(drumSteps, isNotEmpty);
        final drumEvent = drumSteps.last;
        expect(drumEvent['pad_index'], equals(0));
        expect(drumEvent['drum_type'], equals('kick'));
        final expectedDrumStep =
            (((drumEvent['beat'] as num).toDouble() / 0.25).round()) % 16;
        expect(drumEvent['step_index'], equals(expectedDrumStep));

        // 2. Verify calling playPreviewNote and stopPreviewNote with no armed/selected track handles cleanly without throwing
        final emptyController = await _createTestController(
          script: 'bpm: 128\nroot: C3\nscale: #minor\n',
        );
        addTearDown(emptyController.dispose);

        expect(
          () => emptyController.playPreviewNote(pitch: 60),
          returnsNormally,
        );
        expect(
          () => emptyController.stopPreviewNote(pitch: 60),
          returnsNormally,
        );
      },
    );

    testWidgets(
      'Gate R10: PlatformMidiBackend native ALSA seq/RawMIDI discovery and raw MIDI 1.0 stream parser',
      (WidgetTester tester) async {
        final tempDir = _createM58TestDir('m58_alsa_');

        final seqClientsFile = io.File('${tempDir.path}/clients');
        seqClientsFile.writeAsStringSync('''
Client info
  cur  clients : 3
  peak clients : 3
  max  clients : 192

Client   0 : "System" [Kernel]
  Port   0 : "Timer" (Rwe-)
Client  14 : "Midi Through" [Kernel]
  Port   0 : "Midi Through Port-0" (RWe-)
Client  20 : "Launchkey Mini MK3" [User]
  Port   0 : "Launchkey Mini MK3 MIDI 1" (RWeX)
''');

        final sndDir = io.Directory('${tempDir.path}/snd')..createSync();
        io.File('${sndDir.path}/midiC1D0').writeAsBytesSync(const <int>[]);

        final backend = PlatformMidiBackend(
          seqClientsPath: seqClientsFile.path,
          devSndDirPath: sndDir.path,
        );
        final service = MidiHardwareService(backend: backend);
        addTearDown(service.dispose);

        await service.initialize();

        expect(service.connectedDevices.length, equals(3));
        expect(
          service.connectedDevices.map((d) => d.name),
          containsAll(<String>[
            'Midi Through',
            'Launchkey Mini MK3',
            'ALSA RawMIDI (midiC1D0)',
          ]),
        );

        final received = <MidiMessage>[];
        final sub = service.onMessage.listen(received.add);
        addTearDown(sub.cancel);

        // Stream raw MIDI bytes with NoteOn (0x90, 60, 100), Running Status NoteOn (64, 90),
        // Clock (0xF8), CC 74 (0xB0, 74, 64), and NoteOff (0x80, 60, 0).
        final byteChunks = <List<int>>[
          <int>[0x90, 60, 100, 64, 90],
          <int>[0xF8, 0xB0, 74, 64, 0x80, 60, 0],
        ];
        backend.connectByteStream(
          Stream<List<int>>.fromIterable(byteChunks),
          sourceDevice: 'Launchkey Mini MK3',
        );
        await tester.pump();

        expect(received.length, equals(5));
        expect(received[0].isNoteOn, isTrue);
        expect(received[0].noteNumber, equals(60));
        expect(received[1].isNoteOn, isTrue);
        expect(received[1].noteNumber, equals(64));
        expect(received[2].type, equals(MidiMessageType.clock));
        expect(received[3].isControlChange, isTrue);
        expect(received[3].ccNumber, equals(74));
        expect(received[3].ccValueInt, equals(64));
        expect(received[4].isNoteOff, isTrue);
        expect(received[4].noteNumber, equals(60));
      },
    );

    testWidgets(
      'Gate R11 (M12.3): TonaStudioController.initialize() binds MidiHardwareService & MidiLearnManager to route hardware NoteOn, NoteOff, and PitchBend to controller',
      (WidgetTester tester) async {
        final controller = await _createTestController();
        addTearDown(controller.dispose);

        controller.recordedPreviewNotes.clear();
        controller.stoppedPreviewNotes.clear();

        // 1. Hardware NoteOn (data2 > 0) routes to controller.playPreviewNote
        MidiHardwareService.instance.injectMessage(
          MidiMessage.noteOn(channel: 1, note: 64, velocity: 0.8),
        );
        expect(controller.recordedPreviewNotes, hasLength(1));
        expect(controller.recordedPreviewNotes.first['pitch'], equals(64));
        expect(controller.recordedPreviewNotes.first['noteName'], equals('E4'));

        // 2. Hardware NoteOff routes to controller.stopPreviewNote
        MidiHardwareService.instance.injectMessage(
          MidiMessage.noteOff(channel: 1, note: 64),
        );
        expect(controller.stoppedPreviewNotes, hasLength(1));
        expect(controller.stoppedPreviewNotes.first['pitch'], equals(64));

        // 3. Hardware NoteOn with data2 == 0 also routes to controller.stopPreviewNote
        MidiHardwareService.instance.injectMessage(
          const MidiMessage(
            type: MidiMessageType.noteOn,
            channel: 1,
            data1: 67,
            data2: 0,
          ),
        );
        expect(controller.stoppedPreviewNotes, hasLength(2));
        expect(controller.stoppedPreviewNotes.last['pitch'], equals(67));

        // 4. Hardware PitchBend routes through MidiLearnManager.onPitchBend
        double? capturedBend;
        final prevPitchBend = MidiLearnManager.instance.onPitchBend;
        MidiLearnManager.instance.onPitchBend = (double bendNorm, int ch) {
          capturedBend = bendNorm;
          prevPitchBend?.call(bendNorm, ch);
        };
        MidiHardwareService.instance.injectMessage(
          MidiMessage.pitchBend(channel: 1, normalizedValue: 0.5),
        );
        expect(capturedBend, isNotNull);
        expect(capturedBend!, closeTo(0.5, 0.01));
      },
    );
  });
}
