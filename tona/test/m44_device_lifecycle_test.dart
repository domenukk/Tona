import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:tona/src/core/bridge/tona_rust_bridge.dart';
import 'package:tona/src/core/bridge/web_audio/web_audio_driver.dart';
import 'package:tona/src/core/protocol/studio_protocol.g.dart';
import 'package:tona/src/features/arranger/sample_timeline_painters.dart';
import 'package:tona/src/features/preferences/theme_manager.dart';
import 'package:tona/src/features/studio/adaptive_studio_viewport.dart';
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

lead = Saw().lpf(cutoff: 1200hz, res: 0.40).reverb(room: 0.80, mix: 0.25)
''';

  Widget buildTestableWidget(_TestRecordingController controller) {
    return MaterialApp(
      home: Scaffold(
        body: HardwareDeviceRackStrip(
          controller: controller,
          studioTheme: StudioThemeData.nordicObsidian,
        ),
      ),
    );
  }

  void setupDevicesSlice(TonaStudioController controller) {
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
  }

  group('M4.4: Device Lifecycle Mutations in HardwareDeviceRackStrip', () {
    testWidgets(
      'a) + button opens picker and inserting an effect dispatches StudioIntentInsertDevice',
      (WidgetTester tester) async {
        final controller = _TestRecordingController(
          bridge: TonaRustBridge.open(),
          webAudioDriver: _SilentWebAudioDriver(),
          initialScript: script,
        );
        addTearDown(controller.dispose);
        await controller.initialize(startTelemetryLoop: false);
        setupDevicesSlice(controller);
        controller.selectTrackByIndex(0);

        await tester.pumpWidget(buildTestableWidget(controller));
        await tester.pumpAndSettle();

        // Verify insert button exists at slot 1 (between Saw and LPF)
        final insertBtnFinder = find.byKey(const Key('btn_insert_device_1'));
        expect(insertBtnFinder, findsOneWidget);

        // Tap insert button to open popup menu
        await tester.tap(insertBtnFinder);
        await tester.pumpAndSettle();

        // Verify effect choices are present (e.g. 'Delay')
        final delayChoiceFinder = find.text('Delay');
        expect(delayChoiceFinder, findsOneWidget);

        // Tap 'Delay' to select it
        await tester.tap(delayChoiceFinder);
        await tester.pumpAndSettle();

        // Verify StudioIntentInsertDevice was dispatched
        final insertIntents =
            controller.capturedIntents
                .whereType<StudioIntentInsertDevice>()
                .toList();
        expect(insertIntents, isNotEmpty);
        final lastIntent = insertIntents.last;
        expect(lastIntent.trackId, const TrackId(1));
        expect(lastIntent.deviceType, 'Delay');
        expect(lastIntent.slotIndex, 1);
      },
    );

    testWidgets('b) Clicking × delete dispatches StudioIntentRemoveDevice', (
      WidgetTester tester,
    ) async {
      final controller = _TestRecordingController(
        bridge: TonaRustBridge.open(),
        webAudioDriver: _SilentWebAudioDriver(),
        initialScript: script,
      );
      addTearDown(controller.dispose);
      await controller.initialize(startTelemetryLoop: false);
      setupDevicesSlice(controller);
      controller.selectTrackByIndex(0);

      await tester.pumpWidget(buildTestableWidget(controller));
      await tester.pumpAndSettle();

      // Find remove button for device 102 (LPF)
      final removeBtnFinder = find.byKey(const Key('device_card_remove_102'));
      expect(removeBtnFinder, findsOneWidget);

      // Tap delete button
      await tester.tap(removeBtnFinder);
      await tester.pumpAndSettle();

      // Verify StudioIntentRemoveDevice was dispatched
      final removeIntents =
          controller.capturedIntents
              .whereType<StudioIntentRemoveDevice>()
              .toList();
      expect(removeIntents, isNotEmpty);
      final lastIntent = removeIntents.last;
      expect(lastIntent.trackId, const TrackId(1));
      expect(lastIntent.deviceId, const DeviceId(102));
    });

    testWidgets(
      'c) Clicking bypass dispatches StudioIntentToggleDeviceBypass',
      (WidgetTester tester) async {
        final controller = _TestRecordingController(
          bridge: TonaRustBridge.open(),
          webAudioDriver: _SilentWebAudioDriver(),
          initialScript: script,
        );
        addTearDown(controller.dispose);
        await controller.initialize(startTelemetryLoop: false);
        setupDevicesSlice(controller);
        controller.selectTrackByIndex(0);

        await tester.pumpWidget(buildTestableWidget(controller));
        await tester.pumpAndSettle();

        // Find bypass button for device 102 (LPF)
        final bypassBtnFinder = find.byKey(const Key('device_card_bypass_102'));
        expect(bypassBtnFinder, findsOneWidget);

        // Tap bypass button
        await tester.tap(bypassBtnFinder);
        await tester.pumpAndSettle();

        // Verify StudioIntentToggleDeviceBypass was dispatched
        final bypassIntents =
            controller.capturedIntents
                .whereType<StudioIntentToggleDeviceBypass>()
                .toList();
        expect(bypassIntents, isNotEmpty);
        final lastIntent = bypassIntents.last;
        expect(lastIntent.trackId, const TrackId(1));
        expect(lastIntent.deviceId, const DeviceId(102));
      },
    );

    testWidgets('d) Reordering dispatches StudioIntentReorderDevice', (
      WidgetTester tester,
    ) async {
      final controller = _TestRecordingController(
        bridge: TonaRustBridge.open(),
        webAudioDriver: _SilentWebAudioDriver(),
        initialScript: script,
      );
      addTearDown(controller.dispose);
      await controller.initialize(startTelemetryLoop: false);
      setupDevicesSlice(controller);
      controller.selectTrackByIndex(0);

      await tester.pumpWidget(buildTestableWidget(controller));
      await tester.pumpAndSettle();

      // Move device 102 (slot 1) right -> new slot 2
      final moveRightFinder = find.byKey(
        const Key('device_card_move_right_102'),
      );
      expect(moveRightFinder, findsOneWidget);

      await tester.tap(moveRightFinder);
      await tester.pumpAndSettle();

      final reorderIntents =
          controller.capturedIntents
              .whereType<StudioIntentReorderDevice>()
              .toList();
      expect(reorderIntents, isNotEmpty);
      final rightIntent = reorderIntents.last;
      expect(rightIntent.trackId, const TrackId(1));
      expect(rightIntent.deviceId, const DeviceId(102));
      expect(rightIntent.newSlotIndex, 2);

      // Move device 102 (slot 1 LPF) left into locked slot-0 Saw generator must be blocked by M39.5 minSlotIndex guard
      final blockedMoveLeftFinder = find.byKey(
        const Key('device_card_move_left_102'),
      );
      expect(blockedMoveLeftFinder, findsOneWidget);

      await tester.tap(blockedMoveLeftFinder);
      await tester.pumpAndSettle();

      final afterBlockedReorderIntents =
          controller.capturedIntents
              .whereType<StudioIntentReorderDevice>()
              .toList();
      expect(afterBlockedReorderIntents, hasLength(1));

      // Valid FX-to-FX move-left: device 103 (slot 2 Reverb) -> new slot 1
      final moveLeftReverbFinder = find.byKey(
        const Key('device_card_move_left_103'),
      );
      expect(moveLeftReverbFinder, findsOneWidget);
      await tester.ensureVisible(moveLeftReverbFinder);
      await tester.pumpAndSettle();

      await tester.tap(moveLeftReverbFinder);
      await tester.pumpAndSettle();

      final updatedReorderIntents =
          controller.capturedIntents
              .whereType<StudioIntentReorderDevice>()
              .toList();
      expect(updatedReorderIntents, hasLength(2));
      final leftIntent = updatedReorderIntents.last;
      expect(leftIntent.trackId, const TrackId(1));
      expect(leftIntent.deviceId, const DeviceId(103));
      expect(leftIntent.newSlotIndex, 1);
    });

    testWidgets(
      'e) Standard btn_ keys (btn_remove_device_*, btn_bypass_device_*, btn_move_device_*) dispatch mutations',
      (WidgetTester tester) async {
        final controller = _TestRecordingController(
          bridge: TonaRustBridge.open(),
          webAudioDriver: _SilentWebAudioDriver(),
          initialScript: script,
        );
        addTearDown(controller.dispose);
        await controller.initialize(startTelemetryLoop: false);
        setupDevicesSlice(controller);
        controller.selectTrackByIndex(0);

        await tester.pumpWidget(buildTestableWidget(controller));
        await tester.pumpAndSettle();

        // 1. btn_bypass_device_102
        final bypassBtn = find.byKey(const Key('btn_bypass_device_102'));
        expect(bypassBtn, findsOneWidget);
        await tester.tap(bypassBtn);
        await tester.pumpAndSettle();

        final bypassIntents =
            controller.capturedIntents
                .whereType<StudioIntentToggleDeviceBypass>()
                .toList();
        expect(bypassIntents, isNotEmpty);
        expect(bypassIntents.last.deviceId, const DeviceId(102));

        // 2. btn_move_device_right_102
        final moveRightBtn = find.byKey(const Key('btn_move_device_right_102'));
        expect(moveRightBtn, findsOneWidget);
        await tester.tap(moveRightBtn);
        await tester.pumpAndSettle();

        final reorderIntents =
            controller.capturedIntents
                .whereType<StudioIntentReorderDevice>()
                .toList();
        expect(reorderIntents, isNotEmpty);
        expect(reorderIntents.last.deviceId, const DeviceId(102));
        expect(reorderIntents.last.newSlotIndex, 2);

        // 3a. btn_move_device_left_102 (slot 1 LPF) into locked slot-0 Saw generator is blocked by M39.5 minSlotIndex guard
        final blockedMoveLeftBtn = find.byKey(
          const Key('btn_move_device_left_102'),
        );
        expect(blockedMoveLeftBtn, findsOneWidget);
        await tester.tap(blockedMoveLeftBtn);
        await tester.pumpAndSettle();

        expect(
          controller.capturedIntents.whereType<StudioIntentReorderDevice>(),
          hasLength(1),
        );

        // 3b. btn_move_device_left_103 (slot 2 Reverb) -> valid FX-to-FX move-left to slot 1
        final moveLeftBtn = find.byKey(const Key('btn_move_device_left_103'));
        expect(moveLeftBtn, findsOneWidget);
        await tester.ensureVisible(moveLeftBtn);
        await tester.pumpAndSettle();
        await tester.tap(moveLeftBtn);
        await tester.pumpAndSettle();

        final leftReorderIntents =
            controller.capturedIntents
                .whereType<StudioIntentReorderDevice>()
                .toList();
        expect(leftReorderIntents.length, greaterThanOrEqualTo(2));
        expect(leftReorderIntents.last.deviceId, const DeviceId(103));
        expect(leftReorderIntents.last.newSlotIndex, 1);

        // 4. btn_remove_device_102
        final removeBtn = find.byKey(const Key('btn_remove_device_102'));
        expect(removeBtn, findsOneWidget);
        await tester.tap(removeBtn);
        await tester.pumpAndSettle();

        final removeIntents =
            controller.capturedIntents
                .whereType<StudioIntentRemoveDevice>()
                .toList();
        expect(removeIntents, isNotEmpty);
        expect(removeIntents.last.deviceId, const DeviceId(102));
      },
    );

    testWidgets(
      'f) Insert buttons at slot 0 and last slot dispatch correct slotIndex and effect',
      (WidgetTester tester) async {
        final controller = _TestRecordingController(
          bridge: TonaRustBridge.open(),
          webAudioDriver: _SilentWebAudioDriver(),
          initialScript: script,
        );
        addTearDown(controller.dispose);
        await controller.initialize(startTelemetryLoop: false);
        setupDevicesSlice(controller);
        controller.selectTrackByIndex(0);

        await tester.pumpWidget(buildTestableWidget(controller));
        await tester.pumpAndSettle();

        // Slot 0 insert
        final insert0Btn = find.byKey(const Key('btn_insert_device_0'));
        expect(insert0Btn, findsOneWidget);
        await tester.tap(insert0Btn);
        await tester.pumpAndSettle();

        final reverbChoice = find.byKey(const Key('effect_choice_Reverb'));
        expect(reverbChoice, findsOneWidget);
        await tester.tap(reverbChoice);
        await tester.pumpAndSettle();

        final insertIntents =
            controller.capturedIntents
                .whereType<StudioIntentInsertDevice>()
                .toList();
        expect(insertIntents, isNotEmpty);
        expect(insertIntents.last.slotIndex, 0);
        expect(insertIntents.last.deviceType, 'Reverb');

        // Slot 3 (end of 3-device chain) insert
        final insert3Btn = find.byKey(const Key('btn_insert_device_3'));
        expect(insert3Btn, findsOneWidget);
        await tester.ensureVisible(insert3Btn);
        await tester.pumpAndSettle();
        await tester.tap(insert3Btn);
        await tester.pumpAndSettle();

        final flangerChoice = find.byKey(const Key('effect_choice_Flanger'));
        expect(flangerChoice, findsOneWidget);
        await tester.tap(flangerChoice);
        await tester.pumpAndSettle();

        final updatedInsertIntents =
            controller.capturedIntents
                .whereType<StudioIntentInsertDevice>()
                .toList();
        expect(updatedInsertIntents.length, 2);
        expect(updatedInsertIntents.last.slotIndex, 3);
        expect(updatedInsertIntents.last.deviceType, 'Flanger');
      },
    );

    testWidgets(
      'g) Reorder edge boundaries: first card left and last card right are disabled',
      (WidgetTester tester) async {
        final controller = _TestRecordingController(
          bridge: TonaRustBridge.open(),
          webAudioDriver: _SilentWebAudioDriver(),
          initialScript: script,
        );
        addTearDown(controller.dispose);
        await controller.initialize(startTelemetryLoop: false);
        setupDevicesSlice(controller);
        controller.selectTrackByIndex(0);

        await tester.pumpWidget(buildTestableWidget(controller));
        await tester.pumpAndSettle();

        final initialReorderCount =
            controller.capturedIntents
                .whereType<StudioIntentReorderDevice>()
                .length;

        // Locked slot 0 (device 101) hides non-interactive move/remove clutter
        expect(find.byKey(const Key('btn_move_device_left_101')), findsNothing);
        expect(
          controller.capturedIntents
              .whereType<StudioIntentReorderDevice>()
              .length,
          initialReorderCount,
        );

        // Tapping move right on device 103 (at slot 2, last slot) should do nothing
        final rightBtn2 = find.byKey(const Key('btn_move_device_right_103'));
        expect(rightBtn2, findsOneWidget);
        await tester.ensureVisible(rightBtn2);
        await tester.pumpAndSettle();
        await tester.tap(rightBtn2);
        await tester.pumpAndSettle();

        expect(
          controller.capturedIntents
              .whereType<StudioIntentReorderDevice>()
              .length,
          initialReorderCount,
        );
      },
    );

    testWidgets('h) M0.9: Target validation & elimination of hardcoded fallbacks', (
      WidgetTester tester,
    ) async {
      final controller = _TestRecordingController(
        bridge: TonaRustBridge.open(),
        webAudioDriver: _SilentWebAudioDriver(),
        initialScript: '// empty project with no tracks\n',
      );
      addTearDown(controller.dispose);
      await controller.initialize(startTelemetryLoop: false);

      final initialSource = controller.sourceCode;
      final initialIntentCount = controller.capturedIntents.length;

      // 1. commitTouchAutomationEnvelope without target track or trackId
      controller.commitTouchAutomationEnvelope(
        breakpoints: const <AutomationBreakpoint>[
          AutomationBreakpoint(beat: 0.0, value: 0.5),
        ],
      );
      // Must return cleanly without mutating source code or falling back to 'vox'
      expect(controller.sourceCode, equals(initialSource));
      expect(controller.sourceCode, isNot(contains('vox')));

      // 2. updateActiveDeviceDrive without target track
      controller.updateActiveDeviceDrive(0.75);
      // Must return cleanly without mutating source code or falling back to 'lead'
      expect(controller.sourceCode, equals(initialSource));
      expect(controller.sourceCode, isNot(contains('lead')));

      // 3. updateActiveTrackFilterCutoffHz without target track
      controller.updateActiveTrackFilterCutoffHz(2400.0);
      // Must return cleanly without mutating source code or falling back to 'lead'
      expect(controller.sourceCode, equals(initialSource));
      expect(controller.sourceCode, isNot(contains('lead')));
      expect(controller.capturedIntents.length, equals(initialIntentCount));

      // 4. Now load a script with a track without inline cutoff lens and devices slice
      const scriptWithoutCutoff = '''
