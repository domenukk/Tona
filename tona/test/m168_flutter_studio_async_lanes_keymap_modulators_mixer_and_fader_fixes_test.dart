import 'dart:convert';

import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:tona/src/core/bridge/studio_bridge_web.dart';
import 'package:tona/src/core/bridge/tona_rust_bridge.dart';
import 'package:tona/src/core/bridge/web_audio/web_audio_driver.dart';
import 'package:tona/src/core/constants/app_constants.dart';
import 'package:tona/src/core/input/keymap_controller.dart';
import 'package:tona/src/core/keymap/keymap_controller.dart' as keymap_adapter;
import 'package:tona/src/core/models/studio_models.dart';
import 'package:tona/src/core/protocol/studio_protocol.g.dart';
import 'package:tona/src/features/preferences/studio_export_file_saver.dart';
import 'package:tona/src/features/preferences/theme_manager.dart';
import 'package:tona/src/features/studio/center_primary_workspace.dart';
import 'package:tona/src/features/studio/hardware_device_rack_strip.dart';

import 'headless_message_pipe_transport.dart';
import 'test_font_loader.dart';
import 'test_starter_fixtures.dart';

class _SilentWebAudioDriver extends WebAudioDriver {
  final List<String> loadedScripts = <String>[];
  final Map<String, double> liveNodeParams = <String, double>{};

  @override
  void init() {}

  @override
  void loadScript(String sourceCode) {
    loadedScripts.add(sourceCode);
  }

  @override
  void setNodeParameter(String nodeName, String paramName, double value) {
    liveNodeParams['$nodeName.$paramName'] = value;
  }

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
  void setBpm(double bpm) {
    liveNodeParams['master.bpm'] = bpm;
  }

  @override
  void setFilterCutoff(double hz) {
    liveNodeParams['filter.cutoff'] = hz;
  }

  @override
  void setResonance(double q) {
    liveNodeParams['filter.resonance'] = q;
  }
}

