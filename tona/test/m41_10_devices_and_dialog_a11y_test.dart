import 'dart:async' show unawaited;
import 'dart:io';
import 'dart:ui' show Tristate;

import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:tona/main.dart';
import 'package:tona/src/core/bridge/web_audio/web_audio_driver.dart';
import 'package:tona/src/core/widgets/tactile_rotary_knob.dart';
import 'package:tona/src/features/midi/midi.dart';

import 'test_font_loader.dart';

final class _SilentTestWebAudioDriver extends WebAudioDriver {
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
  void noteOff(String noteName) {}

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

const String _kM4110StudioScript = '''
bpm: 126
root: C3
scale: #minor

lead = PolySynth(waveform: #saw, cutoff: 1500hz, res: 0.25).lpf(cutoff: 800hz, res: 0.20).reverb(room: 0.50, mix: 0.25)
sub = Sub(cutoff: 380hz, res: 0.25)

#intro 4bars {
    lead [C4 Eb4 G4 Bb4  C5 _ G4 _  F4 Ab4 C5 _  G4 _ Eb4 _]
    sub  [C2 _ _ C2  Eb2 _ F2 _  C2 _ _ C2  G1 _ Bb1 _]
}

song {
    #intro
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

Future<void> _settleStudio(WidgetTester tester) async {
  await tester.pump();
  await tester.pump(const Duration(milliseconds: 280));
  await tester.pump(const Duration(milliseconds: 60));
}

Future<TonaStudioController> _createIsolatedController(
  String tag, {
  String script = _kM4110StudioScript,
}) async {
  final dir = Directory.systemTemp.createTempSync('tona_m41_10_${tag}_');
  addTearDown(() {
    if (dir.existsSync()) {
      dir.deleteSync(recursive: true);
    }
  });
  final controller = TonaStudioController(
    bridge: TonaRustBridge.open(storageDirPath: dir.path),
    webAudioDriver: _SilentTestWebAudioDriver(),
    initialScript: script,
    initialIsPlaying: false,
  );
  addTearDown(controller.dispose);
  await controller.initialize(
    startTelemetryLoop: false,
    restoreFromDisk: false,
  );
  controller.loadScript(script, quantized: false);
  return controller;
}

Future<void> _sendShiftTab(WidgetTester tester) async {
  await tester.sendKeyDownEvent(LogicalKeyboardKey.shiftLeft);
  await tester.sendKeyEvent(LogicalKeyboardKey.tab);
  await tester.sendKeyUpEvent(LogicalKeyboardKey.shiftLeft);
  await tester.pump();
}

Future<bool> _tabUntilKeyFocused(
  WidgetTester tester,
  Key targetKey, {
  int maxTabs = 96,
}) async {
  for (int i = 0; i < maxTabs; i++) {
    final targetFinder = find.byKey(targetKey);
    final pf = FocusManager.instance.primaryFocus;
    if (targetFinder.evaluate().isNotEmpty && pf != null && !pf.skipTraversal) {
      final primaryCtx = pf.context;
      if (primaryCtx != null) {
        var matched = false;
        primaryCtx.visitAncestorElements((Element ancestor) {
          if (ancestor.widget.key == targetKey) {
            matched = true;
            return false;
          }
          return true;
        });
        if (!matched && primaryCtx.widget.key == targetKey) {
          matched = true;
        }
        if (!matched) {
          final descFocus = find.descendant(
            of: targetFinder,
            matching: find.byWidgetPredicate(
              (Widget w) =>
                  w is Focus && (w.focusNode?.hasPrimaryFocus ?? false),
            ),
          );
          if (descFocus.evaluate().isNotEmpty) {
            matched = true;
          }
        }
        if (!matched) {
          final primaryFinder = find.byElementPredicate(
            (Element e) => identical(e, primaryCtx),
          );
          if (find
              .descendant(of: primaryFinder, matching: targetFinder)
              .evaluate()
              .isNotEmpty) {
            matched = true;
          }
        }
        if (matched) return true;
      }
    }
    await tester.sendKeyEvent(LogicalKeyboardKey.tab);
    await tester.pump(const Duration(milliseconds: 16));
  }
  return false;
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
    'M41.10 — Split-Pane Device Presets, Rack Override Hygiene & Dialog Keyboard A11y',
    () {
      testWidgets(
        '1. Split-pane HardwareDeviceRackStrip alongside Piano Roll exposes Device Presets and clears/remaps local parameter & bypass overrides on reorder and remove',
        (WidgetTester tester) async {
          await _configureViewport(tester, const Size(1440, 900));
          final controller = await _createIsolatedController(
            'split_rack_presets',
          );
          controller.selectInstrument('lead');

          await tester.pumpWidget(
            TonaLiveStudioApp(
              controller: controller,
              initialShowCodeEditor: false,
            ),
          );
          await _settleStudio(tester);

          // Switch Bottom Detail Tray to Notes (Piano Roll) and expand split-pane HardwareDeviceRackStrip.
          await tester.tap(
            find.byKey(BottomDetailTrayKeys.patternSubModePianoRoll),
          );
          await _settleStudio(tester);
          if (find
              .byWidgetPredicate(
                (Widget w) =>
                    w is HardwareDeviceRackStrip && w.compactSplitPane,
              )
              .evaluate()
              .isEmpty) {
            await tester.tap(
              find.byKey(const Key('bottom_detail_split_rack_toggle')),
            );
            await _settleStudio(tester);
          }

          final splitRackFinder = find.byWidgetPredicate(
            (Widget w) => w is HardwareDeviceRackStrip && w.compactSplitPane,
          );
          expect(
            splitRackFinder,
            findsOneWidget,
            reason:
                'Split-pane HardwareDeviceRackStrip must mount next to Piano Roll at 1440x900',
          );

          final initialDevices =
              controller.store.devicesSlice!.trackDevices.first.devices;
          expect(initialDevices.length, greaterThanOrEqualTo(3));
          final lpfBefore = initialDevices[1];
          final reverbBefore = initialDevices[2];

          final splitPresetBtn = find.descendant(
            of: splitRackFinder,
            matching: find.byKey(
              Key('btn_device_presets_${lpfBefore.id.value}'),
            ),
          );
          final splitReverbPresetBtn = find.descendant(
            of: splitRackFinder,
            matching: find.byKey(
              Key('btn_device_presets_${reverbBefore.id.value}'),
            ),
          );
          expect(
            splitPresetBtn,
            findsOneWidget,
            reason:
                'Split-pane Device Rack card must expose Device Presets button',
          );
          expect(splitReverbPresetBtn, findsOneWidget);
          await tester.ensureVisible(splitPresetBtn);
          await _settleStudio(tester);
          await tester.tap(splitPresetBtn);
          await _settleStudio(tester);

          expect(
            find.byKey(const Key('device_preset_browser_dialog')),
            findsOneWidget,
          );
          expect(
            find.byKey(const Key('preset_item_Liquid Sweep')),
            findsOneWidget,
          );

          await tester.tap(find.byKey(const Key('preset_item_Liquid Sweep')));
          await _settleStudio(tester);

          expect(
            find.byKey(const Key('device_preset_browser_dialog')),
            findsNothing,
          );
          expect(
            controller.sourceCode,
            contains('.lpf(cutoff: 2.4khz, res: 0.7)'),
          );
          expect(controller.lens.diagnostics, isEmpty);

          // Switch to full Devices tab to exercise uncommitted live knob override + bypass across Reorder & Remove.
          await tester.tap(find.byKey(BottomDetailTrayKeys.tabDevices));
          await _settleStudio(tester);

          final afterPresetDevices =
              controller.store.devicesSlice!.trackDevices.first.devices;
          final slot1Lpf = afterPresetDevices[1];
          final slot2Reverb = afterPresetDevices[2];
          expect(slot1Lpf.deviceType.toLowerCase(), contains('lpf'));
          expect(slot2Reverb.deviceType.toLowerCase(), contains('reverb'));

          // Toggle bypass ON for Slot 1 (LPF) and verify Slot 2 (Reverb) stays active.
          await tester.tap(
            find.byKey(Key('btn_bypass_device_${slot1Lpf.id.value}')),
          );
          await _settleStudio(tester);

          final bypassedSlot1Devices =
              controller.store.devicesSlice!.trackDevices.first.devices;
          final lpfIdBeforeMove = bypassedSlot1Devices[1].id.value;
          final reverbIdBeforeMove = bypassedSlot1Devices[2].id.value;

          expect(
            tester
                .widget<DeviceCardBypassButton>(
                  find.byWidgetPredicate(
                    (Widget w) =>
                        w is DeviceCardBypassButton &&
                        w.deviceId.value == lpfIdBeforeMove,
                  ),
                )
                .isBypassed,
            isTrue,
          );
          expect(
            tester
                .widget<DeviceCardBypassButton>(
                  find.byWidgetPredicate(
                    (Widget w) =>
                        w is DeviceCardBypassButton &&
                        w.deviceId.value == reverbIdBeforeMove,
                  ),
                )
                .isBypassed,
            isFalse,
          );

          // Inject an uncommitted live parameter override on Slot 1 (LPF) knob without committing to AST.
          final lpfCardFinder = find.byKey(
            const Key('hardware_device_card_filter'),
          );
          expect(lpfCardFinder, findsOneWidget);
          final slot1Knobs = find.descendant(
            of:
                find
                    .ancestor(
                      of: lpfCardFinder,
                      matching: find.byWidgetPredicate(
                        (Widget w) =>
                            w is Container &&
                            (w.key?.toString().contains('device_card_') ??
                                false),
                      ),
                    )
                    .first,
            matching: find.byType(TactileRotaryKnob),
          );
          expect(slot1Knobs, findsWidgets);
          tester.widget<TactileRotaryKnob>(slot1Knobs.first).onChanged(6400.0);
          await tester.pump();

          // REORDER: Move Slot 1 (LPF) right to Slot 2 -> Reverb shifts into Slot 1 (inheriting positional DeviceId 102!).
          await tester.tap(
            find.byKey(Key('btn_move_device_right_$lpfIdBeforeMove')),
          );
          await _settleStudio(tester);

          final reorderedDevices =
              controller.store.devicesSlice!.trackDevices.first.devices;
          final newSlot1Reverb = reorderedDevices[1];
          final newSlot2Lpf = reorderedDevices[2];
          expect(newSlot1Reverb.deviceType.toLowerCase(), contains('reverb'));
          expect(newSlot2Lpf.deviceType.toLowerCase(), contains('lpf'));

          // Adjacent Reverb now occupying Slot 1 MUST NOT inherit LPF's bypass or live 6400.0 knob override!
          final reverbBypassAfterReorder = tester
              .widget<DeviceCardBypassButton>(
                find.byWidgetPredicate(
                  (Widget w) =>
                      w is DeviceCardBypassButton &&
                      w.deviceId == newSlot1Reverb.id,
                ),
              );
          expect(
            reverbBypassAfterReorder.isBypassed,
            isFalse,
            reason:
                'Reverb shifted into Slot 1 must NOT inherit LPF bypass override',
          );
          final reverbCardAfterReorder = find.byKey(
            Key('device_card_${newSlot1Reverb.deviceType}'),
          );
          if (reverbCardAfterReorder.evaluate().isNotEmpty) {
            final reverbFirstKnob = tester.widget<TactileRotaryKnob>(
              find
                  .descendant(
                    of: reverbCardAfterReorder.first,
                    matching: find.byType(TactileRotaryKnob),
                  )
                  .first,
            );
            expect(
              reverbFirstKnob.value,
              closeTo(0.50, 0.05),
              reason:
                  'Reverb shifted into Slot 1 must retain its own room=0.50 parameter',
            );
          }

          // REMOVE: Load two same-type LPF filters (.lpf(cutoff: 450hz).lpf(cutoff: 3600hz)),
          // set live knob + bypass override on Slot 1, delete Slot 1, and verify Slot 2 (now at Slot 1) stays at 3600 Hz un-bypassed!
          const dualLpfScript = '''
bpm: 126
lead = PolySynth(waveform: #saw, cutoff: 1500hz).lpf(cutoff: 450hz, res: 0.20).lpf(cutoff: 3600hz, res: 0.45)
#intro 4bars {
  lead [C4 Eb4 G4 Bb4]
}
song {
  #intro
}
''';
          controller.loadScript(dualLpfScript, quantized: false);
          controller.selectInstrument('lead');
          await _settleStudio(tester);

          final dualDevs =
              controller.store.devicesSlice!.trackDevices.first.devices;
          expect(dualDevs.length, equals(3));
          final firstLpf = dualDevs[1];

          // Bypass Slot 1 LPF and set uncommitted live cutoff=950 Hz on Slot 1 LPF.
          await tester.tap(
            find.byKey(Key('btn_bypass_device_${firstLpf.id.value}')),
          );
          await _settleStudio(tester);

          final firstLpfCard =
              find.byKey(Key('device_card_${firstLpf.deviceType}')).first;
          final firstLpfKnobWidget = tester.widget<TactileRotaryKnob>(
            find
                .descendant(
                  of: firstLpfCard,
                  matching: find.byType(TactileRotaryKnob),
                )
                .first,
          );
          final isKhzKnob = firstLpfKnobWidget.unit.toLowerCase() == 'khz';
          firstLpfKnobWidget.onChanged(isKhzKnob ? 0.95 : 950.0);
          await tester.pump();

          final removeFirstLpfId =
              controller
                  .store
                  .devicesSlice!
                  .trackDevices
                  .first
                  .devices[1]
                  .id
                  .value;
          await tester.tap(
            find.byKey(Key('btn_remove_device_$removeFirstLpfId')),
          );
          await _settleStudio(tester);

          final survivingDevs =
              controller.store.devicesSlice!.trackDevices.first.devices;
          expect(survivingDevs.length, equals(2));
          final survivingLpf = survivingDevs[1];

          final survivingBypass = tester.widget<DeviceCardBypassButton>(
            find.byWidgetPredicate(
              (Widget w) =>
                  w is DeviceCardBypassButton && w.deviceId == survivingLpf.id,
            ),
          );
          expect(
            survivingBypass.isBypassed,
            isFalse,
            reason:
                'Surviving second LPF must NOT inherit deleted first LPF bypass state',
          );

          final survivingCard =
              find.byKey(Key('device_card_${survivingLpf.deviceType}')).first;
          final survivingCutoffKnob = tester.widget<TactileRotaryKnob>(
            find
                .descendant(
                  of: survivingCard,
                  matching: find.byType(TactileRotaryKnob),
                )
                .first,
          );
          final survivingHz =
              survivingCutoffKnob.unit.toLowerCase() == 'khz'
                  ? survivingCutoffKnob.value * 1000.0
                  : survivingCutoffKnob.value;
          expect(
            survivingHz,
            closeTo(3600.0, 1.0),
            reason:
                'Surviving second LPF must display its own 3600 Hz cutoff, NOT deleted Slot 1 live override 950 Hz',
          );
          expect(tester.takeException(), isNull);
        },
      );

      testWidgets(
        '2. TonaZeroLatencyTap supports Tab/Shift+Tab focus, Enter/Space activation, borderless tonal focus highlight, & button semantics without hijacking DAW Space/Tab on mouse tap',
        (WidgetTester tester) async {
          final semanticsHandle = tester.ensureSemantics();
          try {
            int primaryCount = 0;
            int primaryDoubleCount = 0;
            int secondaryCount = 0;

            await tester.pumpWidget(
              MaterialApp(
                home: Scaffold(
                  body: FocusTraversalGroup(
                    policy: WidgetOrderTraversalPolicy(),
                    child: Column(
                      children: <Widget>[
                        TonaZeroLatencyTap.gesture(
                          key: const Key('a11y_zlt_btn_1'),
                          semanticLabel: 'Primary Studio Action',
                          behavior: HitTestBehavior.opaque,
                          onTap: () => primaryCount++,
                          onDoubleTap: () => primaryDoubleCount++,
                          child: const SizedBox(width: 96.0, height: 32.0),
                        ),
                        TonaZeroLatencyTap.ink(
                          key: const Key('a11y_zlt_btn_2'),
                          semanticLabel: 'Secondary Ink Action',
                          onTap: () => secondaryCount++,
                          child: const SizedBox(width: 96.0, height: 32.0),
                        ),
                        TonaZeroLatencyTap.gesture(
                          key: const Key('a11y_zlt_double_only'),
                          onDoubleTap: () => primaryDoubleCount++,
                          child: const SizedBox(width: 96.0, height: 32.0),
                        ),
                      ],
                    ),
                  ),
                ),
              ),
            );
            await tester.pump();

            final btn1 = find.byKey(const Key('a11y_zlt_btn_1'));
            final btn2 = find.byKey(const Key('a11y_zlt_btn_2'));
            final doubleOnly = find.byKey(const Key('a11y_zlt_double_only'));

            final sem1Idle = tester.getSemantics(btn1);
            expect(
              sem1Idle.getSemanticsData().flagsCollection.isButton,
              isTrue,
            );
            expect(
              sem1Idle.getSemanticsData().flagsCollection.isFocused,
              equals(Tristate.isFalse),
            );
            expect(sem1Idle.label, equals('Primary Studio Action'));

            // Double-tap-only decorative reset badge does not capture Tab focus stops.
            expect(
              tester
                  .getSemantics(doubleOnly)
                  .getSemanticsData()
                  .flagsCollection
                  .isFocused,
              equals(Tristate.none),
            );

            // Idle foreground DecoratedBox has zero border and zero fill.
            final idleDecoBox = tester.widget<DecoratedBox>(
              find
                  .descendant(of: btn1, matching: find.byType(DecoratedBox))
                  .first,
            );
            expect((idleDecoBox.decoration as BoxDecoration).border, isNull);
            expect((idleDecoBox.decoration as BoxDecoration).color, isNull);

            // Tab -> focuses btn1 with subtle tonal highlight and zero Border.all!
            await tester.sendKeyEvent(LogicalKeyboardKey.tab);
            await tester.pump();
            expect(
              tester
                  .getSemantics(btn1)
                  .getSemanticsData()
                  .flagsCollection
                  .isFocused,
              equals(Tristate.isTrue),
            );
            final focusedDecoBox = tester.widget<DecoratedBox>(
              find
                  .descendant(of: btn1, matching: find.byType(DecoratedBox))
                  .first,
            );
            final focusedDeco = focusedDecoBox.decoration as BoxDecoration;
            expect(
              focusedDeco.border,
              isNull,
              reason:
                  'Focused TonaZeroLatencyTap must use subtle tonal fill without Border.all',
            );
            expect(focusedDeco.color, isNotNull);

            // Enter & Space both activate onTap without arming double-tap timer!
            await tester.sendKeyEvent(LogicalKeyboardKey.enter);
            await tester.pump();
            expect(primaryCount, equals(1));
            expect(primaryDoubleCount, equals(0));

            await tester.sendKeyEvent(LogicalKeyboardKey.space);
            await tester.pump();
            expect(primaryCount, equals(2));
            expect(primaryDoubleCount, equals(0));

            // Tab -> moves to btn2; Space activates btn2; Shift+Tab returns to btn1!
            await tester.sendKeyEvent(LogicalKeyboardKey.tab);
            await tester.pump();
            expect(
              tester
                  .getSemantics(btn2)
                  .getSemanticsData()
                  .flagsCollection
                  .isFocused,
              equals(Tristate.isTrue),
            );
            await tester.sendKeyEvent(LogicalKeyboardKey.space);
            await tester.pump();
            expect(secondaryCount, equals(1));

            await _sendShiftTab(tester);
            expect(
              tester
                  .getSemantics(btn1)
                  .getSemanticsData()
                  .flagsCollection
                  .isFocused,
              equals(Tristate.isTrue),
            );

            // Mounted DAW regression check: mouse-tapping a TonaZeroLatencyTap button must NOT steal Space/Tab from _shellFocusNode!
            await _configureViewport(tester, const Size(1440, 900));
            final controller = await _createIsolatedController(
              'shell_focus_guard',
            );
            await tester.pumpWidget(
              TonaLiveStudioApp(
                controller: controller,
                initialShowCodeEditor: false,
              ),
            );
            await _settleStudio(tester);
            if (find
                .byKey(const Key('live_studio_track_select_1'))
                .evaluate()
                .isEmpty) {
              await tester.tap(find.byKey(BottomDetailTrayKeys.tabDevices));
              await _settleStudio(tester);
            }

            final trackSelectPill = find.byKey(
              const Key('live_studio_track_select_1'),
            );
            expect(trackSelectPill, findsOneWidget);
            await tester.tap(trackSelectPill);
            await _settleStudio(tester);
            expect(controller.selectedInstrumentId, equals('sub'));

            // Pressing Space right after mouse-clicking TonaZeroLatencyTap starts/stops DAW playback!
            expect(controller.isPlaying, isFalse);
            await tester.sendKeyEvent(LogicalKeyboardKey.space);
            await tester.pump();
            expect(
              controller.isPlaying,
              isTrue,
              reason:
                  'Mouse-tapping TonaZeroLatencyTap must NOT hijack Space transport from _shellFocusNode',
            );
            await tester.sendKeyEvent(LogicalKeyboardKey.space);
            await _settleStudio(tester);
            expect(controller.isPlaying, isFalse);

            // Pressing Tab right after mouse-clicking TonaZeroLatencyTap toggles Arrange <-> Session!
            expect(controller.sessionMatrixMode, isFalse);
            await tester.sendKeyEvent(LogicalKeyboardKey.tab);
            await _settleStudio(tester);
            expect(
              controller.sessionMatrixMode,
              isTrue,
              reason:
                  'Mouse-tapping TonaZeroLatencyTap must NOT hijack Tab Arrange/Session switch',
            );
          } finally {
            semanticsHandle.dispose();
          }
        },
      );

      testWidgets(
        '3. ExportStudioModal, PreferencesModal, PresetBrowserDialog, ProjectManagerDialog, CollabSessionDialog, and CommandPaletteModal support Tab/Shift+Tab, Enter/Space activation, and Escape dismissal',
        (WidgetTester tester) async {
          await _configureViewport(tester, const Size(1440, 900));
          final controller = await _createIsolatedController('dialogs_a11y');
          late BuildContext hostContext;

          await tester.pumpWidget(
            MaterialApp(
              home: Scaffold(
                body: StudioThemeScope(
                  theme: controller.themeManager.theme,
                  themeManager: controller.themeManager,
                  child: Builder(
                    builder: (BuildContext ctx) {
                      hostContext = ctx;
                      return const SizedBox.expand();
                    },
                  ),
                ),
              ),
            ),
          );
          await _settleStudio(tester);

          // (A) ExportStudioModal: Tab -> Enter & Space on pills/tiles -> Shift+Tab -> Escape closes.
          final savedExports = <String, List<int>>{};
          unawaited(
            showDialog<void>(
              context: hostContext,
              builder:
                  (_) => StudioThemeScope(
                    theme: controller.themeManager.theme,
                    themeManager: controller.themeManager,
                    child: ExportStudioModal(
                      controller: controller,
                      fileSaverOverride: (
                        String name,
                        List<int> bytes,
                        String _,
                      ) {
                        savedExports[name] = bytes;
                      },
                    ),
                  ),
            ),
          );
          await _settleStudio(tester);
          expect(find.byKey(const Key('export_studio_modal')), findsOneWidget);

          expect(
            await _tabUntilKeyFocused(
              tester,
              const Key('export_studio_midi_btn'),
            ),
            isTrue,
          );
          await tester.sendKeyEvent(LogicalKeyboardKey.enter);
          await _settleStudio(tester);
          expect(
            savedExports.keys.any((String k) => k.endsWith('.mid')),
            isTrue,
            reason: 'Enter on focused MIDI tile must export .mid artifact',
          );

          expect(
            await _tabUntilKeyFocused(
              tester,
              const Key('export_studio_sr_44100'),
            ),
            isTrue,
            reason:
                'Tab traversal must reach 44.1 kHz sample-rate pill in ExportStudioModal',
          );
          await tester.sendKeyEvent(LogicalKeyboardKey.space);
          await _settleStudio(tester);
          expect(find.textContaining('44.1 kHz'), findsWidgets);

          await _sendShiftTab(tester);

          await tester.sendKeyEvent(LogicalKeyboardKey.escape);
          await _settleStudio(tester);
          expect(find.byKey(const Key('export_studio_modal')), findsNothing);

          // (B) PreferencesModal: Tab to sidebar tab -> Space switches tab -> Escape commits & closes.
          StudioPreferences? committedPrefs;
          unawaited(
            PreferencesModal.show(
              hostContext,
              currentPreferences: controller.preferences,
              onSavePreferences: (StudioPreferences p) => committedPrefs = p,
              controller: controller,
            ),
          );
          await _settleStudio(tester);
          expect(
            find.byKey(const Key('preferences_modal_card')),
            findsOneWidget,
          );

          expect(
            await _tabUntilKeyFocused(tester, const Key('pref_tab_theme')),
            isTrue,
            reason:
                'Tab traversal must reach Theme & Colors tab in PreferencesModal',
          );
          await tester.sendKeyEvent(LogicalKeyboardKey.space);
          await _settleStudio(tester);
          expect(
            find.text('Studio Theme & Color Palettes'),
            findsOneWidget,
            reason:
                'Space on focused Preferences sidebar tab must switch active tab',
          );

          await tester.sendKeyEvent(LogicalKeyboardKey.escape);
          await _settleStudio(tester);
          expect(find.byKey(const Key('preferences_modal_card')), findsNothing);
          expect(committedPrefs, isNotNull);

          // (C) PresetBrowserDialog: Tab to preset item -> Space loads & closes; re-open -> Escape closes.
          expect(controller.presets, isNotEmpty);
          final firstPreset = controller.presets.first;
          unawaited(
            showDialog<void>(
              context: hostContext,
              builder:
                  (_) => StudioThemeScope(
                    theme: controller.themeManager.theme,
                    themeManager: controller.themeManager,
                    child: PresetBrowserDialog(controller: controller),
                  ),
            ),
          );
          await _settleStudio(tester);
          expect(
            find.byKey(const Key('preset_browser_dialog')),
            findsOneWidget,
          );

          expect(
            await _tabUntilKeyFocused(
              tester,
              Key('preset_item_${firstPreset.id}'),
            ),
            isTrue,
            reason:
                'Tab traversal must reach first preset row in PresetBrowserDialog',
          );
          await tester.sendKeyEvent(LogicalKeyboardKey.space);
          await _settleStudio(tester);
          expect(find.byKey(const Key('preset_browser_dialog')), findsNothing);

          unawaited(
            showDialog<void>(
              context: hostContext,
              builder: (_) => PresetBrowserDialog(controller: controller),
            ),
          );
          await _settleStudio(tester);
          expect(
            find.byKey(const Key('preset_browser_dialog')),
            findsOneWidget,
          );
          await tester.sendKeyEvent(LogicalKeyboardKey.escape);
          await _settleStudio(tester);
          expect(find.byKey(const Key('preset_browser_dialog')), findsNothing);

          // (D) Songs (ProjectManagerDialog): Tab -> Enter on Import toggle & MIDI mode -> Escape closes.
          unawaited(ProjectManagerDialog.show(hostContext, controller));
          await _settleStudio(tester);
          expect(
            find.byKey(const Key('project_manager_dialog')),
            findsOneWidget,
          );

          expect(
            await _tabUntilKeyFocused(
              tester,
              const Key('project_manager_toggle_import'),
            ),
            isTrue,
          );
          await tester.sendKeyEvent(LogicalKeyboardKey.enter);
          await _settleStudio(tester);

          expect(
            await _tabUntilKeyFocused(
              tester,
              const Key('project_manager_midi_mode_btn'),
            ),
            isTrue,
          );
          expect(find.text('MIDI: Append'), findsOneWidget);
          await tester.sendKeyEvent(LogicalKeyboardKey.space);
          await _settleStudio(tester);
          expect(find.text('MIDI: New'), findsOneWidget);

          await tester.sendKeyEvent(LogicalKeyboardKey.escape);
          await _settleStudio(tester);
          expect(find.byKey(const Key('project_manager_dialog')), findsNothing);

          // (E) CollabSessionDialog: Tab to Copy Link -> Space activates -> Escape closes.
          unawaited(
            showDialog<void>(
              context: hostContext,
              builder:
                  (_) => StudioThemeScope(
                    theme: controller.themeManager.theme,
                    themeManager: controller.themeManager,
                    child: CollabSessionDialog(controller: controller),
                  ),
            ),
          );
          await _settleStudio(tester);
          expect(
            find.byKey(const Key('collab_session_dialog')),
            findsOneWidget,
          );

          expect(
            await _tabUntilKeyFocused(
              tester,
              const Key('collab_copy_deeplink_button'),
            ),
            isTrue,
            reason:
                'Tab traversal must reach Copy Link TonaZeroLatencyTap in CollabSessionDialog',
          );
          await tester.sendKeyEvent(LogicalKeyboardKey.space);
          await _settleStudio(tester);
          expect(find.text('Copied!'), findsOneWidget);

          await tester.sendKeyEvent(LogicalKeyboardKey.escape);
          await _settleStudio(tester);
          expect(find.byKey(const Key('collab_session_dialog')), findsNothing);

          // (F) CommandPaletteModal: Tab from search box to command row -> Space executes; Tab off search -> Escape closes.
          CommandPaletteItem? executedPaletteItem;
          unawaited(
            CommandPaletteModal.show<void>(
              hostContext,
              controller: controller,
              onActionExecuted:
                  (CommandPaletteItem item) => executedPaletteItem = item,
            ),
          );
          await _settleStudio(tester);
          expect(
            find.byKey(const Key('command_palette_modal')),
            findsOneWidget,
          );

          // Tab past Esc badge onto first command item row and activate via Space!
          await tester.sendKeyEvent(LogicalKeyboardKey.tab);
          await tester.pump();
          await tester.sendKeyEvent(LogicalKeyboardKey.tab);
          await tester.pump();
          await tester.sendKeyEvent(LogicalKeyboardKey.space);
          await _settleStudio(tester);
          expect(find.byKey(const Key('command_palette_modal')), findsNothing);
          expect(executedPaletteItem, isNotNull);

          // Re-open CommandPaletteModal, Tab off search input onto Esc badge, and press Escape!
          unawaited(
            CommandPaletteModal.show<void>(hostContext, controller: controller),
          );
          await _settleStudio(tester);
          expect(
            find.byKey(const Key('command_palette_modal')),
            findsOneWidget,
          );
          await tester.sendKeyEvent(LogicalKeyboardKey.tab);
          await tester.pump();
          await tester.sendKeyEvent(LogicalKeyboardKey.escape);
          await _settleStudio(tester);
          expect(
            find.byKey(const Key('command_palette_modal')),
            findsNothing,
            reason:
                'Escape must close CommandPaletteModal even when focus left _searchFocusNode',
          );

          // (G) InlineAgentPromptModal & InlineElementCommentDialog: Tab traversal & Escape dismissal.
          unawaited(
            InlineAgentPromptModal.show(
              context: hostContext,
              controller: controller,
            ),
          );
          await _settleStudio(tester);
          expect(
            find.byKey(const Key('inline_agent_prompt_modal')),
            findsOneWidget,
          );
          await tester.sendKeyEvent(LogicalKeyboardKey.tab);
          await tester.pump();
          await tester.sendKeyEvent(LogicalKeyboardKey.escape);
          await _settleStudio(tester);
          expect(
            find.byKey(const Key('inline_agent_prompt_modal')),
            findsNothing,
          );

          unawaited(
            showInlineElementCommentDialog(
              hostContext,
              controller: controller,
              elementKind: 'device_card',
              elementId: 'lead:PolySynth',
              trackId: 'lead',
              deviceId: 'PolySynth',
            ),
          );
          await _settleStudio(tester);
          expect(
            find.byKey(
              const Key('inline_comment_dialog_device_card_lead:PolySynth'),
            ),
            findsOneWidget,
          );
          await tester.sendKeyEvent(LogicalKeyboardKey.escape);
          await _settleStudio(tester);
          expect(
            find.byKey(
              const Key('inline_comment_dialog_device_card_lead:PolySynth'),
            ),
            findsNothing,
          );
          expect(tester.takeException(), isNull);
        },
      );
    },
  );
}
