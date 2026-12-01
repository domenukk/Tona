import 'dart:io';

import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:tona/main.dart';
import 'package:tona/src/core/bridge/web_audio/web_audio_driver.dart';
import 'package:tona/src/core/keymap/keymap_controller.dart' as keymap_facade;
import 'package:tona/src/features/midi/midi.dart';
import 'package:tona/src/features/studio/timeline_ruler_and_markers.dart';
import 'package:tona/src/features/studio/track_header_column.dart';

import 'test_font_loader.dart';

final class _RecordingWebAudioDriver extends WebAudioDriver {
  final List<String> noteOns = <String>[];
  final List<String> noteOffs = <String>[];
  final List<(String, String, double, bool, int)> readySignals =
      <(String, String, double, bool, int)>[];
  int paintedFrameCounter = 0;

  @override
  void init() {}

  @override
  void playSynthNote(
    String noteName, {
    double durationSec = 0.35,
    String waveform = 'sawtooth',
    double velocity = 0.85,
  }) {
    noteOns.add(noteName);
  }

  @override
  void noteOff(String noteName) {
    noteOffs.add(noteName);
  }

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

  @override
  void setNodeParameter(String nodeId, String paramName, double value) {
    if (nodeId == '__tona_studio_ready__') {
      readySignals.add((
        nodeId,
        paramName,
        value,
        WidgetsBinding.instance.sendFramesToEngine,
        paintedFrameCounter,
      ));
    }
  }
}

const String _kM413StudioScript = '''
bpm: 124
root: C3
scale: #minor

sub = Sub(cutoff: 380hz, res: 0.25)
lead = PolySynth(waveform: #saw, cutoff: 1800hz, res: 0.30)
kick = Drum(#kick)
snare = Drum(#snare)
hat = Drum(#hat)
clap = Drum(#clap)

#intro 4bars {
    kick  [X _ _ _  X _ _ _  X _ _ _  X _ _ _]
    snare [_ _ _ _  X _ _ _  _ _ _ _  X _ _ _]
    hat   [_ x _ x  _ x _ x  _ x _ x  _ x _ x]
    clap  [_ _ _ _  _ _ _ _  _ _ _ _  X _ _ x]
    sub   [C2 _ _ C2  Eb2 _ F2 _  C2 _ _ C2  G1 _ Bb1 _]
    lead  [C4:2@0.90 _ E4:1@0.80 _  G4:1@0.85 _ _ _  _ _ _ _  _ _ _ _]
}

#drop 4bars {
    kick  [X _ _ _  X _ _ _  X _ _ _  X _ _ _]
    snare [_ _ _ _  X _ _ _  _ _ _ _  X _ _ _]
    hat   [x x x x  x x x x  x x x x  x x x x]
    clap  [_ _ _ _  X _ _ _  _ _ _ _  X _ x _]
    sub   [C2 C2 _ Eb2  F2 _ G2 _  C2 C2 _ Bb1  Ab1 _ G1 _]
    lead  [G4 _ B4 _  D5 _ B4 _  C5 _ G4 _  Eb4 _ C4 _]
}

song {
    #intro
    #drop
}
''';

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

Future<void> _settleUi(WidgetTester tester) async {
  await tester.pump();
  await tester.pump(const Duration(milliseconds: 260));
  await tester.pump(const Duration(milliseconds: 60));
}

Future<({TonaStudioController controller, _RecordingWebAudioDriver audio})>
_createController(String tag, {String script = _kM413StudioScript}) async {
  final dir = Directory.systemTemp.createTempSync('tona_m41_3_${tag}_');
  addTearDown(() {
    if (dir.existsSync()) {
      dir.deleteSync(recursive: true);
    }
  });
  final audio = _RecordingWebAudioDriver();
  final controller = TonaStudioController(
    bridge: TonaRustBridge.open(storageDirPath: dir.path),
    webAudioDriver: audio,
    initialScript: script,
    initialIsPlaying: false,
  );
  addTearDown(controller.dispose);
  await controller.initialize(
    startTelemetryLoop: false,
    restoreFromDisk: false,
  );
  controller.loadScript(script, quantized: false);
  return (controller: controller, audio: audio);
}

