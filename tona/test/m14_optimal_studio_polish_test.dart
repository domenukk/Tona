import 'dart:io';

import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:tona/main.dart';
import 'package:tona/src/core/protocol/studio_protocol.g.dart';

import 'test_font_loader.dart';

bool _isOver200PercentReadout(String text) {
  final t = text.trim();
  if (!t.endsWith('%')) return false;
  final numPart = t.substring(0, t.length - 1).trim();
  final val = double.tryParse(numPart);
  return val != null && val.abs() > 200.0;
}

void main() {
  setUpAll(() async {
    TestWidgetsFlutterBinding.ensureInitialized();
    await loadRealTestFonts();
  });

  testWidgets(
    'M14.1: DeviceCardData.fromEntry resolves slotLensValues accurately with zero 14000% or >200% unitless readouts across all 13 presets',
    (WidgetTester tester) async {
      final tempDir = Directory(
        '${Directory.systemTemp.path}/tona_m14_1_verify',
      );
      if (tempDir.existsSync()) {
        tempDir.deleteSync(recursive: true);
      }
      tempDir.createSync(recursive: true);
      addTearDown(() {
        if (tempDir.existsSync()) {
          tempDir.deleteSync(recursive: true);
        }
      });

      final bridge = TonaRustBridge.open(storageDirPath: tempDir.path);
      final controller = TonaStudioController(
        bridge: bridge,
        initialIsPlaying: false,
      );
      addTearDown(controller.dispose);

      await controller.initialize(startTelemetryLoop: false);
      expect(
        controller.presets.length,
        greaterThanOrEqualTo(13),
        reason: 'Expected all 13 built-in studio presets',
      );

      // 1. Verify all 13 built-in presets produce zero >200% unitless percentage readouts
      for (final preset in controller.presets) {
        controller.loadScript(preset.code, quantized: false);
        controller.selectTrackByIndex(0);

        final slice = controller.store.devicesSlice;
        if (slice != null) {
          for (int t = 0; t < slice.trackDevices.length; t++) {
            final td = slice.trackDevices[t];
            final trackName =
                t < controller.lens.instruments.length
                    ? controller.lens.instruments[t].instrumentId
                    : null;
            for (final entry in td.devices) {
              final card = DeviceCardData.fromEntry(
                entry,
                controller.moduleCatalog,
                td.modulators,
                controller.lens,
                trackName,
              );
              for (final param in card.params) {
                expect(
                  _isOver200PercentReadout(param.formattedValue),
                  isFalse,
                  reason:
                      'Preset "${preset.id}" track "$trackName" device "${card.name}" param "${param.name}" produced invalid readout "${param.formattedValue}"',
                );
              }
            }
          }
        }
      }

      // 2. Load concrete_monolith and verify 1. DrumMachine renders 35% for punch and 340 ms for decay
      // even if a stale DeviceEntry carries 140.0 in params[0]
      final monolith = controller.presets.firstWhere(
        (p) => p.id == 'concrete_monolith',
      );
      controller.loadScript(monolith.code, quantized: false);
      controller.selectTrackByIndex(0);

      tester.view.physicalSize = const Size(1440, 900);
      tester.view.devicePixelRatio = 1.0;
      addTearDown(() {
        tester.view.resetPhysicalSize();
        tester.view.resetDevicePixelRatio();
      });

      await tester.pumpWidget(
        TonaLiveStudioApp(controller: controller, initialShowCodeEditor: false),
      );
      await tester.pumpAndSettle();

      final mismatchedCard = DeviceCardData.fromEntry(
        const DeviceEntry(
          id: DeviceId(101),
          deviceType: 'DrumMachine',
          slotIndex: 0,
          bypassed: false,
          params: <ParamEntry>[
            ParamEntry(id: ParamId(0), value: 140.0),
            ParamEntry(id: ParamId(1), value: 140.0),
          ],
        ),
        controller.moduleCatalog,
        const <ModulatorEntry>[],
        controller.lens,
        'kick',
      );
      final punchParam = mismatchedCard.params.firstWhere(
        (p) => p.name == 'punch',
      );
      final decayParam = mismatchedCard.params.firstWhere(
        (p) => p.name == 'decay',
      );
      expect(punchParam.formattedValue, equals('35%'));
      expect(decayParam.formattedValue, equals('340 ms'));

      expect(find.text('14000%'), findsNothing);
      expect(find.text('35%'), findsWidgets);
      expect(find.text('340 ms'), findsWidgets);
      expect(
        controller.lens.instruments.where((i) => i.moduleType.contains('Drum')),
        isNotEmpty,
      );
      expect(
        find.text(
          'No drum patterns (kick [...] / .step / .four / .euclid) in section.',
        ),
        findsNothing,
      );
      expect(find.textContaining('midnight_serenade'), findsNothing);

      // 3. Also verify canonical Drum(#kick, punch: 0.68, decay: 140ms) script renders 68% and 140 ms and populates drumPatterns
      controller.loadScript(
        'bpm: 135\n'
        'kick = Drum(#kick, punch: 0.68, decay: 140ms)\n'
        '#main 4bars {\n'
        '    kick [X _ _ _  X _ _ _]\n'
        '}\n'
        'song {\n'
        '    #main\n'
        '}\n',
        quantized: false,
      );
      controller.selectTrackByIndex(0);
      await tester.pumpAndSettle();

      expect(controller.lens.drumPatterns, isNotEmpty);
      expect(find.text('68%'), findsWidgets);
      expect(find.text('140 ms'), findsWidgets);
      expect(find.text('14000%'), findsNothing);
    },
  );

  testWidgets(
    'M14.2: BottomDetailTray split-pane mode compacts DeviceCardMiniVisualizer to 64px and caps visible knobs to 4 with zero clipping, while Devices tab shows 96px visualizers and all knobs',
    (WidgetTester tester) async {
      final tempDir = Directory(
        '${Directory.systemTemp.path}/tona_m14_2_verify',
      );
      if (tempDir.existsSync()) {
        tempDir.deleteSync(recursive: true);
      }
      tempDir.createSync(recursive: true);
      addTearDown(() {
        if (tempDir.existsSync()) {
          tempDir.deleteSync(recursive: true);
        }
      });

      final bridge = TonaRustBridge.open(storageDirPath: tempDir.path);
      final controller = TonaStudioController(
        bridge: bridge,
        initialIsPlaying: false,
      );
      addTearDown(controller.dispose);

      await controller.initialize(startTelemetryLoop: false);
      final monolith = controller.presets.firstWhere(
        (p) => p.id == 'concrete_monolith',
      );
      controller.loadScript(monolith.code, quantized: false);

      tester.view.physicalSize = const Size(1440, 900);
      tester.view.devicePixelRatio = 1.0;
      addTearDown(() {
        tester.view.resetPhysicalSize();
        tester.view.resetDevicePixelRatio();
      });

      await tester.pumpWidget(
        TonaLiveStudioApp(controller: controller, initialShowCodeEditor: false),
      );
      await tester.pumpAndSettle();

      // Verify sub_rumble exists without sub_mono strip, then select dub_chord (PolySynth with >4 params)
      final subIdx = controller.arrangementTrackStrips.indexWhere(
        (s) => s.name == 'sub_rumble',
      );
      expect(subIdx, greaterThanOrEqualTo(0));
      expect(
        controller.arrangementTrackStrips.any((s) => s.name == 'sub_mono'),
        isFalse,
      );
      final polyIdx = controller.arrangementTrackStrips.indexWhere(
        (s) => s.name == 'dub_chord',
      );
      expect(polyIdx, greaterThanOrEqualTo(0));
      controller.selectTrackByIndex(polyIdx);
      await tester.pumpAndSettle();

      // 1. In Pattern split-pane mode, HardwareDeviceRackStrip has compactSplitPane: true
      final rackFinder = find.byType(HardwareDeviceRackStrip);
      expect(rackFinder, findsOneWidget);
      final rackWidget = tester.widget<HardwareDeviceRackStrip>(rackFinder);
      expect(rackWidget.compactSplitPane, isTrue);

      final rackRect = tester.getRect(rackFinder);
      expect(rackRect.width, lessThanOrEqualTo(500.0));

      final visualizerFinder = find.descendant(
        of: rackFinder,
        matching: find.byType(DeviceCardMiniVisualizer),
      );
      expect(visualizerFinder, findsWidgets);
      final firstVisualizerSize = tester.getSize(visualizerFinder.first);
      expect(firstVisualizerSize.width, equals(64.0));

      final polyCardFinder = find.byKey(const Key('device_card_PolySynth'));
      expect(polyCardFinder, findsOneWidget);
      expect(find.byKey(const Key('device_card_MidSide')), findsNothing);
      final compactKnobsFinder = find.descendant(
        of: polyCardFinder,
        matching: find.byType(DeviceRackPeerKnobControl),
      );
      expect(compactKnobsFinder.evaluate().length, equals(4));

      // Verify neither knob nor card is clipped at the split divider
      for (final knobEl in compactKnobsFinder.evaluate()) {
        final knobRect =
            (knobEl.renderObject! as RenderBox).localToGlobal(Offset.zero) &
            knobEl.size!;
        expect(
          knobRect.right,
          lessThanOrEqualTo(rackRect.right),
          reason:
              'Compact split pane knob must not clip past the split divider',
        );
      }

      // 2. Switch to full Devices tab (compactSplitPane: false)
      final devicesTabFinder = find.byKey(BottomDetailTrayKeys.tabDevices);
      expect(devicesTabFinder, findsOneWidget);
      await tester.tap(devicesTabFinder);
      await tester.pumpAndSettle();

      final fullRackWidget = tester.widget<HardwareDeviceRackStrip>(rackFinder);
      expect(fullRackWidget.compactSplitPane, isFalse);
      expect(find.byKey(const Key('device_card_MidSide')), findsNothing);
      expect(find.byKey(const Key('device_card_PolySynth')), findsOneWidget);

      final fullKnobsFinder = find.descendant(
        of: polyCardFinder,
        matching: find.byType(DeviceRackPeerKnobControl),
      );
      expect(
        fullKnobsFinder.evaluate().length,
        greaterThan(4),
        reason: 'Full Devices tab must render all PolySynth knobs (>4)',
      );

      // Select <=2-card track (hat_c) on full Devices tab and verify 96px full-width visualizer
      controller.selectInstrument('hat_c');
      await tester.pumpAndSettle();
      final fullVisualizerSize = tester.getSize(visualizerFinder.first);
      expect(fullVisualizerSize.width, equals(96.0));
    },
  );
}
