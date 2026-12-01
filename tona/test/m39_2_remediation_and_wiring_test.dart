import 'dart:convert';

import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:tona/src/core/bridge/studio_bridge_web.dart';
import 'package:tona/src/core/bridge/tona_rust_bridge.dart';
import 'package:tona/src/core/bridge/web_audio/web_audio_driver.dart';
import 'package:tona/src/core/models/studio_models.dart';
import 'package:tona/src/core/protocol/studio_protocol.g.dart';
import 'package:tona/src/features/arranger/in_place_arrangement_mixer.dart';
import 'package:tona/src/features/preferences/theme_manager.dart';
import 'package:tona/src/features/sequencer/sampler_chop_widgets.dart';
import 'package:tona/src/features/studio/arrangement_clip_painters.dart';
import 'package:tona/src/features/studio/automation_lanes_view.dart';
import 'package:tona/src/features/studio/bottom_detail_tray.dart';
import 'package:tona/src/features/studio/device_modulator_slot_bar.dart';
import 'package:tona/src/features/studio/hardware_device_rack_strip.dart';

import 'headless_message_pipe_transport.dart';
import 'm39_2_web_harness.dart';

class _SilentWebAudioDriver extends WebAudioDriver {
  final List<(String node, String param, double value)> liveParams =
      <(String, String, double)>[];

  @override
  void init() {}

  @override
  void loadScript(String script) {}

  @override
  void setBpm(double bpm) {}

  @override
  void setPlaying(bool playing, double bpm) {}

  @override
  void playDrum(String drumType, {double velocity = 0.85}) {}

  @override
  void setFilterCutoff(double hz) {}

  @override
  void setResonance(double q) {}

  @override
  void playSynthNote(
    String noteName, {
    double durationSec = 0.35,
    String waveform = 'sawtooth',
    double velocity = 0.85,
  }) {}

  @override
  void setNodeParameter(String nodeName, String paramName, double value) {
    liveParams.add((nodeName, paramName, value));
  }
}

final class _RemediationHarness {
  _RemediationHarness({bool compileWithFfi = true}) {
    void recordMessage(Object msg) {
      final Map<String, Object?> map =
          msg is String
              ? (jsonDecode(msg) as Map<Object?, Object?>)
                  .cast<String, Object?>()
              : (msg as Map<Object?, Object?>).cast<String, Object?>();
      messages.add(map);
      if (map['type'] == 'bridge_command' && map['request'] is Map) {
        final req =
            (map['request'] as Map<Object?, Object?>).cast<String, Object?>();
        commands.add(req);
        if (req['cmd'] == 'dispatch_studio_event' && req['event'] is Map) {
          events.add(
            (req['event'] as Map<Object?, Object?>).cast<String, Object?>(),
          );
        }
      }
    }

    final compilerBridge = compileWithFfi ? TonaRustBridge.open() : null;
    final transport =
        compilerBridge != null
            ? FfiBackedWebTransport(
              compilerBridge: compilerBridge,
              onPostMessage: recordMessage,
            )
            : HeadlessMessagePipeTransport(onPostMessage: recordMessage);
    audioDriver = _SilentWebAudioDriver();
    controller = TonaStudioController(
      bridge: TonaRustBridge.open(
        explicitLibraryPath: '/nonexistent/libtonalang_missing.so',
        serverBaseUrl: 'http://127.0.0.1:1',
      ),
      webBridge: StudioBridgeWeb(transport: transport),
      webAudioDriver: audioDriver,
      initialIsPlaying: false,
    );
  }

  final List<Map<String, Object?>> messages = <Map<String, Object?>>[];
  final List<Map<String, Object?>> commands = <Map<String, Object?>>[];
  final List<Map<String, Object?>> events = <Map<String, Object?>>[];
  late final _SilentWebAudioDriver audioDriver;
  late final TonaStudioController controller;

  void clearLogs() {
    messages.clear();
    commands.clear();
    events.clear();
    audioDriver.liveParams.clear();
  }
}

