import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:tona/src/core/bridge/tona_rust_bridge.dart';
import 'package:tona/src/core/bridge/web_audio/web_audio_driver.dart';
import 'package:tona/src/core/protocol/studio_protocol.g.dart';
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

let drums = Drum(#kick, punch: 0.85)
let lead = Synth(cutoff: 1200.hz, resonance: 0.40).lpf(cutoff: 900.hz)

song {
    #intro 4.bars {
        drums [x . . . x . . .]
        lead [C4 . Eb4 . G4 . Bb4 .]
    }
}
''';

  group('M13.3: Registry-Driven Dynamic Module Parameters on Device Cards', () {
    testWidgets(
      '1) ModuleParameterSpec carries enumTags, isBool, and isPath from ModuleRegistry and DeviceCardData.fromEntry exposes all >6 params without take(6) cap',
      (WidgetTester tester) async {
        final controller = _TestRecordingController(
          bridge: TonaRustBridge.open(),
          webAudioDriver: _SilentWebAudioDriver(),
          initialScript: script,
        );
        addTearDown(controller.dispose);
        await controller.initialize(startTelemetryLoop: false);

        final catalog = controller.moduleCatalog;
        expect(catalog, isNotEmpty);

        // Verify Enum parameter specs in catalog (e.g. DrumMachine / ZdfFilter / Distortion)
        final enumModules = catalog.where(
          (m) => m.parameters.any((p) => p.enumTags.isNotEmpty),
        );
        expect(
          enumModules,
          isNotEmpty,
          reason: 'ModuleCatalog must expose enumTags for enum parameters',
        );

        // Verify Bool parameter specs in catalog (e.g. Synth integer 0..1 switch or bypass)
        final boolModules = catalog.where(
          (m) => m.parameters.any((p) => p.isBool),
        );
        expect(
          boolModules,
          isNotEmpty,
          reason: 'ModuleCatalog must expose isBool for switch parameters',
        );

        // Verify Path parameter specs in catalog (e.g. Wavetable / Sampler / ConvolutionReverb asset port)
        final pathModules = catalog.where(
          (m) => m.parameters.any((p) => p.isPath),
        );
        expect(
          pathModules,
          isNotEmpty,
          reason: 'ModuleCatalog must expose isPath for DataType::Asset ports',
        );

        // Verify DeviceCardData.fromEntry does not truncate at 6 parameters
        final synthCard = DeviceCardData.fromEntry(
          const DeviceEntry(
            id: DeviceId(1),
            deviceType: 'Synth',
            slotIndex: 0,
            bypassed: false,
            params: <ParamEntry>[],
          ),
          catalog,
        );
        expect(
          synthCard.params.length,
          greaterThan(6),
          reason:
              'Synth has >6 parameters in ModuleRegistry and must not be truncated by take(6)',
        );
      },
    );

    testWidgets(
      '2) HardwareDeviceRackStrip renders Enum pills, Bool toggles, Path pills, and Rotary knobs and dispatches StudioIntentSetDeviceParam',
      (WidgetTester tester) async {
        final controller = _TestRecordingController(
          bridge: TonaRustBridge.open(),
          webAudioDriver: _SilentWebAudioDriver(),
          initialScript: script,
        );
        addTearDown(controller.dispose);
        await controller.initialize(startTelemetryLoop: false);

        final catalog = controller.moduleCatalog;
        final enumModule = catalog.firstWhere(
          (m) => m.parameters.any(
            (p) => p.enumTags.length >= 2 && p.name.toLowerCase() != 'bypass',
          ),
        );
        final boolModule = catalog.firstWhere(
          (m) =>
              m.canonicalName != enumModule.canonicalName &&
              m.parameters.any(
                (p) => p.isBool && p.name.toLowerCase() != 'bypass',
              ),
        );
        final pathModule = catalog.firstWhere(
          (m) =>
              m.canonicalName != enumModule.canonicalName &&
              m.canonicalName != boolModule.canonicalName &&
              m.parameters.any((p) => p.isPath),
        );

        final enumEntry = DeviceEntry(
          id: const DeviceId(201),
          deviceType: enumModule.canonicalName,
          slotIndex: 0,
          bypassed: false,
          params: const <ParamEntry>[],
        );
        final boolEntry = DeviceEntry(
          id: const DeviceId(202),
          deviceType: boolModule.canonicalName,
          slotIndex: 1,
          bypassed: false,
          params: const <ParamEntry>[],
        );
        final pathEntry = DeviceEntry(
          id: const DeviceId(203),
          deviceType: pathModule.canonicalName,
          slotIndex: 2,
          bypassed: false,
          params: const <ParamEntry>[],
        );

        final enumCardParam = DeviceCardData.fromEntry(
          enumEntry,
          catalog,
        ).params.firstWhere((p) => p.enumTags.length >= 2);
        final boolCardParam = DeviceCardData.fromEntry(
          boolEntry,
          catalog,
        ).params.firstWhere((p) => p.isBool);
        final pathCardParam = DeviceCardData.fromEntry(
          pathEntry,
          catalog,
        ).params.firstWhere((p) => p.isPath);

        controller.store.devicesSliceNotifier.value = DevicesSlice(
          sliceVersion: const SliceVersion(1),
          trackDevices: <TrackDevicesEntry>[
            TrackDevicesEntry(
              trackId: const TrackId(1),
              devices: <DeviceEntry>[enumEntry, boolEntry, pathEntry],
              modulators: const <ModulatorEntry>[],
              automationLanes: const <AutomationLaneEntry>[],
            ),
          ],
        );

        controller.selectTrackByIndex(0);

        tester.view.physicalSize = const Size(2400, 1080);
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

        // Verify Enum tag pill selector is rendered
        final enumContainerFinder = find.byKey(
          Key('device_param_enum_${enumCardParam.name}'),
        );
        expect(enumContainerFinder, findsWidgets);

        final secondTag = enumCardParam.enumTags[1];
        final secondTagPillFinder =
            find
                .byKey(
                  Key('device_param_enum_${enumCardParam.name}_$secondTag'),
                )
                .first;
        await tester.ensureVisible(secondTagPillFinder);
        await tester.pumpAndSettle();
        await tester.tap(secondTagPillFinder);
        await tester.pump();

        final enumIntent =
            controller.capturedIntents
                .whereType<StudioIntentSetDeviceParam>()
                .lastOrNull;
        expect(enumIntent, isNotNull);
        expect(enumIntent!.deviceId, const DeviceId(201));
        expect(enumIntent.value, 1.0);

        // Verify Bool toggle pill is rendered and dispatches StudioIntentSetDeviceParam
        final boolCardFinder = find.byKey(
          Key('device_card_${boolModule.canonicalName}'),
        );
        final boolToggleFinder =
            find
                .descendant(
                  of: boolCardFinder,
                  matching: find.byKey(
                    Key('device_param_bool_${boolCardParam.name}'),
                  ),
                )
                .first;
        await tester.ensureVisible(boolToggleFinder);
        await tester.pumpAndSettle();
        await tester.tap(boolToggleFinder);
        await tester.pump();

        final boolIntent =
            controller.capturedIntents
                .whereType<StudioIntentSetDeviceParam>()
                .lastOrNull;
        expect(boolIntent, isNotNull);
        expect(boolIntent!.deviceId, const DeviceId(202));

        // Verify Path picker pill is rendered
        final pathPillFinder = find.byKey(
          Key('device_param_path_${pathCardParam.name}'),
        );
        expect(pathPillFinder, findsWidgets);
      },
    );
  });
}
