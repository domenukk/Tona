import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:tona/src/core/bridge/tona_rust_bridge.dart';
import 'package:tona/src/core/bridge/web_audio/web_audio_driver.dart';
import 'package:tona/src/core/protocol/studio_protocol.g.dart';
import 'package:tona/src/features/preferences/theme_manager.dart';
import 'package:tona/src/features/studio/device_modulator_slot_bar.dart';
import 'package:tona/src/features/studio/hardware_device_rack_strip.dart';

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

class _TestRecordingController extends TonaStudioController {
  _TestRecordingController({
    required super.bridge,
    required super.webAudioDriver,
    super.initialScript,
  });
  final List<StudioIntent> capturedIntents = <StudioIntent>[];
  @override
  bool postIntent(StudioIntent intent, {ClientSeq? clientSeq}) {
    capturedIntents.add(intent);
    return true;
  }
}

void main() {
  TestWidgetsFlutterBinding.ensureInitialized();

  group('M4.7: Per-device modulators & slot bar Gate R Tests', () {
    const testTrackId = TrackId(1);
    const testDeviceId = DeviceId(10);
    const testParamId = ParamId(101);

    testWidgets('Tapping + LFO dispatches StudioIntentAddModulator with Lfo', (
      WidgetTester tester,
    ) async {
      StudioIntent? dispatchedIntent;

      await tester.pumpWidget(
        MaterialApp(
          home: Scaffold(
            body: Center(
              child: SizedBox(
                width: 600.0,
                height: 80.0,
                child: DeviceModulatorSlotBar(
                  trackId: testTrackId,
                  deviceId: testDeviceId,
                  targetParamId: testParamId,
                  modulators: const <ModulatorEntry>[],
                  onDispatchIntent: (StudioIntent intent) {
                    dispatchedIntent = intent;
                  },
                ),
              ),
            ),
          ),
        ),
      );

      final addLfoFinder = find.byKey(const Key('btn_add_lfo'));
      expect(addLfoFinder, findsOneWidget);

      await tester.tap(addLfoFinder);
      await tester.pumpAndSettle();

      expect(dispatchedIntent, isNotNull);
      expect(dispatchedIntent, isA<StudioIntentAddModulator>());
      final intent = dispatchedIntent! as StudioIntentAddModulator;
      expect(intent.trackId, equals(testTrackId));
      expect(intent.modulatorType, equals('Lfo'));
      expect(intent.targetDeviceId, equals(testDeviceId));
      expect(intent.targetParamId, equals(testParamId));
    });

    testWidgets(
      'Tapping + EnvFollow dispatches StudioIntentAddModulator with EnvFollow',
      (WidgetTester tester) async {
        StudioIntent? dispatchedIntent;

        await tester.pumpWidget(
          MaterialApp(
            home: Scaffold(
              body: Center(
                child: SizedBox(
                  width: 600.0,
                  height: 80.0,
                  child: DeviceModulatorSlotBar(
                    trackId: testTrackId,
                    deviceId: testDeviceId,
                    targetParamId: testParamId,
                    modulators: const <ModulatorEntry>[],
                    onDispatchIntent: (StudioIntent intent) {
                      dispatchedIntent = intent;
                    },
                  ),
                ),
              ),
            ),
          ),
        );

        final addEnvFinder = find.byKey(const Key('btn_add_env_follow'));
        expect(addEnvFinder, findsOneWidget);

        await tester.tap(addEnvFinder);
        await tester.pumpAndSettle();

        expect(dispatchedIntent, isNotNull);
        expect(dispatchedIntent, isA<StudioIntentAddModulator>());
        final intent = dispatchedIntent! as StudioIntentAddModulator;
        expect(intent.trackId, equals(testTrackId));
        expect(intent.modulatorType, equals('EnvFollow'));
        expect(intent.targetDeviceId, equals(testDeviceId));
      },
    );

    testWidgets(
      'Renders modulator chips with depth slider and remove button; slider dispatches StudioIntentSetModulationDepth',
      (WidgetTester tester) async {
        StudioIntent? dispatchedIntent;

        const sampleMod = ModulatorEntry(
          id: 42,
          modulatorType: 'Lfo',
          targetDeviceId: testDeviceId,
          targetParamId: testParamId,
          depth: 0.5,
        );

        await tester.pumpWidget(
          MaterialApp(
            home: Scaffold(
              body: Center(
                child: SizedBox(
                  width: 600.0,
                  height: 80.0,
                  child: DeviceModulatorSlotBar(
                    trackId: testTrackId,
                    deviceId: testDeviceId,
                    targetParamId: testParamId,
                    modulators: const <ModulatorEntry>[sampleMod],
                    onDispatchIntent: (StudioIntent intent) {
                      dispatchedIntent = intent;
                    },
                  ),
                ),
              ),
            ),
          ),
        );

        // Verify chip exists with Key('mod_chip_${mod.id}')
        expect(find.byKey(const Key('mod_chip_42')), findsOneWidget);
        expect(find.byKey(const Key('btn_remove_mod_42')), findsOneWidget);

        // Adjust slider
        final sliderFinder = find.byType(Slider);
        expect(sliderFinder, findsOneWidget);

        await tester.drag(sliderFinder, const Offset(50.0, 0.0));
        await tester.pumpAndSettle();

        expect(dispatchedIntent, isNotNull);
        expect(dispatchedIntent, isA<StudioIntentSetModulationDepth>());
        final intent = dispatchedIntent! as StudioIntentSetModulationDepth;
        expect(intent.trackId, equals(testTrackId));
        expect(intent.modulatorId, equals(42));
        expect(intent.depth, greaterThan(0.5));
      },
    );

    testWidgets(
      'Tapping remove button dispatches StudioIntentRemoveModulator',
      (WidgetTester tester) async {
        StudioIntent? dispatchedIntent;

        const sampleMod = ModulatorEntry(
          id: 42,
          modulatorType: 'Lfo',
          targetDeviceId: testDeviceId,
          targetParamId: testParamId,
          depth: 0.5,
        );

        await tester.pumpWidget(
          MaterialApp(
            home: Scaffold(
              body: Center(
                child: SizedBox(
                  width: 600.0,
                  height: 80.0,
                  child: DeviceModulatorSlotBar(
                    trackId: testTrackId,
                    deviceId: testDeviceId,
                    targetParamId: testParamId,
                    modulators: const <ModulatorEntry>[sampleMod],
                    onDispatchIntent: (StudioIntent intent) {
                      dispatchedIntent = intent;
                    },
                  ),
                ),
              ),
            ),
          ),
        );

        final removeButtonFinder = find.byKey(const Key('btn_remove_mod_42'));
        expect(removeButtonFinder, findsOneWidget);

        await tester.tap(removeButtonFinder);
        await tester.pumpAndSettle();

        expect(dispatchedIntent, isNotNull);
        expect(dispatchedIntent, isA<StudioIntentRemoveModulator>());
        final intent = dispatchedIntent! as StudioIntentRemoveModulator;
        expect(intent.trackId, equals(testTrackId));
        expect(intent.modulatorId, equals(42));
      },
    );

    testWidgets(
      'Tapping route picker on chip dispatches StudioIntentAddModulator with next parameter target',
      (WidgetTester tester) async {
        StudioIntent? dispatchedIntent;

        const sampleMod = ModulatorEntry(
          id: 42,
          modulatorType: 'Lfo',
          targetDeviceId: testDeviceId,
          targetParamId: testParamId,
          depth: 0.5,
        );

        await tester.pumpWidget(
          MaterialApp(
            home: Scaffold(
              body: Center(
                child: SizedBox(
                  width: 600.0,
                  height: 80.0,
                  child: DeviceModulatorSlotBar(
                    trackId: testTrackId,
                    deviceId: testDeviceId,
                    targetParamId: testParamId,
                    availableParamIds: const <ParamId>[
                      ParamId(101),
                      ParamId(102),
                    ],
                    modulators: const <ModulatorEntry>[sampleMod],
                    onDispatchIntent: (StudioIntent intent) {
                      dispatchedIntent = intent;
                    },
                  ),
                ),
              ),
            ),
          ),
        );

        final pickerFinder = find.byKey(const Key('mod_route_picker_42'));
        expect(pickerFinder, findsOneWidget);

        await tester.tap(pickerFinder);
        await tester.pumpAndSettle();

        expect(dispatchedIntent, isNotNull);
        expect(dispatchedIntent, isA<StudioIntentAddModulator>());
        final intent = dispatchedIntent! as StudioIntentAddModulator;
        expect(intent.trackId, equals(testTrackId));
        expect(intent.modulatorType, equals('Lfo'));
        expect(intent.targetDeviceId, equals(testDeviceId));
        expect(intent.targetParamId, equals(const ParamId(102)));
      },
    );

    testWidgets(
      'Modulator depth ring and badge are rendered on modulated knob in HardwareDeviceRackStrip',
      (WidgetTester tester) async {
        const script = '''
bpm: 128
root: C3
lead = PolySynth(waveform: #saw).lpf(1200hz, res: 0.40)
#intro 4bars {
    lead [C4@0.85 _]
}
''';
        final controller = _TestRecordingController(
          bridge: TonaRustBridge.open(),
          webAudioDriver: _SilentWebAudioDriver(),
          initialScript: script,
        );
        addTearDown(controller.dispose);
        await controller.initialize(startTelemetryLoop: false);

        controller.store.devicesSliceNotifier.value = const DevicesSlice(
          sliceVersion: SliceVersion(1),
          trackDevices: <TrackDevicesEntry>[
            TrackDevicesEntry(
              trackId: TrackId(1),
              devices: <DeviceEntry>[
                DeviceEntry(
                  id: DeviceId(102),
                  deviceType: 'LPF',
                  slotIndex: 0,
                  bypassed: false,
                  params: <ParamEntry>[
                    ParamEntry(id: ParamId(1), value: 1200.0),
                    ParamEntry(id: ParamId(2), value: 0.40),
                  ],
                ),
              ],
              modulators: <ModulatorEntry>[
                ModulatorEntry(
                  id: 77,
                  modulatorType: 'Lfo',
                  targetDeviceId: DeviceId(102),
                  targetParamId: ParamId(1),
                  depth: 0.65,
                ),
              ],
              automationLanes: <AutomationLaneEntry>[],
            ),
          ],
        );

        controller.selectTrackByIndex(0);

        await tester.pumpWidget(
          MaterialApp(
            home: Scaffold(
              body: HardwareDeviceRackStrip(
                controller: controller,
                studioTheme: StudioThemeData.nordicObsidian,
              ),
            ),
          ),
        );
        await tester.pumpAndSettle();

        // Modulator chip rendered in rack strip
        expect(find.byKey(const Key('mod_chip_77')), findsOneWidget);

        // Modulated knob (cutoff) has depth ring and badge
        expect(find.byKey(const Key('modulator_depth_ring')), findsOneWidget);
        expect(find.byKey(const Key('mod_badge_cutoff')), findsOneWidget);

        // Unmodulated knob (res) does not have badge
        expect(find.byKey(const Key('mod_badge_res')), findsNothing);
      },
    );

    testWidgets(
      'Dragging modulator chip onto unmodulated knob dispatches StudioIntentAddModulator',
      (WidgetTester tester) async {
        tester.view.physicalSize = const Size(1280, 800);
        tester.view.devicePixelRatio = 1.0;
        addTearDown(() {
          tester.view.resetPhysicalSize();
          tester.view.resetDevicePixelRatio();
        });
        const script = '''
bpm: 128
root: C3
lead = PolySynth(waveform: #saw).lpf(1200hz, res: 0.40)
#intro 4bars {
    lead [C4@0.85 _]
}
''';
        final controller = _TestRecordingController(
          bridge: TonaRustBridge.open(),
          webAudioDriver: _SilentWebAudioDriver(),
          initialScript: script,
        );
        addTearDown(controller.dispose);
        await controller.initialize(startTelemetryLoop: false);

        controller.store.devicesSliceNotifier.value = const DevicesSlice(
          sliceVersion: SliceVersion(1),
          trackDevices: <TrackDevicesEntry>[
            TrackDevicesEntry(
              trackId: TrackId(1),
              devices: <DeviceEntry>[
                DeviceEntry(
                  id: DeviceId(102),
                  deviceType: 'LPF',
                  slotIndex: 0,
                  bypassed: false,
                  params: <ParamEntry>[
                    ParamEntry(id: ParamId(1), value: 1200.0),
                    ParamEntry(id: ParamId(2), value: 0.40),
                  ],
                ),
              ],
              modulators: <ModulatorEntry>[
                ModulatorEntry(
                  id: 77,
                  modulatorType: 'Lfo',
                  targetDeviceId: DeviceId(102),
                  targetParamId: ParamId(1),
                  depth: 0.65,
                ),
              ],
              automationLanes: <AutomationLaneEntry>[],
            ),
          ],
        );

        controller.selectTrackByIndex(0);

        await tester.pumpWidget(
          MaterialApp(
            home: Scaffold(
              body: HardwareDeviceRackStrip(
                controller: controller,
                studioTheme: StudioThemeData.nordicObsidian,
              ),
            ),
          ),
        );
        await tester.pumpAndSettle();

        final chipFinder = find.byKey(const Key('mod_chip_77'));
        final resKnobFinder = find.byKey(const Key('knob_res'));
        expect(chipFinder, findsOneWidget);
        expect(resKnobFinder, findsOneWidget);

        // Drag chip onto resonance knob
        final firstLocation = tester.getCenter(find.text('Lfo 77'));
        final targetLocation = tester.getCenter(resKnobFinder);
        final testGesture = await tester.startGesture(firstLocation);
        await tester.pump();
        await testGesture.moveTo(targetLocation);
        await tester.pump();
        await testGesture.up();
        await tester.pumpAndSettle();

        final addModIntents =
            controller.capturedIntents
                .whereType<StudioIntentAddModulator>()
                .toList();
        expect(addModIntents, isNotEmpty);
        final lastAdd = addModIntents.last;
        expect(lastAdd.trackId, equals(const TrackId(1)));
        expect(lastAdd.targetDeviceId, equals(const DeviceId(102)));
        expect(lastAdd.targetParamId, equals(const ParamId(2)));
        expect(lastAdd.modulatorType, equals('Lfo'));
      },
    );

    testWidgets(
      'Gate R (M12.1): Adding, adjusting depth, and removing a modulator writes/updates/removes -> target.param cable in controller.sourceCode and supports multiple modulators without duplicate keys',
      (WidgetTester tester) async {
        const script = '''
bpm: 128
root: C3
scale: #minor

lead = PolySynth(waveform: #saw, cutoff: 1200hz, res: 0.40)

#intro 4bars {
    lead [C4 _ E4 _ G4 _ B4 _]
}
''';
        final controller = TonaStudioController(
          bridge: TonaRustBridge.open(),
          webAudioDriver: _SilentWebAudioDriver(),
          initialScript: script,
        );
        addTearDown(controller.dispose);
        await controller.initialize(
          startTelemetryLoop: false,
          restoreFromDisk: false,
        );
        controller.loadScript(script, quantized: false);

        final leadTrackEntry =
            controller.store.devicesSlice?.trackDevices.firstOrNull;
        final leadTrackId = leadTrackEntry?.trackId ?? const TrackId(1);
        final leadDeviceId =
            leadTrackEntry?.devices.firstOrNull?.id ?? const DeviceId(101);

        // 1. Add LFO modulator on Track 1 (lead), param 1 (cutoff)
        controller.postIntent(
          StudioIntentAddModulator(
            trackId: leadTrackId,
            modulatorType: 'Lfo',
            targetDeviceId: leadDeviceId,
            targetParamId: const ParamId(1),
          ),
        );
        await tester.pump();
        expect(controller.sourceCode, contains('Lfo('));
        expect(controller.sourceCode, contains('-> lead.cutoff'));

        final addedModId =
            controller.store.devicesSlice?.trackDevices
                .where((e) => e.trackId == leadTrackId)
                .firstOrNull
                ?.modulators
                .firstOrNull
                ?.id ??
            1;

        // 2. Update modulation depth to 0.80
        controller.postIntent(
          StudioIntentSetModulationDepth(
            trackId: leadTrackId,
            modulatorId: addedModId,
            depth: 0.80,
          ),
        );
        await tester.pump();
        expect(controller.sourceCode, contains('* 0.8 -> lead.cutoff'));

        // 3. Render DeviceModulatorSlotBar with 2 modulators and verify no duplicate key exception
        await tester.pumpWidget(
          MaterialApp(
            home: Scaffold(
              body: DeviceModulatorSlotBar(
                trackId: leadTrackId,
                deviceId: leadDeviceId,
                targetParamId: const ParamId(1),
                modulators: <ModulatorEntry>[
                  ModulatorEntry(
                    id: addedModId,
                    modulatorType: 'Lfo',
                    targetDeviceId: leadDeviceId,
                    targetParamId: const ParamId(1),
                    depth: 0.80,
                  ),
                  ModulatorEntry(
                    id: addedModId + 1,
                    modulatorType: 'EnvFollow',
                    targetDeviceId: leadDeviceId,
                    targetParamId: const ParamId(2),
                    depth: 0.45,
                  ),
                ],
                onDispatchIntent: controller.postIntent,
              ),
            ),
          ),
        );
        await tester.pumpAndSettle();
        expect(tester.takeException(), isNull);
        expect(find.byKey(const Key('mod_route_depth_slider')), findsOneWidget);
        expect(
          find.byKey(Key('mod_route_depth_slider_$addedModId')),
          findsOneWidget,
        );
        expect(
          find.byKey(Key('mod_route_depth_slider_${addedModId + 1}')),
          findsOneWidget,
        );

        // 4. Remove modulator and verify cable is removed from sourceCode
        controller.postIntent(
          StudioIntentRemoveModulator(
            trackId: leadTrackId,
            modulatorId: addedModId,
          ),
        );
        await tester.pump();
        expect(controller.sourceCode, isNot(contains('-> lead.cutoff')));
      },
    );
  });
}
