import 'dart:convert';

import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:tona/src/core/bridge/tona_rust_bridge.dart';
import 'package:tona/src/core/models/studio_models.dart';
import 'package:tona/src/core/protocol/studio_protocol.g.dart';
import 'package:tona/src/core/view_models/device_chain_view_model.dart';
import 'package:tona/src/core/view_models/mixer_view_model.dart';
import 'package:tona/src/features/live_performance/remote_vst_viewport.dart';
import 'package:tona/src/features/preferences/theme_manager.dart';
import 'package:tona/src/features/studio/center_primary_workspace.dart';
import 'package:tona/src/features/studio/device_modulator_slot_bar.dart';
import 'package:tona/src/features/studio/docking_layout_engine.dart';
import 'package:tona/src/features/studio/hardware_device_rack_strip.dart';
import 'package:tona/src/features/studio/live_studio_right_inspector.dart';

bool _noopIntentDispatcher(StudioIntent _, {ClientSeq? clientSeq}) => true;

void _configureTestViewport(WidgetTester tester, Size size) {
  tester.view.physicalSize = size;
  tester.view.devicePixelRatio = 1.0;
  addTearDown(() {
    tester.view.resetPhysicalSize();
    tester.view.resetDevicePixelRatio();
  });
}

void main() {
  TestWidgetsFlutterBinding.ensureInitialized();

  const String kM395SampleScript = '''
bpm: 128
send_1 = Reverb(room: 0.85, mix: 1.0)
send_2 = Delay(time: 0.25, feedback: 0.45, mix: 1.0)
lead = PolySynth(waveform: #saw, cutoff: 1800hz).eq(low_freq: 120hz, low_gain: 3db, peak1_freq: 1200hz, peak1_gain: -2db, high_freq: 8000hz, high_gain: 1.5db).delay(time: 0.25, mix: 0.3).delay(time: 0.5, mix: 0.6).compress(thresh: -20db, ratio: 4)
kick = Drum(#kick)
drums = Bus(kick)
macro energy = 0.60 { lead.cutoff: 400hz..6khz }
mix {
    lead   0db   send_1: -6db
    kick   -1db  send_2: -9db
    send_1 -2db  pan: 0.25
    send_2 -4db
    master 0db
}
// @mix lead invert_phase=true pre_fader:send_1=true
''';

  Future<TonaStudioController> makeController({
    String source = kM395SampleScript,
  }) async {
    final controller = TonaStudioController(
      bridge: TonaRustBridge.open(),
      initialIsPlaying: false,
    );
    await controller.initialize(
      startTelemetryLoop: false,
      restoreFromDisk: false,
    );
    controller.loadScript(source, quantized: false);
    return controller;
  }

  group('M39.5 Pillar 1 — Expanded Web Binary Telemetry Hydration', () {
    test(
      'RuntimeTelemetryFrame.fromJson hydrates M/S/I LUFS, real phase correlation, track/return peaks, compressor GR, mod arcs, log EQ FFT, and active spans',
      () {
        final frame = RuntimeTelemetryFrame.fromJson(<String, dynamic>{
          'current_beat': 6.25,
          'bpm': 132.0,
          'is_running': true,
          'loop_length_beats': 16.0,
          'peak_l': 0.84,
          'peak_r': 0.79,
          'rms_l': 0.42,
          'rms_r': 0.39,
          'phase_correlation': -0.65,
          'momentary_lufs': -11.2,
          'short_term_lufs': -12.6,
          'integrated_lufs': -13.8,
          'scope_samples': <double>[0.1, -0.1],
          'spectrum_bins': List<double>.filled(64, 0.1),
          'track_eq_spectrum_bins': <double>[
            for (int i = 0; i < 64; i++) i == 18 ? 0.92 : 0.05,
          ],
          'track_peaks': <String, dynamic>{
            'lead': <double>[0.75, 0.70],
            'send_1': <double>[0.48, 0.46],
            'send_2': <double>[0.31, 0.33],
          },
          'compressor_gr_db': <String, dynamic>{
            'lead_fx_4': 6.4,
            'master': 1.8,
          },
          'active_modulations': <Map<String, dynamic>>[
            <String, dynamic>{
              'param_id': 'lead.cutoff',
              'modulator_name': 'lfo_1',
              'depth': 0.45,
              'current_excursion': 0.31,
            },
          ],
          'active_source_spans': <Map<String, dynamic>>[
            <String, dynamic>{
              'start_byte': 42,
              'end_byte': 54,
              'until_beat': 7.0,
            },
          ],
        });

        expect(frame.phaseCorrelation, closeTo(-0.65, 1e-4));
        expect(frame.momentaryLufs, closeTo(-11.2, 1e-4));
        expect(frame.shortTermLufs, closeTo(-12.6, 1e-4));
        expect(frame.integratedLufs, closeTo(-13.8, 1e-4));
        expect(frame.trackPeaks['lead'], equals((0.75, 0.70)));
        expect(frame.trackPeaks['send_1'], equals((0.48, 0.46)));
        expect(frame.trackPeaks['send_2'], equals((0.31, 0.33)));
        expect(frame.compressorGrDb['lead_fx_4'], closeTo(6.4, 1e-4));
        expect(frame.compressorGrDb['master'], closeTo(1.8, 1e-4));
        expect(frame.activeModulations.single.paramId, equals('lead.cutoff'));
        expect(
          frame.activeModulations.single.currentExcursion,
          closeTo(0.31, 1e-4),
        );
        expect(frame.trackEqSpectrumBins.length, equals(64));
        expect(frame.trackEqSpectrumBins[18], closeTo(0.92, 1e-4));
        expect(frame.activeSourceSpans.single, equals((42, 54, 7.0)));
      },
    );
  });

  group(
    'M39.5 Pillar 2 — Real Mixer Routing (Return A/B -> send_1/send_2, Solo-Safe, Bus(), Pre/Post, Phase, Width, Limiter)',
    () {
      test(
        'MixerViewModel filters internal returns out of track strips, resolves send_1/send_2, and syncs Bus/Width/Phase/Pre-Fader',
        () async {
          final commands = <Map<String, dynamic>>[];
          final events = <Map<String, dynamic>>[];
          final controller = await makeController();
          addTearDown(controller.dispose);

          final vm = MixerViewModel(
            store: controller.store,
            dispatchIntent: _noopIntentDispatcher,
            dispatchStudioEvent: events.add,
            dispatchCommand: commands.add,
          );
          vm.syncFromScriptAndMetadata(
            lens: controller.lens,
            sourceCode: kM395SampleScript,
          );

          expect(MixerViewModel.isInternalReturnBusId('send_1'), isTrue);
          expect(MixerViewModel.isInternalReturnBusId('send_2'), isTrue);
          expect(MixerViewModel.isInternalReturnBusId('return_a'), isTrue);
          expect(MixerViewModel.isInternalReturnBusId('lead'), isFalse);

          final strips = vm.deriveTrackStrips(controller.lens);
          expect(strips.any((s) => s.trackId == 'send_1'), isFalse);
          expect(strips.any((s) => s.trackId == 'send_2'), isFalse);

          expect(
            vm.resolveReturnBusId('a', lens: controller.lens),
            equals('send_1'),
          );
          expect(
            vm.resolveReturnBusId('b', lens: controller.lens),
            equals('send_2'),
          );
          expect(vm.returnVolumeDb('send_1'), closeTo(-2.0, 1e-4));
          expect(vm.returnPan('send_1'), closeTo(0.25, 1e-4));

          expect(vm.declaredBuses, contains('drums'));
          expect(vm.trackBusTarget('kick'), equals('drums'));
          expect(vm.isTrackPhaseInverted('lead'), isTrue);
          expect(vm.isSendPreFader('lead', 0), isTrue);

          vm.routeTrackToBus('lead', 'drums');
          expect(vm.trackBusTarget('lead'), equals('drums'));
          expect(
            commands.any(
              (c) =>
                  c['cmd'] == 'route_track_to_bus' && c['new_name'] == 'drums',
            ),
            isTrue,
          );

          vm.updateTrackStereoWidth('lead', 1.45);
          expect(vm.trackStereoWidth('lead'), closeTo(1.45, 1e-4));
          expect(
            commands.any(
              (c) =>
                  c['cmd'] == 'set_track_stereo_width' &&
                  c['new_value'] == 1.45,
            ),
            isTrue,
          );

          vm.updateReturnVolume('send_1', -5.0);
          expect(
            events.any(
              (e) =>
                  e['event_kind'] == 'set_track_mix' &&
                  e['track_id'] == 'send_1',
            ),
            isTrue,
          );
        },
      );

      testWidgets(
        'Mix Console renders solo-safe Return A/B -> send_1/send_2, Bus() menu, Phase Ø, Width, Pre/Post & Master Limiter + LUFS',
        (WidgetTester tester) async {
          _configureTestViewport(tester, const Size(1440, 900));

          final controller = await makeController();
          addTearDown(controller.dispose);
          controller.setViewMode(StudioViewMode.mix);
          controller.telemetryNotifier.value = const RuntimeTelemetryFrame(
            currentBeat: 2.0,
            bpm: 128.0,
            isRunning: true,
            loopLengthBeats: 16.0,
            activeSection: null,
            peakL: 0.72,
            peakR: 0.68,
            rmsL: 0.35,
            rmsR: 0.34,
            phaseCorrelation: 0.92,
            integratedLufs: -12.4,
            momentaryLufs: -11.0,
            shortTermLufs: -11.8,
            scopeSamples: <double>[],
            spectrumBins: <double>[],
            trackPeaks: <String, (double, double)>{
              'lead': (0.65, 0.62),
              'send_1': (0.44, 0.41),
              'send_2': (0.28, 0.29),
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

          expect(
            find.byKey(const Key('mixer_channel_strip_send_1')),
            findsNothing,
          );
          expect(
            find.byKey(const Key('mixer_channel_strip_send_2')),
            findsNothing,
          );
          expect(find.byKey(const Key('mixer_return_strip_a')), findsOneWidget);
          expect(find.byKey(const Key('mixer_return_strip_b')), findsOneWidget);
          expect(
            find.byKey(const Key('mixer_return_solo_safe_a')),
            findsOneWidget,
          );
          expect(find.byKey(const Key('mixer_return_mute_a')), findsOneWidget);
          expect(find.byKey(const Key('mixer_return_pan_a')), findsOneWidget);
          expect(
            find.byKey(const Key('mixer_master_lufs_badge')),
            findsOneWidget,
          );
          expect(find.text('I -12.4 LUFS'), findsOneWidget);

          expect(
            find.byKey(const Key('mixer_bus_route_menu_lead')),
            findsOneWidget,
          );
          expect(
            find.byKey(const Key('mixer_phase_invert_lead')),
            findsOneWidget,
          );
          expect(
            find.byKey(const Key('mixer_stereo_width_lead')),
            findsOneWidget,
          );
          expect(
            find.byKey(const Key('mixer_send_pre_a_lead')),
            findsOneWidget,
          );

          await tester.tap(find.byKey(const Key('mixer_phase_invert_lead')));
          await tester.pump();
          expect(controller.mixer.isTrackPhaseInverted('lead'), isFalse);

          await tester.tap(find.byKey(const Key('mixer_send_pre_a_lead')));
          await tester.pump();
          expect(controller.mixer.isSendPreFader('lead', 0), isFalse);

          await tester.tap(find.byKey(const Key('mixer_return_mute_a')));
          await tester.pump();
          expect(controller.mixer.isReturnMuted('send_1'), isTrue);
        },
      );

      testWidgets(
        'Track Inspector exposes Bus() output menu, Stereo Width, Phase Ø, and Send A/B Pre/Post toggles',
        (WidgetTester tester) async {
          _configureTestViewport(tester, const Size(1200, 900));

          final controller = await makeController();
          addTearDown(controller.dispose);
          controller.selectInstrument('lead');

          await tester.pumpWidget(
            MaterialApp(
              home: Scaffold(
                body: StudioThemeScope(
                  theme: StudioThemeData.nordicObsidian,
                  child: SizedBox(
                    width: 320,
                    height: 820,
                    child: LiveStudioRightInspector(
                      controller: controller,
                      width: 320.0,
                      initialTab: RightDockTab.inspector,
                      initialInspectorContext: 'track',
                    ),
                  ),
                ),
              ),
            ),
          );
          await tester.pump();

          expect(
            find.byKey(const Key('inspector_track_bus_route_menu')),
            findsOneWidget,
          );
          expect(
            find.byKey(const Key('inspector_track_stereo_width_slider')),
            findsOneWidget,
          );
          expect(
            find.byKey(const Key('inspector_track_phase_invert')),
            findsOneWidget,
          );
          expect(
            find.byKey(const Key('inspector_track_send_a_pre_fader')),
            findsOneWidget,
          );
          expect(
            find.byKey(const Key('inspector_track_send_b_pre_fader')),
            findsOneWidget,
          );
        },
      );
    },
  );

  group(
    'M39.5 Pillar 3 — Device Rack Polish (Slot-Index Targeting, Slot-0 Guard, Drag-Reorder, Persistent Presets, EQ Nodes, Macros, kIsWeb Gating)',
    () {
      test(
        'DeviceChainViewModel enforces slot-0 guard, resolves <track>_fx_<n>, persists user presets across reload, and manages user macros',
        () async {
          final commands = <Map<String, dynamic>>[];
          final controller = await makeController();
          addTearDown(controller.dispose);

          final vm = DeviceChainViewModel(
            store: controller.store,
            dispatchIntent: _noopIntentDispatcher,
            dispatchStudioEvent: (_) {},
            dispatchCommand: commands.add,
          );

          expect(
            DeviceChainViewModel.resolveLiveDeviceNodeTarget('lead', 0),
            equals('lead'),
          );
          expect(
            DeviceChainViewModel.resolveLiveDeviceNodeTarget('lead', 1),
            equals('lead_fx_1'),
          );
          expect(
            DeviceChainViewModel.resolveLiveDeviceNodeTarget('lead', 2),
            equals('lead_fx_2'),
          );

          // Slot-0 guard: moving slot 0 or moving into slot 0 must NOT dispatch reorder
          vm.reorderDeviceInChain(
            instrumentId: 'lead',
            fromIndex: 0,
            toIndex: 1,
          );
          vm.reorderDeviceInChain(
            instrumentId: 'lead',
            fromIndex: 1,
            toIndex: 0,
          );
          expect(
            commands.where((c) => c['cmd'] == 'reorder_device_in_chain'),
            isEmpty,
          );

          // FX-to-FX reorder (slot 2 -> slot 1) MUST dispatch cleanly with 0-based FX indices (1 -> 0)
          vm.reorderDeviceInChain(
            instrumentId: 'lead',
            fromIndex: 2,
            toIndex: 1,
          );
          final reorderCmd = commands.singleWhere(
            (c) => c['cmd'] == 'reorder_device_in_chain',
          );
          expect(reorderCmd['from_index'], equals(1));
          expect(reorderCmd['to_index'], equals(0));

          // Persistent user presets survive reload via preferencesJson hydration
          vm.saveUserDevicePreset(
            name: 'My Dub Echo',
            deviceType: 'Delay',
            args: 'time: 3/16, feedback: 0.65, mix: 0.35',
          );
          expect(
            commands.any(
              (c) =>
                  c['cmd'] == 'save_user_device_preset' &&
                  c['preset'] == 'My Dub Echo',
            ),
            isTrue,
          );
          final savedPayload = jsonEncode(<String, dynamic>{
            'user_device_presets': <Map<String, dynamic>>[
              vm.userDevicePresetsForType('Delay').single.toJson(),
            ],
          });

          final vmAfterReload = DeviceChainViewModel(
            store: controller.store,
            dispatchIntent: _noopIntentDispatcher,
            dispatchStudioEvent: (_) {},
            dispatchCommand: (_) {},
          );
          vmAfterReload.syncUserPresetsFromPreferencesJson(savedPayload);
          final hydrated = vmAfterReload.userDevicePresetsForType('Delay');
          expect(hydrated, hasLength(1));
          expect(hydrated.single.name, equals('My Dub Echo'));
          expect(hydrated.single.args, contains('feedback: 0.65'));

          // User macro parser + CRUD
          final parsedMacros = DeviceChainViewModel.extractUserMacrosFromSource(
            kM395SampleScript,
          );
          expect(parsedMacros.single.name, equals('energy'));
          expect(parsedMacros.single.value, closeTo(0.60, 1e-4));
          expect(
            parsedMacros.single.mappings.single.target,
            equals('lead.cutoff'),
          );
        },
      );

      test(
        'deriveInsertEffectChoices gates VST3/CLAP cleanly when isWebPlatform is true',
        () {
          const catalog = <ModuleCatalogEntry>[
            ModuleCatalogEntry(
              canonicalName: 'Reverb',
              category: 'Effect',
              description: 'Reverb',
              aliases: <String>[],
              parameters: <ModuleParameterSpec>[],
            ),
            ModuleCatalogEntry(
              canonicalName: 'SandboxedVst3',
              category: 'Effect',
              description: 'Native VST3 Host',
              aliases: <String>['Vst3'],
              parameters: <ModuleParameterSpec>[],
            ),
            ModuleCatalogEntry(
              canonicalName: 'Vst3Host',
              category: 'Effect',
              description: 'Native VST3 Host',
              aliases: <String>[],
              parameters: <ModuleParameterSpec>[],
            ),
          ];

          final webChoices = deriveInsertEffectChoices(
            catalog,
            isWebPlatform: true,
          );
          expect(webChoices, contains('Reverb'));
          expect(
            webChoices.any((c) => c.toLowerCase().contains('vst3')),
            isFalse,
          );

          final desktopChoices = deriveInsertEffectChoices(
            catalog,
            isWebPlatform: false,
          );
          expect(desktopChoices, contains('SandboxedVst3'));
        },
      );

      testWidgets(
        'RemoteVstPluginViewport shows honest native-desktop notice on Web and hides Tier 1 / 60 FPS YCoCg-R chrome',
        (WidgetTester tester) async {
          await tester.pumpWidget(
            const MaterialApp(
              home: Scaffold(
                body: StudioThemeScope(
                  theme: StudioThemeData.nordicObsidian,
                  child: RemoteVstPluginViewport(
                    pluginId: '42',
                    pluginName: 'Serum.vst3',
                    isWebPlatform: true,
                  ),
                ),
              ),
            ),
          );
          await tester.pump();

          expect(
            find.byKey(const Key('remote_vst_web_unsupported_notice')),
            findsOneWidget,
          );
          expect(find.textContaining('Desktop Host Required'), findsOneWidget);
          expect(find.text('Tier 1: Live Host'), findsNothing);
          expect(find.text('Mode B: 60 FPS YCoCg-R GUI'), findsNothing);
        },
      );

      testWidgets(
        'HardwareDeviceRackStrip enforces slot-0 guard, renders drag-reorder FX cards, user macro editor, draggable EQ visualizer, and Web VST gating',
        (WidgetTester tester) async {
          _configureTestViewport(tester, const Size(1440, 900));

          final controller = await makeController();
          addTearDown(controller.dispose);
          controller.selectInstrument('lead');
          final dispatched = <StudioIntent>[];

          const devices = <DeviceEntry>[
            DeviceEntry(
              id: DeviceId(101),
              deviceType: 'PolySynth',
              slotIndex: 0,
              bypassed: false,
              params: <ParamEntry>[ParamEntry(id: ParamId(1), value: 1800.0)],
            ),
            DeviceEntry(
              id: DeviceId(102),
              deviceType: 'Eq',
              slotIndex: 1,
              bypassed: false,
              params: <ParamEntry>[
                ParamEntry(id: ParamId(1), value: 120.0),
                ParamEntry(id: ParamId(2), value: 3.0),
              ],
            ),
            DeviceEntry(
              id: DeviceId(103),
              deviceType: 'Delay',
              slotIndex: 2,
              bypassed: false,
              params: <ParamEntry>[ParamEntry(id: ParamId(1), value: 0.25)],
            ),
            DeviceEntry(
              id: DeviceId(104),
              deviceType: 'Vst3',
              slotIndex: 3,
              bypassed: false,
              params: <ParamEntry>[],
            ),
          ];

          await tester.pumpWidget(
            MaterialApp(
              home: Scaffold(
                body: HardwareDeviceRackStrip(
                  controller: controller,
                  studioTheme: StudioThemeData.nordicObsidian,
                  isWebPlatform: true,
                  devices: devices,
                  onDispatchIntent: dispatched.add,
                ),
              ),
            ),
          );
          await tester.pump();

          // 1. Slot-0 guard: locked slot 0 PolySynth hides disabled remove/move buttons
          expect(find.byKey(const Key('btn_remove_device_101')), findsNothing);
          expect(dispatched.whereType<StudioIntentRemoveDevice>(), isEmpty);

          // 2. FX cards at slot >= 1 expose drag-reorder draggable + drop targets, slot 0 does NOT
          expect(
            find.byKey(const Key('device_card_draggable_fx_101')),
            findsNothing,
          );
          expect(
            find.byKey(const Key('device_card_draggable_fx_102')),
            findsOneWidget,
          );
          expect(
            find.byKey(const Key('device_card_drop_target_103')),
            findsOneWidget,
          );

          // 3. Hosted VST3 device on Web shows Desktop Only badge instead of native GUI launcher
          expect(
            find.byKey(const Key('device_plugin_web_desktop_only_104')),
            findsOneWidget,
          );
          expect(
            find.byKey(const Key('device_open_plugin_gui_104')),
            findsNothing,
          );

          // 4. Draggable EQ visualizer is mounted and responds to drag without crashing
          final eqViz = find.byKey(const Key('device_visualizer_eq_102'));
          expect(eqViz, findsOneWidget);
          await tester.drag(eqViz, const Offset(12.0, -8.0));
          await tester.pump();

          // 5. User Macro Editor toggles open, renders declared macro, and opens + Macro dialog
          await tester.tap(
            find.byKey(const Key('device_rack_macros_toggle_btn')),
          );
          await tester.pump();
          expect(
            find.byKey(const Key('device_rack_macro_editor_bar')),
            findsOneWidget,
          );
          expect(
            find.byKey(const Key('user_macro_chip_energy')),
            findsOneWidget,
          );

          await tester.tap(find.byKey(const Key('btn_add_user_macro')));
          await tester.pumpAndSettle();
          expect(
            find.byKey(const Key('user_macro_editor_dialog')),
            findsOneWidget,
          );
          await tester.enterText(
            find.byKey(const Key('input_user_macro_name')),
            'sparkle',
          );
          await tester.tap(find.byKey(const Key('btn_save_user_macro')));
          await tester.pumpAndSettle();
          expect(
            controller.deviceChain.userMacros.any((m) => m.name == 'sparkle'),
            isTrue,
          );
        },
      );

      testWidgets(
        'Cross-track modulation ring never bleeds bass.cutoff onto lead.cutoff knob',
        (WidgetTester tester) async {
          _configureTestViewport(tester, const Size(1440, 900));
          final controller = await makeController(
            source: kM395SampleScript.replaceFirst(
              'macro energy = 0.60 { lead.cutoff: 400hz..6khz }\n',
              '',
            ),
          );
          addTearDown(controller.dispose);
          controller.selectInstrument('lead');

          const devices = <DeviceEntry>[
            DeviceEntry(
              id: DeviceId(201),
              deviceType: 'PolySynth',
              slotIndex: 0,
              bypassed: false,
              params: <ParamEntry>[ParamEntry(id: ParamId(1), value: 1800.0)],
            ),
          ];

          controller.telemetryNotifier.value = const RuntimeTelemetryFrame(
            currentBeat: 1.0,
            bpm: 128.0,
            isRunning: true,
            loopLengthBeats: 16.0,
            activeSection: null,
            peakL: 0.4,
            peakR: 0.4,
            rmsL: 0.2,
            rmsR: 0.2,
            phaseCorrelation: 1.0,
            scopeSamples: <double>[],
            spectrumBins: <double>[],
            activeModulations: <ModArcTelemetry>[
              ModArcTelemetry(
                paramId: 'bass.cutoff',
                modulatorName: 'lfo_bass',
                depth: 0.75,
                currentExcursion: 0.60,
              ),
            ],
          );

          await tester.pumpWidget(
            MaterialApp(
              home: Scaffold(
                body: HardwareDeviceRackStrip(
                  controller: controller,
                  studioTheme: StudioThemeData.nordicObsidian,
                  isWebPlatform: false,
                  devices: devices,
                  onDispatchIntent: (_) {},
                ),
              ),
            ),
          );
          await tester.pump();

          final cutoffRingsBefore =
              tester
                  .widgetList<ModulatedKnobRing>(find.byType(ModulatedKnobRing))
                  .where((r) => r.paramName.toLowerCase() == 'cutoff')
                  .toList();
          expect(cutoffRingsBefore, isNotEmpty);
          expect(
            cutoffRingsBefore.every((r) => r.modDepth == 0.0),
            isTrue,
            reason:
                'Modulating bass.cutoff must NEVER light up lead cutoff ring',
          );

          // Now modulate lead.cutoff -> lead ring MUST light up!
          controller.telemetryNotifier.value = const RuntimeTelemetryFrame(
            currentBeat: 1.5,
            bpm: 128.0,
            isRunning: true,
            loopLengthBeats: 16.0,
            activeSection: null,
            peakL: 0.4,
            peakR: 0.4,
            rmsL: 0.2,
            rmsR: 0.2,
            phaseCorrelation: 1.0,
            scopeSamples: <double>[],
            spectrumBins: <double>[],
            activeModulations: <ModArcTelemetry>[
              ModArcTelemetry(
                paramId: 'lead.cutoff',
                modulatorName: 'lfo_lead',
                depth: 0.75,
                currentExcursion: 0.60,
              ),
            ],
          );
          await tester.pump();

          final cutoffRingsAfter =
              tester
                  .widgetList<ModulatedKnobRing>(find.byType(ModulatedKnobRing))
                  .where((r) => r.paramName.toLowerCase() == 'cutoff')
                  .toList();
          expect(cutoffRingsAfter.any((r) => r.modDepth >= 0.55), isTrue);
        },
      );

      testWidgets(
        'Macro editor derives default target track dynamically with zero hardcoded lead fallback',
        (WidgetTester tester) async {
          _configureTestViewport(tester, const Size(1440, 900));
          const noLeadScript = '''
bpm: 120
synth_alpha = Saw(cutoff: 1200hz)
#main 1bar {
  synth_alpha [C4 _ E4 _]
}
song { synth_alpha 1 #main }
''';
          final controller = await makeController(source: noLeadScript);
          addTearDown(controller.dispose);
          controller.selectInstrument('synth_alpha');

          const devices = <DeviceEntry>[
            DeviceEntry(
              id: DeviceId(301),
              deviceType: 'Saw',
              slotIndex: 0,
              bypassed: false,
              params: <ParamEntry>[ParamEntry(id: ParamId(1), value: 1200.0)],
            ),
          ];

          await tester.pumpWidget(
            MaterialApp(
              home: Scaffold(
                body: HardwareDeviceRackStrip(
                  controller: controller,
                  studioTheme: StudioThemeData.nordicObsidian,
                  isWebPlatform: false,
                  devices: devices,
                  onDispatchIntent: (_) {},
                ),
              ),
            ),
          );
          await tester.pump();

          await tester.tap(
            find.byKey(const Key('device_rack_macros_toggle_btn')),
          );
          await tester.pump();
          await tester.tap(find.byKey(const Key('btn_add_user_macro')));
          await tester.pumpAndSettle();

          await tester.enterText(
            find.byKey(const Key('input_user_macro_name')),
            'bright',
          );
          await tester.tap(find.byKey(const Key('btn_save_user_macro')));
          await tester.pumpAndSettle();

          final saved = controller.deviceChain.userMacros.singleWhere(
            (m) => m.name == 'bright',
          );
          expect(saved.mappings.single.target, equals('synth_alpha.cutoff'));
          expect(saved.mappings.single.target.startsWith('lead.'), isFalse);
        },
      );

      testWidgets(
        'Return pan drag coalesces commit on drag end instead of per-frame mutation',
        (WidgetTester tester) async {
          _configureTestViewport(tester, const Size(1440, 900));
          final controller = await makeController();
          addTearDown(controller.dispose);
          controller.setViewMode(StudioViewMode.mix);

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

          final initialPan = controller.mixer.returnPan('send_1');
          final panFinder = find.byKey(const Key('mixer_return_pan_a'));
          expect(panFinder, findsOneWidget);

          final gesture = await tester.startGesture(
            tester.getCenter(panFinder),
          );
          // Cross kTouchSlop (18px) to start horizontal drag, then send 2 drag updates.
          await gesture.moveBy(const Offset(20.0, 0.0));
          await tester.pump();
          await gesture.moveBy(const Offset(15.0, 0.0));
          await tester.pump();
          // During drag update, committed mixer model pan must remain unchanged (coalesced).
          expect(
            controller.mixer.returnPan('send_1'),
            closeTo(initialPan, 1e-4),
          );

          await gesture.moveBy(const Offset(15.0, 0.0));
          await tester.pump();
          expect(
            controller.mixer.returnPan('send_1'),
            closeTo(initialPan, 1e-4),
          );

          // On drag end, committed pan updates once!
          await gesture.up();
          await tester.pump(const Duration(milliseconds: 400));
          expect(
            controller.mixer.returnPan('send_1'),
            greaterThan(initialPan + 0.2),
          );
        },
      );
    },
  );
}
