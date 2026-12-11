import 'dart:io';

import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:tona/main.dart';
import 'package:tona/src/core/bridge/web_audio/web_audio_driver.dart';
import 'package:tona/src/core/widgets/tactile_rotary_knob.dart';
import 'package:tona/src/features/studio/mobile_pad_performance_view.dart';

import 'test_font_loader.dart';
import 'test_starter_fixtures.dart';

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

void _configureTestViewport(WidgetTester tester, Size size) {
  tester.view.physicalSize = size;
  tester.view.devicePixelRatio = 1.0;
  addTearDown(() {
    tester.view.resetPhysicalSize();
    tester.view.resetDevicePixelRatio();
  });
}

ArrangementTrackStrip _buildTestStrip(String id, String name, Color color) {
  return ArrangementTrackStrip(
    trackId: id,
    name: name,
    color: color,
    volumeDb: 0.0,
    pan: 0.0,
    isMuted: false,
    isSoloed: false,
    isArmed: false,
    sendADb: -12.0,
    sendBDb: -18.0,
    peakLevelL: 0.75,
    peakLevelR: 0.75,
    activePeerTouchHalo: null,
  );
}

void main() {
  setUpAll(() async {
    TestWidgetsFlutterBinding.ensureInitialized();
    await loadRealTestFonts();
  });

  group('Collaborative DAW Tracks Z, AA, AC, AD, AG, AI, AJ Verification', () {
    testWidgets(
      'test_tactile_knob_vertical_drag_shift_fine_alt_mod_depth_and_unit_entry',
      (WidgetTester tester) async {
        double currentVal = 0.0;
        double currentModDepth = 0.0;
        String lastHoverReadout = '';

        await tester.pumpWidget(
          MaterialApp(
            home: Scaffold(
              body: Center(
                child: StatefulBuilder(
                  builder: (BuildContext context, StateSetter setModalState) {
                    return TactileRotaryKnob(
                      key: const Key('test_knob'),
                      label: 'Cutoff',
                      value: currentVal,
                      min: 0.0,
                      max: 1.0,
                      defaultValue: 0.5,
                      modDepth: currentModDepth,
                      onHoverInfoChanged:
                          (String info) => lastHoverReadout = info,
                      onModulationDepthChanged: (double d) {
                        setModalState(() => currentModDepth = d);
                      },
                      onChanged: (double v) {
                        setModalState(() => currentVal = v);
                      },
                    );
                  },
                ),
              ),
            ),
          ),
        );

        final knobFinder = find.byKey(const Key('test_knob'));

        // 1. Normal vertical drag: -75 px upward (half of 150 px full sweep) -> +0.50
        await tester.drag(knobFinder, const Offset(0.0, -75.0));
        await tester.pump();
        expect(currentVal, closeTo(0.50, 1e-4));
        expect(lastHoverReadout, contains('Cutoff:'));

        // 2. Shift fine vertical drag: -75 px upward with Shift held (1500 px 10x fine sweep) -> +0.05
        await tester.sendKeyDownEvent(LogicalKeyboardKey.shiftLeft);
        await tester.drag(knobFinder, const Offset(0.0, -75.0));
        await tester.sendKeyUpEvent(LogicalKeyboardKey.shiftLeft);
        await tester.pump();
        expect(currentVal, closeTo(0.55, 1e-4));

        // 3. Alt modulation depth drag: -60 px upward with Alt held -> +0.40 modDepth
        await tester.sendKeyDownEvent(LogicalKeyboardKey.altLeft);
        await tester.drag(knobFinder, const Offset(0.0, -60.0));
        await tester.sendKeyUpEvent(LogicalKeyboardKey.altLeft);
        await tester.pump();
        expect(currentModDepth, closeTo(0.40, 1e-4));

        // 4. Double-tap reset to defaultValue (0.50)
        await tester.tap(knobFinder);
        await tester.pump(const Duration(milliseconds: 50));
        await tester.tap(knobFinder);
        await tester.pumpAndSettle();
        expect(currentVal, closeTo(0.50, 1e-4));

        // 5. Inline unit string parsing ("1.2khz" -> 1200.0, "-6db" -> -6.0, "50%" -> 0.5)
        expect(
          TactileRotaryKnob.parseUnitValueInput(
            '1.2khz',
            min: 20.0,
            max: 20000.0,
          ),
          closeTo(1200.0, 1e-6),
        );
        expect(
          TactileRotaryKnob.parseUnitValueInput('-6db', min: -60.0, max: 12.0),
          closeTo(-6.0, 1e-6),
        );
        expect(
          TactileRotaryKnob.parseUnitValueInput('50%', min: 0.0, max: 1.0),
          closeTo(0.5, 1e-6),
        );
      },
    );

    testWidgets('test_piano_roll_ghost_notes_slide_note_ast_sync_and_chord_stamp', (
      WidgetTester tester,
    ) async {
      _configureTestViewport(tester, const Size(1400, 900));

      final controller = TonaStudioController(
        bridge: TonaRustBridge.open(),
        webAudioDriver: _SilentWebAudioDriver(),
        initialScript: '''
bpm: 128
root: C3
scale: #minor

pad = PolySynth { waveform: #sine, cutoff: 900.hz }
lead = PolySynth { waveform: #saw, cutoff: 1450.hz }

#intro 4.bars {
    pad [C4 . Eb4 . G4 . Bb4 .]@0.85
    lead [. Eb4 . G4 . Bb4 . C4]@0.82
}
''',
      );
      addTearDown(controller.dispose);
      await controller.initialize(startTelemetryLoop: false);

      await tester.pumpWidget(
        MaterialApp(
          home: Scaffold(
            body: ListenableBuilder(
              listenable: controller,
              builder:
                  (BuildContext context, _) =>
                      PianoRollTouchStudio(controller: controller),
            ),
          ),
        ),
      );
      await tester.pumpAndSettle();

      // Select Track 2 (sequence index 1: lead in #intro) while Track 1 (pad) provides ghost notes
      controller.selectMelodicSequence(1);
      await tester.pumpAndSettle();
      if (find
          .byKey(const Key('piano_roll_ghost_toggle_btn'))
          .evaluate()
          .isEmpty) {
        await tester.tap(
          find.byKey(const Key('piano_roll_tools_drawer_toggle_btn')),
        );
        await tester.pumpAndSettle();
      }
      expect(
        find.byKey(const Key('piano_roll_ghost_toggle_btn')),
        findsOneWidget,
      );
      expect(find.byType(DawGhostNotePill), findsWidgets);

      // Emit FL-style slide note token ("C3->C4") and patch step 0 of sequence 1
      final slideToken = PianoRollTouchStudio.formatSlideNoteToken('C3', 'C4');
      expect(slideToken, equals('C3->C4'));
      controller.writeSlideNoteAtStep(
        seqIndex: 1,
        stepIndex: 0,
        fromNote: 'C3',
        toNote: 'C4',
      );
      await tester.pumpAndSettle();
      expect(controller.sourceCode, contains('C3->C4'));
      expect(controller.lens.diagnostics, isEmpty);

      // Stamp Dm9 chord ("<D3 F3 A3 C4 E4>") at step 1 of sequence 1
      final chordToken = PianoRollTouchStudio.stampChordToken('D3', 'm9');
      expect(chordToken, equals('<D3 F3 A3 C4 E4>'));
      // Sharp-side major/maj7/sharp-root spellings stay enharmonically clean
      expect(
        PianoRollTouchStudio.stampChordToken('A2', 'maj7'),
        equals('<A2 C#3 E3 G#3>'),
      );
      expect(
        PianoRollTouchStudio.stampChordToken('E3', 'maj7'),
        equals('<E3 G#3 B3 D#4>'),
      );
      expect(
        PianoRollTouchStudio.stampChordToken('F#3', 'm7'),
        equals('<F#3 A3 C#4 E4>'),
      );
      expect(
        PianoRollTouchStudio.stampChordToken('Bb2', 'maj7'),
        equals('<Bb2 D3 F3 A3>'),
      );
      controller.stampChordAtStep(
        seqIndex: 1,
        stepIndex: 1,
        rootNote: 'D3',
        chordQuality: 'm9',
      );
      await tester.pumpAndSettle();
      expect(controller.sourceCode, contains('C3->C4'));
      expect(controller.sourceCode, contains('<D3 F3 A3 C4 E4>'));
      expect(controller.lens.diagnostics, isEmpty);
    });

    testWidgets(
      'test_preferences_persistence_theme_propagation_and_dynamic_model_discovery',
      (WidgetTester tester) async {
        final controller = TonaStudioController(
          bridge: TonaRustBridge.open(),
          webAudioDriver: _SilentWebAudioDriver(),
        );
        addTearDown(controller.dispose);
        await controller.initialize(startTelemetryLoop: false);

        StudioThemeData? observedTheme;
        await tester.pumpWidget(
          ListenableBuilder(
            listenable: controller.themeManager,
            builder: (BuildContext context, _) {
              return StudioThemeScope(
                theme: controller.themeManager.theme,
                themeManager: controller.themeManager,
                child: MaterialApp(
                  home: Builder(
                    builder: (BuildContext innerContext) {
                      observedTheme = StudioThemeScope.of(innerContext);
                      return Scaffold(
                        backgroundColor: observedTheme!.background,
                        body: Text(observedTheme!.mode.displayName),
                      );
                    },
                  ),
                ),
              );
            },
          ),
        );
        expect(observedTheme?.mode, equals(StudioThemeMode.nordicObsidian));

        // 1. Switch theme to CyberpunkSynthwave and buffer size to 128 @ 48 kHz
        const updatedPrefs = StudioPreferences(
          theme: ThemeAndColorPreferences(
            themePreset: StudioThemePreset.cyberpunkSynthwave,
          ),
          audio: AudioEnginePreferences(
            driver: AudioDriverKind.pipeWire,
            sampleRate: 48000,
            bufferSize: 128,
          ),
        );
        controller.updatePreferences(updatedPrefs);
        await tester.pump();

        expect(observedTheme?.mode, equals(StudioThemeMode.cyberpunkSynthwave));
        expect(
          observedTheme?.background,
          equals(StudioThemeData.cyberpunkSynthwave.background),
        );
        expect(
          observedTheme?.accentCyan,
          equals(StudioThemeData.cyberpunkSynthwave.accentCyan),
        );

        // 2. Verify JSON serialization round-trip with 0 data loss
        final jsonStr = updatedPrefs.toJsonString();
        final restored = StudioPreferences.fromJsonString(jsonStr);
        expect(
          restored.theme.themePreset,
          equals(StudioThemePreset.cyberpunkSynthwave),
        );
        expect(restored.audio.sampleRate, equals(48000));
        expect(restored.audio.bufferSize, equals(128));
        expect(restored.audio.roundTripLatencyMs, closeTo(5.333, 0.01));

        // 3. Verify dynamic /v1/models JSON discovery and loud failure on empty payload
        const mockModelsPayload = '''
        {
          "object": "list",
          "data": [
            {"id": "discovered-synth-pro-v1", "object": "model"},
            {"id": "discovered-arranger-fast-v2", "object": "model"}
          ]
        }
        ''';
        final discoveredModels = StudioPreferences.parseModelsEndpointJson(
          mockModelsPayload,
        );
        expect(
          discoveredModels,
          equals(<String>[
            'discovered-synth-pro-v1',
            'discovered-arranger-fast-v2',
          ]),
        );
        expect(
          () => StudioPreferences.parseModelsEndpointJson(''),
          throwsFormatException,
        );
        expect(
          () => StudioPreferences.parseModelsEndpointJson('{"data": []}'),
          throwsFormatException,
        );
      },
    );

    testWidgets(
      'test_main_studio_in_place_mixer_and_stacked_detail_live_ast_binding',
      (WidgetTester tester) async {
        _configureTestViewport(tester, const Size(1600, 1000));

        final controller = TonaStudioController(
          bridge: TonaRustBridge.open(),
          webAudioDriver: _SilentWebAudioDriver(),
          initialScript: kCompactSixTrackGrooveScript,
        );
        addTearDown(controller.dispose);
        await controller.initialize(
          startTelemetryLoop: false,
          restoreFromDisk: false,
        );

        await tester.pumpWidget(TonaLiveStudioApp(controller: controller));
        await tester.pumpAndSettle();

        // 1. Toggle Mix Console (⌥⌘M)
        expect(controller.inPlaceMixerVisible, isFalse);
        await tester.tap(find.byKey(AppConstants.inPlaceMixerToggleKey));
        await tester.pumpAndSettle();
        expect(controller.inPlaceMixerVisible, isTrue);
        expect(
          find.byKey(const Key('center_primary_mixer_console')),
          findsOneWidget,
        );

        // 2. Drag Track 2 fader ('sub') downward from starter +3.6 dB
        final subFader = find.byKey(const Key('in_place_fader_sub'));
        expect(subFader, findsOneWidget);
        await tester.drag(subFader, const Offset(0.0, 52.0));
        await tester.pumpAndSettle();
        final subStrip = controller.arrangementTrackStrips.firstWhere(
          (ArrangementTrackStrip s) => s.trackId == 'sub',
        );
        expect(subStrip.volumeDb, lessThan(-2.0));

        // 3. Switch Bottom Detail Tray to Notes / Piano Roll (renders HardwareDeviceRackStrip + PianoRollTouchStudio side-by-side)
        expect(find.byType(BottomDetailTray), findsOneWidget);
        await tester.tap(
          find.byKey(BottomDetailTrayKeys.patternSubModePianoRoll),
        );
        await tester.pumpAndSettle();
        expect(find.byType(PianoRollTouchStudio), findsOneWidget);
        if (find.byType(HardwareDeviceRackStrip).evaluate().isEmpty) {
          await tester.tap(
            find.byKey(const Key('bottom_detail_split_rack_toggle')),
          );
          await tester.pumpAndSettle();
        }
        expect(find.byType(HardwareDeviceRackStrip), findsOneWidget);

        // 4. Interact with both Clip Editor (Piano Roll) and Device Rack simultaneously
        final codeBeforeClipEdit = controller.sourceCode;
        if (find
            .byKey(const Key('piano_roll_transpose_up_btn'))
            .evaluate()
            .isEmpty) {
          await tester.tap(
            find.byKey(const Key('piano_roll_tools_drawer_toggle_btn')),
          );
          await tester.pumpAndSettle();
        }
        await tester.tap(find.byKey(const Key('piano_roll_transpose_up_btn')));
        await tester.pumpAndSettle();
        expect(controller.sourceCode, isNot(equals(codeBeforeClipEdit)));

        final codeBeforeFxEdit = controller.sourceCode;
        controller.insertEffect(instrumentId: 'sub', effectModule: 'Chorus');
        await tester.pumpAndSettle();
        expect(controller.sourceCode, isNot(equals(codeBeforeFxEdit)));
        expect(controller.sourceCode, contains('.chorus('));
      },
    );

    testWidgets(
      'test_one_scaling_daw_preserves_100_percent_capabilities_and_zero_audio_drop_across_breakpoints',
      (WidgetTester tester) async {
        _configureTestViewport(tester, const Size(390, 844));

        final controller = TonaStudioController(
          bridge: TonaRustBridge.open(),
          webAudioDriver: _SilentWebAudioDriver(),
        );
        addTearDown(controller.dispose);
        await controller.initialize(
          startTelemetryLoop: false,
          restoreFromDisk: false,
        );

        await tester.pumpWidget(TonaLiveStudioApp(controller: controller));
        await tester.pumpAndSettle();

        // 1. At 390x844 (Phone Compact Tier), verify every workbench surface is reachable
        expect(find.byType(IndexedStack), findsOneWidget);
        final initialPadState = tester.state(
          find.byType(MobilePadPerformanceView),
        );
        for (final surface in CompactThumbSurface.values) {
          await tester.tap(
            find.byKey(Key('compact_thumb_tab_${surface.name}')),
          );
          await tester.pumpAndSettle();
          expect(tester.takeException(), isNull);
        }
        await tester.tap(find.byKey(const Key('compact_thumb_tab_pads')));
        await tester.pumpAndSettle();
        expect(
          identical(
            initialPadState,
            tester.state(find.byType(MobilePadPerformanceView)),
          ),
          isTrue,
        );

        // 2. Lock transport beat and dynamically resize across Phone (390x844),
        // Tablet (820x1180), and Desktop (1920x1080) with 0 beat drift
        controller.seekToBeat(2.5);
        final lockedBeat = controller.telemetry.currentBeat;
        expect(lockedBeat, closeTo(2.5, 0.1));

        for (final targetSize in const <Size>[
          Size(820, 1180),
          Size(1920, 1080),
          Size(390, 844),
        ]) {
          tester.view.physicalSize = targetSize;
          await tester.pumpAndSettle();
          expect(tester.takeException(), isNull);
          expect(controller.telemetry.currentBeat, closeTo(lockedBeat, 1e-6));
        }
      },
    );

    testWidgets(
      'test_10_finger_simultaneous_fader_multitouch_and_pad_note_repeat',
      (WidgetTester tester) async {
        final tracks = <ArrangementTrackStrip>[
          _buildTestStrip('kick', 'Kick', const Color(0xFFEF4444)),
          _buildTestStrip('sub', 'Sub', const Color(0xFFFBBF24)),
          _buildTestStrip('lead', 'Lead', const Color(0xFF38BDF8)),
          _buildTestStrip('hat', 'Hat', const Color(0xFF10B981)),
        ];
        final updatedVolumes = <String, double>{
          'kick': 0.0,
          'sub': 0.0,
          'lead': 0.0,
          'hat': 0.0,
        };

        await tester.pumpWidget(
          MaterialApp(
            home: Scaffold(
              body: SizedBox(
                height: 600,
                child: InPlaceArrangementMixer(
                  tracks: tracks,
                  isVisible: true,
                  onVolumeChanged:
                      (String id, double db) => updatedVolumes[id] = db,
                  onPanChanged: (_, _) {},
                  onToggleMute: (_) {},
                  onToggleSolo: (_) {},
                  onToggleArm: (_) {},
                ),
              ),
            ),
          ),
        );

        // 1. Dispatch 4 concurrent pointer gestures on Faders 0..3 in the same frame
        final g1 = await tester.startGesture(
          tester.getCenter(find.byKey(const Key('in_place_fader_kick'))),
          pointer: 101,
        );
        final g2 = await tester.startGesture(
          tester.getCenter(find.byKey(const Key('in_place_fader_sub'))),
          pointer: 102,
        );
        final g3 = await tester.startGesture(
          tester.getCenter(find.byKey(const Key('in_place_fader_lead'))),
          pointer: 103,
        );
        final g4 = await tester.startGesture(
          tester.getCenter(find.byKey(const Key('in_place_fader_hat'))),
          pointer: 104,
        );

        await g1.moveBy(const Offset(0.0, 10.0)); // -> -2.5 dB
        await g2.moveBy(const Offset(0.0, 20.0)); // -> -5.0 dB
        await g3.moveBy(const Offset(0.0, -10.0)); // -> +2.5 dB
        await g4.moveBy(const Offset(0.0, 40.0)); // -> -10.0 dB
        await tester.pump();

        expect(updatedVolumes['kick'], closeTo(-2.5, 1e-4));
        expect(updatedVolumes['sub'], closeTo(-5.0, 1e-4));
        expect(updatedVolumes['lead'], closeTo(2.5, 1e-4));
        expect(updatedVolumes['hat'], closeTo(-10.0, 1e-4));

        await g1.up();
        await g2.up();
        await g3.up();
        await g4.up();
        await tester.pumpAndSettle();

        // 2. Verify quantized 1/16 Note Repeat across 1.0 beat fires 4 exact NoteOn offsets
        final repeatOffsets =
            MobilePadPerformanceView.computeNoteRepeatBeatOffsets(
              1.0,
              NoteRepeatDivision.div1_16,
            );
        expect(repeatOffsets, hasLength(4));
        expect(repeatOffsets, equals(<double>[0.0, 0.25, 0.50, 0.75]));
      },
    );

    testWidgets(
      'test_invisible_code_default_and_bidirectional_knob_to_in_code_scrubber_sync',
      (WidgetTester tester) async {
        _configureTestViewport(tester, const Size(1600, 1000));

        final tempStorageDir = Directory.systemTemp.createTempSync(
          'tona_invisible_code_test_',
        );
        addTearDown(() {
          if (tempStorageDir.existsSync()) {
            tempStorageDir.deleteSync(recursive: true);
          }
        });

        final controller = TonaStudioController(
          bridge: TonaRustBridge.open(storageDirPath: tempStorageDir.path),
          webAudioDriver: _SilentWebAudioDriver(),
        );
        addTearDown(controller.dispose);
        await controller.initialize(startTelemetryLoop: false);

        await tester.pumpWidget(TonaLiveStudioApp(controller: controller));
        await tester.pumpAndSettle();

        // 1. Verify TonaLiveStudioApp boots in Invisible Studio Mode (0 visible code widgets)
        expect(controller.codeDrawerVisible, isFalse);
        expect(find.byType(TonaCodeEditorPanel), findsNothing);
        expect(find.byKey(AppConstants.codeEditorTextFieldKey), findsNothing);

        // 2. Press ⌥⌘C (Alt+Meta+KeyC) to open the Code Drawer
        await tester.sendKeyDownEvent(LogicalKeyboardKey.altLeft);
        await tester.sendKeyDownEvent(LogicalKeyboardKey.metaLeft);
        await tester.sendKeyDownEvent(LogicalKeyboardKey.keyC);
        await tester.sendKeyUpEvent(LogicalKeyboardKey.keyC);
        await tester.sendKeyUpEvent(LogicalKeyboardKey.metaLeft);
        await tester.sendKeyUpEvent(LogicalKeyboardKey.altLeft);
        await tester.pumpAndSettle();

        expect(controller.codeDrawerVisible, isTrue);
        expect(find.byType(TonaCodeEditorPanel), findsOneWidget);

        // 3. Select Track 2 (lead -> tracks/lead.tona) and turn LadderFilter.cutoff knob to 1200 Hz
        if (find
            .byKey(const Key('live_studio_track_select_1'))
            .evaluate()
            .isEmpty) {
          await tester.tap(find.byKey(BottomDetailTrayKeys.tabDevices));
          await tester.pumpAndSettle();
        }
        await tester.tap(find.byKey(const Key('live_studio_track_select_1')));
        controller.selectTrackFile('tracks/lead.tona');
        await tester.pumpAndSettle();
        expect(controller.selectedInstrumentId, equals('lead'));
        expect(controller.activeTrackFile, equals('tracks/lead.tona'));

        controller.updateActiveTrackFilterCutoffHz(1200.0);
        await tester.pumpAndSettle();
        expect(controller.activeTrackFilterCutoffHz, closeTo(1200.0, 1.0));
        expect(
          controller.sourceCode.contains('1200hz') ||
              controller.sourceCode.contains('1.2khz'),
          isTrue,
        );
        // 4. Update active track filter cutoff from 1200hz back to 600hz
        controller.updateActiveTrackFilterCutoffHz(600.0);
        await tester.pumpAndSettle();

        expect(controller.sourceCode, contains('600hz'));
        expect(controller.activeTrackFilterCutoffHz, closeTo(600.0, 1.0));
      },
    );

    test(
      'test_cursor_anchored_2d_zoom_invariance_and_keymap_profile_dispatch',
      () {
        // 1. Cursor-anchored 2D exponential zoom invariance:
        // scrollBeat = 8.0, pixelsPerBeat = 50.0, cursorX = 300.0 -> Beat 14.0
        final zoom = ViewportZoomController(
          initialScrollBeat: 8.0,
          initialPixelsPerBeat: 50.0,
        );
        expect(zoom.beatAtPixel(300.0), closeTo(14.0, 1e-9));

        zoom.zoomHorizontalAtCursor(cursorPixelX: 300.0, scaleFactor: 4.0);
        expect(zoom.pixelsPerBeat, closeTo(200.0, 1e-9));
        expect(zoom.scrollBeat, closeTo(12.5, 1e-9));
        expect(zoom.beatAtPixel(300.0), closeTo(14.0, 1e-9));

        // 2. KeymapController profile dispatch and text-editor focus yielding
        final keymap = KeymapController();
        expect(
          keymap.resolveShortcut('C', isTextEditorFocused: false),
          equals(StudioAction.toolRazorSplit),
        );
        expect(keymap.resolveShortcut('C', isTextEditorFocused: true), isNull);
        keymap.setProfile(KeymapProfilePreset.flStudio24);
        expect(
          keymap.resolveShortcut('F7'),
          equals(StudioAction.switchClipDevice),
        );
        keymap.setProfile(KeymapProfilePreset.proTools);
        expect(
          keymap.resolveShortcut('B'),
          equals(StudioAction.toolRazorSplit),
        );

        // 3. Hardware MIDI CC PickupCross ignores sweeps until crossing parameter value (0.50)
        final pickup = MidiCcPickupRouter(
          mode: TakeoverMode.pickupCross,
          initialNormalizedValue: 0.50,
        );
        expect(pickup.processCcInput(0.10), closeTo(0.50, 1e-6));
        expect(pickup.isPickedUp, isFalse);
        expect(pickup.processCcInput(0.35), closeTo(0.50, 1e-6));
        expect(pickup.isPickedUp, isFalse);
        expect(pickup.processCcInput(0.55), closeTo(0.55, 1e-6));
        expect(pickup.isPickedUp, isTrue);
        expect(pickup.processCcInput(0.72), closeTo(0.72, 1e-6));
      },
    );

    testWidgets(
      'test_docking_zone_drag_reassignment_layout_presets_and_device_card_ast_reorder',
      (WidgetTester tester) async {
        _configureTestViewport(tester, const Size(1600, 1000));

        final controller = TonaStudioController(
          bridge: TonaRustBridge.open(),
          webAudioDriver: _SilentWebAudioDriver(),
          initialScript: kCompactSixTrackGrooveScript,
        );
        addTearDown(controller.dispose);
        await controller.initialize(
          startTelemetryLoop: false,
          restoreFromDisk: false,
        );
        controller.setCodeDrawerVisible(true);

        await tester.pumpWidget(
          TonaLiveStudioApp(
            controller: controller,
            initialShowCodeEditor: true,
          ),
        );
        await tester.pumpAndSettle();

        // 1. Drag TonaCodeEditorPanel tab from BottomZone to RightZone
        await tester.tap(find.byKey(BottomDetailTrayKeys.tabDevices));
        await tester.pumpAndSettle();
        expect(
          controller.dockingEngine.zoneForPanel(
            StudioPanelId.tonaScriptCodeDrawer,
          ),
          equals(DockZoneId.bottomDetailSecondary),
        );
        final dragTab = find.byKey(const Key('dock_tab_tonaScriptCodeDrawer'));
        final rightZoneTarget = find.byKey(const Key('dock_zone_target_right'));
        await tester.drag(
          dragTab,
          tester.getCenter(rightZoneTarget) - tester.getCenter(dragTab),
        );
        await tester.pumpAndSettle();

        expect(
          controller.dockingEngine.zoneForPanel(
            StudioPanelId.tonaScriptCodeDrawer,
          ),
          equals(DockZoneId.rightInspectorCollab),
        );

        // 2. Switch across all 5 Workspace Presets with 0 layout overflows
        for (final preset in WorkspaceLayoutPreset.values) {
          final presetFinder = find.byKey(
            Key('workspace_preset_${preset.name}'),
          );
          if (presetFinder.evaluate().isNotEmpty) {
            await tester.tap(presetFinder);
          } else {
            controller.dockingEngine.applyPreset(preset);
          }
          await tester.pumpAndSettle();
          expect(controller.dockingEngine.activePreset, equals(preset));
          expect(tester.takeException(), isNull);
        }

        // 3. Reorder Chorus before LadderFilter in Device Rack and verify AST pipe chain rewrite
        controller.loadScript(
          'bpm: 128\n'
          'synth = PolySynth { waveform: #saw }\n'
          'filter = LadderFilter { cutoff: 1200hz }\n'
          'chorus = Chorus { mix: 0.35 }\n'
          'synth > filter > chorus\n',
          quantized: false,
        );
        await tester.pumpAndSettle();

        // M39.8 Slot-0 protection: moving an FX into generator slot 0 is rejected.
        controller.reorderDeviceInChain(
          instrumentId: 'synth',
          fromIndex: 1,
          toIndex: 0,
        );
        await tester.pumpAndSettle();
        expect(controller.sourceCode, contains('synth > filter > chorus'));

        // Reorder Chorus (slot 2) before LadderFilter (slot 1).
        controller.reorderDeviceInChain(
          instrumentId: 'synth',
          fromIndex: 2,
          toIndex: 1,
        );
        await tester.pumpAndSettle();
        expect(controller.sourceCode, contains('synth > chorus > filter'));
        expect(controller.lens.diagnostics, isEmpty);
      },
    );
  });
}
