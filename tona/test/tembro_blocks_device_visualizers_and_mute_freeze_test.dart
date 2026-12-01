import 'dart:io';

import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:tona/src/core/bridge/tona_rust_bridge.dart';
import 'package:tona/src/core/protocol/studio_protocol.g.dart';
import 'package:tona/src/features/preferences/theme_manager.dart';
import 'package:tona/src/features/studio/hardware_device_rack_strip.dart';

void main() {
  group('TEMBRO Blocks Device Visualizers, Mute/Bypass Freeze & Micro-Actions', () {
    testWidgets(
      'routes Comb/Flanger, Chorus/Phaser, Drum/Kick, and Arp/Chordifier cards to TEMBRO Blocks archetype painters',
      (WidgetTester tester) async {
        final tempDir = Directory.systemTemp.createTempSync('tona_tembro_1_');
        addTearDown(() {
          if (tempDir.existsSync()) tempDir.deleteSync(recursive: true);
        });
        final bridge = TonaRustBridge.open(storageDirPath: tempDir.path);
        final controller = TonaStudioController(bridge: bridge);
        addTearDown(controller.dispose);

        final devices = <DeviceEntry>[
          const DeviceEntry(
            id: DeviceId(10),
            deviceType: 'Comb',
            slotIndex: 0,
            bypassed: false,
            params: <ParamEntry>[
              ParamEntry(id: ParamId(1), value: 463.0),
              ParamEntry(id: ParamId(2), value: 0.68),
            ],
          ),
          const DeviceEntry(
            id: DeviceId(11),
            deviceType: 'Chorus',
            slotIndex: 1,
            bypassed: false,
            params: <ParamEntry>[
              ParamEntry(id: ParamId(1), value: 0.64),
              ParamEntry(id: ParamId(2), value: 0.62),
            ],
          ),
          const DeviceEntry(
            id: DeviceId(12),
            deviceType: 'DrumMachine',
            slotIndex: 2,
            bypassed: false,
            params: <ParamEntry>[
              ParamEntry(id: ParamId(1), value: 0.42),
              ParamEntry(id: ParamId(2), value: 0.36),
            ],
          ),
          const DeviceEntry(
            id: DeviceId(13),
            deviceType: 'Arp',
            slotIndex: 3,
            bypassed: false,
            params: <ParamEntry>[
              ParamEntry(id: ParamId(1), value: 5.0),
              ParamEntry(id: ParamId(2), value: 0.5),
            ],
          ),
        ];

        await tester.pumpWidget(
          MaterialApp(
            home: Scaffold(
              body: SizedBox(
                width: 1400,
                height: 220,
                child: HardwareDeviceRackStrip(
                  controller: controller,
                  studioTheme: StudioThemeData.nordicObsidian,
                  devices: devices,
                ),
              ),
            ),
          ),
        );
        await tester.pump();

        expect(
          find.byKey(const Key('device_visualizer_spring_10')),
          findsOneWidget,
        );
        expect(
          find.byKey(const Key('device_visualizer_modulation_11')),
          findsOneWidget,
        );
        expect(
          find.byKey(const Key('device_visualizer_bounce_12')),
          findsOneWidget,
        );
        expect(
          find.byKey(const Key('device_visualizer_polygon_arp_13')),
          findsOneWidget,
        );

        final springPaint = tester.widget<CustomPaint>(
          find.descendant(
            of: find.byKey(const Key('device_visualizer_spring_10')),
            matching: find.byType(CustomPaint),
          ),
        );
        expect(springPaint.painter, isA<CombSpringResonatorPainter>());
        expect(
          (springPaint.painter! as CombSpringResonatorPainter).isFrozen,
          isFalse,
        );

        final modulationPaint = tester.widget<CustomPaint>(
          find.descendant(
            of: find.byKey(const Key('device_visualizer_modulation_11')),
            matching: find.byType(CustomPaint),
          ),
        );
        expect(modulationPaint.painter, isA<StereoChorusModulationPainter>());

        final bouncePaint = tester.widget<CustomPaint>(
          find.descendant(
            of: find.byKey(const Key('device_visualizer_bounce_12')),
            matching: find.byType(CustomPaint),
          ),
        );
        expect(bouncePaint.painter, isA<GravityBounceExciterPainter>());

        final polyPaint = tester.widget<CustomPaint>(
          find.descendant(
            of: find.byKey(const Key('device_visualizer_polygon_arp_13')),
            matching: find.byType(CustomPaint),
          ),
        );
        expect(polyPaint.painter, isA<PolygonKeyboardArpPainter>());
      },
    );

    testWidgets(
      'bypassing a device card desaturates card surface to #14161B and freezes physics painter',
      (WidgetTester tester) async {
        final tempDir = Directory.systemTemp.createTempSync('tona_tembro_2_');
        addTearDown(() {
          if (tempDir.existsSync()) tempDir.deleteSync(recursive: true);
        });
        final bridge = TonaRustBridge.open(storageDirPath: tempDir.path);
        final controller = TonaStudioController(bridge: bridge);
        addTearDown(controller.dispose);

        final devices = <DeviceEntry>[
          const DeviceEntry(
            id: DeviceId(21),
            deviceType: 'Comb',
            slotIndex: 0,
            bypassed: false,
            params: <ParamEntry>[
              ParamEntry(id: ParamId(1), value: 463.0),
              ParamEntry(id: ParamId(2), value: 0.68),
            ],
          ),
        ];

        await tester.pumpWidget(
          MaterialApp(
            home: Scaffold(
              body: SizedBox(
                width: 1200,
                height: 220,
                child: HardwareDeviceRackStrip(
                  controller: controller,
                  studioTheme: StudioThemeData.nordicObsidian,
                  devices: devices,
                ),
              ),
            ),
          ),
        );
        await tester.pump();

        Container cardContainer() =>
            tester.widget<Container>(find.byKey(const Key('device_card_Comb')));
        expect(
          (cardContainer().decoration! as BoxDecoration).color,
          StudioThemeData.nordicObsidian.background,
        );

        // Tap bypass toggle
        await tester.tap(find.byKey(const Key('btn_bypass_device_21')));
        await tester.pump();

        expect(
          (cardContainer().decoration! as BoxDecoration).color,
          StudioThemeData.nordicObsidian.surface,
        );

        final springPaint = tester.widget<CustomPaint>(
          find.descendant(
            of: find.byKey(const Key('device_visualizer_spring_21')),
            matching: find.byType(CustomPaint),
          ),
        );
        final painter = springPaint.painter! as CombSpringResonatorPainter;
        expect(painter.isFrozen, isTrue);
        expect(painter.phaseRad, 0.0);
      },
    );

    testWidgets(
      'Seed and Snap micro-actions dispatch bounded parameter updates on the card',
      (WidgetTester tester) async {
        tester.view.physicalSize = const Size(1200, 800);
        tester.view.devicePixelRatio = 1.0;
        addTearDown(() {
          tester.view.resetPhysicalSize();
          tester.view.resetDevicePixelRatio();
        });
        final tempDir = Directory.systemTemp.createTempSync('tona_tembro_3_');
        addTearDown(() {
          if (tempDir.existsSync()) tempDir.deleteSync(recursive: true);
        });
        final bridge = TonaRustBridge.open(storageDirPath: tempDir.path);
        final controller = TonaStudioController(bridge: bridge);
        addTearDown(controller.dispose);
        final dispatched = <StudioIntentSetDeviceParam>[];

        final devices = <DeviceEntry>[
          const DeviceEntry(
            id: DeviceId(31),
            deviceType: 'Comb',
            slotIndex: 0,
            bypassed: false,
            params: <ParamEntry>[
              ParamEntry(id: ParamId(1), value: 0.33),
              ParamEntry(id: ParamId(2), value: 0.71),
            ],
          ),
        ];

        await tester.pumpWidget(
          MaterialApp(
            home: Scaffold(
              body: SizedBox(
                width: 1200,
                height: 220,
                child: HardwareDeviceRackStrip(
                  controller: controller,
                  studioTheme: StudioThemeData.nordicObsidian,
                  devices: devices,
                  onDispatchIntent: (StudioIntent intent) {
                    if (intent is StudioIntentSetDeviceParam) {
                      dispatched.add(intent);
                    }
                  },
                ),
              ),
            ),
          ),
        );
        await tester.pump();

        await tester.tap(find.byKey(const Key('device_seed_31')));
        await tester.pump();
        expect(dispatched, isNotEmpty);

        dispatched.clear();
        await tester.tap(find.byKey(const Key('device_snap_31')));
        await tester.pump();
        expect(dispatched, isNotEmpty);
      },
    );
  });
}