void main() {
  group(
    'M39.2 Remediation — Production Wiring, Native FFI Curves, Clip Offsets & Chop',
    () {
      testWidgets(
        '1. Mounted HardwareDeviceRackStrip passes live onDispatchStudioEvent & real song tracks to DeviceModulatorSlotBar with zero stale-ID SetModulationDepth',
        (WidgetTester tester) async {
          final h = _RemediationHarness(compileWithFfi: true);
          addTearDown(h.controller.dispose);
          final controller = h.controller;
          controller.updateSourceCode(
            'bpm: 128\n'
            'perc_bus = DrumMachine()\n'
            'sub_bass = Synth(waveform: #sine, cutoff: 420hz)\n'
            'lead_vox = PolySynth(waveform: #saw, cutoff: 1200hz)\n'
            '#intro 4bars {\n'
            '    perc_bus.kick [x . . . x . . .]\n'
            '    sub_bass [C2 _ G1 _]\n'
            '    lead_vox [C4 _ Eb4 _]\n'
            '}\n'
            'song {\n'
            '    #intro\n'
            '}\n',
          );
          await tester.pump();
          await tester.pump();
          controller.selectInstrument('lead_vox');
          final leadTrackId = controller.resolveTrackIdForDevice('lead_vox');
          controller.store.devicesSliceNotifier.value = DevicesSlice(
            sliceVersion: const SliceVersion(10),
            trackDevices: <TrackDevicesEntry>[
              TrackDevicesEntry(
                trackId: leadTrackId,
                devices: const <DeviceEntry>[
                  DeviceEntry(
                    id: DeviceId(1),
                    slotIndex: 0,
                    deviceType: 'PolySynth',
                    bypassed: false,
                    params: <ParamEntry>[
                      ParamEntry(id: ParamId(1), value: 1200.0),
                    ],
                  ),
                ],
                modulators: const <ModulatorEntry>[
                  ModulatorEntry(
                    id: 1,
                    modulatorType: 'Lfo',
                    targetDeviceId: DeviceId(1),
                    targetParamId: ParamId(1),
                    depth: 0.75,
                  ),
                  ModulatorEntry(
                    id: 2,
                    modulatorType: 'EnvFollow',
                    targetDeviceId: DeviceId(1),
                    targetParamId: ParamId(1),
                    depth: 0.65,
                  ),
                ],
                automationLanes: const <AutomationLaneEntry>[],
              ),
            ],
          );

          await tester.pumpWidget(
            MaterialApp(
              home: Scaffold(
                body: SizedBox(
                  width: 1000.0,
                  height: 240.0,
                  child: HardwareDeviceRackStrip(
                    controller: controller,
                    studioTheme: StudioThemeData.nordicObsidian,
                    expandedGraphicalRack: true,
                  ),
                ),
              ),
            ),
          );
          await tester.pump();

          final slotBarFinder = find.byType(DeviceModulatorSlotBar);
          expect(slotBarFinder, findsOneWidget);
          final slotBar = tester.widget<DeviceModulatorSlotBar>(slotBarFinder);
          expect(slotBar.onDispatchStudioEvent, isNotNull);
          expect(
            slotBar.availableSidechainSources,
            containsAll(<String>['perc_bus', 'sub_bass']),
            reason:
                'Sidechain sources must be derived from real song tracks, got ${slotBar.availableSidechainSources}',
          );
          expect(slotBar.availableSidechainSources, isNot(contains('kick')));
          expect(slotBar.availableSidechainSources, isNot(contains('snare')));

          // Tap LFO rate -> single canonical assign_modulator, zero stale set_mod_depth/remove_modulator
          h.clearLogs();
          await tester.tap(find.byKey(const Key('mod_lfo_rate_1')));
          await tester.pump(const Duration(milliseconds: 350));
          expect(h.events.length, equals(1));
          expect(h.events.single['event_kind'], equals('assign_modulator'));
          expect(h.events.single['rate_expr'], equals('4hz'));
          expect(h.events.single['depth'], closeTo(0.75, 1e-4));

          // Tap LFO shape -> single canonical assign_modulator
          h.clearLogs();
          await tester.tap(find.byKey(const Key('mod_lfo_shape_1')));
          await tester.pump(const Duration(milliseconds: 350));
          expect(h.events.length, equals(1));
          expect(h.events.single['event_kind'], equals('assign_modulator'));
          expect(h.events.single['shape'], equals('#tri'));

          // Tap EnvFollow source -> cycles real song track `sub_bass` via single assign_modulator
          h.clearLogs();
          await tester.tap(find.byKey(const Key('mod_env_source_2')));
          await tester.pump(const Duration(milliseconds: 350));
          expect(h.events.length, equals(1));
          expect(h.events.single['event_kind'], equals('assign_modulator'));
          expect(h.events.single['sidechain_source'], equals('sub_bass'));

          // Standalone fallback path (onDispatchStudioEvent == null): NEVER emits stale-ID SetModulationDepth
          final fallbackIntents = <StudioIntent>[];
          Widget buildStandalone(List<ModulatorEntry> mods) => MaterialApp(
            home: Scaffold(
              body: DeviceModulatorSlotBar(
                trackId: const TrackId(1),
                deviceId: const DeviceId(101),
                targetParamId: const ParamId(1),
                paramNamesById: const <int, String>{1: 'cutoff'},
                modulators: mods,
                onDispatchIntent: fallbackIntents.add,
              ),
            ),
          );
          await tester.pumpWidget(
            buildStandalone(const <ModulatorEntry>[
              ModulatorEntry(
                id: 7,
                modulatorType: 'Lfo',
                targetDeviceId: DeviceId(101),
                targetParamId: ParamId(1),
                depth: 0.85,
              ),
              ModulatorEntry(
                id: 8,
                modulatorType: 'EnvFollow',
                targetDeviceId: DeviceId(101),
                targetParamId: ParamId(1),
                depth: 0.5,
              ),
            ]),
          );
          // Without live tracks passed, EnvFollow must not invent hardcoded 'kick'
          expect(find.text('src:none'), findsOneWidget);
          expect(find.text('src:kick'), findsNothing);

          fallbackIntents.clear();
          await tester.tap(find.byKey(const Key('mod_lfo_rate_7')));
          await tester.pump(const Duration(milliseconds: 350));
          expect(
            fallbackIntents.whereType<StudioIntentSetModulationDepth>(),
            isEmpty,
            reason:
                'Fallback path must never dispatch SetModulationDepth targeting deleted mod id 7',
          );
          expect(fallbackIntents.length, equals(2));
          expect(fallbackIntents[0], isA<StudioIntentRemoveModulator>());
          expect(fallbackIntents[1], isA<StudioIntentAddModulator>());

          // Once parent reloads with the new modulator id (9), pending depth targets id 9 (not stale id 7)
          fallbackIntents.clear();
          await tester.pumpWidget(
            buildStandalone(const <ModulatorEntry>[
              ModulatorEntry(
                id: 9,
                modulatorType: 'Lfo|rate=4hz|shape=#sine',
                targetDeviceId: DeviceId(101),
                targetParamId: ParamId(1),
                depth: 0.5,
              ),
            ]),
          );
          final reapplied =
              fallbackIntents
                  .whereType<StudioIntentSetModulationDepth>()
                  .toList();
          expect(reapplied.length, equals(1));
          expect(reapplied.single.modulatorId, equals(9));
          expect(reapplied.single.depth, closeTo(0.85, 1e-4));
        },
      );

      test(
        '2. Native FFI automation translation preserves #step, #exp, and #smooth curve tags',
        () async {
          final h = _RemediationHarness(compileWithFfi: true);
          addTearDown(h.controller.dispose);
          final controller = h.controller;
          controller.updateSourceCode(
            'bpm: 128\nlead = PolySynth(cutoff: 1200hz)\n#intro 4bars {\n    lead [C4 _ Eb4 _]\n}\n',
          );
          await Future<void>.delayed(const Duration(milliseconds: 20));
          controller.store.devicesSliceNotifier.value = const DevicesSlice(
            sliceVersion: SliceVersion(1),
            trackDevices: <TrackDevicesEntry>[
              TrackDevicesEntry(
                trackId: TrackId(1),
                devices: <DeviceEntry>[],
                modulators: <ModulatorEntry>[],
                automationLanes: <AutomationLaneEntry>[
                  AutomationLaneEntry(
                    laneId: 0,
                    points: <AutomationPointEntry>[
                      AutomationPointEntry(
                        position: Beat(0.0),
                        value: 400.0,
                        curveType: '#step',
                        tension: 0.0,
                      ),
                      AutomationPointEntry(
                        position: Beat(4.0),
                        value: 1800.0,
                        curveType: '#exp',
                        tension: 0.0,
                      ),
                    ],
                  ),
                ],
              ),
            ],
          );

          // Multi-point lane preserves each point's curve tag as 3rd tuple element
          final translated = controller
              .translateAutomationEventForNativeFfi(<String, dynamic>{
                'event_kind': 'upsert_automation_point',
                'track_id': 'lead',
                'lane_id': 0,
                'target': 'lead.cutoff',
                'beat': 4.0,
                'value': 1800.0,
                'curve_type': '#exp',
              });
          expect(
            translated['event_kind'],
            equals('commit_touch_automation_envelope'),
          );
          expect(translated['target'], equals('lead.cutoff'));
          final points = translated['points'] as List<Object?>;
          expect(points.length, equals(2));
          expect(points[0], equals(<Object>[0.0, 400.0, '#step']));
          expect(points[1], equals(<Object>[4.0, 1800.0, '#exp']));

          // Curve-only event overrides target segment curve tag cleanly
          final curveTranslated = controller
              .translateAutomationEventForNativeFfi(<String, dynamic>{
                'event_kind': 'set_automation_curve',
                'curve_only': true,
                'track_id': 'lead',
                'lane_id': 0,
                'target': 'lead.cutoff',
                'segment_index': 0,
                'curve_type': '#smooth',
              });
          final curvePoints = curveTranslated['points'] as List<Object?>;
          expect(curvePoints[0], equals(<Object>[0.0, 400.0, '#smooth']));
          expect(curvePoints[1], equals(<Object>[4.0, 1800.0, '#exp']));

          // Single-point fallback without a cached lane still emits 3rd curve element
          final singleTranslated = controller
              .translateAutomationEventForNativeFfi(<String, dynamic>{
                'event_kind': 'upsert_automation_point',
                'track_id': 'lead',
                'target': 'lead.delay.mix',
                'beat': 2.0,
                'value': 0.6,
                'curve_type': '#step',
              });
          final singlePoints = singleTranslated['points'] as List<Object?>;
          expect(
            singlePoints,
            equals(<Object>[
              <Object>[2.0, 0.6, '#step'],
            ]),
          );
        },
      );

      test(
        '3. toggleTempoNodeRampAtIndex and deleteTempoNodeAtIndex emit exactly 1 studio event each',
        () {
          final h = _RemediationHarness(compileWithFfi: false);
          addTearDown(h.controller.dispose);
          final controller = h.controller;
          controller.arranger
              .replaceLocalMasterTempoMap(const <TempoAutomationNode>[
                TempoAutomationNode(beat: 0.0, bpm: 120.0, isRamp: false),
                TempoAutomationNode(beat: 8.0, bpm: 140.0, isRamp: false),
                TempoAutomationNode(beat: 16.0, bpm: 160.0, isRamp: false),
              ]);

          h.clearLogs();
          controller.toggleTempoNodeRampAtIndex(0);
          expect(
            h.events.length,
            equals(1),
            reason:
                'toggleTempoNodeRampAtIndex must emit exactly 1 studio event, got ${h.events}',
          );
          expect(h.events.single['event_kind'], equals('set_tempo_node_curve'));
          expect(h.events.single['segment_index'], equals(0));
          expect(h.events.single['curve_type'], equals('#smooth'));
          expect(controller.masterTempoMap[0].isRamp, isTrue);

          h.clearLogs();
          controller.toggleTempoNodeRampAtIndex(0);
          expect(h.events.length, equals(1));
          expect(h.events.single['curve_type'], equals('#step'));
          expect(controller.masterTempoMap[0].isRamp, isFalse);

          h.clearLogs();
          controller.deleteTempoNodeAtIndex(1);
          expect(
            h.events.length,
            equals(1),
            reason:
                'deleteTempoNodeAtIndex must emit exactly 1 delete_tempo_node event (no upsert_tempo_node loop), got ${h.events}',
          );
          expect(h.events.single['event_kind'], equals('delete_tempo_node'));
          expect(h.events.single['point_index'], equals(1));
          expect(controller.masterTempoMap.length, equals(2));
          expect(controller.masterTempoMap[0].beat, closeTo(0.0, 1e-6));
          expect(controller.masterTempoMap[1].beat, closeTo(16.0, 1e-6));
        },
      );

      testWidgets(
        '4. BottomDetailTray inline clip envelope offsets by clip.startBeat, and clip header envelope drag commits once on onPanEnd',
        (WidgetTester tester) async {
          final h = _RemediationHarness(compileWithFfi: true);
          addTearDown(h.controller.dispose);
          final controller = h.controller;
          controller.updateSourceCode(
            'bpm: 128\nlead = PolySynth(waveform: #saw, cutoff: 1200hz)\n#intro 4bars {\n    lead [C4 _ Eb4 _]\n}\nsong {\n    #intro\n}\n',
          );
          await tester.pump();
          await tester.pump();
          controller.selectInstrument('lead');

          const offsetClip = ArrangementClipBlock(
            clipId: 'lead_bar3',
            trackId: 'lead',
            label: 'lead · bar 3',
            startBeat: 8.0,
            lengthBeats: 8.0,
            durationBeats: 8.0,
            automationPoints: <Offset>[
              Offset(0.0, 0.2),
              Offset(0.5, 0.8),
              Offset(1.0, 0.4),
            ],
          );
          controller.arranger.insertClipBlock(offsetClip);
          controller.selectArrangementClip('lead_bar3', trackId: 'lead');

          // 4a. BottomDetailTray offsets inline clip envelope by clip.startBeat (8.0)
          await tester.pumpWidget(
            MaterialApp(
              home: Scaffold(
                body: SizedBox(
                  width: 960.0,
                  height: 320.0,
                  child: BottomDetailTray(
                    controller: controller,
                    initialTab: BottomDetailTab.automation,
                  ),
                ),
              ),
            ),
          );
          await tester.pump();

          final autoViewFinder = find.byType(AutomationLanesView);
          expect(autoViewFinder, findsOneWidget);
          final autoView = tester.widget<AutomationLanesView>(autoViewFinder);
          expect(autoView.lanes, isNotEmpty);
          final pts = autoView.lanes.first.points;
          expect(pts.length, equals(3));
          expect(
            pts[0].beat,
            closeTo(8.0, 1e-4),
            reason:
                'First clip envelope point must start at clip.startBeat (8.0), got ${pts[0].beat}',
          );
          expect(pts[1].beat, closeTo(12.0, 1e-4));
          expect(pts[2].beat, closeTo(16.0, 1e-4));

          // 4b. Clip header inline envelope drag commits 0 times during drag and exactly 1 time on onPanEnd
          const strip = ArrangementTrackStrip(
            trackId: 'lead',
            name: 'lead',
            color: Colors.cyan,
            volumeDb: 0.0,
            pan: 0.0,
            isMuted: false,
            isSoloed: false,
            isArmed: false,
            sendADb: -48.0,
            sendBDb: -48.0,
            peakLevelL: 0.0,
            peakLevelR: 0.0,
            activePeerTouchHalo: null,
          );
          await tester.pumpWidget(
            MaterialApp(
              home: Scaffold(
                body: SizedBox(
                  width: 480.0,
                  height: 100.0,
                  child: Stack(
                    children: <Widget>[
                      InteractiveArrangementClipCard(
                        controller: controller,
                        strip: strip,
                        clip: offsetClip,
                        timelineTotalWidth: 480.0,
                        totalTimelineBeats: 16.0,
                        trackRowHeight: 100.0,
                      ),
                    ],
                  ),
                ),
              ),
            ),
          );
          await tester.pump();

          final nodeHandle = find.byKey(
            const Key('clip_auto_node_lead_bar3_1'),
          );
          expect(nodeHandle, findsOneWidget);
          h.clearLogs();
          final drag = await tester.startGesture(tester.getCenter(nodeHandle));
          await drag.moveBy(const Offset(18.0, -12.0));
          await tester.pump();
          await drag.moveBy(const Offset(14.0, -10.0));
          await tester.pump();
          expect(
            h.events.where(
              (Map<String, Object?> e) =>
                  e['event_kind'] == 'upsert_automation_point',
            ),
            isEmpty,
            reason:
                'Clip header envelope drag must emit 0 upsert_automation_point commits during drag',
          );
          expect(
            h.audioDriver.liveParams,
            isNotEmpty,
            reason:
                'Clip header envelope drag should preview live audio parameter',
          );
          await drag.up();
          await tester.pump(const Duration(milliseconds: 60));
          expect(
            h.events
                .where(
                  (Map<String, Object?> e) =>
                      e['event_kind'] == 'upsert_automation_point',
                )
                .length,
            equals(1),
            reason:
                'Clip header envelope drag must emit exactly 1 upsert_automation_point commit on release',
          );
        },
      );

      test(
        '5. .slice([0, 0.215, 0.535, 0.78]) reloads with sliceCount == 4 (not 16) and async webBridge does not double-dispatch load_script after apply_surgical_edit',
        () {
          const customSliceScript =
              'bpm: 128\n'
              'amen_chop = Sample("breaks/amen.wav").slice([0, 0.215, 0.535, 0.78])\n'
              '#intro 1bar {\n'
              '    amen_chop [0 1 2 3]\n'
              '}\n';
          final chops = SampleChopLens.extractFromScript(customSliceScript);
          expect(chops.length, equals(1));
          expect(
            chops.first.sliceCount,
            equals(4),
            reason:
                '.slice([0, 0.215, 0.535, 0.78]) must reload with sliceCount == 4, not fallback 16',
          );

          const withNamedArgs =
              'bpm: 128\n'
              'amen_chop = Sample("breaks/amen.wav").slice([0, 0.25, 0.5, 0.75], pitch: 2)\n'
              '#intro 1bar {\n'
              '    amen_chop [0 1 2 3]\n'
              '}\n';
          final chopsNamed = SampleChopLens.extractFromScript(withNamedArgs);
          expect(chopsNamed.first.sliceCount, equals(4));
          expect(chopsNamed.first.pitchSemitones, closeTo(2.0, 1e-6));

          // Async webBridge must emit apply_surgical_edit ONLY (zero redundant load_script!)
          final h = _RemediationHarness(compileWithFfi: false);
          addTearDown(h.controller.dispose);
          final controller = h.controller;
          controller.updateSourceCode(
            'bpm: 128\namen_chop = Sample("breaks/amen.wav").slice(4)\n#intro 1bar {\n    amen_chop [0 1 2 3]\n}\n',
          );
          h.clearLogs();
          controller.setCustomSliceMarkersForTrack('amen_chop', const <double>[
            0.0,
            0.215,
            0.535,
            0.78,
          ]);

          final sliceCmds =
              h.commands
                  .where(
                    (Map<String, Object?> c) =>
                        c['cmd'] == 'bake_punch_in_fx' &&
                        c['fx_method'] == 'set_sample_slice_markers',
                  )
                  .toList();
          final redundantLoads =
              h.commands
                  .where((Map<String, Object?> c) => c['cmd'] == 'load_script')
                  .toList();
          expect(sliceCmds.length, equals(1));
          expect(
            sliceCmds.single['args_code'],
            equals('[0, 0.215, 0.535, 0.78]'),
          );
          expect(
            redundantLoads,
            isEmpty,
            reason:
                'Async webBridge must NOT fire redundant updateSourceCode/load_script right behind set_sample_slice_markers',
          );
        },
      );

      testWidgets(
        '6. mod_route_picker tap & double-tap with depth != 0.5 emit zero stale-ID SetModulationDepth and preserve depth on rebuild',
        (WidgetTester tester) async {
          final dispatched = <StudioIntent>[];
          Widget buildBar(List<ModulatorEntry> mods) => MaterialApp(
            home: Scaffold(
              body: DeviceModulatorSlotBar(
                trackId: const TrackId(1),
                deviceId: const DeviceId(201),
                targetParamId: const ParamId(1),
                availableParamIds: const <ParamId>[
                  ParamId(1),
                  ParamId(2),
                  ParamId(3),
                ],
                paramNamesById: const <int, String>{
                  1: 'cutoff',
                  2: 'res',
                  3: 'drive',
                },
                modulators: mods,
                onDispatchIntent: dispatched.add,
              ),
            ),
          );

          await tester.pumpWidget(
            buildBar(const <ModulatorEntry>[
              ModulatorEntry(
                id: 11,
                modulatorType: 'Lfo',
                targetDeviceId: DeviceId(201),
                targetParamId: ParamId(1),
                depth: 0.82,
              ),
            ]),
          );

          // Single tap on mod_route_picker_11 cycles ParamId(1) -> ParamId(2) with ZERO stale-ID SetModulationDepth
          dispatched.clear();
          await tester.tap(find.byKey(const Key('mod_route_picker_11')));
          await tester.pump(const Duration(milliseconds: 350));

          expect(
            dispatched.whereType<StudioIntentSetModulationDepth>(),
            isEmpty,
            reason:
                'Route picker tap must never dispatch SetModulationDepth targeting deleted modulator id 11',
          );
          expect(dispatched.length, equals(2));
          expect(dispatched[0], isA<StudioIntentRemoveModulator>());
          expect(
            (dispatched[0] as StudioIntentRemoveModulator).modulatorId,
            equals(11),
          );
          expect(dispatched[1], isA<StudioIntentAddModulator>());
          expect(
            (dispatched[1] as StudioIntentAddModulator).targetParamId,
            equals(const ParamId(2)),
          );

          // Rebuild with newly allocated modulator id 12 (default depth 0.5) -> depth 0.82 reapplied to id 12
          dispatched.clear();
          await tester.pumpWidget(
            buildBar(const <ModulatorEntry>[
              ModulatorEntry(
                id: 12,
                modulatorType: 'Lfo',
                targetDeviceId: DeviceId(201),
                targetParamId: ParamId(2),
                depth: 0.5,
              ),
            ]),
          );
          final afterTap =
              dispatched.whereType<StudioIntentSetModulationDepth>().toList();
          expect(afterTap.length, equals(1));
          expect(afterTap.single.modulatorId, equals(12));
          expect(afterTap.single.depth, closeTo(0.82, 1e-4));

          // Update depth to -0.65 on id 12, then double-tap mod_route_picker_12 to reset back to ParamId(1)
          dispatched.clear();
          await tester.pumpWidget(
            buildBar(const <ModulatorEntry>[
              ModulatorEntry(
                id: 12,
                modulatorType: 'Lfo',
                targetDeviceId: DeviceId(201),
                targetParamId: ParamId(2),
                depth: -0.65,
              ),
            ]),
          );
          dispatched.clear();
          await tester.tap(find.byKey(const Key('mod_route_picker_12')));
          await tester.pump(const Duration(milliseconds: 80));
          await tester.tap(find.byKey(const Key('mod_route_picker_12')));
          await tester.pump(const Duration(milliseconds: 350));

          expect(
            dispatched.whereType<StudioIntentSetModulationDepth>(),
            isEmpty,
            reason:
                'Route picker double-tap must never dispatch SetModulationDepth targeting deleted modulator id 12',
          );
          final addedTargets =
              dispatched
                  .whereType<StudioIntentAddModulator>()
                  .map((StudioIntentAddModulator i) => i.targetParamId)
                  .toList();
          expect(addedTargets.last, equals(const ParamId(1)));

          // Rebuild with newly allocated modulator id 13 on ParamId(1) -> depth -0.65 reapplied to id 13
          dispatched.clear();
          await tester.pumpWidget(
            buildBar(const <ModulatorEntry>[
              ModulatorEntry(
                id: 13,
                modulatorType: 'Lfo',
                targetDeviceId: DeviceId(201),
                targetParamId: ParamId(1),
                depth: 0.5,
              ),
            ]),
          );
          final afterDoubleTap =
              dispatched.whereType<StudioIntentSetModulationDepth>().toList();
          expect(afterDoubleTap.length, equals(1));
          expect(afterDoubleTap.single.modulatorId, equals(13));
          expect(afterDoubleTap.single.depth, closeTo(-0.65, 1e-4));
        },
      );
    },
  );
}
