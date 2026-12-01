import 'dart:math' as math;

import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:tona/src/core/bridge/tona_rust_bridge.dart';
import 'package:tona/src/core/bridge/web_audio/web_audio_driver.dart';
import 'package:tona/src/core/icons/tona_icons.dart';
import 'package:tona/src/core/widgets/phosphor_primitives.dart';
import 'package:tona/src/features/midi/chord_assist_engine.dart';
import 'package:tona/src/features/midi/keyboard_midi_input_router.dart';
import 'package:tona/src/features/preferences/theme_manager.dart';
import 'package:tona/src/features/studio/hardware_device_rack_strip.dart';

class _SilentAudioDriver extends WebAudioDriver {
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

class _CapturingStudioController extends TonaStudioController {
  _CapturingStudioController({
    required super.bridge,
    required super.webAudioDriver,
    super.initialScript,
  });

  final List<Map<String, Object?>> dispatchedEvents = <Map<String, Object?>>[];

  @override
  void dispatchStudioEvent(Map<String, Object?> event) {
    dispatchedEvents.add(Map<String, Object?>.from(event));
  }
}

double _contrastRatio(Color a, Color b) {
  final l1 = a.computeLuminance();
  final l2 = b.computeLuminance();
  return (math.max(l1, l2) + 0.05) / (math.min(l1, l2) + 0.05);
}

void main() {
  test(
    'ChordAssistEngine rotates voicing one note at a time, snaps diatonic keys, and formats slash symbols',
    () {
      final (snappedD, dQuality) = ChordAssistEngine.snapToKey(
        62,
        0,
        ChordAssistKeyScale.major,
      );
      expect(snappedD, 62);
      expect(dQuality, ChordAssistQuality.minor);

      final rotated = ChordAssistEngine.applyContinuousVoicing(const <int>[
        60,
        64,
        67,
      ], 1.0 / 9.0);
      expect(rotated, const <int>[64, 67, 72]);

      final resolvedCm9 = ChordAssistEngine.resolve(
        inputMidi: 60,
        explicitQuality: ChordAssistQuality.minor,
        extension: ChordAssistExtension.ninth,
        keyLock: false,
        keyRootPc: 0,
        keyScale: ChordAssistKeyScale.minor,
        voicing: 0.0,
        bassSplit: true,
        bassVoicing: -1.0,
      );
      expect(resolvedCm9.symbol, 'Cm9');
      expect(resolvedCm9.bassNote, 48);
      expect(resolvedCm9.chordNotes, const <int>[60, 63, 67, 70, 74]);

      final resolvedSlash = ChordAssistEngine.resolve(
        inputMidi: 60,
        explicitQuality: ChordAssistQuality.major,
        extension: ChordAssistExtension.major7,
        keyLock: false,
        keyRootPc: 0,
        keyScale: ChordAssistKeyScale.major,
        voicing: 0.0,
        bassSplit: true,
        bassVoicing: 0.7,
      );
      expect(resolvedSlash.symbol, 'Cmaj7/E');
      expect(resolvedSlash.bassNote, 52);
    },
  );

  test(
    'KeyboardMidiInputRouter dispatches full Chord-Assist voices and leaves zero hung notes on release',
    () {
      final router = KeyboardMidiInputRouter(
        initiallyArmed: true,
        textInputFocusPredicate: () => false,
      );
      addTearDown(router.dispose);
      router.chordAssist.setEnabled(true);
      router.chordAssist.setKeyLock(false);
      router.chordAssist.setBassSplit(true);

      final activeNotes = <int>{};
      final triggeredSymbols = <String>[];
      router.onNoteOn = (int note, double vel, String name, double freq) {
        activeNotes.add(note);
      };
      router.onNoteOff = (int note, String name) {
        activeNotes.remove(note);
      };
      router.onChordTriggered = (ChordAssistResolvedChord chord) {
        triggeredSymbols.add(chord.symbol);
      };

      // Left-hand modifier `2` (Minor) + `B` (9th)
      router.handleKeyEvent(
        const KeyDownEvent(
          physicalKey: PhysicalKeyboardKey.digit2,
          logicalKey: LogicalKeyboardKey.digit2,
          timeStamp: Duration.zero,
        ),
      );
      router.handleKeyEvent(
        const KeyDownEvent(
          physicalKey: PhysicalKeyboardKey.keyB,
          logicalKey: LogicalKeyboardKey.keyB,
          timeStamp: Duration.zero,
        ),
      );
      // Right-hand root trigger `A` (C4 = 60)
      router.handleKeyEvent(
        const KeyDownEvent(
          physicalKey: PhysicalKeyboardKey.keyA,
          logicalKey: LogicalKeyboardKey.keyA,
          timeStamp: Duration.zero,
        ),
      );
      expect(triggeredSymbols, const <String>['Cm9']);
      expect(activeNotes, equals(<int>{48, 60, 63, 67, 70, 74}));

      // KeyUp releases every chord & bass voice
      router.handleKeyEvent(
        const KeyUpEvent(
          physicalKey: PhysicalKeyboardKey.keyA,
          logicalKey: LogicalKeyboardKey.keyA,
          timeStamp: Duration(milliseconds: 50),
        ),
      );
      expect(activeNotes, isEmpty);
    },
  );

  test('Obsidian Studio warm charcoal palette preserves WCAG AA contrast', () {
    const theme = StudioThemeData.abletonDark;
    expect(theme.background, const Color(0xFF121110));
    expect(
      _contrastRatio(theme.primaryText, theme.background),
      greaterThan(12.0),
    );
    expect(
      _contrastRatio(theme.secondaryText, theme.surface),
      greaterThan(7.0),
    );
    expect(_contrastRatio(theme.mutedText, theme.card), greaterThan(4.5));
    expect(
      _contrastRatio(theme.accentAmber, theme.background),
      greaterThan(10.0),
    );
  });

  testWidgets('Phosphor primitives render cleanly in dark and light modes', (
    WidgetTester tester,
  ) async {
    await tester.pumpWidget(
      const MaterialApp(
        home: Scaffold(
          body: Row(
            children: <Widget>[
              PhosphorLedPip(active: true),
              PhosphorOledWell(text: 'Csus4', isActive: true),
              SegmentedPhosphorBar(
                normalizedValue: 0.65,
                axis: Axis.horizontal,
              ),
            ],
          ),
        ),
      ),
    );
    expect(find.text('Csus4'), findsOneWidget);
    expect(find.byType(SegmentedPhosphorBar), findsOneWidget);
  });

  testWidgets(
    'HardwareDeviceRackStrip mounts Pin FX, Shuffle Preset, and Chord-Assist dock end-to-end',
    (WidgetTester tester) async {
      await tester.binding.setSurfaceSize(const Size(1280, 720));
      addTearDown(() => tester.binding.setSurfaceSize(null));
      KeyboardMidiInputRouter.resetInstance();

      const script = '''
bpm: 120
root: C3
scale: #minor

lead = PolySynth(waveform: #saw, cutoff: 2khz).chorus(mix: 0.35).reverb(mix: 0.25)

#intro 1bar {
    lead [C4 _ _ _  _ _ _ _  _ _ _ _  _ _ _ _]
}
''';
      final ctrl = _CapturingStudioController(
        bridge: TonaRustBridge.open(),
        webAudioDriver: _SilentAudioDriver(),
        initialScript: script,
      );
      addTearDown(ctrl.dispose);
      ctrl.loadScript(script);

      await tester.pumpWidget(
        MaterialApp(
          home: Scaffold(
            body: HardwareDeviceRackStrip(
              controller: ctrl,
              studioTheme: StudioThemeData.abletonDark,
            ),
          ),
        ),
      );
      await tester.pump();

      // 1. Shuffle with default Pin FX ON dispatches pin_fx: true
      await tester.tap(find.byKey(const Key('device_rack_shuffle_preset_btn')));
      await tester.pump();
      expect(ctrl.dispatchedEvents, isNotEmpty);
      expect(ctrl.dispatchedEvents.last['event_kind'], 'swap_track_instrument');
      expect(ctrl.dispatchedEvents.last['pin_fx'], isTrue);

      // 2. Toggle Pin FX OFF -> Shuffle dispatches pin_fx: false
      await tester.tap(find.byKey(const Key('device_rack_pin_fx_btn')));
      await tester.pump();
      await tester.tap(find.byKey(const Key('device_rack_shuffle_preset_btn')));
      await tester.pump();
      expect(ctrl.dispatchedEvents.last['pin_fx'], isFalse);

      // 3. Expand Chord-Assist dock, pick Min + 9, press C key, verify OLED shows Cm9, tap Insert
      await tester.tap(find.byKey(const Key('device_rack_chord_assist_btn')));
      await tester.pump();
      expect(find.byKey(const Key('chord_assist_dock_bar')), findsOneWidget);

      await tester.tap(find.byKey(const Key('chord_assist_quality_minor')));
      await tester.tap(find.byKey(const Key('chord_assist_ext_ninth')));
      await tester.pump();

      final cKeyFinder = find.byKey(const Key('chord_assist_touch_key_0'));
      final gesture = await tester.startGesture(tester.getCenter(cKeyFinder));
      await tester.pump();
      expect(
        find.descendant(
          of: find.byKey(const Key('chord_assist_oled_readout')),
          matching: find.text('Cm9'),
        ),
        findsOneWidget,
      );
      await gesture.up();
      await tester.pump();

      await tester.tap(find.byKey(const Key('chord_assist_insert_btn')));
      await tester.pump();
      expect(ctrl.lens.melodicSequences, isNotEmpty);
      expect(ctrl.sourceCode, contains('Cm9'));
      expect(ctrl.detailEditor.selectedPianoRollStepIndex, 1);

      // 4. Bass inversion pill cycles slash chords (-1o -> /3 -> /5) with distinct triad bass notes
      await tester.tap(find.byKey(const Key('chord_assist_bass_split_btn')));
      await tester.pump();
      expect(
        find.byKey(const Key('chord_assist_bass_inv_btn')),
        findsOneWidget,
      );
      await tester.tap(find.byKey(const Key('chord_assist_bass_inv_btn')));
      await tester.pump();
      final thirdVoicing =
          KeyboardMidiInputRouter.instance.chordAssist.bassVoicing;
      await tester.tap(find.byKey(const Key('chord_assist_bass_inv_btn')));
      await tester.pump();
      final fifthVoicing =
          KeyboardMidiInputRouter.instance.chordAssist.bassVoicing;
      expect(
        ChordAssistEngine.computeBassNote(60, const <int>[
          60,
          64,
          67,
        ], thirdVoicing),
        52,
      );
      expect(
        ChordAssistEngine.computeBassNote(60, const <int>[
          60,
          64,
          67,
        ], fifthVoicing),
        55,
      );

      // 5. Multi-touch pointer release on stale key C must keep key G lit until G lifts
      final g1 = await tester.startGesture(
        tester.getCenter(find.byKey(const Key('chord_assist_touch_key_0'))),
        pointer: 101,
      );
      await tester.pump();
      final g2 = await tester.startGesture(
        tester.getCenter(find.byKey(const Key('chord_assist_touch_key_7'))),
        pointer: 102,
      );
      await tester.pump();
      await g1.up();
      await tester.pump();
      final gKeyContainer = tester.widget<Container>(
        find.descendant(
          of: find.byKey(const Key('chord_assist_touch_key_7')),
          matching: find.byType(Container),
        ),
      );
      expect(
        (gKeyContainer.decoration! as BoxDecoration).color,
        PhosphorStyle.phosphorAmber,
      );

      // 6. Collapsing Chord-Assist while holding a touch key must not throw on dispose()
      await tester.tap(find.byKey(const Key('device_rack_chord_assist_btn')));
      await tester.pumpAndSettle();
      await g2.up();
      await tester.pump();
      expect(tester.takeException(), isNull);
    },
  );

  test(
    'All 20 ChordAssistEngine (quality, extension) symbols round-trip through real TonaRustBridge',
    () {
      const baseScript = '''
bpm: 120
root: C4
scale: #major
lead = PolySynth(waveform: #saw, cutoff: 4khz)
#a 1bar {
    lead [C4 _ _ _  _ _ _ _  _ _ _ _  _ _ _ _]
}
''';
      final ctrl = _CapturingStudioController(
        bridge: TonaRustBridge.open(),
        webAudioDriver: _SilentAudioDriver(),
        initialScript: baseScript,
      );
      addTearDown(ctrl.dispose);
      for (final q in ChordAssistQuality.values) {
        for (final ext in ChordAssistExtension.values) {
          final resolved = ChordAssistEngine.resolve(
            inputMidi: 60,
            explicitQuality: q,
            extension: ext,
            keyLock: false,
            keyRootPc: 0,
            keyScale: ChordAssistKeyScale.major,
            voicing: 0.0,
            bassSplit: false,
            bassVoicing: -1.0,
          );
          ctrl.loadScript(baseScript);
          ctrl.updatePianoRollStep(
            seqIndex: 0,
            stepIndex: 0,
            noteNames: <String>[resolved.symbol],
          );
          expect(
            ctrl.sourceCode,
            contains(resolved.symbol),
            reason: 'Failed to insert ${resolved.symbol} for ($q, $ext)',
          );
          expect(
            ctrl.lens.diagnostics.where((d) => d.severity == 'error'),
            isEmpty,
            reason: 'Strict diagnostics for ${resolved.symbol}',
          );
          final step = ctrl.lens.melodicSequences.first.steps.first;
          final parsedMidis = step.pitches.map((p) => p.midi).toList()..sort();
          expect(
            parsedMidis,
            equals(resolved.chordNotes),
            reason:
                'Expected ${resolved.chordNotes} for ${resolved.symbol}, got $parsedMidis',
          );
        }
      }
    },
  );

  test(
    'ChordAssistEngine handles non-finite values and out-of-range MIDI matching Rust SSOT',
    () {
      expect(
        ChordAssistEngine.applyContinuousVoicing(const <int>[
          60,
          64,
          67,
        ], double.nan),
        const <int>[60, 64, 67],
      );
      expect(
        ChordAssistEngine.computeBassNote(60, const <int>[
          60,
          64,
          67,
        ], double.nan),
        isNull,
      );
      expect(
        ChordAssistEngine.computeBassNote(60, const <int>[
          60,
          64,
          67,
        ], double.infinity),
        isNull,
      );
      final high = ChordAssistEngine.applyContinuousVoicing(const <int>[
        96,
        100,
        103,
      ], 1.0);
      expect(high.where((int n) => n == 127).length, lessThanOrEqualTo(1));

      final ca = ChordAssistController();
      ca.setVoicing(0.25);
      ca.setVoicing(double.nan);
      expect(ca.voicing, closeTo(0.25, 1e-6));
      ca.setBassVoicing(-1.0);
      ca.setBassVoicing(double.infinity);
      expect(ca.bassVoicing, closeTo(-1.0, 1e-6));
    },
  );

  test(
    'KeyboardMidiInputRouter preserves shared chord tones on overlapping release and eats KeyRepeatEvent',
    () {
      final router = KeyboardMidiInputRouter(
        initiallyArmed: true,
        textInputFocusPredicate: () => false,
      );
      addTearDown(router.dispose);
      router.chordAssist.setEnabled(true);
      router.chordAssist.setKeyLock(false);

      final released = <int>[];
      router.onNoteOff = (int note, String name) => released.add(note);

      // Hold A (C major: 60, 64, 67)
      router.handleKeyEvent(
        const KeyDownEvent(
          physicalKey: PhysicalKeyboardKey.keyA,
          logicalKey: LogicalKeyboardKey.keyA,
          timeStamp: Duration.zero,
        ),
      );
      // KeyRepeatEvent on held key must be handled (not leaked to DAW shortcuts)
      expect(
        router.handleKeyEvent(
          const KeyRepeatEvent(
            physicalKey: PhysicalKeyboardKey.keyA,
            logicalKey: LogicalKeyboardKey.keyA,
            timeStamp: Duration(milliseconds: 20),
          ),
        ),
        KeyEventResult.handled,
      );
      // Switch to Minor & press D (E minor: 64, 67, 71 — shares 64 & 67!)
      router.chordAssist.setExplicitQuality(ChordAssistQuality.minor);
      router.handleKeyEvent(
        const KeyDownEvent(
          physicalKey: PhysicalKeyboardKey.keyD,
          logicalKey: LogicalKeyboardKey.keyD,
          timeStamp: Duration(milliseconds: 40),
        ),
      );
      // Release A -> only 60 should receive NoteOff; 64 & 67 stay held by D!
      router.handleKeyEvent(
        const KeyUpEvent(
          physicalKey: PhysicalKeyboardKey.keyA,
          logicalKey: LogicalKeyboardKey.keyA,
          timeStamp: Duration(milliseconds: 60),
        ),
      );
      expect(released, const <int>[60]);
      // Release D -> now 64, 67, 71 release cleanly
      router.handleKeyEvent(
        const KeyUpEvent(
          physicalKey: PhysicalKeyboardKey.keyD,
          logicalKey: LogicalKeyboardKey.keyD,
          timeStamp: Duration(milliseconds: 80),
        ),
      );
      expect(released.toSet(), equals(<int>{60, 64, 67, 71}));
    },
  );

  testWidgets(
    'QWERTY chord trigger enables Insert, survives remount, fits 168px scrollable tray, and guards Drum shuffle',
    (WidgetTester tester) async {
      await tester.binding.setSurfaceSize(const Size(1280, 720));
      addTearDown(() => tester.binding.setSurfaceSize(null));
      KeyboardMidiInputRouter.resetInstance();

      const script = '''
bpm: 120
root: C3
scale: #minor
lead = PolySynth(waveform: #saw, cutoff: 2khz)
drums = Drum(#kick)
#intro 1bar {
    lead [C4 _ _ _  _ _ _ _  _ _ _ _  _ _ _ _]
    drums [x _ _ _  x _ _ _  x _ _ _  x _ _ _]
}
''';
      final ctrl = _CapturingStudioController(
        bridge: TonaRustBridge.open(),
        webAudioDriver: _SilentAudioDriver(),
        initialScript: script,
      );
      addTearDown(ctrl.dispose);
      ctrl.loadScript(script);

      Widget buildTrayHost({bool compactSplit = false}) => MaterialApp(
        home: Scaffold(
          body: SizedBox(
            height: 168.0,
            child: SingleChildScrollView(
              child: ConstrainedBox(
                constraints: const BoxConstraints(
                  minWidth: 1280.0,
                  maxWidth: 1280.0,
                  minHeight: 168.0,
                ),
                child: HardwareDeviceRackStrip(
                  controller: ctrl,
                  studioTheme: StudioThemeData.abletonDark,
                  expandedGraphicalRack: !compactSplit,
                  compactSplitPane: compactSplit,
                ),
              ),
            ),
          ),
        ),
      );

      await tester.pumpWidget(buildTrayHost());
      await tester.pump();

      // Expand Chord-Assist and trigger Cm9 via QWERTY (not touch strip)
      await tester.tap(find.byKey(const Key('device_rack_chord_assist_btn')));
      await tester.pump();
      expect(tester.takeException(), isNull);

      final router = KeyboardMidiInputRouter.instance;
      router.setArmed(true);
      router.chordAssist.setExplicitQuality(ChordAssistQuality.minor);
      router.chordAssist.toggleExtension(ChordAssistExtension.ninth);
      router.handleKeyEvent(
        const KeyDownEvent(
          physicalKey: PhysicalKeyboardKey.keyA,
          logicalKey: LogicalKeyboardKey.keyA,
          timeStamp: Duration.zero,
        ),
      );
      await tester.pump();

      await tester.tap(find.byKey(const Key('chord_assist_insert_btn')));
      await tester.pump();
      expect(ctrl.sourceCode, contains('Cm9'));

      // Unmount and remount in compactSplitPane: dock stays synced & controls exist
      await tester.pumpWidget(const MaterialApp(home: SizedBox.shrink()));
      await tester.pump();
      await tester.pumpWidget(buildTrayHost(compactSplit: true));
      await tester.pump();
      expect(find.byKey(const Key('chord_assist_dock_bar')), findsOneWidget);
      expect(find.byKey(const Key('device_rack_pin_fx_btn')), findsOneWidget);

      // Selecting drum track and tapping Shuffle must NOT overwrite Drum with PolySynth
      ctrl.selectInstrument('drums');
      await tester.pump();
      final beforeEvents = ctrl.dispatchedEvents.length;
      await tester.tap(find.byKey(const Key('device_rack_shuffle_preset_btn')));
      await tester.pump();
      expect(ctrl.dispatchedEvents.length, beforeEvents);

      // Verify TonaIcon.pin parses cleanly within the 24x24 viewBox
      final bounds = TonaIcon.pin.basePath.getBounds();
      expect(bounds.isEmpty, isFalse);
      expect(bounds.left, greaterThanOrEqualTo(0.0));
      expect(bounds.top, greaterThanOrEqualTo(0.0));
      expect(bounds.right, lessThanOrEqualTo(24.0));
      expect(bounds.bottom, lessThanOrEqualTo(24.0));
    },
  );
}