bpm: 128
root: C3
scale: #minor

lead = Saw().reverb(room: 0.80, mix: 0.25)
''';
      controller.loadScript(scriptWithoutCutoff, quantized: false);
      setupDevicesSlice(controller);
      controller.selectTrackByIndex(0);

      // updateActiveTrackFilterCutoffHz with selected track dispatches typed StudioIntentSetDeviceParam
      controller.updateActiveTrackFilterCutoffHz(1800.0);
      final setParamIntents =
          controller.capturedIntents
              .whereType<StudioIntentSetDeviceParam>()
              .toList();
      expect(setParamIntents, isNotEmpty);
      final cutoffIntent = setParamIntents.last;
      expect(cutoffIntent.trackId, const TrackId(1));
      expect(cutoffIntent.deviceId, const DeviceId(102));
      expect(cutoffIntent.paramId, const ParamId(1));
      expect(cutoffIntent.value, 1800.0);

      // Verify NO deprecated string formatting '.set(cutoff: ...)' was appended to sourceCode
      expect(controller.sourceCode, isNot(contains('.set(cutoff:')));

      // 5. When an inline cutoff lens exists, updating cutoff scrubs in-place without appending .set
      controller.loadScript(script, quantized: false);
      controller.selectTrackByIndex(0);
      controller.updateActiveTrackFilterCutoffHz(2000.0);
      expect(controller.sourceCode, contains('cutoff: 2khz'));
      expect(controller.sourceCode, isNot(contains('.set(cutoff:')));

      // 6. updateActiveDeviceDrive on a track with neither a drive value nor a drive device must not
      //    guess a device param slot (slot 3 would scrub the reverb `room`); it lowers to `lead.drive(...)`.
      final driveIntentCountBefore =
          controller.capturedIntents
              .whereType<StudioIntentSetDeviceParam>()
              .length;
      controller.updateActiveDeviceDrive(0.85);
      expect(
        controller.capturedIntents
            .whereType<StudioIntentSetDeviceParam>()
            .length,
        driveIntentCountBefore,
      );
      expect(controller.sourceCode, contains('lead.drive(0.85)'));
      expect(controller.sourceCode, contains('room: 0.8'));
      expect(controller.sourceCode, isNot(contains('.set(drive:')));

      // 7. updateActiveDeviceResonance with selected track dispatches typed StudioIntentSetDeviceParam without .set(resonance:
      controller.loadScript(scriptWithoutCutoff, quantized: false);
      setupDevicesSlice(controller);
      controller.selectTrackByIndex(0);
      controller.updateActiveDeviceResonance(0.65);
      final resIntents =
          controller.capturedIntents
              .whereType<StudioIntentSetDeviceParam>()
              .toList();
      expect(resIntents, isNotEmpty);
      final resIntent = resIntents.last;
      expect(resIntent.trackId, const TrackId(1));
      expect(resIntent.deviceId, const DeviceId(102));
      expect(resIntent.paramId, const ParamId(2));
      expect(resIntent.value, 0.65);
      expect(controller.sourceCode, isNot(contains('.set(resonance:')));
    });

    testWidgets(
      'i) M4.4: toggleModuleBypass and reorderDeviceInChain dispatch typed intents without regex surgery',
      (WidgetTester tester) async {
        final controller = _TestRecordingController(
          bridge: TonaRustBridge.open(),
          webAudioDriver: _SilentWebAudioDriver(),
          initialScript: script,
        );
        addTearDown(controller.dispose);
        await controller.initialize(startTelemetryLoop: false);
        setupDevicesSlice(controller);
        controller.selectTrackByIndex(0);

        // 1. toggleModuleBypass dispatches StudioIntentToggleDeviceBypass without regex appending '.bypass(true)'
        controller.toggleModuleBypass('LPF');
        final bypassIntents =
            controller.capturedIntents
                .whereType<StudioIntentToggleDeviceBypass>()
                .toList();
        expect(bypassIntents, isNotEmpty);
        expect(bypassIntents.last.trackId, const TrackId(1));
        expect(bypassIntents.last.deviceId, const DeviceId(102));
        // Source code must NOT have ad-hoc regex-appended '.bypass(true)'
        expect(controller.sourceCode, isNot(contains('LPF.bypass(')));

        // 2. reorderDeviceInChain dispatches StudioIntentReorderDevice without rewritePipeChainOrder surgery
        controller.reorderDeviceInChain(trackId: '1', fromIndex: 1, toIndex: 2);
        final reorderIntents =
            controller.capturedIntents
                .whereType<StudioIntentReorderDevice>()
                .toList();
        expect(reorderIntents, isNotEmpty);
        expect(reorderIntents.last.trackId, const TrackId(1));
        expect(reorderIntents.last.deviceId, const DeviceId(102));
        expect(reorderIntents.last.newSlotIndex, 2);
      },
    );

    testWidgets(
      'j) M4.4: Mobile device drawer bypass switch in AdaptiveStudioViewport dispatches StudioIntentToggleDeviceBypass',
      (WidgetTester tester) async {
        tester.view.physicalSize = const Size(390, 844);
        tester.view.devicePixelRatio = 1.0;
        addTearDown(() {
          tester.view.resetPhysicalSize();
          tester.view.resetDevicePixelRatio();
        });

        final controller = _TestRecordingController(
          bridge: TonaRustBridge.open(),
          webAudioDriver: _SilentWebAudioDriver(),
          initialScript: script,
        );
        addTearDown(controller.dispose);
        await controller.initialize(startTelemetryLoop: false);
        setupDevicesSlice(controller);
        controller.selectTrackByIndex(0);

        await tester.pumpWidget(
          MaterialApp(home: AdaptiveStudioViewport(controller: controller)),
        );
        await tester.pumpAndSettle();

        // Switch to 'Mix/FX' thumb surface tab
        final mixTabFinder = find.text('Mix/FX');
        expect(mixTabFinder, findsOneWidget);
        await tester.tap(mixTabFinder);
        await tester.pumpAndSettle();

        // Tap 'Rack Sheet' button to open bottom drawer
        final rackSheetBtn = find.text('Rack Sheet');
        expect(rackSheetBtn, findsOneWidget);
        await tester.tap(rackSheetBtn);
        await tester.pumpAndSettle();

        // Find bypass switch for 'lead' device (LPF, index 1) via alias and device id
        final leadBypassSwitch = find.byKey(
          const Key('mobile_device_bypass_switch_lead'),
        );
        final lpfBypassSwitch = find.byKey(
          const Key('mobile_device_bypass_switch_102'),
        );
        expect(leadBypassSwitch, findsOneWidget);
        expect(lpfBypassSwitch, findsOneWidget);

        // Tap the bypass switch
        await tester.tap(lpfBypassSwitch);
        await tester.pumpAndSettle();

        // Verify StudioIntentToggleDeviceBypass was dispatched
        final bypassIntents =
            controller.capturedIntents
                .whereType<StudioIntentToggleDeviceBypass>()
                .toList();
        expect(bypassIntents, isNotEmpty);
        expect(bypassIntents.last.trackId, const TrackId(1));
        expect(bypassIntents.last.deviceId, const DeviceId(102));
      },
    );

    testWidgets(
      'k) M4.4: Mobile device drawer renders authentic empty state when track has no devices',
      (WidgetTester tester) async {
        tester.view.physicalSize = const Size(390, 844);
        tester.view.devicePixelRatio = 1.0;
        addTearDown(() {
          tester.view.resetPhysicalSize();
          tester.view.resetDevicePixelRatio();
        });

        final controller = _TestRecordingController(
          bridge: TonaRustBridge.open(),
          webAudioDriver: _SilentWebAudioDriver(),
          initialScript: script,
        );
        addTearDown(controller.dispose);
        await controller.initialize(startTelemetryLoop: false);
        // Empty track devices slice
        controller.store.devicesSliceNotifier.value = const DevicesSlice(
          sliceVersion: SliceVersion(1),
          trackDevices: <TrackDevicesEntry>[],
        );

        await tester.pumpWidget(
          MaterialApp(home: AdaptiveStudioViewport(controller: controller)),
        );
        await tester.pumpAndSettle();

        final mixTabFinder = find.text('Mix/FX');
        expect(mixTabFinder, findsOneWidget);
        await tester.tap(mixTabFinder);
        await tester.pumpAndSettle();

        final rackSheetBtn = find.text('Rack Sheet');
        expect(rackSheetBtn, findsOneWidget);
        await tester.tap(rackSheetBtn);
        await tester.pumpAndSettle();

        expect(
          find.byKey(const Key('mobile_device_drawer_empty_state')),
          findsOneWidget,
        );
        expect(find.text('No devices on this track'), findsOneWidget);
      },
    );

    testWidgets(
      'l) M4.4: Real TonaStudioController auto-populates store.devicesSlice from AST and lowers postIntent mutations to sourceCode',
      (WidgetTester tester) async {
        final controller = TonaStudioController(
          bridge: TonaRustBridge.open(),
          webAudioDriver: _SilentWebAudioDriver(),
          initialScript: script,
        );
        addTearDown(controller.dispose);
        await controller.initialize(startTelemetryLoop: false);
        controller.selectTrackByIndex(0);

        // Verify store.devicesSlice was automatically populated from the AST without setupDevicesSlice()
        final initialDevicesSlice = controller.store.devicesSlice;
        expect(initialDevicesSlice, isNotNull);
        expect(initialDevicesSlice!.trackDevices, isNotEmpty);
        final track1Devices = initialDevicesSlice.trackDevices.first.devices;
        expect(track1Devices.length, 3);
        expect(track1Devices[0].id, const DeviceId(101));
        expect(track1Devices[0].deviceType, 'Saw');
        expect(track1Devices[1].id, const DeviceId(102));
        expect(track1Devices[1].deviceType, 'LPF');
        expect(track1Devices[2].id, const DeviceId(103));
        expect(track1Devices[2].deviceType, 'Reverb');

        tester.view.physicalSize = const Size(1440, 900);
        tester.view.devicePixelRatio = 1.0;
        addTearDown(() {
          tester.view.resetPhysicalSize();
          tester.view.resetDevicePixelRatio();
        });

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

        // 1. Tap bypass on LPF (device 102) -> postIntent lowers to store.devicesSlice
        await tester.tap(find.byKey(const Key('btn_bypass_device_102')));
        await tester.pumpAndSettle();
        final afterBypass = controller
            .store
            .devicesSlice!
            .trackDevices
            .first
            .devices
            .firstWhere((d) => d.id == const DeviceId(102));
        expect(afterBypass.bypassed, isTrue);

        // 2. Tap insert at slot 1 -> select Delay -> lowers to sourceCode and store.devicesSlice
        await tester.tap(find.byKey(const Key('btn_insert_device_1')));
        await tester.pumpAndSettle();
        await tester.tap(find.byKey(const Key('effect_choice_Delay')));
        await tester.pumpAndSettle();
        expect(controller.sourceCode.toLowerCase(), contains('delay'));
        expect(
          controller.store.devicesSlice!.trackDevices.first.devices.length,
          greaterThanOrEqualTo(4),
        );

        // 3. Tap remove on LPF (shifted to slot 2 after inserting Delay at slot 1) -> lowers to sourceCode and removes from store.devicesSlice
        final lpfAfterInsert = controller
            .store
            .devicesSlice!
            .trackDevices
            .first
            .devices
            .firstWhere((d) => d.deviceType == 'LPF');
        final removeLpfKey = Key(
          'btn_remove_device_${lpfAfterInsert.id.value}',
        );
        await tester.ensureVisible(find.byKey(removeLpfKey));
        await tester.pumpAndSettle();
        await tester.tap(find.byKey(removeLpfKey));
        await tester.pumpAndSettle();
        expect(controller.sourceCode, isNot(contains('.lpf(')));
      },
    );
  });
}
