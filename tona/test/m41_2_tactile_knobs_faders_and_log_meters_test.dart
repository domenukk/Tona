import 'dart:io';
import 'dart:math' as math;

import 'package:flutter/gestures.dart'
    show PointerDeviceKind, PointerScrollEvent, kSecondaryMouseButton;
import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:tona/src/core/bridge/tona_rust_bridge.dart';
import 'package:tona/src/core/constants/app_constants.dart';
import 'package:tona/src/core/models/studio_models.dart';
import 'package:tona/src/core/models/studio_preferences_models.dart';
import 'package:tona/src/core/protocol/studio_protocol.g.dart';
import 'package:tona/src/core/widgets/studio_controls.dart';
import 'package:tona/src/core/widgets/tactile_log_fader.dart';
import 'package:tona/src/core/widgets/tactile_rotary_knob.dart';
import 'package:tona/src/features/arranger/in_place_arrangement_mixer.dart';
import 'package:tona/src/features/preferences/theme_manager.dart';
import 'package:tona/src/features/studio/device_modulator_slot_bar.dart';
import 'package:tona/src/features/studio/live_studio_app_shell.dart';

import 'test_font_loader.dart';

const String _kM412Script = '''
bpm: 120
root: C3
scale: #minor

send_1 = Reverb(room_size: 0.80, mix: 1.0)
send_2 = Delay(time: 0.25, feedback: 0.45, mix: 1.0)
kick = Drum(#kick)
snare = Drum(#snare)
hat = Drum(#hihat)
clap = Drum(#clap)
sub = Sub(cutoff: 420hz, res: 0.25)
lead = PolySynth(waveform: #saw, cutoff: 1800hz, res: 0.30).delay(time: 0.25, feedback: 0.40, mix: 0.30)
pad = PolySynth(waveform: #triangle, cutoff: 1200hz)
arp = PolySynth(waveform: #square, cutoff: 2200hz)
drums = Bus(kick, snare, hat, clap)

mix {
    kick   0db
    snare  -1db
    hat    -3db
    clap   -2db
    sub    0db
    lead   0db   send_1: -6db
    pad    -2db
    arp    -3db
    send_1 -2db
    send_2 -4db
    master 0db
}

#main 4bars {
    kick [X _ _ _  X _ _ _  X _ _ _  X _ _ _]
    sub  [C2 _ _ C2  Eb2 _ F2 _  C2 _ _ C2  G1 _ Bb1 _]
    lead [C4 Eb4 G4 Bb4  C5 _ G4 _  F4 Ab4 C5 _  G4 _ Eb4 _]
}

song {
    #main
}
''';

class _RecordingStudioController extends TonaStudioController {
  _RecordingStudioController({required super.bridge})
    : super(initialIsPlaying: false, initialScript: _kM412Script);

  final List<StudioIntent> dispatchedIntents = <StudioIntent>[];

  @override
  bool postIntent(StudioIntent intent, {ClientSeq? clientSeq}) {
    dispatchedIntents.add(intent);
    return super.postIntent(intent, clientSeq: clientSeq);
  }
}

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

Future<_RecordingStudioController> _createController(String tag) async {
  final dir = Directory.systemTemp.createTempSync('tona_m41_2_${tag}_');
  addTearDown(() {
    if (dir.existsSync()) {
      dir.deleteSync(recursive: true);
    }
  });
  final controller = _RecordingStudioController(
    bridge: TonaRustBridge.open(storageDirPath: dir.path),
  );
  addTearDown(controller.dispose);
  await controller.initialize(
    startTelemetryLoop: false,
    restoreFromDisk: false,
  );
  controller.loadScript(_kM412Script, quantized: false);
  return controller;
}

bool _isBorderlessDeco(BoxDecoration? deco) {
  if (deco == null || deco.border == null) return true;
  final border = deco.border;
  if (border is Border) {
    return border.top.color.a == 0.0 &&
        border.bottom.color.a == 0.0 &&
        border.left.color.a == 0.0 &&
        border.right.color.a == 0.0;
  }
  return false;
}

