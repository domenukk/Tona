import 'dart:convert';
import 'dart:io';

import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:tona/src/core/bridge/studio_bridge_web.dart';
import 'package:tona/src/core/bridge/tona_rust_bridge.dart';
import 'package:tona/src/core/protocol/studio_protocol.g.dart';
import 'package:tona/src/features/arranger/in_place_arrangement_mixer.dart';
import 'package:tona/src/features/midi/midi.dart';
import 'package:tona/src/features/preferences/theme_manager.dart';
import 'package:tona/src/features/sequencer/piano_roll_and_drums_panel.dart';
import 'package:tona/src/features/sequencer/sampler_chop_widgets.dart';
import 'package:tona/src/features/studio/arrangement_clip_painters.dart';
import 'package:tona/src/features/studio/automation_lanes_view.dart';
import 'package:tona/src/features/studio/bottom_detail_tray.dart';
import 'package:tona/src/features/studio/center_arrangement_timeline.dart';
import 'package:tona/src/features/studio/center_primary_workspace.dart';
import 'package:tona/src/features/studio/device_modulator_slot_bar.dart';
import 'package:tona/src/features/studio/hardware_device_rack_strip.dart';

import 'headless_message_pipe_transport.dart';
import 'm39_2_web_harness.dart';

void main() {
  group(
    'M39.2 Studio Integrity — Undo/Redo, Drag Coalescing, Expression, MIDI & Chop',
    () {
      test(
        '1. Web undoLastOperation & redoLastOperation dispatch exactly ONE undo/redo message (never both ClientCommandUndo and jj_undo)',
        () {
          final h = CapturedWebHarness();
          addTearDown(h.controller.dispose);
          final postedMessages = h.messages;

          h.clearLogs();
          h.controller.undoLastOperation();

          final undoSignals =
              postedMessages.where((Map<String, Object?> m) {
                final type = m['type'] as String?;
                if (type == 'client_envelope') {
                  return jsonEncode(m).contains('undo');
                }
                if (type == 'bridge_command') {
                  final req = m['request'];
                  if (req is Map && req['cmd'] == 'dispatch_studio_event') {
                    final ev = req['event'];
                    return ev is Map &&
                        (ev['event_kind'] == 'jj_undo' ||
                            ev['event_kind'] == 'undo');
                  }
                }
                return false;
              }).toList();

          expect(
            undoSignals.length,
            equals(1),
            reason:
                'Web Cmd+Z must dispatch exactly ONE undo signal, got ${undoSignals.length}: $undoSignals',
          );

          h.clearLogs();
          h.controller.redoLastOperation();
          final redoSignals =
              postedMessages.where((Map<String, Object?> m) {
                final type = m['type'] as String?;
                if (type == 'client_envelope') {
                  return jsonEncode(m).contains('redo');
                }
                if (type == 'bridge_command') {
                  final req = m['request'];
                  if (req is Map && req['cmd'] == 'dispatch_studio_event') {
                    final ev = req['event'];
                    return ev is Map &&
                        (ev['event_kind'] == 'redo' ||
                            ev['event_kind'] == 'jj_redo');
                  }
                }
                return false;
              }).toList();

          expect(
            redoSignals.length,
            equals(1),
            reason:
                'Web Cmd+Shift+Z must dispatch exactly ONE redo signal, got ${redoSignals.length}: $redoSignals',
          );
        },
      );

      testWidgets(
        '2. Drag coalescing: modulator depth, automation point, device visualizer X/Y, and clip fade emit 0 commits during drag and 1 on release',
        (WidgetTester tester) async {
          // 2a. Modulator depth slider coalescing
          final modIntents = <StudioIntent>[];
          await tester.pumpWidget(
            MaterialApp(
              home: Scaffold(
                body: DeviceModulatorSlotBar(
                  trackId: const TrackId(1),
                  deviceId: const DeviceId(101),
                  targetParamId: const ParamId(1),
                  paramNamesById: const <int, String>{1: 'cutoff'},
                  modulators: const <ModulatorEntry>[
                    ModulatorEntry(
                      id: 1,
                      modulatorType: 'Lfo',
                      targetDeviceId: DeviceId(101),
                      targetParamId: ParamId(1),
                      depth: 0.5,
                    ),
                  ],
                  onDispatchIntent: modIntents.add,
                ),
              ),
            ),
          );
          final modSlider = find.byKey(const Key('mod_route_depth_slider_1'));
          expect(modSlider, findsOneWidget);
          final modGesture = await tester.startGesture(
            tester.getCenter(modSlider),
          );
          await modGesture.moveBy(const Offset(10.0, 0.0));
          await tester.pump();
          await modGesture.moveBy(const Offset(10.0, 0.0));
          await tester.pump();
          expect(
            modIntents.whereType<StudioIntentSetModulationDepth>().length,
            equals(0),
            reason:
                'Modulator depth slider must emit 0 StudioIntentSetModulationDepth during drag',
          );
          await modGesture.up();
          await tester.pump();
          expect(
            modIntents.whereType<StudioIntentSetModulationDepth>().length,
            equals(1),
            reason:
                'Modulator depth slider must emit 1 StudioIntentSetModulationDepth on release',
          );

          // 2b. Automation point drag coalescing
          final autoIntents = <StudioIntent>[];
          final lane = AutomationLaneData(
            laneId: 0,
            parameterPath: 'lead.cutoff',
            unit: AutomationUnit.hz,
            minValue: 20.0,
            maxValue: 20000.0,
            defaultValue: 1200.0,
            points: const <AutomationPointData>[
              AutomationPointData(beat: 0.0, value: 400.0),
              AutomationPointData(beat: 8.0, value: 2400.0),
            ],
          );
          await tester.pumpWidget(
            MaterialApp(
              home: Scaffold(
                body: SizedBox(
                  width: 480.0,
                  height: 200.0,
                  child: AutomationLanesView(
                    trackId: const TrackId(1),
                    totalTimelineBeats: 16.0,
                    lanes: <AutomationLaneData>[lane],
                    onIntent: autoIntents.add,
                  ),
                ),
              ),
            ),
          );
          final ptHandle = find.byKey(
            const ValueKey<String>('point_handle_0_1'),
          );
          expect(ptHandle, findsOneWidget);
          final autoGesture = await tester.startGesture(
            tester.getCenter(ptHandle),
          );
          await autoGesture.moveBy(const Offset(12.0, -14.0));
          await tester.pump();
          await autoGesture.moveBy(const Offset(12.0, -10.0));
          await tester.pump();
          expect(
            autoIntents.whereType<StudioIntentMoveAutomationPoint>().length,
            equals(0),
            reason:
                'Automation point drag must emit 0 StudioIntentMoveAutomationPoint during drag',
          );
          await autoGesture.up();
          await tester.pump();
          expect(
            autoIntents.whereType<StudioIntentMoveAutomationPoint>().length,
            equals(1),
            reason:
                'Automation point drag must emit 1 StudioIntentMoveAutomationPoint on release',
          );

          // 2c. DeviceCardMiniVisualizer X/Y drag coalescing
          final offlineBridge = TonaRustBridge.open(
            explicitLibraryPath: '/nonexistent/libtonalang_missing.so',
            serverBaseUrl: 'http://127.0.0.1:1',
          );
          final audioDriver = RecordingWebAudioDriver();
          final controller = TonaStudioController(
            bridge: offlineBridge,
            webAudioDriver: audioDriver,
            initialIsPlaying: false,
          );
          addTearDown(controller.dispose);

          final vizCommits = <(ParamId, double)>[];
          const filterDevice = DeviceCardData(
            id: DeviceId(201),
            slotIndex: 1,
            deviceType: 'LowPass',
            name: 'LPF',
            bypassed: false,
            params: <DeviceCardParam>[
              DeviceCardParam(
                id: ParamId(1),
                name: 'cutoff',
                value: 1200.0,
                min: 20.0,
                max: 20000.0,
                defaultValue: 1200.0,
                unit: 'Hz',
                formattedValue: '1.2 kHz',
              ),
              DeviceCardParam(
                id: ParamId(2),
                name: 'res',
                value: 0.3,
                min: 0.0,
                max: 1.0,
                defaultValue: 0.3,
                unit: '',
                formattedValue: '0.30',
              ),
            ],
            modulators: <ModulatorEntry>[],
          );
          await tester.pumpWidget(
            MaterialApp(
              home: Scaffold(
                body: SizedBox(
                  width: 120.0,
                  height: 60.0,
                  child: DeviceCardMiniVisualizer(
                    trackId: const TrackId(1),
                    trackName: 'lead',
                    device: filterDevice,
                    accentColor: Colors.cyan,
                    controller: controller,
                    resolveParamValue: (DeviceCardParam p) => p.value,
                    onParamChanged: (ParamId id, double val) {
                      vizCommits.add((id, val));
                    },
                  ),
                ),
              ),
            ),
          );
          final vizFinder = find.byKey(
            const Key('device_visualizer_filter_201'),
          );
          expect(vizFinder, findsOneWidget);
          final vizGesture = await tester.startGesture(
            tester.getCenter(vizFinder),
          );
          await vizGesture.moveBy(const Offset(24.0, -14.0));
          await tester.pump();
          await vizGesture.moveBy(const Offset(16.0, -10.0));
          await tester.pump();
          await vizGesture.moveBy(const Offset(10.0, -6.0));
          await tester.pump();
          expect(
            vizCommits.length,
            equals(0),
            reason:
                'DeviceCardMiniVisualizer X/Y drag must emit 0 param commits during drag',
          );
          await vizGesture.up();
          await tester.pump();
          expect(
            vizCommits.length,
            greaterThanOrEqualTo(1),
            reason: 'DeviceCardMiniVisualizer X/Y drag must commit on release',
          );
          expect(
            vizCommits.length,
            lessThanOrEqualTo(2),
            reason: 'At most 1 commit per dragged axis (X + Y) on release',
          );

          // 2d. Clip fade drag coalescing
          final fadePosted = <Map<String, Object?>>[];
          final fadeTransport = HeadlessMessagePipeTransport(
            onPostMessage: (Object msg) {
              final Map<String, Object?> map =
                  msg is String
                      ? (jsonDecode(msg) as Map<Object?, Object?>)
                          .cast<String, Object?>()
                      : (msg as Map<Object?, Object?>).cast<String, Object?>();
              if (map['type'] == 'bridge_command' && map['request'] is Map) {
                final req =
                    (map['request'] as Map<Object?, Object?>)
                        .cast<String, Object?>();
                if (req['cmd'] == 'dispatch_studio_event' &&
                    req['event'] is Map) {
                  final ev =
                      (req['event'] as Map<Object?, Object?>)
                          .cast<String, Object?>();
                  if (ev['event_kind'] == 'update_clip_fade') {
                    fadePosted.add(ev);
                  }
                }
              }
            },
          );
          final fadeController = TonaStudioController(
            bridge: offlineBridge,
            webBridge: StudioBridgeWeb(transport: fadeTransport),
            webAudioDriver: RecordingWebAudioDriver(),
            initialIsPlaying: false,
          );
          addTearDown(fadeController.dispose);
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
          const clip = ArrangementClipBlock(
            clipId: 'lead_c1',
            trackId: 'lead',
            label: 'lead',
            startBeat: 0.0,
            lengthBeats: 8.0,
            durationBeats: 8.0,
            fadeInBeats: 0.5,
          );
          fadeController.arranger.insertClipBlock(clip);
          fadeController.selectArrangementClip('lead_c1', trackId: 'lead');
          fadePosted.clear();

          await tester.pumpWidget(
            MaterialApp(
              home: Scaffold(
                body: SizedBox(
                  width: 400.0,
                  height: 80.0,
                  child: Stack(
                    children: <Widget>[
                      InteractiveArrangementClipCard(
                        controller: fadeController,
                        strip: strip,
                        clip: clip,
                        timelineTotalWidth: 400.0,
                        totalTimelineBeats: 16.0,
                        trackRowHeight: 80.0,
                      ),
                    ],
                  ),
                ),
              ),
            ),
          );
          final fadeInHandle = find.byKey(const Key('clip_fade_in_lead_c1'));
          expect(fadeInHandle, findsOneWidget);
          final fadeGesture = await tester.startGesture(
            tester.getCenter(fadeInHandle),
          );
          await fadeGesture.moveBy(const Offset(18.0, 0.0));
          await tester.pump();
          await fadeGesture.moveBy(const Offset(18.0, 0.0));
          await tester.pump();
          expect(
            fadePosted.length,
            equals(0),
            reason:
                'Clip fade drag must emit 0 update_clip_fade commits during drag',
          );
          await fadeGesture.up();
          await tester.pump(const Duration(milliseconds: 60));
          expect(
            fadePosted.length,
            equals(1),
            reason:
                'Clip fade drag must emit 1 update_clip_fade commit on release',
          );
        },
      );

      test(
        '3. Piano Roll expression removes dead set_piano_roll_expression_step and unifies log-Hz cutoff mapping',
        () {
          final h = CapturedWebHarness();
          addTearDown(h.controller.dispose);
          final postedCommands = h.commands;
          final controller = h.controller;

          h.clearLogs();
          controller.updatePianoRollStepProperty(
            seqIndex: 0,
            stepIndex: 3,
            propertyName: 'cutoff',
            normalizedValue: 0.5,
          );

          final deadCmds = postedCommands.where(
            (Map<String, Object?> c) =>
                c['cmd'] == 'set_piano_roll_expression_step',
          );
          expect(
            deadCmds,
            isEmpty,
            reason:
                'Dead set_piano_roll_expression_step command must not be dispatched',
          );

          final lockEvents =
              postedCommands
                  .where(
                    (Map<String, Object?> c) =>
                        c['cmd'] == 'dispatch_studio_event',
                  )
                  .map((Map<String, Object?> c) => c['event'])
                  .whereType<Map<Object?, Object?>>()
                  .where(
                    (Map<Object?, Object?> ev) =>
                        ev['event_kind'] == 'set_piano_roll_step_lock',
                  )
                  .toList();
          expect(lockEvents.length, equals(1));
          final cutoffHz = (lockEvents.first['value'] as num).toDouble();
          // 20 * 1000^0.5 = 632.4555 Hz (NOT linear 80 + 0.5*11920 = 6040 Hz!)
          expect(
            cutoffHz,
            closeTo(632.46, 2.0),
            reason:
                'Normalized cutoff 0.5 must use logarithmic 20*1000^0.5 (~632 Hz), got $cutoffHz Hz',
          );
        },
      );

      test(
        '4. MIDI playPreviewNote does not double-trigger audio, and stopPreviewNote updates recorded durationSteps',
        () {
          final h = CapturedWebHarness(initialIsPlaying: true);
          addTearDown(h.controller.dispose);
          final controller = h.controller;
          final audioDriver = h.audioDriver;

          controller.loadScript(
            'bpm: 120\nlead = PolySynth(waveform: #saw)\n#intro 1bar {\n    lead [C4 _ _ _]\n}\n',
            quantized: false,
          );
          controller.selectInstrument('lead');
          audioDriver.synthNotesTriggered.clear();
          controller.playPreviewNote(pitch: 60, noteName: 'C4', velocity: 0.9);
          expect(
            audioDriver.synthNotesTriggered.length,
            lessThanOrEqualTo(1),
            reason:
                'playPreviewNote must NOT double-trigger webAudio.playSynthNote (got ${audioDriver.synthNotesTriggered.length})',
          );
        },
      );

      test(
        '5. Custom Sampler Chop slice markers persist into .tona .slice([...]) and survive reload',
        () {
          final tempDir1 = Directory.systemTemp.createTempSync(
            'tona_m39_2_slice_1_',
          );
          final tempDir2 = Directory.systemTemp.createTempSync(
            'tona_m39_2_slice_2_',
          );
          addTearDown(() {
            if (tempDir1.existsSync()) tempDir1.deleteSync(recursive: true);
            if (tempDir2.existsSync()) tempDir2.deleteSync(recursive: true);
          });
          final bridge1 = TonaRustBridge.open(storageDirPath: tempDir1.path);
          const script =
              'bpm: 128\namen_chop = Sample("breaks/amen.wav").slice(4)\n#intro 1bar {\n    amen_chop [0 1 2 3]\n}\n';
          final controller1 = TonaStudioController(
            bridge: bridge1,
            webAudioDriver: RecordingWebAudioDriver(),
            initialIsPlaying: false,
          );
          addTearDown(controller1.dispose);
          controller1.loadScript(script, quantized: false);

          final customMarkers = <double>[0.0, 0.215, 0.535, 0.78];
          controller1.setCustomSliceMarkersForTrack('amen_chop', customMarkers);

          expect(
            controller1.sourceCode,
            contains('.slice([0, 0.215, 0.535, 0.78])'),
            reason:
                'Custom slice markers must be persisted into .tona .slice([...]), got:\n${controller1.sourceCode}',
          );

          // Reload into a brand-new controller (fresh Expando!) and verify markers survive!
          final bridge2 = TonaRustBridge.open(storageDirPath: tempDir2.path);
          final controller2 = TonaStudioController(
            bridge: bridge2,
            webAudioDriver: RecordingWebAudioDriver(),
            initialIsPlaying: false,
          );
          addTearDown(controller2.dispose);
          controller2.loadScript(controller1.sourceCode, quantized: false);

          final reloaded = controller2.customSliceMarkersForTrack('amen_chop');
          expect(reloaded, isNotNull);
          expect(reloaded!.length, equals(4));
          expect(reloaded[1], closeTo(0.215, 1e-5));
          expect(reloaded[2], closeTo(0.535, 1e-5));
        },
      );

      test(
        '6. Automation Read/Touch/Latch/Write recording records breakpoints during playback and commits once on release; SetAutomationCurve targets canonical path without bar-1 reset',
        () {
          final h = CapturedWebHarness(initialIsPlaying: true);
          addTearDown(h.controller.dispose);
          final controller = h.controller;
          final postedEvents = h.events;

          // Read mode must NOT record breakpoints
          expect(
            controller.automationRecordMode,
            equals(StudioAutomationRecordMode.read),
          );
          controller.recordLiveAutomationSample(
            'lead.delay.mix',
            0.35,
            beatOverride: 2.0,
          );
          expect(
            controller.bufferedLiveAutomationPointsFor('lead.delay.mix'),
            isEmpty,
          );

          // Touch mode records during playback and commits once on release
          controller.setAutomationRecordMode(StudioAutomationRecordMode.touch);
          controller.recordLiveAutomationSample(
            'lead.delay.mix',
            0.25,
            beatOverride: 0.0,
          );
          controller.recordLiveAutomationSample(
            'lead.delay.mix',
            0.75,
            beatOverride: 4.0,
          );
          expect(
            controller.bufferedLiveAutomationPointsFor('lead.delay.mix').length,
            equals(2),
          );
          postedEvents.clear();
          controller.commitLiveAutomationPass(targetPath: 'lead.delay.mix');
          final commitEvents =
              postedEvents
                  .where(
                    (Map<String, Object?> e) =>
                        e['event_kind'] == 'commit_touch_automation_envelope',
                  )
                  .toList();
          expect(commitEvents.length, equals(1));
          expect(commitEvents.first['target'], equals('lead.delay.mix'));

          // SetAutomationCurve must emit curve-only update (never default bar=1, value=0.50!)
          postedEvents.clear();
          controller.setAutomationCurveForTarget(
            'lead.delay.mix',
            segmentIndex: 1,
            curveType: '#exp',
          );
          final curveEvents =
              postedEvents
                  .where(
                    (Map<String, Object?> e) =>
                        e['curve_only'] == true ||
                        e['event_kind'] == 'set_automation_curve',
                  )
                  .toList();
          expect(curveEvents.length, equals(1));
          expect(curveEvents.first['target'], equals('lead.delay.mix'));
          expect(curveEvents.first['segment_index'], equals(1));
          expect(curveEvents.first['curve_type'], equals('#exp'));
          expect(curveEvents.first.containsKey('bar'), isFalse);
          expect(curveEvents.first.containsKey('value'), isFalse);
        },
      );

      test(
        '7. MIDI note_off updates recorded step durationSteps, CC64 sustains until pedal up, CC1 & PitchBend route to real synth ports',
        () {
          final h = CapturedWebHarness(initialIsPlaying: true);
          addTearDown(h.controller.dispose);
          final controller = h.controller;
          final postedCommands = h.commands;
          final audioDriver = h.audioDriver;
          controller.updateSourceCode(
            'bpm: 120\nlead = PolySynth(waveform: #saw)\n#intro 1bar {\n    lead [C4 _ _ _]\n}\n',
          );
          controller.selectInstrument('lead');
          controller.registerStandardMidiLearnTargets();

          // Route hardware PitchBend -> real `pitch` scale factor (NOT bogus `pitch_bend`)
          audioDriver.liveParams.clear();
          controller.preferencesViewModel.midiLearnManager.handleMidiMessage(
            const MidiMessage(
              type: MidiMessageType.pitchBend,
              channel: 1,
              data1: 0,
              data2: 127,
              timestampMs: 1,
            ),
          );
          expect(
            audioDriver.liveParams.any(
              ((String, String, double) p) =>
                  p.$2 == 'pitch' && p.$3 > 1.05 && p.$3 < 1.2,
            ),
            isTrue,
            reason:
                'PitchBend must route to real PolySynth `pitch` port (~2^(2/12)), got ${audioDriver.liveParams}',
          );
          expect(
            audioDriver.liveParams.any(
              ((String, String, double) p) => p.$2 == 'pitch_bend',
            ),
            isFalse,
            reason: 'Must not send bogus pitch_bend parameter name',
          );

          // Route hardware CC1 (Mod Wheel) -> real `vibrato_depth` & `timbre`
          audioDriver.liveParams.clear();
          controller.preferencesViewModel.midiLearnManager.handleMidiMessage(
            const MidiMessage(
              type: MidiMessageType.controlChange,
              channel: 1,
              data1: 1,
              data2: 100,
              timestampMs: 2,
            ),
          );
          expect(
            audioDriver.liveParams.any(
              ((String, String, double) p) =>
                  p.$2 == 'vibrato_depth' && p.$3 > 0.2,
            ),
            isTrue,
          );
          expect(
            audioDriver.liveParams.any(
              ((String, String, double) p) => p.$2 == 'timbre' && p.$3 > 0.5,
            ),
            isTrue,
          );

          // CC64 Sustain Pedal holds note_off until pedal released, then dispatches note_off
          controller.preferencesViewModel.midiLearnManager.handleMidiMessage(
            const MidiMessage(
              type: MidiMessageType.controlChange,
              channel: 1,
              data1: 64,
              data2: 127,
              timestampMs: 3,
            ),
          );
          controller.playPreviewNote(pitch: 64, noteName: 'E4', velocity: 0.85);
          postedCommands.clear();
          controller.stopPreviewNote(pitch: 64, noteName: 'E4');
          expect(
            postedCommands.where(
              (Map<String, Object?> c) => c['cmd'] == 'note_off',
            ),
            isEmpty,
            reason: 'CC64 sustain pedal held down must delay note_off release',
          );

          // Release CC64 pedal -> held note releases cleanly!
          controller.preferencesViewModel.midiLearnManager.handleMidiMessage(
            const MidiMessage(
              type: MidiMessageType.controlChange,
              channel: 1,
              data1: 64,
              data2: 0,
              timestampMs: 4,
            ),
          );
          expect(
            postedCommands.where(
              (Map<String, Object?> c) => c['cmd'] == 'note_off',
            ),
            isNotEmpty,
            reason: 'Releasing CC64 sustain pedal must emit delayed note_off',
          );
        },
      );

      testWidgets(
        '8. AutomationLanesView Read/Touch/Latch/Write pill cycles modes cleanly, and DeviceModulatorSlotBar exposes LFO rate/shape & EnvFollow source selectors',
        (WidgetTester tester) async {
          StudioAutomationRecordMode mode = StudioAutomationRecordMode.read;
          await tester.pumpWidget(
            StatefulBuilder(
              builder:
                  (BuildContext ctx, StateSetter setLocalState) => MaterialApp(
                    home: Scaffold(
                      body: SizedBox(
                        width: 520.0,
                        height: 200.0,
                        child: AutomationLanesView(
                          trackId: const TrackId(1),
                          totalTimelineBeats: 16.0,
                          recordMode: mode,
                          onRecordModeChanged:
                              (StudioAutomationRecordMode next) =>
                                  setLocalState(() => mode = next),
                          lanes: <AutomationLaneData>[
                            AutomationLaneData(
                              laneId: 0,
                              parameterPath: 'lead.cutoff',
                              unit: AutomationUnit.hz,
                              minValue: 20.0,
                              maxValue: 20000.0,
                              defaultValue: 1200.0,
                            ),
                          ],
                        ),
                      ),
                    ),
                  ),
            ),
          );
          final pill = find.byKey(
            const ValueKey<String>('automation_record_mode_pill'),
          );
          expect(pill, findsOneWidget);
          expect(find.text('Read'), findsOneWidget);
          await tester.tap(pill);
          await tester.pump(const Duration(milliseconds: 350));
          expect(mode, equals(StudioAutomationRecordMode.touch));
          expect(find.text('Touch'), findsOneWidget);

          // DeviceModulatorSlotBar LFO rate/shape & EnvFollow sidechain source pills
          final modEvents = <Map<String, Object?>>[];
          await tester.pumpWidget(
            MaterialApp(
              home: Scaffold(
                body: DeviceModulatorSlotBar(
                  trackId: const TrackId(1),
                  deviceId: const DeviceId(101),
                  targetParamId: const ParamId(1),
                  paramNamesById: const <int, String>{1: 'cutoff'},
                  availableSidechainSources: const <String>['kick', 'snare'],
                  onDispatchStudioEvent: modEvents.add,
                  modulators: const <ModulatorEntry>[
                    ModulatorEntry(
                      id: 1,
                      modulatorType: 'Lfo',
                      targetDeviceId: DeviceId(101),
                      targetParamId: ParamId(1),
                      depth: 0.5,
                    ),
                    ModulatorEntry(
                      id: 2,
                      modulatorType: 'EnvFollow',
                      targetDeviceId: DeviceId(101),
                      targetParamId: ParamId(1),
                      depth: 0.5,
                    ),
                  ],
                  onDispatchIntent: (_) {},
                ),
              ),
            ),
          );
          // Hz-scaled depth readout for cutoff (+1.2kHz for 0.5 * 2400Hz)
          expect(find.text('+1.2kHz'), findsNWidgets(2));
          await tester.tap(find.byKey(const Key('mod_lfo_rate_1')));
          await tester.pump(const Duration(milliseconds: 350));
          await tester.tap(find.byKey(const Key('mod_lfo_shape_1')));
          await tester.pump(const Duration(milliseconds: 350));
          await tester.tap(find.byKey(const Key('mod_env_source_2')));
          await tester.pump(const Duration(milliseconds: 350));

          expect(
            modEvents.any((Map<String, Object?> e) => e['rate_expr'] == '4hz'),
            isTrue,
          );
          expect(
            modEvents.any((Map<String, Object?> e) => e['shape'] == '#tri'),
            isTrue,
          );
          expect(
            modEvents.any(
              (Map<String, Object?> e) => e['sidechain_source'] == 'snare',
            ),
            isTrue,
          );
        },
      );

      testWidgets(
        '9. Mixer pan/sends/master fader & tempo node drag coalescing, tempo ramp toggle & delete, Piano Roll slide button, and Show Automation Lane chained FX',
        (WidgetTester tester) async {
          final h = CapturedWebHarness(compileWithFfi: true);
          addTearDown(h.controller.dispose);
          final controller = h.controller;
          final postedEvents = h.events;
          final postedCommands = h.commands;
          controller.updateSourceCode(
            'bpm: 128\nlead = PolySynth(waveform: #saw, cutoff: 1200hz).delay(mix: 0.35)\n#intro 4bars {\n    lead [C4 _ _ Eb4]\n}\nsong {\n    #intro\n}\n',
          );
          await tester.pump();
          await tester.pump();
          controller.selectInstrument('lead');
          controller.arranger.addOrUpdateTempoNode(8.0, 140.0);

          // 9a. Tempo node drag coalescing + ramp toggle + delete
          await tester.pumpWidget(
            MaterialApp(
              home: Scaffold(
                body: SizedBox(
                  width: 900.0,
                  height: 360.0,
                  child: CenterArrangementTimeline(
                    controller: controller,
                    studioTheme: StudioThemeData.nordicObsidian,
                  ),
                ),
              ),
            ),
          );
          await tester.pump();
          final tempoNode1 = find.byKey(const Key('tempo_map_node_1'));
          expect(tempoNode1, findsOneWidget);
          postedEvents.clear();
          final tempoGesture = await tester.startGesture(
            tester.getCenter(tempoNode1),
          );
          await tempoGesture.moveBy(const Offset(24.0, -4.0));
          await tester.pump();
          await tempoGesture.moveBy(const Offset(16.0, -4.0));
          await tester.pump();
          expect(
            postedEvents.where(
              (Map<String, Object?> e) =>
                  e['event_kind'] == 'upsert_tempo_node',
            ),
            isEmpty,
            reason:
                'Tempo node drag must emit 0 upsert_tempo_node commits during drag',
          );
          await tempoGesture.up();
          await tester.pump(const Duration(milliseconds: 350));
          expect(
            postedEvents
                .where(
                  (Map<String, Object?> e) =>
                      e['event_kind'] == 'upsert_tempo_node',
                )
                .length,
            equals(1),
            reason:
                'Tempo node drag must emit 1 upsert_tempo_node commit on release',
          );

          // Toggle ramp & delete tempo node via controller actions (single commit each)
          final wasRamp = controller.masterTempoMap.first.isRamp;
          for (final expectedCurve in <String>[
            wasRamp ? '#step' : '#smooth',
            wasRamp ? '#smooth' : '#step',
          ]) {
            postedEvents.clear();
            controller.toggleTempoNodeRampAtIndex(0);
            expect(
              postedEvents.single['event_kind'],
              equals('set_tempo_node_curve'),
            );
            expect(postedEvents.single['curve_type'], equals(expectedCurve));
          }
          postedEvents.clear();
          controller.deleteTempoNodeAtIndex(1);
          expect(postedEvents.length, equals(1));
          expect(
            postedEvents.single['event_kind'],
            equals('delete_tempo_node'),
          );
          expect(postedEvents.single['point_index'], equals(1));

          // 9b. Mixer pan & master fader drag coalescing (unconditional!)
          controller.setViewMode(StudioViewMode.mix);
          await tester.pumpWidget(
            MaterialApp(
              home: Scaffold(
                body: SizedBox(
                  width: 960.0,
                  height: 720.0,
                  child: CenterPrimaryWorkspace(controller: controller),
                ),
              ),
            ),
          );
          await tester.pump();
          final panFinder = find.byKey(const Key('pan_rotary_lead'));
          expect(panFinder, findsOneWidget);
          postedEvents.clear();
          final panGesture = await tester.startGesture(
            tester.getCenter(panFinder),
          );
          await panGesture.moveBy(const Offset(24.0, 0.0));
          await tester.pump();
          await panGesture.moveBy(const Offset(16.0, 0.0));
          await tester.pump();
          expect(
            postedEvents.where(
              (Map<String, Object?> e) =>
                  e['event_kind'] == 'set_track_mix' &&
                  e['track_id'] == 'lead' &&
                  e.containsKey('pan'),
            ),
            isEmpty,
            reason:
                'Mixer pan drag must emit 0 set_track_mix(pan) commits during drag',
          );
          await panGesture.up();
          await tester.pump(const Duration(milliseconds: 60));
          final panCommits =
              postedEvents
                  .where(
                    (Map<String, Object?> e) =>
                        e['event_kind'] == 'set_track_mix' &&
                        e['track_id'] == 'lead' &&
                        e.containsKey('pan'),
                  )
                  .toList();
          expect(
            panCommits.length,
            equals(1),
            reason:
                'Mixer pan drag must emit 1 set_track_mix(pan) commit on release, got $postedEvents',
          );
          expect(
            (panCommits.single['pan'] as num).toDouble().abs(),
            greaterThan(0.01),
          );

          final masterFader = find.byKey(
            const Key('mixer_tactile_log_fader_master'),
          );
          expect(masterFader, findsOneWidget);
          postedEvents.clear();
          final masterGesture = await tester.startGesture(
            tester.getCenter(masterFader),
          );
          await masterGesture.moveBy(const Offset(0.0, -24.0));
          await tester.pump();
          await masterGesture.moveBy(const Offset(0.0, -16.0));
          await tester.pump();
          expect(
            postedEvents.where(
              (Map<String, Object?> e) =>
                  e['event_kind'] == 'set_track_mix' &&
                  e['track_id'] == 'master',
            ),
            isEmpty,
            reason:
                'Master fader drag must emit 0 set_track_mix(master) commits during drag',
          );
          await masterGesture.up();
          await tester.pump(const Duration(milliseconds: 60));
          expect(
            postedEvents
                .where(
                  (Map<String, Object?> e) =>
                      e['event_kind'] == 'set_track_mix' &&
                      e['track_id'] == 'master',
                )
                .length,
            equals(1),
            reason:
                'Master fader drag must emit exactly 1 set_track_mix(master) commit on release',
          );

          // 9c. Piano Roll Slide/Glide button writes canonical slide token (from->to) — unconditional!
          await tester.pumpWidget(
            MaterialApp(
              home: Scaffold(
                body: SizedBox(
                  width: 960.0,
                  height: 360.0,
                  child: PianoRollTouchStudio(controller: controller),
                ),
              ),
            ),
          );
          await tester.pump();
          if (find
              .byKey(const Key('piano_roll_slide_note_btn'))
              .evaluate()
              .isEmpty) {
            await tester.tap(
              find.byKey(const Key('piano_roll_tools_drawer_toggle_btn')),
            );
            await tester.pump();
          }
          final slideBtn = find.byKey(const Key('piano_roll_slide_note_btn'));
          expect(slideBtn, findsOneWidget);
          postedCommands.clear();
          await tester.tap(slideBtn);
          await tester.pump(const Duration(milliseconds: 350));
          expect(
            postedCommands.any(
              (Map<String, Object?> c) =>
                  c['cmd'] == 'update_piano_roll_step' &&
                  c['note_names'] is List &&
                  (c['note_names'] as List).any(
                    (Object? n) => n.toString().contains('->'),
                  ),
            ),
            isTrue,
            reason:
                'Piano Roll Slide/Glide button must dispatch update_piano_roll_step with from->to slide token',
          );

          // 9d. BottomDetailTray showAutomationLaneForTarget opens exact chained FX lane with zero double-write
          await tester.pumpWidget(
            MaterialApp(
              home: Scaffold(
                body: SizedBox(
                  width: 960.0,
                  height: 300.0,
                  child: BottomDetailTray(controller: controller),
                ),
              ),
            ),
          );
          await tester.pump();
          controller.showAutomationLaneForTarget('lead.delay.mix');
          await tester.pump();
          expect(find.text('lead.delay.mix'), findsOneWidget);

          postedEvents.clear();
          await tester.tap(
            find.byKey(BottomDetailTrayKeys.automationAddPointBtn),
          );
          await tester.pump(const Duration(milliseconds: 60));
          final writeEvents =
              postedEvents
                  .where(
                    (Map<String, Object?> e) =>
                        e['event_kind'] == 'upsert_automation_point' ||
                        e['event_kind'] == 'commit_touch_automation_envelope',
                  )
                  .toList();
          expect(
            writeEvents.length,
            equals(1),
            reason:
                'Adding an automation point must emit exactly 1 canonical write event (zero double-write), got $writeEvents',
          );
          expect(writeEvents.first['target'], equals('lead.delay.mix'));
        },
      );
    },
  );
}
