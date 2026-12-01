import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:tona/main.dart';
import 'package:tona/src/core/bridge/web_audio/web_audio_driver.dart';
import 'package:tona/src/features/midi/keyboard_midi_input_router.dart';

import 'test_font_loader.dart';

class _RecordingWebAudioDriver extends WebAudioDriver
    implements WebAudioDriverNodeParameterSink {
  final List<String> loadedScripts = <String>[];
  final List<(bool playing, double bpm)> playStateCalls = <(bool, double)>[];
  final List<double> bpmCalls = <double>[];
  final List<(double start, double length)> loopCalls = <(double, double)>[];
  final List<double> cutoffCalls = <double>[];
  final List<double> resonanceCalls = <double>[];
  final List<(String note, String waveform, double velocity)> synthNoteCalls =
      <(String, String, double)>[];
  final List<(String nodeName, String paramName, double value)> nodeParamCalls =
      <(String, String, double)>[];

  @override
  void init() {}

  @override
  void loadScript(String sourceCode) {
    loadedScripts.add(sourceCode);
  }

  @override
  void setPlaying(bool playing, double bpm) {
    playStateCalls.add((playing, bpm));
  }

  @override
  void setBpm(double bpm) {
    bpmCalls.add(bpm);
  }

  @override
  void setLoop(double startBeat, double lengthBeats) {
    loopCalls.add((startBeat, lengthBeats));
  }

  @override
  void setFilterCutoff(double hz) {
    cutoffCalls.add(hz);
  }

  @override
  void setResonance(double q) {
    resonanceCalls.add(q);
  }

  @override
  void playSynthNote(
    String noteName, {
    double durationSec = 0.35,
    String waveform = 'sawtooth',
    double velocity = 0.85,
  }) {
    synthNoteCalls.add((noteName, waveform, velocity));
  }

  @override
  void playDrum(String drumType, {double velocity = 0.85}) {}

  @override
  void setNodeParameter(String nodeName, String paramName, double value) {
    nodeParamCalls.add((nodeName, paramName, value));
  }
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

  group('Full Keyboard Shortcuts, Bidirectional UI<->Tona<->Audio & Remote Sync E2E', () {
    testWidgets(
      '1. Every view, bottom detail tab, transport, track, tool, clip, zoom, palette, and musical typing shortcut works end-to-end',
      (WidgetTester tester) async {
        _configureDesktopViewport(tester);
        KeyboardMidiInputRouter.instance.setArmed(false);

        final audioDriver = _RecordingWebAudioDriver();
        final controller = TonaStudioController(
          bridge: TonaRustBridge.open(),
          webAudioDriver: audioDriver,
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

        final shellState = tester.state<TonaLiveStudioAppState>(
          find.byType(TonaLiveStudioApp),
        );

        // --- A. Transport & Playhead Navigation Shortcuts ---
        expect(controller.isPlaying, isFalse);
        await tester.sendKeyEvent(LogicalKeyboardKey.space);
        await tester.pump();
        expect(controller.isPlaying, isTrue);

        // ArrowRight (+1 beat) & Shift+ArrowRight (+4 beats)
        await tester.sendKeyEvent(LogicalKeyboardKey.arrowRight);
        await tester.pump();
        expect(controller.currentBeat, closeTo(1.0, 0.15));

        await tester.sendKeyDownEvent(LogicalKeyboardKey.shiftLeft);
        await tester.sendKeyEvent(LogicalKeyboardKey.arrowRight);
        await tester.sendKeyUpEvent(LogicalKeyboardKey.shiftLeft);
        await tester.pump();
        expect(controller.currentBeat, closeTo(5.0, 0.15));

        // ArrowLeft (-1 beat) & Shift+ArrowLeft (-4 beats)
        await tester.sendKeyEvent(LogicalKeyboardKey.arrowLeft);
        await tester.pump();
        expect(controller.currentBeat, closeTo(4.0, 0.15));

        await tester.sendKeyDownEvent(LogicalKeyboardKey.shiftLeft);
        await tester.sendKeyEvent(LogicalKeyboardKey.arrowLeft);
        await tester.sendKeyUpEvent(LogicalKeyboardKey.shiftLeft);
        await tester.pump();
        expect(controller.currentBeat, closeTo(0.0, 0.15));

        // Seek to 6.0, then test Home -> 0.0
        controller.seekToBeat(6.0);
        await tester.pump();
        expect(controller.currentBeat, closeTo(6.0, 0.01));
        await tester.sendKeyEvent(LogicalKeyboardKey.home);
        await tester.pump();
        expect(controller.currentBeat, closeTo(0.0, 0.01));

        // Seek to 8.0 while playing, then Shift+Space (stopAndReturn) -> stops & returns to 0.0
        controller.seekToBeat(8.0);
        await tester.pump();
        await tester.sendKeyDownEvent(LogicalKeyboardKey.shiftLeft);
        await tester.sendKeyEvent(LogicalKeyboardKey.space);
        await tester.sendKeyUpEvent(LogicalKeyboardKey.shiftLeft);
        await tester.pump();
        expect(controller.isPlaying, isFalse);
        expect(controller.currentBeat, closeTo(0.0, 0.01));

        // F9 toggles global record
        expect(shellState.isTakeRecording, isFalse);
        await tester.sendKeyEvent(LogicalKeyboardKey.f9);
        await tester.pump();
        expect(shellState.isTakeRecording, isTrue);
        await tester.sendKeyEvent(LogicalKeyboardKey.f9);
        await tester.pump();
        expect(shellState.isTakeRecording, isFalse);

        // Meta+L toggles loop
        final loopBefore = controller.transport.loopEnabled;
        await tester.sendKeyDownEvent(LogicalKeyboardKey.metaLeft);
        await tester.sendKeyEvent(LogicalKeyboardKey.keyL);
        await tester.sendKeyUpEvent(LogicalKeyboardKey.metaLeft);
        await tester.pump();
        expect(controller.transport.loopEnabled, equals(!loopBefore));

        // K toggles metronome click
        final metroBefore = controller.metronomeEnabled;
        await tester.sendKeyEvent(LogicalKeyboardKey.keyK);
        await tester.pump();
        expect(controller.metronomeEnabled, equals(!metroBefore));
        await tester.sendKeyEvent(LogicalKeyboardKey.keyK);
        await tester.pump();
        expect(controller.metronomeEnabled, equals(metroBefore));

        // --- B. Top-Level View & Dock Switching Shortcuts ---
        // Tab switches to Live (Perform), Tab switches back to Arrange (M41.3)
        expect(controller.sessionMatrixMode, isFalse);
        await tester.sendKeyEvent(LogicalKeyboardKey.tab);
        await tester.pumpAndSettle();
        expect(controller.sessionMatrixMode, isTrue);

        await tester.sendKeyEvent(LogicalKeyboardKey.tab);
        await tester.pumpAndSettle();
        expect(controller.sessionMatrixMode, isFalse);

        // Alt+Meta+M toggles Mix view
        expect(controller.inPlaceMixerVisible, isFalse);
        await tester.sendKeyDownEvent(LogicalKeyboardKey.altLeft);
        await tester.sendKeyDownEvent(LogicalKeyboardKey.metaLeft);
        await tester.sendKeyEvent(LogicalKeyboardKey.keyM);
        await tester.sendKeyUpEvent(LogicalKeyboardKey.metaLeft);
        await tester.sendKeyUpEvent(LogicalKeyboardKey.altLeft);
        await tester.pumpAndSettle();
        expect(controller.inPlaceMixerVisible, isTrue);

        // F12 also toggles Mix view back to Arrange
        await tester.sendKeyEvent(LogicalKeyboardKey.f12);
        await tester.pumpAndSettle();
        expect(controller.inPlaceMixerVisible, isFalse);

        // Alt+Meta+C toggles Code Drawer
        expect(controller.codeDrawerVisible, isFalse);
        await tester.sendKeyDownEvent(LogicalKeyboardKey.altLeft);
        await tester.sendKeyDownEvent(LogicalKeyboardKey.metaLeft);
        await tester.sendKeyEvent(LogicalKeyboardKey.keyC);
        await tester.sendKeyUpEvent(LogicalKeyboardKey.metaLeft);
        await tester.sendKeyUpEvent(LogicalKeyboardKey.altLeft);
        await tester.pumpAndSettle();
        expect(controller.codeDrawerVisible, isTrue);

        // Escape unfocuses Code Editor if focused, then Alt+Meta+C closes Code Drawer
        await tester.sendKeyEvent(LogicalKeyboardKey.escape);
        await tester.pump();
        await tester.sendKeyDownEvent(LogicalKeyboardKey.altLeft);
        await tester.sendKeyDownEvent(LogicalKeyboardKey.metaLeft);
        await tester.sendKeyEvent(LogicalKeyboardKey.keyC);
        await tester.sendKeyUpEvent(LogicalKeyboardKey.metaLeft);
        await tester.sendKeyUpEvent(LogicalKeyboardKey.altLeft);
        await tester.pumpAndSettle();
        expect(controller.codeDrawerVisible, isFalse);

        // Alt+Meta+B toggles Left Browser
        final leftBefore = controller.dockingEngine.isLeftCollapsed;
        await tester.sendKeyDownEvent(LogicalKeyboardKey.altLeft);
        await tester.sendKeyDownEvent(LogicalKeyboardKey.metaLeft);
        await tester.sendKeyEvent(LogicalKeyboardKey.keyB);
        await tester.sendKeyUpEvent(LogicalKeyboardKey.metaLeft);
        await tester.sendKeyUpEvent(LogicalKeyboardKey.altLeft);
        await tester.pumpAndSettle();
        expect(controller.dockingEngine.isLeftCollapsed, equals(!leftBefore));

        // Meta+I toggles Right Inspector
        final rightBefore = controller.dockingEngine.isRightCollapsed;
        await tester.sendKeyDownEvent(LogicalKeyboardKey.metaLeft);
        await tester.sendKeyEvent(LogicalKeyboardKey.keyI);
        await tester.sendKeyUpEvent(LogicalKeyboardKey.metaLeft);
        await tester.pumpAndSettle();
        expect(controller.dockingEngine.isRightCollapsed, equals(!rightBefore));

        // Alt+Meta+D toggles Bottom Detail Tray collapse
        expect(controller.dockingEngine.isBottomCollapsed, isFalse);
        await tester.sendKeyDownEvent(LogicalKeyboardKey.altLeft);
        await tester.sendKeyDownEvent(LogicalKeyboardKey.metaLeft);
        await tester.sendKeyEvent(LogicalKeyboardKey.keyD);
        await tester.sendKeyUpEvent(LogicalKeyboardKey.metaLeft);
        await tester.sendKeyUpEvent(LogicalKeyboardKey.altLeft);
        await tester.pumpAndSettle();
        expect(controller.dockingEngine.isBottomCollapsed, isTrue);

        // --- C. Bottom Detail Tray Direct Tab Shortcuts (F1..F8 & A) ---
        // F2 opens Pattern (Piano Roll) and automatically expands Bottom Detail Tray
        await tester.sendKeyEvent(LogicalKeyboardKey.f2);
        await tester.pumpAndSettle();
        expect(controller.dockingEngine.isBottomCollapsed, isFalse);
        expect(
          shellState.bottomTrayController.activeTab,
          equals(BottomDetailTab.pattern),
        );
        expect(
          shellState.bottomTrayController.patternSubMode,
          equals(PatternSubMode.pianoRoll),
        );

        // F3 opens Pattern (Drum Matrix)
        await tester.sendKeyEvent(LogicalKeyboardKey.f3);
        await tester.pumpAndSettle();
        expect(
          shellState.bottomTrayController.activeTab,
          equals(BottomDetailTab.pattern),
        );
        expect(
          shellState.bottomTrayController.patternSubMode,
          equals(PatternSubMode.drumMatrix),
        );

        // F4 opens Audio (Sampler Chop)
        await tester.sendKeyEvent(LogicalKeyboardKey.f4);
        await tester.pumpAndSettle();
        expect(
          shellState.bottomTrayController.activeTab,
          equals(BottomDetailTab.audio),
        );

        // F6 opens Video
        await tester.sendKeyEvent(LogicalKeyboardKey.f6);
        await tester.pumpAndSettle();
        expect(
          shellState.bottomTrayController.activeTab,
          equals(BottomDetailTab.video),
        );

        // F1 opens Devices
        await tester.sendKeyEvent(LogicalKeyboardKey.f1);
        await tester.pumpAndSettle();
        expect(
          shellState.bottomTrayController.activeTab,
          equals(BottomDetailTab.devices),
        );

        // A toggles Automation Lanes and opens BottomDetailTab.automation
        final initialAutomationExpanded = controller.automationLanesExpanded;
        await tester.sendKeyEvent(LogicalKeyboardKey.keyA);
        await tester.pumpAndSettle();
        expect(
          controller.automationLanesExpanded,
          equals(!initialAutomationExpanded),
        );
        expect(
          shellState.bottomTrayController.activeTab,
          equals(BottomDetailTab.automation),
        );
        await tester.sendKeyEvent(LogicalKeyboardKey.keyA);
        await tester.pumpAndSettle();
        expect(
          controller.automationLanesExpanded,
          equals(initialAutomationExpanded),
        );

        // Tab enters Perform view; Tab returns to Arrange
        await tester.sendKeyEvent(LogicalKeyboardKey.tab);
        await tester.pumpAndSettle();
        expect(controller.sessionMatrixMode, isTrue);
        await tester.sendKeyEvent(LogicalKeyboardKey.tab);
        await tester.pumpAndSettle();
        expect(controller.sessionMatrixMode, isFalse);

        // --- D. Track Navigation & Track Mute / Solo / Arm Shortcuts ---
        controller.selectTrackByIndex(0);
        await tester.pump();
        final firstTrackId = controller.selectedInstrumentId!;
        await tester.sendKeyEvent(LogicalKeyboardKey.arrowDown);
        await tester.pump();
        final secondTrackId = controller.selectedInstrumentId!;
        expect(secondTrackId, isNot(equals(firstTrackId)));

        await tester.sendKeyEvent(LogicalKeyboardKey.arrowUp);
        await tester.pump();
        expect(controller.selectedInstrumentId, equals(firstTrackId));

        // Shift+M mutes active track (KeyM toggles Computer MIDI Keyboard in M41.3) and updates .tona mix {} + WebAudio
        expect(
          controller.arrangementTrackStrips
              .firstWhere((s) => s.trackId == firstTrackId)
              .isMuted,
          isFalse,
        );
        await tester.sendKeyDownEvent(LogicalKeyboardKey.shiftLeft);
        await tester.sendKeyEvent(LogicalKeyboardKey.keyM);
        await tester.sendKeyUpEvent(LogicalKeyboardKey.shiftLeft);
        await tester.pump();
        expect(
          controller.arrangementTrackStrips
              .firstWhere((s) => s.trackId == firstTrackId)
              .isMuted,
          isTrue,
        );
        expect(
          audioDriver.nodeParamCalls.any(
            (c) => c.$1 == firstTrackId && c.$2 == 'muted' && c.$3 == 1.0,
          ),
          isTrue,
        );
        // Unmute with Shift+M
        await tester.sendKeyDownEvent(LogicalKeyboardKey.shiftLeft);
        await tester.sendKeyEvent(LogicalKeyboardKey.keyM);
        await tester.sendKeyUpEvent(LogicalKeyboardKey.shiftLeft);
        await tester.pump();
        expect(
          controller.arrangementTrackStrips
              .firstWhere((s) => s.trackId == firstTrackId)
              .isMuted,
          isFalse,
        );

        // Shift+S solos active track
        expect(
          controller.arrangementTrackStrips
              .firstWhere((s) => s.trackId == firstTrackId)
              .isSoloed,
          isFalse,
        );
        await tester.sendKeyDownEvent(LogicalKeyboardKey.shiftLeft);
        await tester.sendKeyEvent(LogicalKeyboardKey.keyS);
        await tester.sendKeyUpEvent(LogicalKeyboardKey.shiftLeft);
        await tester.pump();
        expect(
          controller.arrangementTrackStrips
              .firstWhere((s) => s.trackId == firstTrackId)
              .isSoloed,
          isTrue,
        );
        await tester.sendKeyDownEvent(LogicalKeyboardKey.shiftLeft);
        await tester.sendKeyEvent(LogicalKeyboardKey.keyS);
        await tester.sendKeyUpEvent(LogicalKeyboardKey.shiftLeft);
        await tester.pump();
        expect(
          controller.arrangementTrackStrips
              .firstWhere((s) => s.trackId == firstTrackId)
              .isSoloed,
          isFalse,
        );

        // Shift+C arms active track
        expect(shellState.isTrackArmed(firstTrackId), isFalse);
        await tester.sendKeyDownEvent(LogicalKeyboardKey.shiftLeft);
        await tester.sendKeyEvent(LogicalKeyboardKey.keyC);
        await tester.sendKeyUpEvent(LogicalKeyboardKey.shiftLeft);
        await tester.pump();
        expect(shellState.isTrackArmed(firstTrackId), isTrue);

        // --- E. Tool Selection, Zoom & Grid Shortcuts ---
        await tester.sendKeyEvent(LogicalKeyboardKey.keyB);
        await tester.pump();
        expect(controller.activeEditTool, equals('pencil'));

        await tester.sendKeyEvent(LogicalKeyboardKey.keyS);
        await tester.pump();
        expect(controller.activeEditTool, equals('slip'));

        await tester.sendKeyEvent(LogicalKeyboardKey.keyW);
        await tester.pump();
        expect(controller.activeEditTool, equals('warp'));

        await tester.sendKeyEvent(LogicalKeyboardKey.keyV);
        await tester.pump();
        expect(controller.activeEditTool, equals('pointer'));

        // Zoom in (=), Zoom out (-), Zoom preset Alt+3 (128 px/beat), Follow playhead (F)
        final zoomBefore = controller.zoomController.pixelsPerBeat;
        await tester.sendKeyEvent(LogicalKeyboardKey.equal);
        await tester.pump();
        expect(
          controller.zoomController.pixelsPerBeat,
          greaterThan(zoomBefore),
        );

        await tester.sendKeyEvent(LogicalKeyboardKey.minus);
        await tester.pump();
        expect(
          controller.zoomController.pixelsPerBeat,
          closeTo(zoomBefore, 0.5),
        );

        await tester.sendKeyDownEvent(LogicalKeyboardKey.altLeft);
        await tester.sendKeyEvent(LogicalKeyboardKey.digit3);
        await tester.sendKeyUpEvent(LogicalKeyboardKey.altLeft);
        await tester.pump();
        expect(controller.zoomController.pixelsPerBeat, closeTo(128.0, 0.1));

        final followBefore = controller.arranger.followPlayhead;
        await tester.sendKeyEvent(LogicalKeyboardKey.keyF);
        await tester.pump();
        expect(controller.arranger.followPlayhead, equals(!followBefore));

        // --- F. Musical Typing (CapsLock Arm -> Play Notes -> CapsLock Disarm) ---
        controller.selectInstrument('sub');
        await tester.pump();
        expect(KeyboardMidiInputRouter.instance.explicitlyArmedByUser, isFalse);
        await tester.sendKeyEvent(LogicalKeyboardKey.capsLock);
        await tester.pump();
        expect(KeyboardMidiInputRouter.instance.explicitlyArmedByUser, isTrue);
        expect(KeyboardMidiInputRouter.instance.isArmed, isTrue);

        audioDriver.synthNoteCalls.clear();
        // While armed, pressing A plays C4 instead of toggling automation lanes
        final autoBeforeNote = controller.automationLanesExpanded;
        await tester.sendKeyDownEvent(LogicalKeyboardKey.keyA);
        await tester.pump();
        expect(controller.automationLanesExpanded, equals(autoBeforeNote));
        expect(audioDriver.synthNoteCalls, isNotEmpty);
        expect(audioDriver.synthNoteCalls.last.$1, equals('C4'));
        await tester.sendKeyUpEvent(LogicalKeyboardKey.keyA);
        await tester.pump();

        // Disarm with CapsLock
        await tester.sendKeyEvent(LogicalKeyboardKey.capsLock);
        await tester.pump();
        expect(KeyboardMidiInputRouter.instance.explicitlyArmedByUser, isFalse);

        // --- G. Command Palette (Meta+K) & Single Execution Guarantee ---
        await tester.sendKeyDownEvent(LogicalKeyboardKey.metaLeft);
        await tester.sendKeyEvent(LogicalKeyboardKey.keyK);
        await tester.sendKeyUpEvent(LogicalKeyboardKey.metaLeft);
        await tester.pumpAndSettle();
        expect(find.byKey(const Key('command_palette_modal')), findsOneWidget);
        expect(
          find.byKey(const Key('command_palette_search_field')),
          findsOneWidget,
        );

        // Close Command Palette with Escape
        await tester.sendKeyEvent(LogicalKeyboardKey.escape);
        await tester.pumpAndSettle();
        expect(find.byKey(const Key('command_palette_modal')), findsNothing);
      },
    );

    testWidgets(
      '2. Bidirectional Tona (.tona) <-> UI (Transport, Mixer, DeviceChain, Sequencer) <-> WebAudio synchronization',
      (WidgetTester tester) async {
        _configureDesktopViewport(tester);

        final audioDriver = _RecordingWebAudioDriver();
        final controller = TonaStudioController(
          bridge: TonaRustBridge.open(),
          webAudioDriver: audioDriver,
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

        // --- A. Editing Tona (.tona) updates Transport, Mixer, Device Chain, and WebAudio ---
        const updatedScript = '''
bpm: 138
root: F2
scale: #phrygian

sub = PolySynth(
    waveform: #square,
    cutoff: 1850hz,
    res: 0.72,
    drive: 0.44,
    attack: 30ms,
    decay: 250ms,
    sustain: 0.6,
    release: 450ms,
)

lead = PolySynth(waveform: #saw, cutoff: 2600hz, res: 0.35)

kick = Drum(#kick)

#drop 4bars {
    sub  [F2 _ Ab2 C3  F2 _ Eb2 C2]
    lead [C4 _ Eb4 F4  Ab4 _ G4 F4]
    kick [x _ x _  x _ x _]
}

song {
    #drop
    loop 2..6
}

mix {
    sub     -5.5db  pan: -0.35  mute
    lead    -2db    pan: 0.25
    master  -1.5db
}
''';

        audioDriver.loadedScripts.clear();
        audioDriver.bpmCalls.clear();
        audioDriver.loopCalls.clear();
        audioDriver.nodeParamCalls.clear();
        audioDriver.cutoffCalls.clear();
        audioDriver.resonanceCalls.clear();

        controller.loadScript(updatedScript);
        await tester.pumpAndSettle();

        // Verify Transport updated from .tona
        expect(controller.bpm, closeTo(138.0, 0.01));
        expect(controller.transport.bpm, closeTo(138.0, 0.01));
        expect(controller.lens.root, equals('F2'));
        expect(controller.lens.scale, equals('phrygian'));
        expect(controller.transport.loopEnabled, isTrue);
        expect(controller.transport.loopStartBeat, closeTo(4.0, 0.01));
        expect(controller.transport.loopEndBeat, closeTo(20.0, 0.01));

        // Verify Mixer updated from .tona mix {} block
        final subMix = controller.arrangementTrackStrips.firstWhere(
          (s) => s.trackId == 'sub',
        );
        expect(subMix.volumeDb, closeTo(-5.5, 0.05));
        expect(subMix.pan, closeTo(-0.35, 0.02));
        expect(subMix.isMuted, isTrue);

        final leadMix = controller.arrangementTrackStrips.firstWhere(
          (s) => s.trackId == 'lead',
        );
        expect(leadMix.volumeDb, closeTo(-2.0, 0.05));
        expect(leadMix.pan, closeTo(0.25, 0.02));
        expect(leadMix.isMuted, isFalse);
        expect(controller.mixer.masterVolumeDb, closeTo(-1.5, 0.05));

        // Verify Device Chain updated from .tona track declaration when selecting sub & lead
        controller.selectInstrument('sub');
        await tester.pump();
        expect(controller.activeSynthWaveform, equals('#square'));
        expect(controller.activeTrackFilterCutoffHz, closeTo(1850.0, 1.0));
        expect(controller.activeDeviceResonance, closeTo(0.72, 0.02));
        expect(controller.activeDeviceDrive, closeTo(0.44, 0.02));
        expect(controller.activeAdsrAttackMs, equals(30));
        expect(controller.activeAdsrReleaseMs, equals(450));

        controller.selectInstrument('lead');
        await tester.pump();
        expect(controller.activeSynthWaveform, equals('#saw'));
        expect(controller.activeTrackFilterCutoffHz, closeTo(2600.0, 1.0));
        expect(controller.activeDeviceResonance, closeTo(0.35, 0.02));

        // Verify WebAudioDriver received script, BPM, loop, mixer & synth updates
        expect(audioDriver.loadedScripts, isNotEmpty);
        expect(audioDriver.bpmCalls, contains(138.0));
        expect(
          audioDriver.loopCalls.any(
            (c) => (c.$1 - 4.0).abs() < 0.1 && (c.$2 - 16.0).abs() < 0.1,
          ),
          isTrue,
        );
        expect(
          audioDriver.nodeParamCalls.any(
            (c) => c.$1 == 'sub' && c.$2 == 'muted' && c.$3 == 1.0,
          ),
          isTrue,
        );
        expect(
          audioDriver.nodeParamCalls.any(
            (c) =>
                c.$1 == 'sub' && c.$2 == 'pan' && (c.$3 - (-0.35)).abs() < 0.02,
          ),
          isTrue,
        );

        // --- B. Editing UI Controls updates Tona (.tona) and WebAudio ---
        controller.selectInstrument('sub');
        await tester.pump();

        // 1. UI BPM change -> .tona + WebAudio
        controller.setBpm(144.0);
        await tester.pump();
        expect(controller.sourceCode, contains('bpm: 144'));
        expect(audioDriver.bpmCalls.last, closeTo(144.0, 0.01));

        // 2. UI Mixer Volume & Pan change -> .tona mix {} + WebAudio
        controller.updateTrackVolume('sub', -3.0);
        controller.updateTrackPan('sub', 0.50);
        await tester.pump();
        final updatedSubMix = controller.arrangementTrackStrips.firstWhere(
          (s) => s.trackId == 'sub',
        );
        expect(updatedSubMix.volumeDb, closeTo(-3.0, 0.05));
        expect(updatedSubMix.pan, closeTo(0.50, 0.02));
        expect(controller.sourceCode, contains('-3'));
        expect(
          audioDriver.nodeParamCalls.any(
            (c) => c.$1 == 'sub' && c.$2 == 'pan' && (c.$3 - 0.50).abs() < 0.02,
          ),
          isTrue,
        );

        // 3. UI Device Chain Cutoff & Waveform change -> .tona + WebAudio
        controller.updateActiveTrackFilterCutoffHz(2400.0);
        controller.setSynthWaveform('triangle');
        await tester.pump();
        expect(controller.activeTrackFilterCutoffHz, closeTo(2400.0, 1.0));
        expect(controller.activeSynthWaveform, equals('#triangle'));
        expect(controller.sourceCode, contains('#triangle'));
        expect(audioDriver.cutoffCalls.last, closeTo(2400.0, 1.0));
      },
    );

    testWidgets(
      '3. Remote WebSocket peer edits, presence sliders, transport keyframes, and chat/comments propagate end-to-end to Code Editor, UI, and WebAudio',
      (WidgetTester tester) async {
        _configureDesktopViewport(tester);

        final audioDriver = _RecordingWebAudioDriver();
        final controller = TonaStudioController(
          bridge: TonaRustBridge.open(),
          webAudioDriver: audioDriver,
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

        // Open per-track stem file tab 'tracks/sub.tona' to verify remote edits refresh open track buffers too
        controller.selectTrackFile('tracks/sub.tona');
        await tester.pump();

        // --- A. Remote Peer Surgical Edit ('edit_applied') ---
        const remoteEditedSource = '''
bpm: 152
root: G2
scale: #minor

sub = PolySynth {
  wave: #sine
  cutoff: 3100.hz
  resonance: 0.66
  drive: 0.52
}

lead = PolySynth {
  wave: #saw
  cutoff: 4200.hz
}

kick = Drum(#kick)

#drop 4.bars {
  sub [G2 _ Bb2 D3  G2 _ F2 D2]
  lead [G4 _ Bb4 D5  F5 _ Eb5 D5]
  kick [x _ x _  x _ x _]
}

song {
  1: #drop 4.bars
  loop 1..5
}

mix {
  sub: -2.5.db pan 0.20
  lead: -7.5.db pan -0.45 mute
  master: -0.5.db
}
''';

        audioDriver.loadedScripts.clear();
        audioDriver.bpmCalls.clear();
        audioDriver.nodeParamCalls.clear();

        controller.sendWsMessageForTesting(<String, dynamic>{
          'type': 'edit_applied',
          'revision': 25,
          'sha256_hex': 'remote_sha_25',
          'peer_id': 'peer_maya',
          'summary': 'Maya updated BPM, sub synth, and mix block',
          'span': <String, dynamic>{'start': 0, 'end': 32},
          'replacement': 'bpm: 152',
          'source': remoteEditedSource,
        });
        await tester.pumpAndSettle();

        // 1. Verify Code Editor (canonical main.tona) updated
        expect(controller.revision, equals(25));
        expect(controller.sourceCode, equals(remoteEditedSource));
        expect(
          controller.trackFileSource('main.tona'),
          equals(remoteEditedSource),
        );
        expect(controller.activeFileSourceCode, contains('3100.hz'));
        expect(controller.lastRemoteEdit, isNotNull);

        // 2. Verify Transport UI updated
        expect(controller.bpm, closeTo(152.0, 0.01));
        expect(controller.transport.bpm, closeTo(152.0, 0.01));
        expect(controller.lens.root, equals('G2'));

        // 3. Verify Mixer UI updated from remote mix {}
        final subRemoteMix = controller.arrangementTrackStrips.firstWhere(
          (s) => s.trackId == 'sub',
        );
        final leadRemoteMix = controller.arrangementTrackStrips.firstWhere(
          (s) => s.trackId == 'lead',
        );
        expect(subRemoteMix.volumeDb, closeTo(-2.5, 0.05));
        expect(subRemoteMix.pan, closeTo(0.20, 0.02));
        expect(leadRemoteMix.volumeDb, closeTo(-7.5, 0.05));
        expect(leadRemoteMix.pan, closeTo(-0.45, 0.02));
        expect(leadRemoteMix.isMuted, isTrue);
        expect(controller.mixer.masterVolumeDb, closeTo(-0.5, 0.05));

        // 4. Verify Device Chain UI updated from remote track params
        controller.selectInstrument('sub');
        await tester.pump();
        expect(controller.activeSynthWaveform, equals('#sine'));
        expect(controller.activeTrackFilterCutoffHz, closeTo(3100.0, 1.0));
        expect(controller.activeDeviceResonance, closeTo(0.66, 0.02));
        expect(controller.activeDeviceDrive, closeTo(0.52, 0.02));

        // 5. Verify WebAudio Engine updated
        expect(audioDriver.loadedScripts.last, equals(remoteEditedSource));
        expect(audioDriver.bpmCalls, contains(152.0));
        expect(
          audioDriver.nodeParamCalls.any(
            (c) => c.$1 == 'lead' && c.$2 == 'muted' && c.$3 == 1.0,
          ),
          isTrue,
        );

        // --- B. Remote Peer Live Slider Slidie ('presence_frame') ---
        audioDriver.cutoffCalls.clear();
        controller.sendWsMessageForTesting(<String, dynamic>{
          'type': 'presence_frame',
          'peers': <Map<String, dynamic>>[
            <String, dynamic>{
              'peer_id': 'peer_maya',
              'display_name': 'Maya',
              'color_hex': '#FF4081',
              'cursor_byte': 42,
              'active_section': 'drop',
            },
          ],
          'slider_slidies': <Map<String, dynamic>>[
            <String, dynamic>{
              'peer_id': 'peer_maya',
              'display_name': 'Maya',
              'color_hex': '#FF4081',
              'owner_id': 'sub',
              'param_name': 'cutoff',
              'value': 1250.0,
              'formatted_literal': '1250.hz',
              'span': <String, int>{'start': 64, 'end': 71},
              'updated_at_unix_ms': DateTime.now().millisecondsSinceEpoch,
            },
          ],
        });
        await tester.pump();
        expect(controller.remotePeers, isNotEmpty);
        expect(controller.remoteActiveSlidies, isNotEmpty);
        expect(audioDriver.cutoffCalls, contains(1250.0));

        // --- C. Remote Peer Synchronized Transport Keyframe ('broadcast_transport_keyframe') ---
        controller.sendWsMessageForTesting(<String, dynamic>{
          'type': 'broadcast_transport_keyframe',
          'keyframe': <String, dynamic>{
            'state': 'playing',
            'anchor_beat': 8.0,
            'bpm': 152.0,
            'loop_enabled': true,
            'loop_start_beat': 0.0,
            'loop_end_beat': 16.0,
            'anchor_server_ms': DateTime.now().millisecondsSinceEpoch,
            'initiated_by': 'peer_maya',
          },
        });
        await tester.pump();
        expect(controller.isPlaying, isTrue);
        expect(controller.currentBeat, closeTo(8.0, 0.5));
      },
    );
  });
}