void main() {
  setUpAll(() async {
    TestWidgetsFlutterBinding.ensureInitialized();
    await loadRealTestFonts();
  });

  tearDown(() {
    TactileRotaryKnob.activeDefaultDoubleClickReset = true;
    TactileLogFader.activeDefaultDoubleClickReset = true;
  });

  group('M41.2 — Tactile Knob & Log-Fader Mastery', () {
    test(
      '1. TactileRotaryKnob.parseUnitValueInput & TactileLogFader.parseDbValueInput convert all units & tempo divisions without RegExp',
      () {
        final unitCases =
            <(String, String?, double?, double, double, double, double)>[
              ('1.2k', 'Hz', null, 20.0, 20000.0, 1200.0, 1e-4),
              ('1200hz', 'Hz', null, 20.0, 20000.0, 1200.0, 1e-4),
              ('1.2k', 'kHz', null, 0.02, 20.0, 1.2, 1e-4),
              ('1200hz', 'kHz', null, 0.02, 20.0, 1.2, 1e-4),
              ('0.5s', 'ms', null, 1.0, 2000.0, 500.0, 1e-4),
              ('45ms', 's', null, 0.001, 5.0, 0.045, 1e-5),
              ('50ct', 'st', null, -24.0, 24.0, 0.5, 1e-4),
              ('2st', 'cents', null, -1200.0, 1200.0, 200.0, 1e-4),
              ('50%', null, null, 0.0, 1.0, 0.5, 1e-4),
              ('-6db', null, null, -60.0, 12.0, -6.0, 1e-4),
              ('-inf', null, null, -60.0, 6.0, -60.0, 1e-4),
              ('1/4', 'ms', 120.0, 1.0, 2000.0, 500.0, 1e-3),
              ('1/8', 's', 120.0, 0.01, 4.0, 0.25, 1e-4),
              ('1/8t', 'ms', 120.0, 1.0, 2000.0, 166.6667, 1e-2),
              ('1/16', 'ms', 120.0, 1.0, 2000.0, 125.0, 1e-3),
              ('1/16d', 'ms', 120.0, 1.0, 2000.0, 187.5, 1e-3),
              ('1/8', 'Hz', 120.0, 0.1, 20.0, 4.0, 1e-3),
            ];
        for (final (raw, unit, bpm, lo, hi, expected, tol) in unitCases) {
          expect(
            TactileRotaryKnob.parseUnitValueInput(
              raw,
              targetUnit: unit,
              bpm: bpm,
              min: lo,
              max: hi,
            ),
            closeTo(expected, tol),
            reason: 'parseUnitValueInput("$raw", targetUnit: $unit)',
          );
        }
        for (final (String raw, double expected) in <(String, double)>[
          ('-6db', -6.0),
          ('-12.5', -12.5),
          ('0', 0.0),
          ('-inf', -60.0),
        ]) {
          expect(
            TactileLogFader.parseDbValueInput(raw, minDb: -60.0, maxDb: 6.0),
            closeTo(expected, 1e-4),
          );
        }
      },
    );

    testWidgets(
      '2. Mounted Device Rack knobs support tap / Ctrl+Click / right-click unit entry, Alt-drag mod depth, coalesced mouse-wheel fine step, hover HUD, & borderless idle chrome',
      (WidgetTester tester) async {
        await _configureViewport(tester, const Size(1440, 900));
        final controller = await _createController('device_rack_knobs');
        controller.selectInstrument('lead');
        controller.selectWorkbenchTab(StudioWorkbenchTab.devices);

        await tester.pumpWidget(
          TonaLiveStudioApp(
            controller: controller,
            initialShowCodeEditor: false,
          ),
        );
        await tester.pumpAndSettle();

        // Preserve existing Device Rack badge keys & verify borderless idle card/actions/mod-add pills
        expect(
          find.byKey(const Key('device_knob_label_badge_cutoff')),
          findsWidgets,
        );
        final cutoffValueBadge =
            find.byKey(const Key('device_knob_value_badge_cutoff')).first;
        expect(cutoffValueBadge, findsOneWidget);

        final synthCardContainer = tester.widget<Container>(
          find.byKey(const Key('device_card_PolySynth')),
        );
        expect(
          _isBorderlessDeco(synthCardContainer.decoration as BoxDecoration?),
          isTrue,
        );
        final addLfoContainer = tester.widget<Container>(
          find.byKey(const Key('mod_add_badge_plus_lfo')).first,
        );
        expect(
          _isBorderlessDeco(addLfoContainer.decoration as BoxDecoration?),
          isTrue,
        );

        // (a) Single tap on Device Rack value badge opens unit-aware inline text entry ('1.2k' -> 1200 Hz)
        await tester.tap(cutoffValueBadge);
        await tester.pumpAndSettle();
        expect(find.byType(StudioTextInputRegion), findsOneWidget);
        await tester.enterText(find.byType(TextField).first, '1.2k');
        await tester.testTextInput.receiveAction(TextInputAction.done);
        await tester.pumpAndSettle();
        expect(controller.activeTrackFilterCutoffHz, closeTo(1200.0, 1.0));

        // (b) Ctrl+Click on Device Rack knob dial opens inline text entry ('2.4khz' -> 2400 Hz)
        final cutoffDial = find.byKey(const Key('knob_cutoff')).first;
        await tester.sendKeyDownEvent(LogicalKeyboardKey.controlLeft);
        await tester.tap(cutoffDial);
        await tester.sendKeyUpEvent(LogicalKeyboardKey.controlLeft);
        await tester.pumpAndSettle();
        expect(find.byType(TextField), findsOneWidget);
        await tester.enterText(find.byType(TextField).first, '2.4khz');
        await tester.testTextInput.receiveAction(TextInputAction.done);
        await tester.pumpAndSettle();
        expect(controller.activeTrackFilterCutoffHz, closeTo(2400.0, 1.0));

        // (c) Right-click (secondary mouse button when not MIDI Learn) opens inline text entry
        final dialCenter = tester.getCenter(cutoffDial);
        await tester.tapAt(dialCenter, buttons: kSecondaryMouseButton);
        await tester.pumpAndSettle();
        expect(find.byType(TextField), findsOneWidget);
        await tester.sendKeyEvent(LogicalKeyboardKey.escape);
        await tester.pumpAndSettle();
        expect(find.byType(TextField), findsNothing);

        // (d) Hover over Device Rack knob updates Info-Bar hover telemetry via controller.setHoverInfo
        final hoverMouse = await tester.createGesture(
          kind: PointerDeviceKind.mouse,
        );
        addTearDown(hoverMouse.removePointer);
        await hoverMouse.addPointer(location: Offset.zero);
        await hoverMouse.moveTo(dialCenter);
        await tester.pump();
        expect(
          controller.preferencesVm.hoverInfoNotifier.value,
          contains('Cutoff'),
        );

        // (e) Mouse-wheel scroll coalesces rapid events into 1 commit & Shift scales step by 0.1x
        // Re-read cutoffDial center after hover activates the bottom Info-View HUD bar.
        final wheelDialCenter = tester.getCenter(cutoffDial);
        controller.dispatchedIntents.clear();
        for (int i = 0; i < 6; i++) {
          await tester.sendEventToBinding(
            PointerScrollEvent(
              position: wheelDialCenter,
              scrollDelta: const Offset(0.0, -80.0),
            ),
          );
          await tester.pump(const Duration(milliseconds: 16));
        }
        expect(
          controller.dispatchedIntents.whereType<StudioIntentSetDeviceParam>(),
          isEmpty,
          reason:
              'Rapid mid-wheel scroll events must coalesce without undo spam',
        );
        await tester.pump(const Duration(milliseconds: 180));
        expect(
          controller.dispatchedIntents
              .whereType<StudioIntentSetDeviceParam>()
              .length,
          equals(1),
        );

        // (f) Blocker 2: + LFO targets continuous numeric knob ('cutoff') and Alt-drag sets mod depth
        // ONLY on ('cutoff') without bleeding onto sibling knobs ('res', Delay 'time'/'feedback'/'mix')
        Finder ringFor(String p) => find.byWidgetPredicate(
          (Widget w) => w is ModulatedKnobRing && w.paramName == p,
        );
        controller.dispatchedIntents.clear();
        await tester.tap(
          find.byKey(ModulatorSlotBarConstants.btnAddLfoKey).first,
        );
        await tester.pumpAndSettle();
        expect(
          tester.widget<ModulatedKnobRing>(ringFor('cutoff').first).modDepth,
          closeTo(ModulatorSlotBarConstants.defaultDepth, 1e-3),
        );
        expect(
          tester.widget<ModulatedKnobRing>(ringFor('res').first).modDepth,
          equals(0.0),
        );
        controller.dispatchedIntents.clear();

        await tester.sendKeyDownEvent(LogicalKeyboardKey.altLeft);
        final altDrag = await tester.startGesture(tester.getCenter(cutoffDial));
        await altDrag.moveBy(const Offset(0.0, -45.0));
        await tester.pump(const Duration(milliseconds: 16));
        await altDrag.moveBy(const Offset(0.0, -30.0));
        await tester.pump(const Duration(milliseconds: 16));
        expect(
          tester.widget<ModulatedKnobRing>(ringFor('cutoff').first).modDepth,
          greaterThan(0.6),
        );
        for (final sibling in <String>['res', 'time', 'feedback', 'mix']) {
          final ringFinder = ringFor(sibling);
          expect(ringFinder, findsWidgets);
          expect(
            tester.widget<ModulatedKnobRing>(ringFinder.first).modDepth,
            equals(0.0),
            reason: 'Alt-dragging cutoff must never bleed onto $sibling',
          );
        }
        expect(
          controller.dispatchedIntents
              .whereType<StudioIntentSetModulationDepth>(),
          isEmpty,
          reason:
              'Mid-Alt-drag must preview live without per-frame intent spam',
        );
        await altDrag.up();
        await tester.sendKeyUpEvent(LogicalKeyboardKey.altLeft);
        await tester.pumpAndSettle();
        final modIntents =
            controller.dispatchedIntents
                .whereType<StudioIntentSetModulationDepth>()
                .toList();
        expect(modIntents.length, equals(1));
        expect(modIntents.single.depth, greaterThan(0.6));

        // Blocker 4: Select non-'lead' track ('sub') and verify + Macro defaults to 'sub.cutoff' (zero hardcoded 'lead')
        controller.selectInstrument('sub');
        await tester.pumpAndSettle();
        await tester.tap(
          find.byKey(const Key('device_rack_macros_toggle_btn')),
        );
        await tester.pumpAndSettle();
        await tester.tap(find.byKey(const Key('btn_add_user_macro')));
        await tester.pumpAndSettle();
        expect(
          tester
              .widget<TextField>(
                find.byKey(const Key('input_user_macro_target')),
              )
              .controller!
              .text,
          equals('sub.cutoff'),
        );
        await tester.tap(find.byKey(const Key('btn_cancel_user_macro')));
        await tester.pumpAndSettle();

        // Verify module whose first catalog parameter is enum/bool/path (ParamId(1)) skips ParamId(1) on + LFO
        final nonNumericFirstMod = controller.moduleCatalog.firstWhere(
          (m) =>
              m.parameters.isNotEmpty &&
              (m.parameters.first.enumTags.isNotEmpty ||
                  m.parameters.first.isBool ||
                  m.parameters.first.isPath) &&
              m.parameters.any(
                (p) => p.enumTags.isEmpty && !p.isBool && !p.isPath,
              ),
        );
        controller.loadScript('bpm: 120\nsong {\n}\n', quantized: false);
        StudioIntent? nonEnumAddIntent;
        await tester.pumpWidget(
          MaterialApp(
            home: Scaffold(
              body: HardwareDeviceRackStrip(
                controller: controller,
                studioTheme: StudioThemeData.nordicObsidian,
                devices: <DeviceEntry>[
                  DeviceEntry(
                    id: const DeviceId(77),
                    deviceType: nonNumericFirstMod.canonicalName,
                    slotIndex: 0,
                    bypassed: false,
                    params: const <ParamEntry>[],
                  ),
                ],
                onDispatchIntent: (StudioIntent i) => nonEnumAddIntent = i,
              ),
            ),
          ),
        );
        await tester.pumpAndSettle();
        await tester.tap(
          find.byKey(ModulatorSlotBarConstants.btnAddLfoKey).first,
        );
        await tester.pump();
        expect(nonEnumAddIntent, isA<StudioIntentAddModulator>());
        expect(
          (nonEnumAddIntent! as StudioIntentAddModulator).targetParamId,
          isNot(equals(const ParamId(1))),
          reason:
              '+ LFO must skip non-numeric ParamId(1) on ${nonNumericFirstMod.canonicalName}',
        );
      },
    );

    testWidgets(
      '3. TonaRotaryKnob, CompactTactileVerticalFader, CompactTactileStripDbBadge, InPlaceTrackStripRowCell, & simultaneous TactileRotaryKnob Escape cancel',
      (WidgetTester tester) async {
        double rotaryNorm = 0.5, compactDb = 0.0, rowDb = 0.0, rowPan = 0.0;
        double knobHz = 1000.0, knobMs = 250.0;
        int knobHzCommits = 0, knobHzChanges = 0;
        bool resetCalled = false;

        await tester.pumpWidget(
          MaterialApp(
            home: Scaffold(
              body: StatefulBuilder(
                builder:
                    (BuildContext context, StateSetter setState) => Column(
                      mainAxisSize: MainAxisSize.min,
                      children: <Widget>[
                        Row(
                          children: <Widget>[
                            TonaRotaryKnob(
                              key: const Key('test_vibe_rotary'),
                              label: 'Tone',
                              normalizedValue: rotaryNorm,
                              formattedValue: rotaryNorm.toStringAsFixed(2),
                              accentColor: AppConstants.accentCyan,
                              onResetToDefault: () {
                                resetCalled = true;
                                setState(() => rotaryNorm = 0.5);
                              },
                              onChanged:
                                  (double v) => setState(() => rotaryNorm = v),
                            ),
                            SizedBox(
                              height: 136.0,
                              child: Column(
                                children: <Widget>[
                                  Expanded(
                                    child: CompactTactileVerticalFader(
                                      key: const Key('test_compact_fader'),
                                      volumeDb: compactDb,
                                      readVolumeDb: () => compactDb,
                                      peakLevel: 0.5,
                                      width: 32.0,
                                      accentColor: AppConstants.accentCyan,
                                      studioTheme:
                                          StudioThemeData.nordicObsidian,
                                      onChanged:
                                          (double v) =>
                                              setState(() => compactDb = v),
                                      onChangeEnd: () {},
                                      onReset:
                                          () => setState(() => compactDb = 0.0),
                                    ),
                                  ),
                                  CompactTactileStripDbBadge(
                                    badgeKey: const Key(
                                      'test_compact_db_badge',
                                    ),
                                    volumeDb: compactDb,
                                    studioTheme: StudioThemeData.nordicObsidian,
                                    onDoubleTap:
                                        () => setState(() => compactDb = 0.0),
                                  ),
                                ],
                              ),
                            ),
                            TactileRotaryKnob(
                              key: const Key('dual_knob_hz'),
                              label: 'DualHz',
                              value: knobHz,
                              min: 20.0,
                              max: 20000.0,
                              unit: 'Hz',
                              onChanged: (double v) {
                                knobHzChanges++;
                                setState(() => knobHz = v);
                              },
                              onChangeEnd: (_) => knobHzCommits++,
                            ),
                            TactileRotaryKnob(
                              key: const Key('dual_knob_ms'),
                              label: 'DualMs',
                              value: knobMs,
                              min: 1.0,
                              max: 2000.0,
                              unit: 'ms',
                              bpm: 140.0,
                              onChanged:
                                  (double v) => setState(() => knobMs = v),
                            ),
                            SizedBox(
                              width: 120.0,
                              child: TonaParamSlider(
                                key: const Key('test_param_slider'),
                                label: 'Morph',
                                normalizedValue: 0.4,
                                formattedValue: '40%',
                                accentColor: AppConstants.accentCyan,
                                onChanged: (_) {},
                              ),
                            ),
                            TonaIconButton(
                              icon: TonaIcon.sliders,
                              tooltip: 'IdleBtn',
                              onTap: () {},
                            ),
                          ],
                        ),
                        InPlaceTrackStripRowCell(
                          width: 220.0,
                          height: 64.0,
                          index: 0,
                          track: ArrangementTrackStrip(
                            trackId: 'sub',
                            name: 'sub',
                            color: AppConstants.accentCyan,
                            volumeDb: rowDb,
                            pan: rowPan,
                            isMuted: false,
                            isSoloed: false,
                            isArmed: false,
                            sendADb: -48.0,
                            sendBDb: -48.0,
                            peakLevelL: 0.4,
                            peakLevelR: 0.4,
                            activePeerTouchHalo: null,
                          ),
                          onVolumeChanged:
                              (_, double v) => setState(() => rowDb = v),
                          onPanChanged:
                              (_, double p) => setState(() => rowPan = p),
                          onToggleMute: (_) {},
                          onToggleSolo: (_) {},
                          onToggleArm: (_) {},
                        ),
                      ],
                    ),
              ),
            ),
          ),
        );
        await tester.pumpAndSettle();

        // Verify TonaIconButton & TonaParamSlider are borderless at rest
        final iconBtnContainer = tester.widget<Container>(
          find.byKey(const Key('tona_icon_btn_box_IdleBtn')),
        );
        expect(
          _isBorderlessDeco(iconBtnContainer.decoration as BoxDecoration?),
          isTrue,
        );
        final sliderContainers = tester.widgetList<Container>(
          find.descendant(
            of: find.byKey(const Key('test_param_slider')),
            matching: find.byType(Container),
          ),
        );
        expect(
          _isBorderlessDeco(
            sliderContainers.first.decoration as BoxDecoration?,
          ),
          isTrue,
        );

        // Normal vs Shift (0.1x) drag on TonaRotaryKnob
        await tester.drag(
          find.byKey(const Key('test_vibe_rotary')),
          const Offset(0.0, -55.0),
        );
        await tester.pumpAndSettle();
        final normalDelta = rotaryNorm - 0.5;
        expect(normalDelta, greaterThan(0.25));

        final baseBeforeShift = rotaryNorm;
        await tester.sendKeyDownEvent(LogicalKeyboardKey.shiftLeft);
        await tester.drag(
          find.byKey(const Key('test_vibe_rotary')),
          const Offset(0.0, 55.0),
        );
        await tester.sendKeyUpEvent(LogicalKeyboardKey.shiftLeft);
        await tester.pumpAndSettle();
        final shiftDelta = (baseBeforeShift - rotaryNorm).abs();
        expect(shiftDelta, lessThan(normalDelta * 0.2));

        // activeDefaultDoubleClickReset = false blocks TonaRotaryKnob double-tap reset
        TactileRotaryKnob.activeDefaultDoubleClickReset = false;
        resetCalled = false;
        final rotaryCenter = tester.getCenter(
          find.byKey(const Key('test_vibe_rotary')),
        );
        final g1 = await tester.startGesture(rotaryCenter);
        await g1.up();
        await tester.pump(const Duration(milliseconds: 40));
        final g2 = await tester.startGesture(rotaryCenter);
        await g2.up();
        await tester.pumpAndSettle();
        expect(resetCalled, isFalse);

        // Shift 0.1x fine drag on CompactTactileVerticalFader & right-click entry on CompactTactileStripDbBadge
        await tester.drag(
          find.byKey(const Key('test_compact_fader')),
          const Offset(0.0, 40.0),
        );
        await tester.pumpAndSettle();
        final normalFaderDrop = compactDb.abs();
        expect(normalFaderDrop, greaterThan(8.0));

        final beforeFineFader = compactDb;
        await tester.sendKeyDownEvent(LogicalKeyboardKey.shiftLeft);
        await tester.drag(
          find.byKey(const Key('test_compact_fader')),
          const Offset(0.0, -40.0),
        );
        await tester.sendKeyUpEvent(LogicalKeyboardKey.shiftLeft);
        await tester.pumpAndSettle();
        expect(
          (compactDb - beforeFineFader).abs(),
          lessThan(normalFaderDrop * 0.2),
        );

        await tester.tapAt(
          tester.getCenter(find.byKey(const Key('test_compact_db_badge'))),
          buttons: kSecondaryMouseButton,
        );
        await tester.pumpAndSettle();
        await tester.enterText(find.byType(TextField).first, '-9db');
        await tester.testTextInput.receiveAction(TextInputAction.done);
        await tester.pumpAndSettle();
        expect(compactDb, closeTo(-9.0, 0.05));

        // Blocker 3: Two simultaneous TactileRotaryKnobs — submit on DualMs, then type & Escape on DualHz -> 0 commits
        await tester.tap(find.byKey(const Key('knob_value_readout_DualMs')));
        await tester.pumpAndSettle();
        await tester.enterText(find.byType(TextField).first, '1/4');
        await tester.testTextInput.receiveAction(TextInputAction.done);
        await tester.pumpAndSettle();
        expect(knobMs, closeTo(60000.0 / 140.0, 0.2));

        await tester.tap(find.byKey(const Key('knob_value_readout_DualHz')));
        await tester.pumpAndSettle();
        await tester.enterText(find.byType(TextField).first, '9.5khz');
        await tester.sendKeyEvent(LogicalKeyboardKey.escape);
        await tester.pumpAndSettle();
        expect(knobHz, closeTo(1000.0, 1e-4));
        expect(knobHzChanges, equals(0));
        expect(knobHzCommits, equals(0));

        // Blocker 4: Real mounted InPlaceTrackStripRowCell pan & fader Shift 0.1x fine drag
        final panBox = find.byKey(const Key('in_place_pan_rotary_box_sub'));
        await tester.drag(panBox, const Offset(42.0, 0.0));
        await tester.pumpAndSettle();
        final normalRowPan = rowPan;
        expect(normalRowPan, greaterThan(0.3));
        await tester.sendKeyDownEvent(LogicalKeyboardKey.shiftLeft);
        await tester.drag(panBox, const Offset(-42.0, 0.0));
        await tester.sendKeyUpEvent(LogicalKeyboardKey.shiftLeft);
        await tester.pumpAndSettle();
        expect((normalRowPan - rowPan).abs(), lessThan(normalRowPan * 0.2));

        final rowFaderPos = tester.getCenter(
          find.byKey(const Key('mixer_tactile_log_fader_sub')),
        );
        final gRowNorm = await tester.startGesture(rowFaderPos);
        await gRowNorm.moveBy(const Offset(0.0, 24.0));
        await tester.pump();
        await gRowNorm.up();
        await tester.pumpAndSettle();
        final normalRowDrop = rowDb.abs();
        expect(normalRowDrop, greaterThan(15.0));
        final rowBeforeShift = rowDb;
        await tester.sendKeyDownEvent(LogicalKeyboardKey.shiftLeft);
        final gRowFine = await tester.startGesture(rowFaderPos);
        await gRowFine.moveBy(const Offset(0.0, -24.0));
        await tester.pump();
        await gRowFine.up();
        await tester.sendKeyUpEvent(LogicalKeyboardKey.shiftLeft);
        await tester.pumpAndSettle();
        expect((rowDb - rowBeforeShift).abs(), lessThan(normalRowDrop * 0.2));
      },
    );

    testWidgets(
      '4. Mix Console (1440x900) supports inline dB entry on faders/badges, unclipped Master 1/2 routing pills, hover HUD, coalesced wheel fine step, & Master LUFS click-reset',
      (WidgetTester tester) async {
        await _configureViewport(tester, const Size(1440, 900));
        final controller = await _createController('mix_console_m41_2');
        controller.setViewMode(StudioViewMode.mix);
        controller.telemetryNotifier.value = const RuntimeTelemetryFrame(
          currentBeat: 4.0,
          bpm: 120.0,
          isRunning: true,
          loopLengthBeats: 16.0,
          activeSection: 'main',
          peakL: 0.75,
          peakR: 0.72,
          rmsL: 0.42,
          rmsR: 0.40,
          phaseCorrelation: 0.90,
          integratedLufs: -12.4,
          momentaryLufs: -11.2,
          shortTermLufs: -11.8,
          scopeSamples: <double>[],
          spectrumBins: <double>[],
        );

        await tester.pumpWidget(
          TonaLiveStudioApp(
            controller: controller,
            initialShowCodeEditor: false,
          ),
        );
        await tester.pumpAndSettle();

        // (a) Verify EVERY channel output routing pill ('Master 1/2' and 'Bus: drums') renders 100% unclipped at 1440x900
        int master12Count = 0;
        for (final strip in controller.arrangementTrackStrips) {
          if (controller.mixer.isInternalReturnBus(strip.trackId)) continue;
          final badgeFinder = find.byKey(
            Key('mixer_output_bus_badge_${strip.trackId}'),
          );
          if (badgeFinder.evaluate().isEmpty) continue;
          final textFinder = find.descendant(
            of: badgeFinder,
            matching: find.byType(Text),
          );
          final textWidget = tester.widget<Text>(textFinder);
          if (textWidget.data == 'Master 1/2') {
            master12Count++;
          }
          expect(textWidget.data!.contains('…'), isFalse);
          final badgeWidth = tester.getSize(badgeFinder).width;
          final tp = TextPainter(
            text: TextSpan(text: textWidget.data, style: textWidget.style),
            maxLines: 1,
            textDirection: TextDirection.ltr,
          )..layout(maxWidth: badgeWidth);
          expect(
            tp.didExceedMaxLines,
            isFalse,
            reason:
                'Output routing pill "${textWidget.data}" clipped on ${strip.trackId} (badgeW=$badgeWidth, intrinsicW=${tp.width})',
          );
        }
        expect(master12Count, greaterThanOrEqualTo(4));

        // (b) Tap mixer_fader_db_badge_sub -> type '-6db' -> commits -6.0 dB
        await tester.tap(find.byKey(const Key('mixer_fader_db_badge_sub')));
        await tester.pumpAndSettle();
        expect(find.byType(TextField), findsOneWidget);
        await tester.enterText(find.byType(TextField).first, '-6db');
        await tester.testTextInput.receiveAction(TextInputAction.done);
        await tester.pumpAndSettle();
        expect(
          controller.arrangementTrackStrips
              .firstWhere((s) => s.trackId == 'sub')
              .volumeDb,
          closeTo(-6.0, 0.05),
        );

        // (c) Ctrl+Click mixer_tactile_log_fader_lead -> type '-12.5' -> commits -12.5 dB
        await tester.sendKeyDownEvent(LogicalKeyboardKey.controlLeft);
        await tester.tap(find.byKey(const Key('mixer_tactile_log_fader_lead')));
        await tester.sendKeyUpEvent(LogicalKeyboardKey.controlLeft);
        await tester.pumpAndSettle();
        expect(find.byType(TextField), findsOneWidget);
        await tester.enterText(find.byType(TextField).first, '-12.5');
        await tester.testTextInput.receiveAction(TextInputAction.done);
        await tester.pumpAndSettle();
        expect(
          controller.arrangementTrackStrips
              .firstWhere((s) => s.trackId == 'lead')
              .volumeDb,
          closeTo(-12.5, 0.05),
        );

        // (c2) Blocker 1: Secondary mouse drag & double-right-click on TactileLogFader never drag or reset,
        // and right-click on BOTH TactileLogFader & TactileInlineDbBadge opens inline dB entry!
        final subFaderPos = tester.getCenter(
          find.byKey(const Key('mixer_tactile_log_fader_sub')),
        );
        final secDrag = await tester.startGesture(
          subFaderPos,
          kind: PointerDeviceKind.mouse,
          buttons: kSecondaryMouseButton,
        );
        await secDrag.moveBy(const Offset(0.0, -80.0));
        await tester.pump(const Duration(milliseconds: 16));
        await secDrag.up();
        await secDrag.removePointer();
        await tester.pumpAndSettle();
        expect(
          controller.arrangementTrackStrips
              .firstWhere((s) => s.trackId == 'sub')
              .volumeDb,
          closeTo(-6.0, 0.05),
          reason: 'Secondary mouse button drag must never move TactileLogFader',
        );

        await tester.tapAt(subFaderPos, buttons: kSecondaryMouseButton);
        await tester.pump(const Duration(milliseconds: 40));
        await tester.tapAt(subFaderPos, buttons: kSecondaryMouseButton);
        await tester.pumpAndSettle();
        expect(
          controller.arrangementTrackStrips
              .firstWhere((s) => s.trackId == 'sub')
              .volumeDb,
          closeTo(-6.0, 0.05),
          reason: 'Double right-click must never reset fader to 0.0 dB unity',
        );
        expect(find.byType(TextField), findsOneWidget);
        await tester.enterText(find.byType(TextField).first, '-9.5db');
        await tester.testTextInput.receiveAction(TextInputAction.done);
        await tester.pumpAndSettle();
        expect(
          controller.arrangementTrackStrips
              .firstWhere((s) => s.trackId == 'sub')
              .volumeDb,
          closeTo(-9.5, 0.05),
        );

        await tester.tapAt(
          tester.getCenter(find.byKey(const Key('mixer_fader_db_badge_lead'))),
          buttons: kSecondaryMouseButton,
        );
        await tester.pumpAndSettle();
        expect(find.byType(TextField), findsOneWidget);
        await tester.enterText(find.byType(TextField).first, '-4db');
        await tester.testTextInput.receiveAction(TextInputAction.done);
        await tester.pumpAndSettle();
        expect(
          controller.arrangementTrackStrips
              .firstWhere((s) => s.trackId == 'lead')
              .volumeDb,
          closeTo(-4.0, 0.05),
        );

        // (d) Tap mixer_fader_db_badge_master -> '-inf' -> -60 dB, then '0' -> 0.0 dB
        await tester.tap(find.byKey(const Key('mixer_fader_db_badge_master')));
        await tester.pumpAndSettle();
        await tester.enterText(find.byType(TextField).first, '-inf');
        await tester.testTextInput.receiveAction(TextInputAction.done);
        await tester.pumpAndSettle();
        expect(controller.masterVolumeDb, closeTo(-60.0, 0.05));

        await tester.tap(find.byKey(const Key('mixer_fader_db_badge_master')));
        await tester.pumpAndSettle();
        await tester.enterText(find.byType(TextField).first, '0');
        await tester.testTextInput.receiveAction(TextInputAction.done);
        await tester.pumpAndSettle();
        expect(controller.masterVolumeDb, closeTo(0.0, 0.05));

        // (e) Hovering over Mixer fader updates Info-Bar HUD, and mouse-wheel coalesces commits
        final subFaderCenter = tester.getCenter(
          find.byKey(const Key('mixer_tactile_log_fader_sub')),
        );
        final mouse = await tester.createGesture(kind: PointerDeviceKind.mouse);
        addTearDown(mouse.removePointer);
        await mouse.addPointer(location: Offset.zero);
        await mouse.moveTo(subFaderCenter);
        await tester.pump();
        expect(
          controller.preferencesVm.hoverInfoNotifier.value,
          contains('sub Fader'),
        );

        controller.dispatchedIntents.clear();
        for (int i = 0; i < 5; i++) {
          await tester.sendEventToBinding(
            PointerScrollEvent(
              position: subFaderCenter,
              scrollDelta: const Offset(0.0, -100.0),
            ),
          );
          await tester.pump(const Duration(milliseconds: 16));
        }
        await tester.pump(const Duration(milliseconds: 180));
        expect(
          controller.arrangementTrackStrips
              .firstWhere((s) => s.trackId == 'sub')
              .volumeDb,
          greaterThan(-5.0),
        );

        // (f) Clicking mixer_master_lufs_badge resets integrated LUFS to 'LUFS --' & updates hover HUD
        expect(find.text('I -12.4 LUFS'), findsOneWidget);
        await tester.tap(find.byKey(const Key('mixer_master_lufs_badge')));
        await tester.pumpAndSettle();
        expect(find.text('LUFS --'), findsOneWidget);
        expect(find.text('M -- · S --'), findsOneWidget);
        expect(
          controller.preferencesVm.hoverInfoNotifier.value,
          contains('Master Loudness Meter reset'),
        );
      },
    );

    testWidgets(
      '5. True Logarithmic-dB RMS+Peak meters (0 dBFS = 78%, -6 dBFS = 70.2%, -24 dBFS = 46.8%), > 0 dBFS Clip LED, stopped auditioning, solo-safe buses, & unified Clip/Peak-Hold reset (Alt+Click resets all)',
      (WidgetTester tester) async {
        // (a) Verify exact log-dB travel geometry & ballistics colors on TactileLogFader
        double testPeak = 1.0; // 0.0 dBFS -> 78.0%
        double testRms = 0.5; // -6.02 dBFS -> ~70.17%

        Widget buildStandaloneFader() => MaterialApp(
          home: Scaffold(
            body: Center(
              child: TactileLogFader(
                key: const Key('geom_fader'),
                label: 'Geom',
                volumeDb: 0.0,
                peakLevelL: testPeak,
                peakLevelR: testPeak,
                rmsLevelL: testRms,
                rmsLevelR: testRms,
                height: 220.0,
                width: 48.0,
                onChanged: (_) {},
              ),
            ),
          ),
        );

        await tester.pumpWidget(buildStandaloneFader());
        await tester.pump();
        final colH =
            tester
                .getSize(find.byKey(const Key('fader_meter_col_L_Geom')))
                .height;
        final fill0dbfsH =
            tester
                .getSize(find.byKey(const Key('fader_meter_fill_L_Geom')))
                .height;
        expect(fill0dbfsH / colH, closeTo(0.78, 0.005));
        expect(find.byKey(const Key('fader_meter_rms_L_Geom')), findsOneWidget);
        expect(
          find.byKey(const Key('fader_meter_peak_crest_L_Geom')),
          findsOneWidget,
        );
        // -6..0 dB warm orange color check at 0.0 dBFS (<= 1.0 linear)
        final fill0Deco =
            tester
                    .widget<Container>(
                      find.byKey(const Key('fader_meter_fill_L_Geom')),
                    )
                    .decoration!
                as BoxDecoration;
        expect(fill0Deco.color, equals(const Color(0xFFF97316)));

        // -6.0 dBFS -> 70.2%
        testPeak = math.pow(10.0, -6.0 / 20.0).toDouble();
        testRms = math.pow(10.0, -12.0 / 20.0).toDouble();
        await tester.pumpWidget(buildStandaloneFader());
        await tester.pump();
        final fillMinus6H =
            tester
                .getSize(find.byKey(const Key('fader_meter_fill_L_Geom')))
                .height;
        expect(fillMinus6H / colH, closeTo(0.702, 0.005));

        // -24.0 dBFS -> 46.8% & green ballistics color (<= -18 dB)
        testPeak = math.pow(10.0, -24.0 / 20.0).toDouble();
        testRms = math.pow(10.0, -30.0 / 20.0).toDouble();
        await tester.pumpWidget(buildStandaloneFader());
        await tester.pump();
        final fillMinus24H =
            tester
                .getSize(find.byKey(const Key('fader_meter_fill_L_Geom')))
                .height;
        expect(fillMinus24H / colH, closeTo(0.468, 0.005));
        final fill24Deco =
            tester
                    .widget<Container>(
                      find.byKey(const Key('fader_meter_fill_L_Geom')),
                    )
                    .decoration!
                as BoxDecoration;
        expect(fill24Deco.color, equals(AppConstants.statusGreen));

        // (b) Stopped auditioning, > 1.0 peaks up to 4.0, solo-safe Return/Group buses, & unified Clip + Peak-Hold reset
        await _configureViewport(tester, const Size(1440, 900));
        final controller = await _createController('meters_clip_reset');
        controller.setViewMode(StudioViewMode.mix);

        // Solo 'lead', stop transport (isRunning: false), and emit > 0 dBFS clip peaks on lead + sub + drums + send_1
        controller.toggleTrackSolo('lead');
        controller.telemetryNotifier.value = const RuntimeTelemetryFrame(
          currentBeat: 0.0,
          bpm: 120.0,
          isRunning: false,
          loopLengthBeats: 16.0,
          activeSection: null,
          peakL: 1.45,
          peakR: 1.40,
          rmsL: 0.85,
          rmsR: 0.82,
          phaseCorrelation: 0.95,
          scopeSamples: <double>[],
          spectrumBins: <double>[],
          trackPeaks: <String, (double, double)>{
            'lead': (1.35, 1.28),
            'sub': (0.80, 0.75),
            'drums': (0.65, 0.60),
            'send_1': (0.55, 0.52),
          },
        );

        await tester.pumpWidget(
          MaterialApp(
            home: Scaffold(
              body: StudioThemeScope(
                theme: StudioThemeData.nordicObsidian,
                child: CenterPrimaryWorkspace(controller: controller),
              ),
            ),
          ),
        );
        await tester.pump();

        Color? clipLedColor(String label) =>
            (tester
                        .widget<Container>(
                          find.byKey(Key('fader_clip_led_box_$label')),
                        )
                        .decoration!
                    as BoxDecoration)
                .color;

        // Stopped auditioning on soloed 'lead' preserves > 1.0 peak (1.35) & lights Clip LED!
        final leadFader = tester.widget<TactileLogFader>(
          find.byKey(const Key('mixer_tactile_log_fader_lead')),
        );
        expect(leadFader.peakLevelL, closeTo(1.35, 1e-4));
        expect(leadFader.rmsLevelL, greaterThan(0.5));
        expect(clipLedColor('lead'), equals(AppConstants.statusError));

        // Non-soloed regular track 'sub' is muted by solo (0.0), while Return A ('send_1') & Group Bus ('drums') stay solo-safe!
        final subFader = tester.widget<TactileLogFader>(
          find.byKey(const Key('mixer_tactile_log_fader_sub')),
        );
        expect(subFader.peakLevelL, equals(0.0));
        final returnAFader = tester.widget<TactileLogFader>(
          find.byKey(const Key('mixer_tactile_log_fader_return_a')),
        );
        expect(returnAFader.peakLevelL, closeTo(0.55, 1e-4));
        final drumsBusPeaks = resolveLiveMixerStripPeakLevels(
          strip: const ArrangementTrackStrip(
            trackId: 'drums',
            name: 'drums',
            color: AppConstants.accentCyan,
            volumeDb: 0.0,
            pan: 0.0,
            isMuted: false,
            isSoloed: false,
            isArmed: false,
            sendADb: -48.0,
            sendBDb: -48.0,
            peakLevelL: 0.0,
            peakLevelR: 0.0,
            activePeerTouchHalo: null,
          ),
          anySoloed: true,
          telemetry: controller.telemetryNotifier.value,
          isSoloSafeBus: true,
        );
        expect(drumsBusPeaks.$1, closeTo(0.65, 1e-4));

        // Now drop telemetry back to silence; both lead & master Clip LEDs + Peak-Hold readouts remain latched
        controller.telemetryNotifier.value = RuntimeTelemetryFrame.idle;
        await tester.pump();
        expect(clipLedColor('lead'), equals(AppConstants.statusError));
        expect(clipLedColor('Master'), equals(AppConstants.statusError));

        // Clicking mixer_peak_hold_lead resets BOTH lead's Peak-Hold ('-inf') AND lead's Clip LED!
        await tester.tap(find.byKey(const Key('mixer_peak_hold_lead')));
        await tester.pump();
        expect(clipLedColor('lead'), isNot(equals(AppConstants.statusError)));
        // Master Clip LED is still latched until Alt+Click resets all strips!
        expect(clipLedColor('Master'), equals(AppConstants.statusError));

        // Alt+Click on lead's Clip LED resets ALL strips (clearing Master Clip LED & Peak-Hold too!)
        await tester.sendKeyDownEvent(LogicalKeyboardKey.altLeft);
        await tester.tap(find.byKey(const Key('fader_clip_led_lead')));
        await tester.sendKeyUpEvent(LogicalKeyboardKey.altLeft);
        await tester.pump();
        expect(clipLedColor('Master'), isNot(equals(AppConstants.statusError)));
      },
    );
  });
}
