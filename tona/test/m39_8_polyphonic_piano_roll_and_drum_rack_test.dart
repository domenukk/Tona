import 'dart:io';

import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:tona/main.dart';
import 'package:tona/src/core/bridge/web_audio/web_audio_driver.dart';
import 'package:tona/src/core/view_models/detail_editor_view_model.dart';
import 'package:tona/src/features/browser/browser_models.dart';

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

const String _polyphonicScript = '''
bpm: 120
root: C3
scale: #minor

lead = PolySynth(waveform: #saw)
bass = PolySynth(waveform: #sine)

#main 4bars {
    lead [<C3:4@0.9 Eb3:2@0.52> _ _ _  G3 _ Bb3 _  _ _ _ _  _ _ _ _]
    bass [C2:4 _ _ _  G1:4 _ _ _  _ _ _ _  _ _ _ _]
}
''';

const String _drumRackAndMatrixScript = '''
bpm: 128

kick  = Drum(#kick)
snare = Drum(#snare)
rack  = DrumRack(sample: "analog_kick_909")

#main 8bars {
    kick  [X _ _ _  x _ _ _  X _ _ _  x _ _ _]
    snare [_ _ _ _  X _ _ _  _ _ _ _  X _ _ _]
}
''';

Future<TonaStudioController> _mountStudioApp(
  WidgetTester tester, {
  required String script,
  required StudioWorkbenchTab initialTab,
  bool expandBrowser = false,
}) async {
  tester.view.physicalSize = const Size(1600, 1120);
  tester.view.devicePixelRatio = 1.0;
  addTearDown(() {
    tester.view.resetPhysicalSize();
    tester.view.resetDevicePixelRatio();
  });

  final dir = Directory.systemTemp.createTempSync('tona_m39_8_dart_');
  addTearDown(() {
    if (dir.existsSync()) dir.deleteSync(recursive: true);
  });
  final bridge = TonaRustBridge.open(storageDirPath: dir.path);
  expect(
    bridge.isNativeFfiBound,
    isTrue,
    reason: 'M39.8 Gate S requires real compiled Rust FFI (libtonalang.so)',
  );

  final controller = TonaStudioController(
    bridge: bridge,
    webAudioDriver: _SilentWebAudioDriver(),
    initialScript: script,
    initialIsPlaying: false,
  );
  addTearDown(controller.dispose);
  await controller.initialize(
    startTelemetryLoop: false,
    restoreFromDisk: false,
  );
  controller.loadScript(script, quantized: false);
  controller.selectWorkbenchTab(initialTab);
  controller.dockingEngine.setLeftCollapsed(!expandBrowser);
  controller.dockingEngine.setRightCollapsed(true);
  await tester.pumpWidget(TonaLiveStudioApp(controller: controller));
  await tester.pumpAndSettle();
  return controller;
}

