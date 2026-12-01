import 'dart:io' as io;

import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:tona/src/core/bridge/tona_rust_bridge.dart';
import 'package:tona/src/core/bridge/web_audio/web_audio_driver.dart';
import 'package:tona/src/core/constants/app_constants.dart';
import 'package:tona/src/core/input/keymap_controller.dart';
import 'package:tona/src/core/models/studio_preferences_models.dart';
import 'package:tona/src/core/protocol/studio_protocol.g.dart';
import 'package:tona/src/core/store/studio_preferences_store.dart';
import 'package:tona/src/core/view_models/preferences_view_model.dart';
import 'package:tona/src/core/widgets/tactile_rotary_knob.dart';
import 'package:tona/src/features/editor/tona_code_editor_panel.dart';
import 'package:tona/src/features/midi/midi.dart';
import 'package:tona/src/features/preferences/theme_manager.dart';

void _dummyOnValueChanged(double _) {}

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

class _MockPreferencesStorage implements PreferencesStorageAdapter {
  final Map<String, String> data = <String, String>{};

  @override
  Future<String?> read(String scopeKey) async => data[scopeKey];

  @override
  Future<void> write(String scopeKey, String content) async {
    data[scopeKey] = content;
  }

  @override
  Future<void> delete(String scopeKey) async {
    data.remove(scopeKey);
  }
}

