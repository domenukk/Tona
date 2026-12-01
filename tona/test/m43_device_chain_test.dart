import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:tona/src/core/bridge/tona_rust_bridge.dart';
import 'package:tona/src/core/bridge/web_audio/web_audio_driver.dart';
import 'package:tona/src/core/protocol/studio_protocol.g.dart';
import 'package:tona/src/features/editor/in_code_scrubber.dart';
import 'package:tona/src/features/preferences/theme_manager.dart';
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

  const script = '''
bpm: 128
root: C3
scale: #minor

lead = Saw().lpf(cutoff: 1200.hz, resonance: 0.40).reverb(room: 0.80, mix: 0.25)
empty_track = PolySynth()

#intro 4.bars {
    lead [C4 . Eb4 . G4 . Bb4 .]@0.85
}
''';

  group('M4.3: Dynamic AST-Derived Device Chain HardwareDeviceRackStrip', () {
    testWidgets(
      'a) Selecting a track with 3 devices renders exactly 3 dynamic cards matching device names',
      (WidgetTester tester) async {
        final controller = _TestRecordingController(
          bridge: TonaRustBridge.open(),
          webAudioDriver: _SilentWebAudioDriver(),
          initialScript: script,
        );
        addTearDown(controller.dispose);
        await controller.initialize(startTelemetryLoop: false);

        // Configure DevicesSlice with 3 devices for Track 1
        controller.store.devicesSliceNotifier.value = const DevicesSlice(
          sliceVersion: SliceVersion(1),
          trackDevices: <TrackDevicesEntry>[
            TrackDevicesEntry(
              trackId: TrackId(1),
              devices: <DeviceEntry>[
                DeviceEntry(
                  id: DeviceId(101),
                  deviceType: 'Saw',
                  slotIndex: 0,
                  bypassed: false,
                  params: <ParamEntry>[ParamEntry(id: ParamId(1), value: 0.35)],
                ),
                DeviceEntry(
                  id: DeviceId(102),
                  deviceType: 'LPF',
                  slotIndex: 1,
                  bypassed: false,
                  params: <ParamEntry>[
                    ParamEntry(id: ParamId(1), value: 1200.0),
                    ParamEntry(id: ParamId(2), value: 0.40),
                  ],
                ),
                DeviceEntry(
                  id: DeviceId(103),
                  deviceType: 'Reverb',
                  slotIndex: 2,
                  bypassed: false,
                  params: <ParamEntry>[
                    ParamEntry(id: ParamId(1), value: 0.80),
                    ParamEntry(id: ParamId(2), value: 0.25),
                  ],
                ),
              ],
              modulators: <ModulatorEntry>[],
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

        // Verify exactly 3 device cards are rendered with their names
        expect(find.text('Saw'), findsOneWidget);
        expect(find.text('LPF'), findsOneWidget);
        expect(find.text('Reverb'), findsOneWidget);

        expect(find.byKey(const Key('device_card_Saw')), findsOneWidget);
        expect(find.byKey(const Key('device_card_LPF')), findsOneWidget);
        expect(find.byKey(const Key('device_card_Reverb')), findsOneWidget);

        // Verify role keys are attached to real non-zero visible widgets (not 0x0 stubs)
        expect(
          tester
              .getSize(find.byKey(const Key('hardware_device_card_synth')))
              .width,
          greaterThan(0.0),
        );
        expect(
          tester
              .getSize(find.byKey(const Key('hardware_device_card_filter')))
              .width,
          greaterThan(0.0),
        );
        expect(
          tester
              .getSize(find.byKey(const Key('hardware_device_card_fx')))
              .width,
          greaterThan(0.0),
        );

        // Verify phantom cards from the old hardcoded 5-card rack are absent
        expect(
          find.byKey(const Key('hardware_device_card_scale')),
          findsNothing,
        );
        expect(
          find.byKey(const Key('hardware_device_card_adsr')),
          findsNothing,
        );
      },
    );

    testWidgets(
      'b) Each card contains tactile knobs bound to device parameters with Key("knob_\${param.name}")',
      (WidgetTester tester) async {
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
                  id: DeviceId(101),
                  deviceType: 'Saw',
                  slotIndex: 0,
                  bypassed: false,
                  params: <ParamEntry>[ParamEntry(id: ParamId(1), value: 0.35)],
                ),
                DeviceEntry(
                  id: DeviceId(102),
                  deviceType: 'LPF',
                  slotIndex: 1,
                  bypassed: false,
                  params: <ParamEntry>[
                    ParamEntry(id: ParamId(1), value: 1200.0),
                    ParamEntry(id: ParamId(2), value: 0.40),
                  ],
                ),
                DeviceEntry(
                  id: DeviceId(103),
                  deviceType: 'Reverb',
                  slotIndex: 2,
                  bypassed: false,
                  params: <ParamEntry>[
                    ParamEntry(id: ParamId(1), value: 0.80),
                    ParamEntry(id: ParamId(2), value: 0.25),
                  ],
                ),
              ],
              modulators: <ModulatorEntry>[],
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

        // Verify tactile knobs with Key('knob_${param.name}') exist from dynamic moduleCatalog
        expect(find.byKey(const Key('knob_drive')), findsOneWidget);
        expect(find.byKey(const Key('knob_cutoff')), findsOneWidget);
        expect(find.byKey(const Key('knob_resonance')), findsOneWidget);
        expect(find.byKey(const Key('knob_room')), findsOneWidget);
        expect(find.byKey(const Key('knob_mix')), findsOneWidget);
        expect(
          find.byKey(const Key('dock_tab_tonaScriptCodeDrawer')),
          findsOneWidget,
        );
      },
    );

    testWidgets(
      'c) Dragging a knob or typing a value dispatches StudioIntentSetDeviceParam',
      (WidgetTester tester) async {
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
              modulators: <ModulatorEntry>[],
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

        // 1. Drag the cutoff knob
        final cutoffKnob = find.byKey(const Key('knob_cutoff'));
        expect(cutoffKnob, findsOneWidget);
        await tester.drag(cutoffKnob, const Offset(0.0, -50.0));
        await tester.pump();

        expect(controller.capturedIntents.isNotEmpty, isTrue);
        final setParamIntent =
            controller.capturedIntents
                .whereType<StudioIntentSetDeviceParam>()
                .lastOrNull;
        expect(setParamIntent, isNotNull);
        expect(setParamIntent!.trackId, const TrackId(1));
        expect(setParamIntent.deviceId, const DeviceId(102));
        expect(setParamIntent.paramId, const ParamId(1));
        expect(setParamIntent.value, greaterThan(1200.0));

        // 2. Value readout badge renders and double-tap resets cutoff to default via StudioIntentSetDeviceParam
        final cutoffReadout = find.byKey(
          const Key('device_knob_value_badge_cutoff'),
        );
        expect(cutoffReadout, findsOneWidget);
        await tester.tap(cutoffReadout);
        await tester.pump(const Duration(milliseconds: 50));
        await tester.tap(cutoffReadout);
        await tester.pumpAndSettle();

        final resetIntent =
            controller.capturedIntents
                .whereType<StudioIntentSetDeviceParam>()
                .last;
        expect(resetIntent.trackId, const TrackId(1));
        expect(resetIntent.deviceId, const DeviceId(102));
        expect(resetIntent.paramId, const ParamId(1));
        expect(resetIntent.value, lessThan(setParamIntent.value));
      },
    );

    testWidgets(
      'd) Selecting an empty track renders the empty device rack hint / add prompt with zero phantom racks',
      (WidgetTester tester) async {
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
                  id: DeviceId(101),
                  deviceType: 'Saw',
                  slotIndex: 0,
                  bypassed: false,
                  params: <ParamEntry>[ParamEntry(id: ParamId(1), value: 0.35)],
                ),
              ],
              modulators: <ModulatorEntry>[],
              automationLanes: <AutomationLaneEntry>[],
            ),
            TrackDevicesEntry(
              trackId: TrackId(2),
              devices: <DeviceEntry>[],
              modulators: <ModulatorEntry>[],
              automationLanes: <AutomationLaneEntry>[],
            ),
          ],
        );

        // Select empty track (index 1 / TrackId 2)
        controller.selectTrackByIndex(1);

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

        // Verify empty rack hint and add prompt are rendered
        expect(find.byKey(const Key('device_rack_empty_slot')), findsOneWidget);
        expect(find.byKey(const Key('btn_add_device')), findsOneWidget);
        expect(
          find.text('+ Add Instrument / FX').evaluate().isNotEmpty ||
              find.text('+ Add Device').evaluate().isNotEmpty ||
              find.text('Add Device').evaluate().isNotEmpty,
          isTrue,
        );

        // Verify zero phantom cards from the old 5-card hardcoded rack
        expect(
          find.byKey(const Key('hardware_device_card_scale')),
          findsNothing,
        );
        expect(
          find.byKey(const Key('hardware_device_card_adsr')),
          findsNothing,
        );
        expect(find.byKey(const Key('device_card_Saw')), findsNothing);
      },
    );

    testWidgets(
      'e) Toggling bypass button dispatches StudioIntentToggleDeviceBypass',
      (WidgetTester tester) async {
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
                  ],
                ),
              ],
              modulators: <ModulatorEntry>[],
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

        final bypassBtn = find.byKey(const Key('device_card_bypass_102'));
        expect(bypassBtn, findsOneWidget);
        await tester.tap(bypassBtn);
        await tester.pump();

        final bypassIntent =
            controller.capturedIntents
                .whereType<StudioIntentToggleDeviceBypass>()
                .lastOrNull;
        expect(bypassIntent, isNotNull);
        expect(bypassIntent!.trackId, const TrackId(1));
        expect(bypassIntent.deviceId, const DeviceId(102));
      },
    );

    testWidgets(
      'f) InCodeScrubberWidget formats Hz >= 1000 as khz rather than hz',
      (WidgetTester tester) async {
        await tester.pumpWidget(
          MaterialApp(
            home: Scaffold(
              body: InCodeScrubberWidget(
                tokenSpan: const InCodeTokenSpan(
                  lineIndex: 1,
                  startChar: 0,
                  endChar: 8,
                  rawValue: 3200.0,
                  unit: TonaNumberUnit.hz,
                  targetParamName: 'cutoff',
                ),
                onValueChanged: (_) {},
                onScrubEnd: () {},
              ),
            ),
          ),
        );
        expect(find.text('3.20'), findsOneWidget);
        expect(find.text('khz'), findsOneWidget);
        expect(find.text('hz'), findsNothing);
        expect(find.text('.khz'), findsNothing);
      },
    );

    testWidgets(
      'g) M12.5: Long-pressing live_studio_track_select_0 in HardwareDeviceRackStrip does NOT delete the track',
      (WidgetTester tester) async {
        final controller = _TestRecordingController(
          bridge: TonaRustBridge.open(),
          webAudioDriver: _SilentWebAudioDriver(),
          initialScript: script,
        );
        addTearDown(controller.dispose);
        await controller.initialize(startTelemetryLoop: false);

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

        final trackPill = find.byKey(const Key('live_studio_track_select_0'));
        expect(trackPill, findsOneWidget);
        final initialTrackCount = controller.arrangementTrackStrips.length;
        final deleteEventsBefore =
            controller.studioEventLog
                .where((e) => e['event_kind'] == 'delete_track')
                .length;

        await tester.longPress(trackPill);
        await tester.pumpAndSettle();

        final deleteEventsAfter =
            controller.studioEventLog
                .where((e) => e['event_kind'] == 'delete_track')
                .length;
        expect(deleteEventsAfter, equals(deleteEventsBefore));
        expect(
          controller.arrangementTrackStrips.length,
          equals(initialTrackCount),
        );
      },
    );
  });
}