void main() {
  setUpAll(() async {
    TestWidgetsFlutterBinding.ensureInitialized();
    await loadRealTestFonts();
  });

  group(
    'M39.8 Gate S Pillar 1: Mounted TonaLiveStudioApp Polyphonic Piano Roll (100% Rust SSOT)',
    () {
      testWidgets(
        'Overlapping polyphonic notes hold independent durations & velocities via Rust SSOT without clobber',
        (WidgetTester tester) async {
          final controller = await _mountStudioApp(
            tester,
            script: _polyphonicScript,
            initialTab: StudioWorkbenchTab.pianoRoll,
          );

          // Open Piano Roll Tools drawer, then fold to active notes so C3 and Eb3 are directly visible
          await tester.tap(
            find.byKey(const Key('piano_roll_tools_drawer_toggle_btn')),
          );
          await tester.pumpAndSettle();
          await tester.tap(find.byKey(const Key('piano_roll_fold_active_btn')));
          await tester.pumpAndSettle();

          final c3Pill = find.byKey(
            const ValueKey<String>('active_note_pill_0_0_C3'),
          );
          final eb3Pill = find.byKey(
            const ValueKey<String>('active_note_pill_0_0_Eb3'),
          );
          expect(c3Pill, findsOneWidget);
          expect(eb3Pill, findsOneWidget);

          // C3 (:4) MUST be strictly wider (~2x) than overlapping sibling Eb3 (:2) on the same beat!
          final c3W = tester.getSize(c3Pill).width;
          final eb3W = tester.getSize(eb3Pill).width;
          expect(c3W, greaterThan(eb3W * 1.6));

          // Edit ONLY Eb3's duration -> 3 steps & velocity -> 0.65 via Rust SSOT; C3 MUST stay :4@0.9!
          controller.updatePolyphonicPianoRollNoteFields(
            seqIndex: 0,
            stepIndex: 0,
            pitchMidi: 51, // Eb3
            durationSteps: 3.0,
            velocity: 0.65,
          );
          await tester.pumpAndSettle();

          expect(controller.sourceCode, contains('C3:4@0.9'));
          expect(controller.sourceCode, contains('Eb3:3@0.65'));
          expect(controller.lens.diagnostics.where((d) => d.isError), isEmpty);

          // Adding a third overlapping note G3 (:1@0.72) via Rust SSOT preserves both C3 and Eb3!
          controller.upsertPolyphonicPianoRollNote(
            seqIndex: 0,
            stepIndex: 0,
            noteName: 'G3',
            durationSteps: 1.0,
            velocity: 0.72,
            audition: false,
          );
          await tester.pumpAndSettle();

          expect(controller.sourceCode, contains('C3:4@0.9'));
          expect(controller.sourceCode, contains('Eb3:3@0.65'));
          expect(controller.sourceCode, contains('G3@0.72'));
          expect(controller.lens.diagnostics.where((d) => d.isError), isEmpty);
        },
      );

      testWidgets(
        'Triplet grids (1/8T, 1/16T), off-grid micro-timing nudge, and melodic ratchets (*3) via Rust SSOT',
        (WidgetTester tester) async {
          final controller = await _mountStudioApp(
            tester,
            script: _polyphonicScript,
            initialTab: StudioWorkbenchTab.pianoRoll,
          );

          // Open Piano Roll Tools drawer, then switch to 1/8T triplet grid
          await tester.tap(
            find.byKey(const Key('piano_roll_tools_drawer_toggle_btn')),
          );
          await tester.pumpAndSettle();
          // 1. Switch to 1/8T triplet grid
          await tester.tap(find.byKey(const Key('piano_roll_grid_1_8t_btn')));
          await tester.pumpAndSettle();
          expect(controller.sourceCode, contains(']/8t'));
          expect(
            controller.lens.melodicSequences.first.gridDivisionLabel,
            equals('1/8T'),
          );
          expect(find.text('.2t'), findsWidgets);
          expect(controller.lens.diagnostics.where((d) => d.isError), isEmpty);

          // 2. Switch to 1/16T triplet grid
          await tester.tap(find.byKey(const Key('piano_roll_grid_1_16t_btn')));
          await tester.pumpAndSettle();
          expect(controller.sourceCode, contains(']/16t'));
          expect(
            controller.lens.melodicSequences.first.gridDivisionLabel,
            equals('1/16T'),
          );
          expect(controller.lens.diagnostics.where((d) => d.isError), isEmpty);

          // 3. Apply off-grid micro-timing nudge (+0.02 beats -> +10ms at 120 BPM) via Rust SSOT
          controller.selectPianoRollStep(4); // G3
          await tester.tap(find.byKey(const Key('piano_roll_nudge_right_btn')));
          await tester.pumpAndSettle();
          expect(controller.sourceCode, contains('nudge: 0.02'));
          expect(find.text('+10ms'), findsOneWidget);
          expect(controller.lens.diagnostics.where((d) => d.isError), isEmpty);

          // 4. Apply melodic ratchet *3 on selected step via Rust SSOT
          await tester.tap(find.byKey(const Key('piano_roll_ratchet_3_btn')));
          await tester.pumpAndSettle();
          expect(controller.sourceCode, contains('*3'));
          expect(controller.lens.diagnostics.where((d) => d.isError), isEmpty);
        },
      );

      testWidgets(
        'Rubber-band marquee multi-select + group copy/paste/delete + Brush paint via Rust SSOT',
        (WidgetTester tester) async {
          final controller = await _mountStudioApp(
            tester,
            script: _polyphonicScript,
            initialTab: StudioWorkbenchTab.pianoRoll,
          );

          await tester.tap(
            find.byKey(const Key('piano_roll_tools_drawer_toggle_btn')),
          );
          await tester.pumpAndSettle();
          await tester.tap(find.byKey(const Key('piano_roll_fold_active_btn')));
          await tester.pumpAndSettle();

          // 1. Switch to Select tool and rubber-band drag across the pitch grid
          await tester.tap(find.byKey(const Key('piano_roll_select_tool_btn')));
          await tester.pumpAndSettle();

          final marqueeSurface = find.byKey(
            const Key('piano_roll_marquee_surface'),
          );
          expect(marqueeSurface, findsOneWidget);
          final rect = tester.getRect(marqueeSurface);
          final gesture = await tester.startGesture(
            rect.topLeft + const Offset(4, 4),
          );
          await gesture.moveTo(rect.bottomRight - const Offset(4, 4));
          await tester.pump();
          expect(
            find.byKey(const Key('piano_roll_marquee_box')),
            findsOneWidget,
          );
          await gesture.up();
          await tester.pumpAndSettle();

          expect(
            find.byKey(const Key('piano_roll_copy_selection_btn')),
            findsOneWidget,
          );
          expect(
            find.byKey(const Key('piano_roll_delete_selection_btn')),
            findsOneWidget,
          );
          expect(
            find.byKey(const Key('piano_roll_resize_selection_plus_btn')),
            findsOneWidget,
          );

          // 2. Copy selection, move cursor to step 8, Paste selection
          await tester.tap(
            find.byKey(const Key('piano_roll_copy_selection_btn')),
          );
          await tester.pumpAndSettle();
          expect(
            find.byKey(const Key('piano_roll_paste_selection_btn')),
            findsOneWidget,
          );

          controller.selectPianoRollStep(8);
          await tester.tap(
            find.byKey(const Key('piano_roll_paste_selection_btn')),
          );
          await tester.pumpAndSettle();

          // 3. Delete pasted selection -> original notes remain untouched
          await tester.tap(
            find.byKey(const Key('piano_roll_delete_selection_btn')),
          );
          await tester.pumpAndSettle();
          expect(
            find.byKey(const Key('piano_roll_delete_selection_btn')),
            findsNothing,
          );
          expect(controller.sourceCode, contains('C3:4@0.9'));
          expect(controller.lens.diagnostics.where((d) => d.isError), isEmpty);

          // 4. Switch to Brush tool and drag across grid to paint smoothly via Rust SSOT
          await tester.tap(find.byKey(const Key('piano_roll_brush_tool_btn')));
          await tester.pumpAndSettle();
          final brushSurface = find.byKey(
            const Key('piano_roll_brush_surface'),
          );
          expect(brushSurface, findsOneWidget);
          final bRect = tester.getRect(brushSurface);
          final bGesture = await tester.startGesture(
            Offset(bRect.left + bRect.width * 0.65, bRect.top + 16.0),
          );
          await bGesture.moveTo(
            Offset(bRect.left + bRect.width * 0.85, bRect.top + 16.0),
          );
          await bGesture.up();
          await tester.pumpAndSettle();

          final seqAfterBrush = controller.lens.melodicSequences.first;
          final paintedCount =
              seqAfterBrush.steps
                  .skip(9)
                  .where((s) => !s.isRest && !s.isTie)
                  .length;
          expect(paintedCount, greaterThanOrEqualTo(1));
          expect(controller.lens.diagnostics.where((d) => d.isError), isEmpty);
        },
      );

      testWidgets(
        'Unquantized Overdub vs Replace MIDI recording + Timed Retroactive Capture via Rust SSOT',
        (WidgetTester tester) async {
          final controller = await _mountStudioApp(
            tester,
            script: _polyphonicScript,
            initialTab: StudioWorkbenchTab.pianoRoll,
          );
          controller.selectInstrument('lead');
          await tester.pumpAndSettle();

          // Open Piano Roll Tools drawer, then toggle Quantize OFF (Unquantized) in Overdub mode
          await tester.tap(
            find.byKey(const Key('piano_roll_tools_drawer_toggle_btn')),
          );
          await tester.pumpAndSettle();
          // 1. Toggle Quantize OFF (Unquantized) in Overdub mode
          await tester.tap(
            find.byKey(const Key('piano_roll_record_quantize_btn')),
          );
          await tester.pumpAndSettle();
          expect(controller.detailEditor.midiRecordQuantizeEnabled, isFalse);
          expect(
            controller.detailEditor.midiRecordMode,
            equals(MidiRecordMode.overdub),
          );

          // Arm live recording and play off-grid note (beat 0.04 -> 0.79 = 3 steps held)
          controller.setXyMorphRecordArmed(true);
          controller.transport.updateTelemetryBeat(0.04);
          controller.playPreviewNote(pitch: 67, velocity: 0.78); // G4
          controller.transport.updateTelemetryBeat(0.79);
          controller.stopPreviewNote(pitch: 67);
          await tester.pumpAndSettle();

          expect(controller.sourceCode, contains('C3:4@0.9'));
          expect(controller.sourceCode, contains('G4:3'));
          expect(controller.sourceCode, contains('nudge: 0.04'));
          expect(controller.lens.diagnostics.where((d) => d.isError), isEmpty);

          // 2. Timed Retroactive Capture (free-running without live record armed) via Rust SSOT
          controller.setXyMorphRecordArmed(false);
          controller.detailEditor.clearTimedRetroactiveMidiNotes();
          controller.transport.updateTelemetryBeat(2.05);
          controller.playPreviewNote(pitch: 60, velocity: 0.88); // C4
          controller.transport.updateTelemetryBeat(2.55);
          controller.stopPreviewNote(pitch: 60);
          await tester.pumpAndSettle();

          expect(find.text('Capture (1)'), findsOneWidget);
          await tester.tap(
            find.byKey(const Key('piano_roll_retroactive_capture_btn')),
          );
          await tester.pumpAndSettle();

          expect(controller.sourceCode, contains('C4:2'));
          expect(controller.sourceCode, contains('nudge: 0.05'));
          expect(controller.lens.diagnostics.where((d) => d.isError), isEmpty);

          // 3. Switch to Replace mode and verify mode toggle + replace behavior via Rust SSOT
          await tester.tap(find.byKey(const Key('piano_roll_record_mode_btn')));
          await tester.pumpAndSettle();
          expect(
            controller.detailEditor.midiRecordMode,
            equals(MidiRecordMode.replace),
          );

          controller.detailEditor.recordTimedRetroactiveNoteOn(
            midi: 64,
            noteName: 'E4',
            startBeat: 0.5,
            velocity: 0.9,
          );
          controller.detailEditor.completeTimedRetroactiveNoteOff(
            midi: 64,
            endBeat: 1.0,
          );
          controller.commitTimedRetroactiveMidiCapture(seqIndex: 0);
          await tester.pumpAndSettle();
          expect(controller.sourceCode, contains('E4:2'));
          expect(controller.sourceCode, isNot(contains('C3:4@0.9')));
          expect(controller.lens.diagnostics.where((d) => d.isError), isEmpty);
        },
      );
    },
  );

  group(
    'M39.8 Gate S Pillar 2: Mounted TonaLiveStudioApp Drum Matrix & 16-Pad DrumRack (100% Rust SSOT)',
    () {
      testWidgets(
        '4-bar / 8-bar drum patterns, Bar page switcher, flams, and per-pattern swing/groove via Rust SSOT',
        (WidgetTester tester) async {
          final controller = await _mountStudioApp(
            tester,
            script: _drumRackAndMatrixScript,
            initialTab: StudioWorkbenchTab.drumMatrix,
          );

          // 1. Expand kick (pattern 0) to 4 bars (64 steps) and toggle step 48 on Bar 4
          await tester.tap(find.byKey(const Key('drum_matrix_bars_4_btn')));
          await tester.pumpAndSettle();
          expect(
            find.byKey(const Key('drum_matrix_bar_page_3')),
            findsOneWidget,
          );

          await tester.tap(find.byKey(const Key('drum_matrix_bar_page_3')));
          await tester.pumpAndSettle();
          final bar4Step0 = find.byKey(const Key('drum_step_cell_0_48'));
          expect(bar4Step0, findsOneWidget);
          await tester.tap(bar4Step0);
          await tester.pumpAndSettle();
          expect(controller.sourceCode, contains('|'));
          expect(controller.lens.drumPatterns.first.steps.length, equals(64));

          // 2. Expand to 8 bars (128 steps) and verify Bar 8 page tab
          await tester.tap(find.byKey(const Key('drum_matrix_bars_8_btn')));
          await tester.pumpAndSettle();
          expect(
            find.byKey(const Key('drum_matrix_bar_page_7')),
            findsOneWidget,
          );
          await tester.tap(find.byKey(const Key('drum_matrix_bar_page_7')));
          await tester.pumpAndSettle();
          expect(find.byKey(const Key('drum_step_cell_0_112')), findsOneWidget);
          expect(controller.lens.drumPatterns.first.steps.length, equals(128));

          // Return to Bar 1, select snare (row 1) to reveal row controls, and toggle Flam via Rust SSOT
          await tester.tap(find.byKey(const Key('drum_matrix_bar_page_0')));
          await tester.pumpAndSettle();
          await tester.tap(find.byKey(const Key('drum_pattern_select_1')));
          await tester.pumpAndSettle();
          final snareFlamBtn = find.byKey(const Key('drum_row_flam_btn_1'));
          expect(snareFlamBtn, findsOneWidget);
          await tester.tap(snareFlamBtn);
          await tester.pumpAndSettle();
          expect(controller.sourceCode, contains('[o@0.4 X]'));
          expect(controller.lens.drumPatterns[1].steps[4].isFlam, isTrue);
          expect(
            find.byKey(const Key('drum_step_flam_badge_1_4')),
            findsOneWidget,
          );

          // 3. Adjust per-pattern Swing -> canonical `.swing(0.28)` via Rust SSOT
          controller.setDrumPatternSwing(patternIndex: 1, swing: 0.28);
          await tester.pumpAndSettle();
          expect(controller.sourceCode, contains('.swing(0.28)'));
          expect(controller.lens.drumPatterns[1].swing, closeTo(0.28, 0.01));

          // 4. Select `#vintage_swing` groove template -> canonical `groove: #vintage_swing` via Rust SSOT
          controller.setDrumGrooveTemplate('#vintage_swing');
          await tester.pumpAndSettle();
          expect(controller.sourceCode, contains('groove: #vintage_swing'));
          expect(
            controller.lens.drumPatterns[1].groove,
            equals('#vintage_swing'),
          );
          expect(controller.lens.diagnostics.where((d) => d.isError), isEmpty);
        },
      );

      testWidgets(
        '16-pad DrumRack editor reads pads from Rust lens, supports real BrowserItem drag-drop, choke groups, and gain/pan/tune via Rust SSOT',
        (WidgetTester tester) async {
          final controller = await _mountStudioApp(
            tester,
            script: _drumRackAndMatrixScript,
            initialTab: StudioWorkbenchTab.drumMatrix,
            expandBrowser: true,
          );

          // Verify Rust extract_drum_racks populated controller.lens.drumRacks!
          expect(controller.lens.drumRacks, hasLength(1));
          expect(controller.lens.drumRacks.first.instrumentId, equals('rack'));
          expect(controller.lens.drumRacks.first.pads, hasLength(16));

          // 1. Switch left browser to Samples tab and switch bottom Drum Matrix to 16-Pad DrumRack view
          final samplesTab = find.byKey(LeftCollapsibleBrowserKeys.tabSamples);
          expect(samplesTab, findsOneWidget);
          await tester.tap(samplesTab);
          await tester.pumpAndSettle();

          final padsTab = find.byKey(const Key('drum_matrix_pads_tab_btn'));
          expect(padsTab, findsOneWidget);
          await tester.tap(padsTab);
          await tester.pumpAndSettle();

          expect(
            find.byKey(const Key('drum_rack_pad_editor_root')),
            findsOneWidget,
          );
          for (int i = 0; i < 16; i++) {
            expect(find.byKey(Key('drum_rack_pad_$i')), findsOneWidget);
          }

          // 2. Drag and drop REAL BrowserItem sample from mounted LeftCollapsibleBrowser onto Pad 10 (hat_o)
          final dragSrc = find.byKey(const Key('browser_item_row_amen_break'));
          final pad10Target = find.byKey(
            const Key('drum_rack_pad_drop_target_10'),
          );
          expect(dragSrc, findsOneWidget);
          expect(pad10Target, findsOneWidget);
          final draggableAncestor = find.ancestor(
            of: dragSrc,
            matching: find.byType(Draggable<BrowserItem>),
          );
          final draggableTopLeft =
              tester.getRect(draggableAncestor.first).topLeft;
          final dragStart =
              tester.getRect(dragSrc).topLeft + const Offset(10.0, 10.0);
          final grabOffset = dragStart - draggableTopLeft;
          final dropPos = tester.getCenter(pad10Target) + grabOffset;
          final gesture = await tester.startGesture(dragStart);
          await tester.pump(const Duration(milliseconds: 50));
          await gesture.moveBy(const Offset(40.0, 0.0));
          await tester.pump(const Duration(milliseconds: 50));
          await gesture.moveTo(dropPos);
          await tester.pump(const Duration(milliseconds: 50));
          await gesture.up();
          await tester.pumpAndSettle();
          expect(controller.sourceCode, contains('assets/samples/amen.wav'));

          // 3. Assign Choke Group 2 to Pad 10 (hat_o) and Pad 6 (hat_c) via Rust SSOT
          await tester.tap(find.byKey(const Key('drum_rack_pad_10')));
          await tester.pumpAndSettle();
          await tester.tap(find.byKey(const Key('drum_rack_choke_btn_2')));
          await tester.pumpAndSettle();
          expect(controller.sourceCode, contains('hat_o.choke: 2'));
          expect(
            controller.lens.drumRacks.first.pads[10].chokeGroup,
            equals(2),
          );
          expect(
            find.byKey(const Key('drum_rack_pad_choke_badge_10')),
            findsOneWidget,
          );

          await tester.tap(find.byKey(const Key('drum_rack_pad_6')));
          await tester.pumpAndSettle();
          await tester.tap(find.byKey(const Key('drum_rack_choke_btn_2')));
          await tester.pumpAndSettle();
          expect(controller.sourceCode, contains('hat_c.choke: 2'));
          expect(controller.lens.drumRacks.first.pads[6].chokeGroup, equals(2));

          // 4. Persist Gain, Pan, and Tune on Pad 2 (snare) via Rust SSOT
          controller.setDrumRackPadParams(
            rackId: 'rack',
            padIndex: 2,
            gain: 0.88,
            pan: -0.25,
            tune: 0.65,
          );
          await tester.pumpAndSettle();
          expect(controller.sourceCode, contains('snare.gain: 0.88'));
          expect(controller.sourceCode, contains('snare.pan: -0.25'));
          expect(controller.sourceCode, contains('snare.pitch: 0.65'));
          expect(
            controller.lens.drumRacks.first.pads[2].gain,
            closeTo(0.88, 0.02),
          );
          expect(
            controller.lens.drumRacks.first.pads[2].pan,
            closeTo(-0.25, 0.02),
          );
          expect(
            controller.lens.drumRacks.first.pads[2].tune,
            closeTo(0.65, 0.02),
          );
          expect(controller.lens.diagnostics.where((d) => d.isError), isEmpty);
        },
      );
    },
  );
}