void main() {
  TestWidgetsFlutterBinding.ensureInitialized();

  group('M6.2 Preference Wiring to Non-Modal Consumers', () {
    late StudioStore store;
    late StudioPreferencesStore preferencesStore;
    late List<Map<String, dynamic>> dispatchedCommands;
    late List<Map<String, dynamic>> dispatchedStudioEvents;
    late PreferencesViewModel viewModel;

    setUp(() async {
      store = StudioStore();
      final storage = _MockPreferencesStorage();
      preferencesStore = StudioPreferencesStore(storage: storage);
      await preferencesStore.initialize();

      dispatchedCommands = <Map<String, dynamic>>[];
      dispatchedStudioEvents = <Map<String, dynamic>>[];

      viewModel = PreferencesViewModel(
        store: store,
        preferencesStore: preferencesStore,
        dispatchIntent: (StudioIntent _, {ClientSeq? clientSeq}) => true,
        dispatchStudioEvent: (event) => dispatchedStudioEvents.add(event),
        dispatchCommand: (cmd) => dispatchedCommands.add(cmd),
      );
    });

    tearDown(() {
      viewModel.dispose();
      store.dispose();
    });

    test(
      'UI scale preference updates text scaler and notify UI listeners',
      () async {
        expect(viewModel.effectiveTextScaler, const TextScaler.linear(1.0));
        expect(viewModel.uiScale, 1.0);

        bool notified = false;
        viewModel.addListener(() => notified = true);

        await viewModel.setUiScale(1.25);

        expect(notified, isTrue);
        expect(viewModel.uiScale, 1.25);
        expect(viewModel.effectiveTextScaler, const TextScaler.linear(1.25));
        expect(preferencesStore.deviceConfig.uiScale, 1.25);
      },
    );

    test(
      'Theme preset and accent color update StudioThemeData consumers',
      () async {
        expect(viewModel.themeMode, StudioThemeMode.nordicObsidian);

        await viewModel.setTheme(StudioThemeMode.cyberpunkSynthwave);
        expect(viewModel.themeMode, StudioThemeMode.cyberpunkSynthwave);
        expect(viewModel.themeManager.mode, StudioThemeMode.cyberpunkSynthwave);

        const customAccent = Color(0xFFFF007F);
        await viewModel.setCustomAccentColor(customAccent);
        expect(viewModel.effectiveAccentColor, customAccent);
        expect(preferencesStore.userPrefs.accentColor, customAccent);
        expect(viewModel.themeManager.effectiveAccentColor, customAccent);
        expect(viewModel.themeManager.theme.effectiveAccentColor, customAccent);
        expect(viewModel.themeManager.theme.accentCyan, customAccent);
      },
    );

    test('High contrast mode updates contrast styling', () async {
      expect(viewModel.isHighContrastOled, isFalse);
      expect(viewModel.themeManager.isHighContrastOled, isFalse);
      expect(viewModel.themeManager.theme.isHighContrastOled, isFalse);

      await viewModel.setHighContrastOledMode(true);
      expect(viewModel.isHighContrastOled, isTrue);
      expect(preferencesStore.deviceConfig.highContrastOledMode, isTrue);
      expect(viewModel.themeManager.isHighContrastOled, isTrue);
      expect(viewModel.themeManager.theme.isHighContrastOled, isTrue);
      expect(viewModel.themeManager.theme.background, const Color(0xFF000000));
    });

    test('Editor preferences wire to code editor configuration', () async {
      expect(viewModel.editorFontSize, 13.5);
      expect(viewModel.editorLigaturesEnabled, isTrue);
      expect(viewModel.editorMinimapEnabled, isTrue);
      expect(viewModel.editorRelativeLineNumbers, isFalse);

      await viewModel.updateEditorPreferences(
        fontSize: 16.0,
        ligatures: false,
        minimap: false,
        relativeLineNumbers: true,
      );

      expect(viewModel.editorFontSize, 16.0);
      expect(viewModel.editorLigaturesEnabled, isFalse);
      expect(viewModel.editorMinimapEnabled, isFalse);
      expect(viewModel.editorRelativeLineNumbers, isTrue);

      final editorConfig = viewModel.activeEditorConfig;
      expect(editorConfig.fontSize, 16.0);
      expect(editorConfig.enableLigatures, isFalse);
      expect(editorConfig.showMinimap, isFalse);
      expect(editorConfig.relativeLineNumbers, isTrue);
    });

    test(
      'Audio device, sample rate, buffer size and monitor trim persist cleanly without fictional commands',
      () async {
        await viewModel.configureAudioEngine(
          outputDeviceId: 'hw:Scarlett_2i2',
          inputDeviceId: 'hw:Scarlett_2i2_In',
          sampleRate: 96000,
          bufferSize: 64,
          masterMonitorTrimDb: -3.5,
          enabledOutputChannels: const <bool>[true, true, false, false],
        );

        expect(
          preferencesStore.deviceConfig.audioOutputDeviceId,
          'hw:Scarlett_2i2',
        );
        expect(
          preferencesStore.deviceConfig.audioInputDeviceId,
          'hw:Scarlett_2i2_In',
        );
        expect(preferencesStore.deviceConfig.sampleRate, 96000);
        expect(preferencesStore.deviceConfig.bufferSize, 64);
        expect(preferencesStore.deviceConfig.masterMonitorTrimDb, -3.5);
        expect(
          preferencesStore.deviceConfig.enabledOutputChannels,
          const <bool>[true, true, false, false],
        );

        expect(viewModel.audioOutputDeviceId, 'hw:Scarlett_2i2');
        expect(viewModel.audioInputDeviceId, 'hw:Scarlett_2i2_In');
        expect(viewModel.audioSampleRate, 96000);
        expect(viewModel.audioBufferSize, 64);
        expect(viewModel.masterMonitorTrimDb, -3.5);
        expect(viewModel.enabledOutputChannels, const <bool>[
          true,
          true,
          false,
          false,
        ]);

        // Fictional command 'configure_audio_device' must never be dispatched
        expect(
          dispatchedCommands.any(
            (cmd) => cmd['cmd'] == 'configure_audio_device',
          ),
          isFalse,
        );
      },
    );

    test('MIDI preferences route to MIDI router and CC table', () async {
      await viewModel.configureMidi(
        inputDeviceId: 'Launchkey Mini',
        outputDeviceId: 'Launchkey Mini Out',
        enableMpe: false,
        sendMidiClock: true,
        ccLearnTable: const <String, int>{'cutoff': 74, 'resonance': 71},
      );

      expect(preferencesStore.deviceConfig.midiInputDeviceId, 'Launchkey Mini');
      expect(
        preferencesStore.deviceConfig.midiOutputDeviceId,
        'Launchkey Mini Out',
      );
      expect(preferencesStore.deviceConfig.enableMpe, isFalse);
      expect(preferencesStore.deviceConfig.sendMidiClock, isTrue);
      expect(preferencesStore.deviceConfig.midiCcLearnTable['cutoff'], 74);
      expect(preferencesStore.deviceConfig.midiCcLearnTable['resonance'], 71);

      expect(viewModel.resolveMidiCcForParam('cutoff'), 74);
      expect(viewModel.resolveMidiCcForParam('resonance'), 71);
      expect(viewModel.resolveMidiCcForParam('volume'), isNull);

      // Verify MidiLearnManager was updated from midiCcLearnTable (M6.2 Gate P)
      expect(
        MidiLearnManager.instance.getBindingForCc(0, 74)?.targetId,
        'cutoff',
      );
      expect(
        MidiLearnManager.instance.getBindingForTarget('resonance')?.cc,
        71,
      );

      // Verify reverse path: MidiLearnManager mutation saves back to DeviceConfig.midiCcLearnTable
      MidiLearnManager.instance.bindManually(
        cc: 80,
        target: MidiLearnTarget(
          id: 'reverb_wet',
          label: 'Reverb Wet',
          defaultValue: 0.2,
          minValue: 0.0,
          maxValue: 1.0,
          onValueChanged: _dummyOnValueChanged,
        ),
      );
      expect(preferencesStore.deviceConfig.midiCcLearnTable['reverb_wet'], 80);
      expect(viewModel.midiCcLearnTable['reverb_wet'], 80);
    });

    test(
      'GPU shader stage, FPS cap, and local storage path wire to active consumers',
      () async {
        await viewModel.setGpuShaderStageEnabled(false);
        expect(viewModel.isGpuShaderStageEnabled, isFalse);
        expect(preferencesStore.deviceConfig.enableGpuShaderStage, isFalse);

        await viewModel.setFpsCap(120);
        expect(viewModel.activeFpsCap, 120);
        expect(preferencesStore.deviceConfig.fpsCap, 120);

        await viewModel.setLocalStoragePath('/custom/studio/projects');
        expect(viewModel.resolvedStoragePath, '/custom/studio/projects');
        expect(
          preferencesStore.deviceConfig.localStoragePath,
          '/custom/studio/projects',
        );
      },
    );

    test(
      'User profile, avatar, keymap, and AI agent preferences wire to active consumers',
      () async {
        await viewModel.updateUserProfile(
          displayName: 'MasteringGuru',
          avatar: 'avatar_99.png',
        );
        expect(viewModel.displayName, 'MasteringGuru');
        expect(viewModel.avatar, 'avatar_99.png');

        await viewModel.setKeymapProfile('Bitwig');
        expect(viewModel.activeKeymapProfile, 'Bitwig');
        expect(
          viewModel.keymapController.activeProfile,
          KeymapProfilePreset.bitwigStudio5,
        );

        await viewModel.setCustomKeyBinding('action.split', 'Meta+KeyB');
        expect(viewModel.resolveCustomKeyBinding('action.split'), 'Meta+KeyB');
        expect(
          viewModel.keymapController.resolveShortcut('Meta+KeyB'),
          StudioAction.toolRazorSplit,
        );

        await viewModel.configureAiAgent(
          endpointUrl: 'http://127.0.0.1:9000',
          modelName: 'music-producer-pro',
          autoGenerateAuditionSnippet: false,
          streamTokenSpeed: 100,
        );
        expect(viewModel.agentEndpointUrl, 'http://127.0.0.1:9000');
        expect(viewModel.agentModelName, 'music-producer-pro');
        expect(viewModel.autoGenerateAuditionSnippet, isFalse);
        expect(viewModel.agentStreamTokenSpeed, 100);
      },
    );

    test(
      'Every field in DeviceConfig and UserPrefs is verified by consumer getters',
      () {
        final dev = preferencesStore.deviceConfig;
        expect(viewModel.audioOutputDeviceId, dev.audioOutputDeviceId);
        expect(viewModel.audioInputDeviceId, dev.audioInputDeviceId);
        expect(viewModel.audioSampleRate, dev.sampleRate);
        expect(viewModel.audioBufferSize, dev.bufferSize);
        expect(viewModel.enabledOutputChannels, dev.enabledOutputChannels);
        expect(viewModel.masterMonitorTrimDb, dev.masterMonitorTrimDb);
        expect(viewModel.midiInputDeviceId, dev.midiInputDeviceId);
        expect(viewModel.midiOutputDeviceId, dev.midiOutputDeviceId);
        expect(viewModel.isMpeEnabled, dev.enableMpe);
        expect(viewModel.isMidiClockSyncEnabled, dev.sendMidiClock);
        expect(viewModel.midiCcLearnTable, dev.midiCcLearnTable);
        expect(viewModel.uiScale, dev.uiScale);
        expect(viewModel.isHighContrastOled, dev.highContrastOledMode);
        expect(viewModel.isGpuShaderStageEnabled, dev.enableGpuShaderStage);
        expect(viewModel.activeFpsCap, dev.fpsCap);
        expect(viewModel.resolvedStoragePath, dev.localStoragePath);

        final user = preferencesStore.userPrefs;
        expect(viewModel.themePreset, user.themePreset);
        expect(viewModel.effectiveAccentColor, user.accentColor);
        expect(viewModel.editorFontSize, user.fontSize);
        expect(viewModel.editorLigaturesEnabled, user.editorLigatures);
        expect(viewModel.editorMinimapEnabled, user.editorMinimap);
        expect(
          viewModel.editorRelativeLineNumbers,
          user.editorRelativeLineNumbers,
        );
        expect(viewModel.activeKeymapProfile, user.keymapProfile);
        expect(viewModel.customKeyBindings, user.customKeyBindings);
        expect(viewModel.displayName, user.displayName);
        expect(viewModel.avatar, user.avatar);
        expect(viewModel.agentEndpointUrl, user.agentEndpointUrl);
        expect(viewModel.agentModelName, user.agentModelName);
        expect(
          viewModel.autoGenerateAuditionSnippet,
          user.autoGenerateAuditionSnippet,
        );
        expect(viewModel.agentStreamTokenSpeed, user.streamTokenSpeed);
      },
    );

    test(
      'showMicrotonalScaleCents fictional toggle is completely removed from models and store',
      () {
        final json = const ProjectPrefs().toJson();
        expect(json.containsKey('show_microtonal_scale_cents'), isFalse);
      },
    );

    testWidgets(
      'Pumping MaterialApp with effectiveTextScaler builder and changing uiScalePercent verifies textScaler updates',
      (WidgetTester tester) async {
        final bridge = TonaRustBridge.open();
        final controller = TonaStudioController(
          bridge: bridge,
          webAudioDriver: _SilentWebAudioDriver(),
          initialIsPlaying: false,
          preferencesStore: StudioPreferencesStore(
            storage: _MockPreferencesStorage(),
          ),
        );
        addTearDown(controller.dispose);
        await tester.runAsync(() async {
          await controller.initialize(
            startTelemetryLoop: false,
            restoreFromDisk: false,
          );
        });

        await tester.pumpWidget(
          AnimatedBuilder(
            animation: controller.preferencesVm,
            builder:
                (context, _) => MaterialApp(
                  builder:
                      (context, child) => MediaQuery(
                        data: MediaQuery.of(context).copyWith(
                          textScaler:
                              controller.preferencesVm.effectiveTextScaler,
                        ),
                        child: child!,
                      ),
                  home: const Scaffold(
                    body: Center(
                      child: Text(
                        'Studio Scale Test',
                        key: Key('scale_target'),
                      ),
                    ),
                  ),
                ),
          ),
        );
        await tester.pump();

        final targetElement = tester.element(
          find.byKey(const Key('scale_target')),
        );
        expect(
          MediaQuery.textScalerOf(targetElement),
          const TextScaler.linear(1.0),
        );

        await tester.runAsync(() async {
          await controller.preferencesVm.setUiScale(1.5);
        });
        await tester.pump();

        final updatedElement = tester.element(
          find.byKey(const Key('scale_target')),
        );
        expect(
          MediaQuery.textScalerOf(updatedElement),
          const TextScaler.linear(1.5),
        );

        await tester.pumpWidget(const SizedBox.shrink());
        await tester.pump();
      },
    );

    testWidgets(
      'Pumping TonaCodeEditorPanel and changing fontSize and relativeLineNumbers verifies text style and gutter updates',
      (WidgetTester tester) async {
        final bridge = TonaRustBridge.open();
        final controller = TonaStudioController(
          bridge: bridge,
          webAudioDriver: _SilentWebAudioDriver(),
          initialIsPlaying: false,
          preferencesStore: StudioPreferencesStore(
            storage: _MockPreferencesStorage(),
          ),
        );
        addTearDown(controller.dispose);
        await tester.runAsync(() async {
          await controller.initialize(
            startTelemetryLoop: false,
            restoreFromDisk: false,
          );
        });

        await tester.pumpWidget(
          MaterialApp(
            home: Scaffold(body: TonaCodeEditorPanel(controller: controller)),
          ),
        );
        await tester.pump();

        final textFieldBefore = tester.widget<TextField>(
          find.byKey(AppConstants.codeEditorTextFieldKey),
        );
        expect(textFieldBefore.style?.fontSize, 13.5);
        // In default absolute mode, line numbers start at 1; '0' is not rendered in gutter
        expect(find.text('0'), findsNothing);

        await tester.runAsync(() async {
          await controller.preferencesVm.updateEditorPreferences(
            fontSize: 18.0,
            relativeLineNumbers: true,
          );
        });
        await tester.pump();

        final textFieldAfter = tester.widget<TextField>(
          find.byKey(AppConstants.codeEditorTextFieldKey),
        );
        expect(textFieldAfter.style?.fontSize, 18.0);
        // In relative mode with active line 1, active line renders 0 in gutter
        expect(find.text('0'), findsOneWidget);
      },
    );

    testWidgets(
      'M11.7 Gate R: TactileRotaryKnob honors knobDragMode (vertical, linear, circular) and doubleClickResetToDefault',
      (WidgetTester tester) async {
        double knobVal = 0.5;
        await tester.pumpWidget(
          MaterialApp(
            home: Scaffold(
              body: Center(
                child: StatefulBuilder(
                  builder:
                      (context, setState) => TactileRotaryKnob(
                        label: 'Cutoff',
                        value: knobVal,
                        defaultValue: 0.25,
                        dragMode: KnobDragMode.linear,
                        doubleClickResetToDefault: false,
                        onChanged: (v) => setState(() => knobVal = v),
                      ),
                ),
              ),
            ),
          ),
        );
        await tester.pump();

        // 1. In linear mode, horizontal drag (+75px right, 0px vertical) increases knobVal
        final knobFinder = find.byKey(const Key('knob_Cutoff'));
        expect(knobFinder, findsOneWidget);
        await tester.drag(knobFinder, const Offset(75.0, 0.0));
        await tester.pump();
        expect(knobVal, greaterThan(0.65));

        // 2. When doubleClickResetToDefault is false, double-tapping does NOT reset to defaultValue (0.25)
        final beforeDoubleTap = knobVal;
        final center = tester.getCenter(knobFinder);
        final g1 = await tester.startGesture(center);
        await g1.up();
        await tester.pump(const Duration(milliseconds: 50));
        final g2 = await tester.startGesture(center);
        await g2.up();
        await tester.pumpAndSettle();
        expect(knobVal, closeTo(beforeDoubleTap, 1e-4));

        // 3. In circular mode with doubleClickResetToDefault: true, clockwise angular drag increases value and double-tap resets to 0.25
        knobVal = 0.5;
        await tester.pumpWidget(
          MaterialApp(
            home: Scaffold(
              body: Center(
                child: StatefulBuilder(
                  builder:
                      (context, setState) => TactileRotaryKnob(
                        label: 'Reso',
                        value: knobVal,
                        defaultValue: 0.25,
                        dragMode: KnobDragMode.circular,
                        doubleClickResetToDefault: true,
                        onChanged: (v) => setState(() => knobVal = v),
                      ),
                ),
              ),
            ),
          ),
        );
        await tester.pump();

        final resoFinder = find.byKey(const Key('knob_Reso'));
        final resoCenter = tester.getCenter(resoFinder);
        // Drag from top of knob (center + (0, -20)) clockwise to right of knob
        await tester.dragFrom(
          resoCenter + const Offset(0.0, -20.0),
          const Offset(30.0, 20.0),
        );
        await tester.pump();
        expect(knobVal, greaterThan(0.55));

        // Wait past double-tap timeout before performing the explicit double-tap
        await tester.pump(const Duration(milliseconds: 500));
        // Double-tap resets to defaultValue (0.25)
        final d1 = await tester.startGesture(resoCenter);
        await d1.up();
        await tester.pump(const Duration(milliseconds: 50));
        final d2 = await tester.startGesture(resoCenter);
        await d2.up();
        await tester.pumpAndSettle();
        expect(knobVal, closeTo(0.25, 1e-4));
      },
    );

    test(
      'M12.3 Gate R: DefaultPreferencesStorage resolves ~/.local/share/tona_studio/preferences, TonaStudioController.initialize() initializes preferencesStore from persistent storage, and display.frameRate wires to telemetryInterval',
      () async {
        final defaultStorage = DefaultPreferencesStorage();
        expect(
          defaultStorage.storageDir.endsWith(
            '/.local/share/tona_studio/preferences',
          ),
          isTrue,
        );

        final tempDir = io.Directory.systemTemp.createTempSync('m123_prefs_');
        addTearDown(() {
          if (tempDir.existsSync()) {
            tempDir.deleteSync(recursive: true);
          }
        });

        final seedStore = StudioPreferencesStore(
          storage: DefaultPreferencesStorage(storageDir: tempDir.path),
        );
        await seedStore.updateDeviceConfig(
          const DeviceConfig(
            sampleRate: 96000,
            bufferSize: 256,
            fpsCap: 30,
            uiScale: 1.25,
          ),
        );
        await seedStore.updateUserPrefs(
          const UserPrefs(
            themePreset: StudioThemePreset.cyberpunkSynthwave,
            keymapProfile: 'Bitwig',
          ),
        );

        final bootStore = StudioPreferencesStore(
          storage: DefaultPreferencesStorage(storageDir: tempDir.path),
        );
        expect(bootStore.isInitialized, isFalse);

        final controller = TonaStudioController(
          bridge: TonaRustBridge.open(storageDirPath: tempDir.path),
          webAudioDriver: _SilentWebAudioDriver(),
          initialIsPlaying: false,
          preferencesStore: bootStore,
        );
        addTearDown(controller.dispose);

        await controller.initialize(
          startTelemetryLoop: true,
          restoreFromDisk: true,
        );

        expect(controller.preferencesVm.preferencesStore.isInitialized, isTrue);
        expect(controller.preferencesVm.audioSampleRate, 96000);
        expect(controller.preferencesVm.audioBufferSize, 256);
        expect(controller.preferencesVm.uiScale, 1.25);
        expect(
          controller.preferencesVm.themePreset,
          StudioThemePreset.cyberpunkSynthwave,
        );
        expect(controller.telemetryInterval, const Duration(milliseconds: 33));

        await controller.preferencesVm.updatePreferences(
          controller.preferences.copyWith(
            display: controller.preferences.display.copyWith(
              frameRate: FrameRateTarget.fps120,
              enableTouchGestures: false,
            ),
          ),
        );

        expect(controller.telemetryInterval, const Duration(milliseconds: 8));
        expect(controller.enableTouchGestures, isFalse);
      },
    );
  });
}