void main() {
  setUpAll(() async {
    TestWidgetsFlutterBinding.ensureInitialized();
    await loadRealTestFonts();
  });

  setUp(() {
    KeyboardMidiInputRouter.resetInstance();
  });

  group(
    'M41.3 — Web First-Paint Focus, Multi-Dock Layout, Shortcuts, & VSync Playhead',
    () {
      testWidgets(
        '1. Web boot waits for post-allowFirstFrame paint before __tona_studio_ready__, auto-focuses root shell for immediate Spacebar, and renders borderless DialogTheme',
        (WidgetTester tester) async {
          await _configureViewport(tester, const Size(1440, 900));
          final dir = Directory.systemTemp.createTempSync('tona_m41_3_boot_');
          addTearDown(() {
            if (dir.existsSync()) dir.deleteSync(recursive: true);
          });
          final audio = _RecordingWebAudioDriver();
          void countFrame(Duration _) {
            if (WidgetsBinding.instance.sendFramesToEngine) {
              audio.paintedFrameCounter++;
            }
          }

          WidgetsBinding.instance.addPersistentFrameCallback(countFrame);
          final controller = TonaStudioController(
            bridge: TonaRustBridge.open(storageDirPath: dir.path),
            webAudioDriver: audio,
            initialScript: _kM413StudioScript,
            initialIsPlaying: false,
          );
          addTearDown(controller.dispose);

          final baselineFrames = audio.paintedFrameCounter;
          await tester.pumpWidget(
            TonaStudioBootWrapper(
              controller: controller,
              startTelemetryLoop: false,
              restoreFromDisk: false,
              isWebOverride: true,
            ),
          );
          // Initialization resolves asynchronously; pump frames step-by-step.
          await tester.pump();
          await tester.pump();
          await tester.pump(const Duration(milliseconds: 50));

          expect(audio.readySignals, isNotEmpty);
          final firstReady = audio.readySignals.first;
          expect(firstReady.$1, equals('__tona_studio_ready__'));
          expect(firstReady.$2, equals('ready'));
          expect(
            firstReady.$4,
            isTrue,
            reason:
                '__tona_studio_ready__ must fire only after allowFirstFrame()',
          );
          expect(
            firstReady.$5 - baselineFrames,
            greaterThanOrEqualTo(2),
            reason:
                '__tona_studio_ready__ must wait for a post-allowFirstFrame painted frame',
          );
          expect(find.byType(TonaLiveStudioApp), findsOneWidget);

          // Borderless DialogTheme check
          final scaffoldCtx = tester.element(find.byType(Scaffold).first);
          final dialogShape = Theme.of(scaffoldCtx).dialogTheme.shape;
          expect(dialogShape, isA<RoundedRectangleBorder>());
          expect(
            (dialogShape! as RoundedRectangleBorder).side,
            equals(BorderSide.none),
          );

          // Immediate Spacebar right after boot WITHOUT clicking canvas first!
          expect(controller.isPlaying, isFalse);
          await tester.sendKeyEvent(LogicalKeyboardKey.space);
          await tester.pump();
          expect(
            controller.isPlaying,
            isTrue,
            reason:
                'Root shell must hold focus at boot so Space works immediately',
          );
          await tester.sendKeyEvent(LogicalKeyboardKey.space);
          await _settleUi(tester);
          expect(controller.isPlaying, isFalse);
        },
      );

      testWidgets(
        '2. Opening Browser + Inspector preserves CenterPrimaryWorkspace (Arrange), clip headers preserve _ descenders, and 1440/1280/820/390 toolbars & pills never slice mid-word',
        (WidgetTester tester) async {
          expect(DockingLayoutEngine.defaultLeftWidth, equals(228.0));
          expect(DockingLayoutEngine.defaultRightWidth, equals(320.0));
          expect(DockingLayoutEngine.minRightWidth, equals(280.0));

          final env = await _createController('layout_clipping');
          final controller = env.controller;
          controller.selectInstrument('lead');

          for (final viewport in const <Size>[
            Size(1440, 900),
            Size(1280, 720),
            Size(1080, 800),
          ]) {
            await _configureViewport(tester, viewport);
            controller.dockingEngine.setLeftCollapsed(false);
            controller.dockingEngine.openRightDock(RightDockTab.inspector);
            await tester.pumpWidget(
              TonaLiveStudioApp(
                controller: controller,
                initialShowCodeEditor: true,
              ),
            );
            await _settleUi(tester);
            expect(tester.takeException(), isNull);

            final arrangeWorkspace = find.byType(CenterPrimaryWorkspace);
            expect(
              arrangeWorkspace,
              findsOneWidget,
              reason:
                  'CenterPrimaryWorkspace (Arrange) must NEVER vanish when Browser + Inspector are open at $viewport',
            );
            expect(
              tester.getSize(arrangeWorkspace).width,
              greaterThanOrEqualTo(320.0),
            );
          }

          // Verify clip header descender preservation (`height: 1.15`, `forceStrutHeight: false`)
          await _configureViewport(tester, const Size(1440, 900));
          controller.dockingEngine.setLeftCollapsed(true);
          controller.dockingEngine.setRightCollapsed(true);
          await tester.pumpWidget(
            TonaLiveStudioApp(
              controller: controller,
              initialShowCodeEditor: false,
            ),
          );
          await _settleUi(tester);

          final clipHeaderBadges = find.byWidgetPredicate(
            (Widget w) =>
                w is Container &&
                (w.key?.toString().contains('clip_header_title_badge_') ??
                    false),
          );
          expect(clipHeaderBadges, findsWidgets);
          final firstClipText = tester.widget<Text>(
            find
                .descendant(
                  of: clipHeaderBadges.first,
                  matching: find.byType(Text),
                )
                .first,
          );
          expect(firstClipText.style?.height, closeTo(1.15, 0.01));
          expect(firstClipText.strutStyle?.forceStrutHeight, isFalse);

          // Verify `+ Add Track` on wide desktop vs `+ Track` on narrow (<148px)
          expect(find.text('+ Add Track'), findsOneWidget);

          // Verify `• clap` (`device_rack_track_select_badge_5`) fits 100% unclipped inside split-pane rack at 1440x900
          await tester.tap(
            find.byKey(BottomDetailTrayKeys.patternSubModePianoRoll),
          );
          await _settleUi(tester);
          final rackRect = tester.getRect(find.byType(HardwareDeviceRackStrip));
          final clapPill = find.byKey(
            const Key('device_rack_track_select_badge_5'),
          );
          expect(clapPill, findsOneWidget);
          final clapRect = tester.getRect(clapPill);
          expect(
            clapRect.right,
            lessThanOrEqualTo(rackRect.right + 0.5),
            reason:
                'Track pill clap must fit unclipped inside split-pane rack ($clapRect vs $rackRect)',
          );

          // Tablet 820x1180: `+ Track` label, `Humanize` unclipped, borderless idle expression lane pills
          await _configureViewport(tester, const Size(820, 1180));
          await _settleUi(tester);
          expect(tester.takeException(), isNull);
          final addTrackPill = find.byKey(const Key('add_track_button_pill'));
          if (addTrackPill.evaluate().isNotEmpty &&
              tester.getSize(find.byType(AddTrackButton).first).width < 148.0) {
            expect(find.text('+ Track'), findsWidgets);
          }

          if (find
              .byKey(const Key('piano_roll_m39_8_tools_strip'))
              .evaluate()
              .isEmpty) {
            await tester.tap(
              find.byKey(const Key('piano_roll_tools_drawer_toggle_btn')),
            );
            await _settleUi(tester);
          }
          final stripRect820 = tester.getRect(
            find.byKey(const Key('piano_roll_m39_8_tools_strip')),
          );
          final humanizeRect820 = tester.getRect(
            find.byKey(const Key('piano_roll_humanize_btn')),
          );
          expect(
            humanizeRect820.right,
            lessThanOrEqualTo(stripRect820.right + 0.5),
            reason:
                'Humanize button must not slice mid-word at Tablet 820x1180',
          );

          final unselectedPropBadge = tester.widget<Container>(
            find.byKey(const Key('piano_roll_prop_lane_badge_cc64Sustain')),
          );
          final propDeco = unselectedPropBadge.decoration! as BoxDecoration;
          expect(propDeco.border, isNull);

          // Mobile 390x844: narrow AddTrackButton renders `+ Track` without overflow
          await _configureViewport(tester, const Size(390, 844));
          await tester.pumpWidget(
            MaterialApp(
              home: Scaffold(
                body: SizedBox(
                  width: 120.0,
                  child: AddTrackButton(controller: controller),
                ),
              ),
            ),
          );
          await _settleUi(tester);
          expect(tester.takeException(), isNull);
          expect(find.text('+ Track'), findsOneWidget);
          expect(find.text('+ Add Track'), findsNothing);
        },
      );

      testWidgets(
        '3. Canonical DAW shortcuts: Tab 2-way, Shift+Tab Devices<->Clip/Pattern, M/CapsLock + Top-Bar MIDI Keyboard HUD, C split, Alt+Cmd+B Tablet/Desktop, FL Cmd+B, +/- playhead zoom, & Z selection zoom',
        (WidgetTester tester) async {
          // Consolidated KeymapController & disarmed-by-default KeyboardMidiInputRouter
          final legacyStudioKm = StudioKeymapController();
          expect(legacyStudioKm, isA<KeymapController>());
          legacyStudioKm.dispose();

          final freshRouter = KeyboardMidiInputRouter();
          expect(freshRouter.isArmed, isFalse);
          expect(freshRouter.explicitlyArmedByUser, isFalse);
          freshRouter.dispose();

          final facade = keymap_facade.KeymapController();
          expect(
            facade.resolveShortcut('KeyM'),
            equals(StudioShortcutAction.toggleComputerMidiKeyboard),
          );
          expect(
            facade.resolveShortcut('CapsLock'),
            equals(StudioShortcutAction.toggleComputerMidiKeyboard),
          );
          expect(
            facade.resolveShortcut('KeyC'),
            equals(StudioShortcutAction.splitAtPlayhead),
          );
          facade.dispose();

          await _configureViewport(tester, const Size(1440, 900));
          final env = await _createController('shortcuts_daw');
          final controller = env.controller;
          final audio = env.audio;
          controller.selectInstrument('lead');

          await tester.pumpWidget(
            TonaLiveStudioApp(
              controller: controller,
              initialShowCodeEditor: false,
            ),
          );
          await _settleUi(tester);

          final shellState = tester.state<TonaLiveStudioAppState>(
            find.byType(TonaLiveStudioApp),
          );

          // A. Disarmed QWERTY typing NEVER triggers stray notes on D, E, G, H, J, T, Y, U
          audio.noteOns.clear();
          for (final k in const <LogicalKeyboardKey>[
            LogicalKeyboardKey.keyD,
            LogicalKeyboardKey.keyE,
            LogicalKeyboardKey.keyG,
            LogicalKeyboardKey.keyH,
            LogicalKeyboardKey.keyJ,
            LogicalKeyboardKey.keyT,
            LogicalKeyboardKey.keyY,
            LogicalKeyboardKey.keyU,
          ]) {
            await tester.sendKeyEvent(k);
          }
          await tester.pump();
          expect(
            audio.noteOns,
            isEmpty,
            reason: 'Disarmed QWERTY keys must NEVER trigger stray synth notes',
          );

          // B. Tab toggles Arrange <-> Live Session in BOTH directions!
          expect(controller.sessionMatrixMode, isFalse);
          await tester.sendKeyEvent(LogicalKeyboardKey.tab);
          await _settleUi(tester);
          expect(controller.sessionMatrixMode, isTrue);

          await tester.sendKeyEvent(LogicalKeyboardKey.tab);
          await _settleUi(tester);
          expect(controller.sessionMatrixMode, isFalse);

          // C. Shift+Tab toggles Bottom Detail Tray Devices <-> Clip/Pattern and auto-opens if collapsed!
          controller.dockingEngine.setBottomCollapsed(true);
          await _settleUi(tester);
          expect(controller.dockingEngine.isBottomCollapsed, isTrue);

          await tester.sendKeyDownEvent(LogicalKeyboardKey.shiftLeft);
          await tester.sendKeyEvent(LogicalKeyboardKey.tab);
          await tester.sendKeyUpEvent(LogicalKeyboardKey.shiftLeft);
          await _settleUi(tester);
          expect(controller.dockingEngine.isBottomCollapsed, isFalse);
          final firstShiftTab = shellState.bottomTrayController.activeTab;

          await tester.sendKeyDownEvent(LogicalKeyboardKey.shiftLeft);
          await tester.sendKeyEvent(LogicalKeyboardKey.tab);
          await tester.sendKeyUpEvent(LogicalKeyboardKey.shiftLeft);
          await _settleUi(tester);
          final secondShiftTab = shellState.bottomTrayController.activeTab;
          expect(
            <BottomDetailTab>{firstShiftTab, secondShiftTab},
            equals(<BottomDetailTab>{
              BottomDetailTab.devices,
              BottomDetailTab.pattern,
            }),
          );

          // D. Computer MIDI Keyboard (`M` + Top-Bar HUD + `MusicalTypingKeyboardWidget`)
          final midiHudFinder = find.byKey(
            const Key('top_bar_computer_midi_toggle'),
          );
          expect(midiHudFinder, findsOneWidget);
          final hudSize = tester.getSize(midiHudFinder);
          expect(hudSize.width, greaterThanOrEqualTo(24.0));
          expect(hudSize.height, greaterThanOrEqualTo(24.0));

          final idleBadge = tester.widget<Container>(
            find.byKey(const Key('top_bar_computer_midi_badge')),
          );
          final idleDeco = idleBadge.decoration! as BoxDecoration;
          expect(idleDeco.color, equals(Colors.transparent));
          expect(idleDeco.border, isNull);
          expect(find.byType(MusicalTypingKeyboardWidget), findsNothing);

          // Press `M` to arm Computer MIDI Keyboard
          await tester.sendKeyEvent(LogicalKeyboardKey.keyM);
          await _settleUi(tester);
          expect(KeyboardMidiInputRouter.instance.isArmed, isTrue);
          expect(find.byType(MusicalTypingKeyboardWidget), findsOneWidget);
          expect(
            tester
                .widget<Text>(
                  find.byKey(const Key('top_bar_computer_midi_octave_label')),
                )
                .data,
            equals('C4'),
          );

          // Armed: `A` plays C4, `Z` shifts octave down to C3
          audio.noteOns.clear();
          await tester.sendKeyDownEvent(LogicalKeyboardKey.keyA);
          await tester.pump();
          await tester.sendKeyUpEvent(LogicalKeyboardKey.keyA);
          await tester.pump();
          expect(audio.noteOns, contains('C4'));

          await tester.sendKeyEvent(LogicalKeyboardKey.keyZ);
          await tester.pump();
          expect(
            tester
                .widget<Text>(
                  find.byKey(const Key('top_bar_computer_midi_octave_label')),
                )
                .data,
            equals('C3'),
          );

          // Press `M` again to disarm Computer MIDI Keyboard
          await tester.sendKeyEvent(LogicalKeyboardKey.keyM);
          await _settleUi(tester);
          expect(KeyboardMidiInputRouter.instance.isArmed, isFalse);
          expect(find.byType(MusicalTypingKeyboardWidget), findsNothing);

          // Tap Top-Bar button to arm and CapsLock to disarm
          await tester.tap(midiHudFinder);
          await _settleUi(tester);
          expect(KeyboardMidiInputRouter.instance.isArmed, isTrue);
          await tester.sendKeyEvent(LogicalKeyboardKey.capsLock);
          await _settleUi(tester);
          expect(KeyboardMidiInputRouter.instance.isArmed, isFalse);

          // E. `C` splits clip at playhead without needing manual razor tool selection
          final leadClipsBefore = controller.clipsForTrack('lead').length;
          controller.seekToBeat(8.0);
          await tester.pump();
          final clipAtPlayhead = controller
              .clipsForTrack('lead')
              .firstWhere(
                (c) => c.startBeat <= 8.0 && c.startBeat + c.lengthBeats > 8.0,
              );
          controller.selectArrangementClip(
            clipAtPlayhead.clipId,
            trackId: 'lead',
          );
          controller.seekToBeat(clipAtPlayhead.startBeat + 4.0);
          await tester.pump();
          await tester.sendKeyEvent(LogicalKeyboardKey.keyC);
          await _settleUi(tester);
          expect(
            controller.clipsForTrack('lead').length,
            greaterThan(leadClipsBefore),
            reason: 'Pressing C must split the clip at playhead',
          );

          // F. FL Studio profile `Cmd+B` duplicates selection instead of toggling Browser
          controller.keymapController.setProfile(
            KeymapProfilePreset.flStudio24,
          );
          final browserWasCollapsed = controller.dockingEngine.isLeftCollapsed;
          final clipsBeforeFlDup = controller.clipsForTrack('lead').length;
          final firstLeadClip = controller.clipsForTrack('lead').first;
          controller.selectArrangementClip(
            firstLeadClip.clipId,
            trackId: 'lead',
          );
          await tester.sendKeyDownEvent(LogicalKeyboardKey.metaLeft);
          await tester.sendKeyEvent(LogicalKeyboardKey.keyB);
          await tester.sendKeyUpEvent(LogicalKeyboardKey.metaLeft);
          await _settleUi(tester);
          expect(
            controller.dockingEngine.isLeftCollapsed,
            equals(browserWasCollapsed),
            reason: 'Meta+KeyB must not be hardcoded to toggle Browser',
          );
          expect(
            controller.clipsForTrack('lead').length,
            greaterThan(clipsBeforeFlDup),
          );
          controller.keymapController.setProfile(
            KeymapProfilePreset.abletonLive12,
          );

          // G. `=` / `numpadAdd` / `-` / `numpadSubtract` zoom anchored at playhead X, and `Z` zooms to selection & back
          controller.seekToBeat(8.0);
          await tester.pump();
          final ppbInitial = controller.zoomController.pixelsPerBeat;
          final playheadPxBefore = controller.zoomController.pixelAtBeat(8.0);

          await tester.sendKeyEvent(LogicalKeyboardKey.numpadAdd);
          await tester.pump();
          expect(
            controller.zoomController.pixelsPerBeat,
            greaterThan(ppbInitial),
          );
          expect(
            controller.zoomController.pixelAtBeat(8.0),
            closeTo(playheadPxBefore, 0.5),
            reason: 'Zoom in must stay anchored at playhead X',
          );

          await tester.sendKeyEvent(LogicalKeyboardKey.numpadSubtract);
          await tester.pump();
          expect(
            controller.zoomController.pixelsPerBeat,
            closeTo(ppbInitial, 0.5),
          );

          // Select a single clip and press `Z` -> zooms to selection, press `Z` again -> zooms back to full song
          final selClip = controller.clipsForTrack('sub').first;
          controller.selectArrangementClip(selClip.clipId, trackId: 'sub');
          await tester.sendKeyEvent(LogicalKeyboardKey.keyZ);
          await tester.pump();
          final zoomedSelectionPpb = controller.zoomController.pixelsPerBeat;
          expect(
            controller.zoomController.scrollBeat,
            closeTo(selClip.startBeat, 0.05),
          );

          await tester.sendKeyEvent(LogicalKeyboardKey.keyZ);
          await tester.pump();
          expect(
            controller.zoomController.pixelsPerBeat,
            lessThan(zoomedSelectionPpb),
            reason: 'Second Z press must toggle back out to full-song zoom',
          );

          // H. `Alt+Cmd+B` toggles Browser on BOTH Desktop (1440x900) and Tablet (820x1180)
          final desktopBrowserBefore = controller.dockingEngine.isLeftCollapsed;
          await tester.sendKeyDownEvent(LogicalKeyboardKey.altLeft);
          await tester.sendKeyDownEvent(LogicalKeyboardKey.metaLeft);
          await tester.sendKeyEvent(LogicalKeyboardKey.keyB);
          await tester.sendKeyUpEvent(LogicalKeyboardKey.metaLeft);
          await tester.sendKeyUpEvent(LogicalKeyboardKey.altLeft);
          await _settleUi(tester);
          expect(
            controller.dockingEngine.isLeftCollapsed,
            equals(!desktopBrowserBefore),
          );

          await _configureViewport(tester, const Size(820, 1180));
          await _settleUi(tester);
          final tabletOpenBefore = controller.dockingEngine.isTabletLeftOpen;
          await tester.sendKeyDownEvent(LogicalKeyboardKey.altLeft);
          await tester.sendKeyDownEvent(LogicalKeyboardKey.metaLeft);
          await tester.sendKeyEvent(LogicalKeyboardKey.keyB);
          await tester.sendKeyUpEvent(LogicalKeyboardKey.metaLeft);
          await tester.sendKeyUpEvent(LogicalKeyboardKey.altLeft);
          await _settleUi(tester);
          expect(
            controller.dockingEngine.isTabletLeftOpen,
            equals(!tabletOpenBefore),
            reason:
                'Alt+Cmd+B must toggle Tablet left browser drawer at <=1024px',
          );
        },
      );

      testWidgets(
        '4. Piano Roll local shortcuts (Cmd+A, Arrows, Shift+Arrows, 0 mute, Cmd+D duplicate, Cmd+X cut) stay scoped to Piano Roll, and VSync playhead glides smoothly without Ruler setState',
        (WidgetTester tester) async {
          await _configureViewport(tester, const Size(1440, 900));
          final env = await _createController('piano_roll_and_vsync');
          final controller = env.controller;
          final leadIntroSeqIdx = controller.lens.melodicSequences.indexWhere(
            (s) => s.instrumentId == 'lead' && s.sectionName.contains('intro'),
          );
          expect(leadIntroSeqIdx, greaterThanOrEqualTo(0));
          controller.selectInstrument('lead');
          controller.selectMelodicSequence(leadIntroSeqIdx);

          await tester.pumpWidget(
            TonaLiveStudioApp(
              controller: controller,
              initialShowCodeEditor: false,
            ),
          );
          await _settleUi(tester);

          await tester.tap(
            find.byKey(BottomDetailTrayKeys.patternSubModePianoRoll),
          );
          await _settleUi(tester);

          // Select an arrangement clip on lead first to verify Piano Roll shortcuts NEVER leak to Arrangement clips!
          final leadClip = controller.clipsForTrack('lead').first;
          controller.selectArrangementClip(leadClip.clipId, trackId: 'lead');
          controller.selectMelodicSequence(leadIntroSeqIdx);
          await tester.pump();
          final leadClipCountBefore = controller.clipsForTrack('lead').length;

          // Tap Piano Roll header icon to focus _pianoRollFocusNode without drawing an extra note
          await tester.tap(
            find.byKey(const Key('piano_roll_header_icon_badge')),
          );
          await tester.pump();

          // 1. Cmd+A selects all non-rest notes in lead#intro (C4, E4, G4 = 3 notes) without selecting all arrangement clips
          await tester.sendKeyDownEvent(LogicalKeyboardKey.metaLeft);
          await tester.sendKeyEvent(LogicalKeyboardKey.keyA);
          await tester.sendKeyUpEvent(LogicalKeyboardKey.metaLeft);
          await tester.pump();
          expect(find.text('Clear (3)'), findsOneWidget);
          expect(
            controller.selectedClipIds.length,
            lessThanOrEqualTo(1),
            reason:
                'Piano Roll Cmd+A must not leak selectAllClips to Arrangement',
          );

          // 2. Shift+ArrowUp transposes all 3 selected notes +12 semitones (C4->C5, E4->E5, G4->G5) in 1 undo step
          await tester.sendKeyDownEvent(LogicalKeyboardKey.shiftLeft);
          await tester.sendKeyEvent(LogicalKeyboardKey.arrowUp);
          await tester.sendKeyUpEvent(LogicalKeyboardKey.shiftLeft);
          await tester.pump();
          final seqAfterOctUp = controller.lens.melodicSequences.firstWhere(
            (s) => s.instrumentId == 'lead' && s.sectionName.contains('intro'),
          );
          expect(seqAfterOctUp.steps[0].pitches.first.noteName, equals('C5'));

          // 3. ArrowRight moves selected notes right by 1 step without seeking Arrangement playhead
          final beatBeforeArrow = controller.currentBeat;
          await tester.sendKeyEvent(LogicalKeyboardKey.arrowRight);
          await tester.pump();
          expect(controller.currentBeat, equals(beatBeforeArrow));
          final seqAfterRight = controller.lens.melodicSequences.firstWhere(
            (s) => s.instrumentId == 'lead' && s.sectionName.contains('intro'),
          );
          expect(seqAfterRight.steps[0].isRest, isTrue);
          expect(seqAfterRight.steps[1].pitches.first.noteName, equals('C5'));

          // 4. Digit0 mutes selected notes' velocity (0.01) and pressing Digit0 again restores original velocity (0.90) without muting leadClip!
          await tester.sendKeyEvent(LogicalKeyboardKey.digit0);
          await tester.pump();
          final seqMuted = controller.lens.melodicSequences.firstWhere(
            (s) => s.instrumentId == 'lead' && s.sectionName.contains('intro'),
          );
          expect(
            seqMuted.steps[1].pitches.first.velocity,
            closeTo(0.01, 0.015),
          );
          expect(
            controller
                .clipsForTrack('lead')
                .firstWhere((c) => c.clipId == leadClip.clipId)
                .isMuted,
            isFalse,
            reason: 'Piano Roll Digit0 must not mute Arrangement clip',
          );

          await tester.sendKeyEvent(LogicalKeyboardKey.digit0);
          await tester.pump();
          final seqUnmuted = controller.lens.melodicSequences.firstWhere(
            (s) => s.instrumentId == 'lead' && s.sectionName.contains('intro'),
          );
          expect(
            seqUnmuted.steps[1].pitches.first.velocity,
            closeTo(0.90, 0.02),
          );

          // 5. Cmd+D duplicates selected notes immediately after maxEndStep without duplicating Arrangement clips!
          int countActiveNotes(MelodicSequenceLens s) => s.steps
              .where((st) => !st.isRest && !st.isTie)
              .fold<int>(0, (acc, st) => acc + st.pitches.length);
          final notesBeforeDup = countActiveNotes(seqUnmuted);
          await tester.sendKeyDownEvent(LogicalKeyboardKey.metaLeft);
          await tester.sendKeyEvent(LogicalKeyboardKey.keyD);
          await tester.sendKeyUpEvent(LogicalKeyboardKey.metaLeft);
          await tester.pump();
          final seqAfterDup = controller.lens.melodicSequences.firstWhere(
            (s) => s.instrumentId == 'lead' && s.sectionName.contains('intro'),
          );
          expect(countActiveNotes(seqAfterDup), equals(notesBeforeDup + 3));
          expect(
            controller.clipsForTrack('lead').length,
            equals(leadClipCountBefore),
            reason:
                'Piano Roll Cmd+D must not leak to Arrangement clip duplicate',
          );

          // 6. Cmd+X cuts the newly selected duplicate notes in 1 undo step, leaving the original 3 notes intact
          await tester.sendKeyDownEvent(LogicalKeyboardKey.metaLeft);
          await tester.sendKeyEvent(LogicalKeyboardKey.keyX);
          await tester.sendKeyUpEvent(LogicalKeyboardKey.metaLeft);
          await tester.pump();
          final seqAfterCut = controller.lens.melodicSequences.firstWhere(
            (s) => s.instrumentId == 'lead' && s.sectionName.contains('intro'),
          );
          expect(countActiveNotes(seqAfterCut), equals(notesBeforeDup));

          // 7. VSync Playhead glides smoothly across BOTH Timeline Ruler & Piano Roll on 16ms VSync frames with 0 Ruler widget rebuilds on telemetry!
          final rulerPlayheadPaint = tester.widget<CustomPaint>(
            find.byKey(const Key('timeline_ruler_vsync_playhead')),
          );
          final rulerPainter =
              rulerPlayheadPaint.painter! as TimelineRulerVsyncPlayheadPainter;

          final prPlayheadFinder = find.byKey(
            const Key('piano_roll_grid_vsync_playhead'),
          );
          final prPlayheadPaint = tester.widget<CustomPaint>(prPlayheadFinder);
          final prGridWidth = tester.getSize(prPlayheadFinder).width;
          final prPainter =
              prPlayheadPaint.painter! as PianoRollContinuousPlayheadPainter;

          controller.triggerSynchronizedTransport(
            state: CollabTransportSyncState.playing,
            anchorBeat: 0.0,
          );
          await tester.pump();
          final rX0 = rulerPainter.resolvePlayheadX();
          final pX0 = prPainter.resolvePlayheadX(prGridWidth)!;

          await tester.pump(const Duration(milliseconds: 16));
          final rX1 = rulerPainter.resolvePlayheadX();
          final pX1 = prPainter.resolvePlayheadX(prGridWidth)!;

          await tester.pump(const Duration(milliseconds: 16));
          final rX2 = rulerPainter.resolvePlayheadX();
          final pX2 = prPainter.resolvePlayheadX(prGridWidth)!;

          await tester.pump(const Duration(milliseconds: 16));
          final rX3 = rulerPainter.resolvePlayheadX();
          final pX3 = prPainter.resolvePlayheadX(prGridWidth)!;

          expect(rX1, greaterThan(rX0));
          expect(rX2, greaterThan(rX1));
          expect(rX3, greaterThan(rX2));
          expect(pX1, greaterThan(pX0));
          expect(pX2, greaterThan(pX1));
          expect(pX3, greaterThan(pX2));

          // Verify telemetryNotifier updates do NOT mark TimelineRulerAndMarkers dirty (`0` setState rebuilds)
          final rulerElement =
              tester.element(find.byType(TimelineRulerAndMarkers).first)
                  as StatefulElement;
          controller.telemetryNotifier.value = const RuntimeTelemetryFrame(
            currentBeat: 1.5,
            bpm: 124.0,
            isRunning: true,
            loopLengthBeats: 16.0,
            activeSection: 'intro',
            peakL: 0.4,
            peakR: 0.4,
            rmsL: 0.25,
            rmsR: 0.25,
            phaseCorrelation: 0.9,
            scopeSamples: <double>[],
            spectrumBins: <double>[],
          );
          expect(
            rulerElement.dirty,
            isFalse,
            reason:
                '60 Hz telemetryNotifier ticks must repaint via CustomPainter(repaint:) without calling setState on TimelineRulerAndMarkers',
          );
          expect(rulerPainter.playheadNotifier.currentBeat, closeTo(1.5, 0.05));

          controller.stop();
          await _settleUi(tester);
        },
      );
    },
  );
}