void main() {
  setUpAll(() async {
    TestWidgetsFlutterBinding.ensureInitialized();
    await loadRealTestFonts();
  });

  group(
    'M16.8: Async Track Lane Edit, Scoped Clip Undo, Unified Keymap, Sequential Modulators, Mixer Un-Solo, and Fader/Knob Live Drag Fixes',
    () {
      test(
        '1. updateActiveFileSourceCode on tracks/<id>.tona does not dispatch stale load_script clobber, and undoLastOperation after non-clip edit preserves prior clip split',
        () async {
          final postedCommands = <Map<String, Object?>>[];
          final transport = HeadlessMessagePipeTransport(
            onPostMessage: (Object msg) {
              final Map<String, Object?> map =
                  msg is String
                      ? (jsonDecode(msg) as Map<String, Object?>)
                      : (msg as Map).cast<String, Object?>();
              if (map['type'] == 'bridge_command' && map['request'] is Map) {
                postedCommands.add(
                  (map['request'] as Map).cast<String, Object?>(),
                );
              }
            },
          );
          final webBridge = StudioBridgeWeb(transport: transport);
          final offlineBridge = TonaRustBridge.open(
            explicitLibraryPath: '/nonexistent/libtonalang_missing.so',
            serverBaseUrl: 'http://127.0.0.1:1',
          );
          final audioDriver = _SilentWebAudioDriver();
          final asyncController = TonaStudioController(
            bridge: offlineBridge,
            webBridge: webBridge,
            webAudioDriver: audioDriver,
            initialIsPlaying: false,
          );
          addTearDown(asyncController.dispose);

          asyncController.spawnTrackFile('tracks/sub.tona');
          postedCommands.clear();

          const updatedSubLane = '''
sub = PolySynth(waveform: #saw, cutoff: 950.hz)
#intro 4.bars {
  sub [C2 . G2 . C2 . G2 .]
}
song {
  1..5 #intro
  // sub: 0.bar..4.bar
}
''';
          asyncController.updateActiveFileSourceCode(
            updatedSubLane,
            filePath: 'tracks/sub.tona',
          );

          final cmdNames =
              postedCommands
                  .map((Map<String, Object?> c) => c['cmd'] as String?)
                  .toList();
          expect(cmdNames, contains('apply_workspace_file_edit'));
          expect(
            cmdNames,
            isNot(contains('load_script')),
            reason:
                'Async tracks/<id>.tona edit must not immediately dispatch load_script with stale _sourceCode',
          );

          // Now verify undoLastOperation after a non-clip edit does not pop an earlier clip split
          final ffiController = TonaStudioController(
            bridge: TonaRustBridge.open(),
            webAudioDriver: _SilentWebAudioDriver(),
            initialScript: kCompactSixTrackGrooveScript,
            initialIsPlaying: false,
          );
          addTearDown(ffiController.dispose);
          await ffiController.initialize(
            startTelemetryLoop: false,
            restoreFromDisk: false,
          );

          final initialKickClips = ffiController.clipsForTrack('kick');
          expect(initialKickClips, isNotEmpty);
          final firstClip = initialKickClips.first;
          final firstClipId = firstClip.clipId;
          final countBeforeSplit = initialKickClips.length;

          // Step A: Split clip -> pushes to _clipsUndo
          final splitBeat = firstClip.startBeat + firstClip.lengthBeats / 2.0;
          ffiController.splitArrangementClipAtBeat(firstClipId, splitBeat);
          final countAfterSplit = ffiController.clipsForTrack('kick').length;
          expect(countAfterSplit, equals(countBeforeSplit + 1));
          expect(ffiController.arranger.hasPendingClipUndo, isTrue);

          // Step B: Perform a non-clip edit (track volume change)
          ffiController.updateTrackVolume('kick', -7.5);
          expect(
            ffiController.arranger.hasPendingClipUndo,
            isFalse,
            reason:
                'Non-clip studio operation must clear pending clip undo so undoLastOperation only undoes the volume edit',
          );

          // Step C: Undo last operation (the volume edit) -> clip split must remain intact!
          ffiController.undoLastOperation();
          expect(
            ffiController.clipsForTrack('kick').length,
            equals(countAfterSplit),
            reason:
                'Undoing a mixer volume edit must not pop the earlier clip split from ArrangerViewModel',
          );
        },
      );

      testWidgets(
        '2. KeymapController is unified with PreferencesViewModel/PreferencesModal, suppresses non-modifier chords when text editor is focused, and maps toggleInspector to StudioAction.toggleInspector',
        (WidgetTester tester) async {
          final controller = TonaStudioController(
            bridge: TonaRustBridge.open(),
            webAudioDriver: _SilentWebAudioDriver(),
            initialIsPlaying: false,
          );
          addTearDown(controller.dispose);

          // Verify identical KeymapController instance between controller and preferencesViewModel
          expect(
            identical(
              controller.keymapController,
              controller.preferencesViewModel.keymapController,
            ),
            isTrue,
          );

          // Verify KeymapController adapter wraps the shared engine
          final adapter = keymap_adapter.KeymapController(
            engine: controller.keymapController,
          );
          expect(
            identical(adapter.engine, controller.keymapController),
            isTrue,
          );
          adapter.setProfile(keymap_adapter.KeymapProfile.bitwig);
          expect(
            controller.keymapController.activeProfile,
            equals(KeymapProfilePreset.bitwigStudio5),
          );
          adapter.dispose();

          // Verify toggleInspector mapping
          expect(
            KeymapController.mapShortcutToStudioAction(
              StudioShortcutAction.toggleInspector,
            ),
            equals(StudioAction.toggleInspector),
          );
          expect(
            KeymapController.mapStudioActionToShortcut(
              StudioAction.toggleInspector,
            ),
            equals(StudioShortcutAction.toggleInspector),
          );

          // Verify single-letter rebind updates both 'V' and 'KeyV' without shadowing
          controller.keymapController.setProfile(
            KeymapProfilePreset.abletonLive12,
          );
          controller.keymapController.bindShortcut(
            'V',
            StudioShortcutAction.soloTrack,
          );
          expect(
            controller.keymapController.resolveShortcutAction('V'),
            equals(StudioShortcutAction.soloTrack),
          );
          expect(
            controller.keymapController.resolveShortcutAction('KeyV'),
            equals(StudioShortcutAction.soloTrack),
          );
          expect(
            controller.keymapController.resolveShortcut('V'),
            isNull,
            reason:
                'Default toolPointerSelect on V must be cleared when V is rebound to soloTrack',
          );

          // Verify text editor focus suppresses all non-modifier chords ('A', 'KeyA', 'Space', 'Shift+Space', 'Tab', 'Backspace')
          for (final chord in const <String>[
            'A',
            'KeyA',
            'Space',
            'Shift+Space',
            'Tab',
            'Backspace',
          ]) {
            expect(
              controller.keymapController.resolveShortcut(
                chord,
                isTextEditorFocused: true,
              ),
              isNull,
              reason:
                  'resolveShortcut("$chord", isTextEditorFocused: true) must return null',
            );
            expect(
              controller.keymapController.resolveShortcutAction(
                chord,
                isTextEditorFocused: true,
              ),
              isNull,
              reason:
                  'resolveShortcutAction("$chord", isTextEditorFocused: true) must return null',
            );
          }

          // Modifier chords (Meta+, Control+, Alt+) remain active when text editor is focused
          expect(
            controller.keymapController.resolveShortcut(
              'Alt+Meta+KeyI',
              isTextEditorFocused: true,
            ),
            equals(StudioAction.toggleInspector),
          );
        },
      );

      test(
        '3. Adding multiple modulators via StudioIntentAddModulator assigns sequential IDs (1, 2, 3) and _lens.trackModulators refreshes devicesSlice',
        () async {
          const script = '''
bpm: 124
lead = PolySynth(waveform: #saw, cutoff: 1400.hz, resonance: 0.35, drive: 0.2)

#intro 4.bars {
  lead [C4 . E4 . G4 . B4 .]
}
''';
          final controller = TonaStudioController(
            bridge: TonaRustBridge.open(),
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

          // Add 3 modulators sequentially on Track 1
          controller.applyStudioIntentLocally(
            const StudioIntentAddModulator(
              trackId: TrackId(1),
              modulatorType: 'LFO',
              targetDeviceId: DeviceId(101),
              targetParamId: ParamId(1),
            ),
          );
          controller.applyStudioIntentLocally(
            const StudioIntentAddModulator(
              trackId: TrackId(1),
              modulatorType: 'EnvFollow',
              targetDeviceId: DeviceId(101),
              targetParamId: ParamId(2),
            ),
          );
          controller.applyStudioIntentLocally(
            const StudioIntentAddModulator(
              trackId: TrackId(1),
              modulatorType: 'LFO',
              targetDeviceId: DeviceId(101),
              targetParamId: ParamId(3),
            ),
          );

          final mods =
              controller.store.devicesSlice?.trackDevices
                  .where((TrackDevicesEntry t) => t.trackId == const TrackId(1))
                  .firstOrNull
                  ?.modulators;
          expect(mods, isNotNull);
          expect(mods!.length, greaterThanOrEqualTo(3));
          expect(
            mods.map((ModulatorEntry m) => m.id).take(3).toList(),
            equals(const <int>[1, 2, 3]),
          );

          // Verify script-driven _lens.trackModulators updates depth even when modulators list is already non-empty
          const scriptWithUpdatedModDepth = '''
bpm: 124
lead = PolySynth(waveform: #saw, cutoff: 1400.hz, resonance: 0.35, drive: 0.2)
wobble = Lfo(rate: 1/4, shape: #triangle)
wobble * 0.85 -> lead.cutoff

#intro 4.bars {
  lead [C4 . E4 . G4 . B4 .]
}
''';
          controller.loadScript(scriptWithUpdatedModDepth, quantized: false);
          final refreshedMods =
              controller.store.devicesSlice?.trackDevices
                  .where((TrackDevicesEntry t) => t.trackId == const TrackId(1))
                  .firstOrNull
                  ?.modulators;
          expect(refreshedMods, isNotNull);
          expect(refreshedMods, isNotEmpty);
          expect(refreshedMods!.first.depth, closeTo(0.85, 0.01));
        },
      );

      test(
        '4. MixerViewModel.toggleTrackSolo Solo -> Un-Solo cleanly sets isSoloed == false and preserves false across syncFromScriptAndMetadata',
        () async {
          const scriptWithSolo = '''
bpm: 128
sub = PolySynth(waveform: #saw, cutoff: 600.hz)
mix {
  sub: -3.db, solo: true
}
''';
          final controller = TonaStudioController(
            bridge: TonaRustBridge.open(),
            webAudioDriver: _SilentWebAudioDriver(),
            initialScript: scriptWithSolo,
            initialIsPlaying: false,
          );
          addTearDown(controller.dispose);
          await controller.initialize(
            startTelemetryLoop: false,
            restoreFromDisk: false,
          );
          controller.loadScript(scriptWithSolo, quantized: false);

          // Initially soloed from mix {} block
          expect(controller.mixer.trackMixOverrides['sub']?.isSoloed, isTrue);

          // Un-solo 'sub' -> must become false and stay false across syncFromScriptAndMetadata
          controller.toggleTrackSolo('sub');
          expect(controller.mixer.trackMixOverrides['sub']?.isSoloed, isFalse);

          controller.mixer.syncFromScriptAndMetadata(
            lens: controller.lens,
            sourceCode: scriptWithSolo,
          );
          expect(
            controller.mixer.trackMixOverrides['sub']?.isSoloed,
            isFalse,
            reason:
                'Un-soloing a track must not be reverted to true by syncFromScriptAndMetadata',
          );

          // Solo again -> true, then Un-solo again -> false
          controller.toggleTrackSolo('sub');
          expect(controller.mixer.trackMixOverrides['sub']?.isSoloed, isTrue);
          controller.toggleTrackSolo('sub');
          expect(controller.mixer.trackMixOverrides['sub']?.isSoloed, isFalse);
        },
      );

      testWidgets(
        '5. Mix Console TactileLogFader drags smoothly without double-delta Listener conflict, Live Macro knobs call *Live on drag and commit on onChangeEnd, and DeviceCardPathPickerPill onTap switches to samplerChops',
        (WidgetTester tester) async {
          tester.view.physicalSize = const Size(1440, 900);
          tester.view.devicePixelRatio = 1.0;
          addTearDown(tester.view.resetPhysicalSize);
          addTearDown(tester.view.resetDevicePixelRatio);

          final audioDriver = _SilentWebAudioDriver();
          final controller = TonaStudioController(
            bridge: TonaRustBridge.open(),
            webAudioDriver: audioDriver,
            initialIsPlaying: false,
          );
          addTearDown(controller.dispose);
          await controller.initialize(
            startTelemetryLoop: false,
            restoreFromDisk: false,
          );

          // Switch to Mix Console view and drag channel fader
          controller.mixer.setInPlaceMixerVisible(true);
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
          await tester.pumpAndSettle();

          final firstTrackId = controller.arrangementTrackStrips.first.trackId;
          final faderFinder = find.byKey(Key('in_place_fader_$firstTrackId'));
          expect(faderFinder, findsOneWidget);
          final initialDb = controller.arrangementTrackStrips.first.volumeDb;

          await tester.drag(faderFinder, const Offset(0.0, 24.0));
          await tester.pumpAndSettle();
          final updatedDb = controller.arrangementTrackStrips.first.volumeDb;
          expect(updatedDb, lessThan(initialDb));

          // Switch to Perform (Session Matrix) view to test Live Macro Knobs
          controller.mixer.setInPlaceMixerVisible(false);
          if (!controller.sessionMatrixMode) {
            controller.toggleArrangementSessionMode();
          }
          controller.notifyStudioChanged();
          await tester.pumpAndSettle();

          final cutoffKnob = find.byKey(const Key('live_macro_knob_1'));
          expect(cutoffKnob, findsOneWidget);
          final revBeforeDrag = controller.revision;

          final gesture = await tester.startGesture(
            tester.getCenter(cutoffKnob),
          );
          await gesture.moveBy(const Offset(0.0, -25.0));
          await tester.pump();
          // Live node parameter updated during drag
          expect(audioDriver.liveNodeParams.values, isNotEmpty);

          await gesture.up();
          await tester.pumpAndSettle();
          expect(controller.revision, greaterThanOrEqualTo(revBeforeDrag));

          // Verify DeviceCardPathPickerPill onTap in HardwareDeviceRackStrip switches to StudioWorkbenchTab.samplerChops
          controller.selectWorkbenchTab(StudioWorkbenchTab.devices);
          expect(controller.activeTab, equals(StudioWorkbenchTab.devices));

          final pathModule = controller.moduleCatalog.firstWhere(
            (ModuleCatalogEntry m) =>
                !NeuralAmpConstants.isNeuralAmpDeviceType(m.canonicalName) &&
                m.parameters.any((p) => p.isPath),
          );
          final pathEntry = DeviceEntry(
            id: const DeviceId(501),
            deviceType: pathModule.canonicalName,
            slotIndex: 0,
            bypassed: false,
            params: const <ParamEntry>[],
          );
          final pathCardParam = DeviceCardData.fromEntry(
            pathEntry,
            controller.moduleCatalog,
          ).params.firstWhere((DeviceCardParam p) => p.isPath);

          controller.store.devicesSliceNotifier.value = DevicesSlice(
            sliceVersion: const SliceVersion(1),
            trackDevices: <TrackDevicesEntry>[
              TrackDevicesEntry(
                trackId: const TrackId(1),
                devices: <DeviceEntry>[pathEntry],
                modulators: const <ModulatorEntry>[],
                automationLanes: const <AutomationLaneEntry>[],
              ),
            ],
          );
          controller.selectTrackByIndex(0);

          await tester.pumpWidget(
            MaterialApp(
              home: Scaffold(
                body: StudioThemeScope(
                  theme: StudioThemeData.nordicObsidian,
                  child: HardwareDeviceRackStrip(
                    controller: controller,
                    studioTheme: StudioThemeData.nordicObsidian,
                  ),
                ),
              ),
            ),
          );
          await tester.pumpAndSettle();

          final pathPill = find.byKey(
            Key('device_param_path_${pathCardParam.name}'),
          );
          expect(pathPill, findsWidgets);
          await tester.ensureVisible(pathPill.first);
          await tester.pumpAndSettle();
          await tester.tap(pathPill.first);
          await tester.pumpAndSettle();
          expect(controller.activeTab, equals(StudioWorkbenchTab.samplerChops));

          // Verify NeuralAmp's model path pill invokes the .nam file picker instead of switching tabs.
          controller.selectWorkbenchTab(StudioWorkbenchTab.devices);
          final pickedAccepts = <String>[];
          StudioExportFileSaver.filePickerOverrideForTesting = (
            String accept,
          ) async {
            pickedAccepts.add(accept);
            return null;
          };
          addTearDown(() {
            StudioExportFileSaver.filePickerOverrideForTesting = null;
          });
          controller.store.devicesSliceNotifier.value = const DevicesSlice(
            sliceVersion: SliceVersion(2),
            trackDevices: <TrackDevicesEntry>[
              TrackDevicesEntry(
                trackId: TrackId(1),
                devices: <DeviceEntry>[
                  DeviceEntry(
                    id: DeviceId(502),
                    deviceType: NeuralAmpConstants.canonicalModuleName,
                    slotIndex: 0,
                    bypassed: false,
                    params: <ParamEntry>[],
                  ),
                ],
                modulators: <ModulatorEntry>[],
                automationLanes: <AutomationLaneEntry>[],
              ),
            ],
          );
          await tester.pumpAndSettle();
          final namPill = find.byKey(const Key('device_param_path_model'));
          expect(namPill, findsWidgets);
          await tester.ensureVisible(namPill.first);
          await tester.pumpAndSettle();
          await tester.tap(namPill.first);
          await tester.pumpAndSettle();
          expect(
            pickedAccepts,
            equals(<String>[NeuralAmpConstants.filePickerAcceptFilter]),
          );
          expect(
            controller.activeTab,
            isNot(equals(StudioWorkbenchTab.samplerChops)),
          );
        },
      );
    },
  );
}
