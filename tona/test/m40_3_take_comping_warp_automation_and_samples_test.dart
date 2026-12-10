import 'dart:io';
import 'dart:typed_data';

import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:tona/src/core/bridge/sample_waveform_decoder.dart';
import 'package:tona/src/core/bridge/tona_rust_bridge.dart';
import 'package:tona/src/core/protocol/studio_protocol.g.dart';
import 'package:tona/src/features/browser/browser_models.dart';
import 'package:tona/src/features/browser/left_collapsible_browser.dart';
import 'package:tona/src/features/midi/midi.dart';
import 'package:tona/src/features/preferences/studio_export_file_saver.dart';
import 'package:tona/src/features/preferences/theme_manager.dart';
import 'package:tona/src/features/studio/automation_lanes_view.dart';
import 'package:tona/src/features/studio/live_studio_app_shell.dart';
import 'package:tona/src/features/studio/timeline_comp_and_warp_extension.dart';

Uint8List _buildPcm16MonoWav({
  int sampleRate = 44100,
  int frames = 4410,
  int amplitude = 18000,
}) {
  final dataBytes = frames * 2;
  final out = Uint8List(44 + dataBytes);
  final bd = ByteData.sublistView(out);
  void writeTag(int offset, String tag) {
    for (int i = 0; i < 4; i++) {
      out[offset + i] = tag.codeUnitAt(i);
    }
  }

  writeTag(0, 'RIFF');
  bd.setUint32(4, 36 + dataBytes, Endian.little);
  writeTag(8, 'WAVE');
  writeTag(12, 'fmt ');
  bd.setUint32(16, 16, Endian.little);
  bd.setUint16(20, 1, Endian.little);
  bd.setUint16(22, 1, Endian.little);
  bd.setUint32(24, sampleRate, Endian.little);
  bd.setUint32(28, sampleRate * 2, Endian.little);
  bd.setUint16(32, 2, Endian.little);
  bd.setUint16(34, 16, Endian.little);
  writeTag(36, 'data');
  bd.setUint32(40, dataBytes, Endian.little);
  for (int i = 0; i < frames; i++) {
    final s = (i % 64 < 32) ? amplitude : -amplitude;
    bd.setInt16(44 + i * 2, s, Endian.little);
  }
  return out;
}

TonaStudioController _makeTestController({String? script}) {
  final dir = Directory.systemTemp.createTempSync('tona_m40_3_test_');
  addTearDown(() {
    if (dir.existsSync()) dir.deleteSync(recursive: true);
  });
  final bridge = TonaRustBridge.open(storageDirPath: dir.path);
  final c = TonaStudioController(bridge: bridge);
  if (script != null) {
    c.loadScript(script);
  }
  return c;
}

void main() {
  group('M40.3 — Take-Comping, Warp/Crossfade, Automation Modes, Browser & Ctrl+D', () {
    testWidgets(
      '1. Expandable mounted take-comping lanes derive from real project takes & commit comp into .tona (render_comp_takes)',
      (WidgetTester tester) async {
        await tester.binding.setSurfaceSize(const Size(1280, 720));
        addTearDown(() => tester.binding.setSurfaceSize(null));

        final controller = _makeTestController(
          script: '''bpm: 120
vox = Audio()
lead = PolySynth(cutoff: 1.2khz)
#intro 4bars {
  lead[C4 _ E4 _]
}
song {
  #intro
}
''',
        );
        addTearDown(controller.dispose);

        // Register 4.0s WAV takes (8.0 beats at 120 BPM) directly into real project/FFI state
        final wav1 = _buildPcm16MonoWav(frames: 44100 * 4, amplitude: 16000);
        final wav2 = _buildPcm16MonoWav(frames: 44100 * 4, amplitude: 24000);
        await controller.registerSampleAsset('audio/rec/vox_take1.wav', wav1);
        await controller.registerSampleAsset('audio/rec/vox_take2.wav', wav2);
        controller.hydrateSamplePeaksFromCas(
          'audio/rec/vox_take1.wav',
          wavBytes: wav1,
        );
        controller.hydrateSamplePeaksFromCas(
          'audio/rec/vox_take2.wav',
          wavBytes: wav2,
        );
        controller.selectInstrument('vox');

        const theme = StudioThemeData.nordicObsidian;
        tester.view.physicalSize = const Size(1280, 720);
        tester.view.devicePixelRatio = 1.0;
        addTearDown(() {
          tester.view.resetPhysicalSize();
          tester.view.resetDevicePixelRatio();
        });
        await tester.pumpWidget(
          MaterialApp(
            home: Scaffold(
              body: SizedBox(
                width: 1200,
                height: 600,
                child: CenterArrangementTimeline(
                  controller: controller,
                  studioTheme: theme,
                ),
              ),
            ),
          ),
        );
        await tester.pumpAndSettle();

        expect(
          find.byKey(const Key('timeline_take_lanes_drawer_vox')),
          findsNothing,
        );
        await tester.tap(find.byKey(const Key('timeline_tools_overflow_menu')));
        await tester.pumpAndSettle();
        await tester.tap(
          find.byKey(const Key('timeline_take_lanes_overflow_item')),
        );
        await tester.pumpAndSettle();

        expect(
          find.byKey(const Key('timeline_take_lanes_drawer_vox')),
          findsOneWidget,
        );
        expect(
          find.byKey(const Key('timeline_take_lane_vox_take1')),
          findsOneWidget,
        );
        expect(
          find.byKey(const Key('timeline_take_lane_vox_take2')),
          findsOneWidget,
        );

        // Select Take 1 [0..4] and Take 2 [4..8] directly on mounted take lane rows
        final t1Box = tester.getRect(
          find.byKey(const Key('timeline_take_lane_vox_take1')),
        );
        await tester.tapAt(Offset(t1Box.left + 12.0, t1Box.center.dy));
        await tester.pumpAndSettle();

        final t2Box = tester.getRect(
          find.byKey(const Key('timeline_take_lane_vox_take2')),
        );
        final ppb = controller.arranger.pxPerBeat;
        await tester.tapAt(Offset(t2Box.left + (4.5 * ppb), t2Box.center.dy));
        await tester.pumpAndSettle();

        // Zero unhandled `select_comp_take_segment` events emitted
        expect(
          controller.studioEventLog.any(
            (e) => e['event_kind'] == 'select_comp_take_segment',
          ),
          isFalse,
        );

        final slices = controller.activeCompSegmentsForTrack('vox');
        expect(slices.length, equals(2));
        expect(slices[0].takeId, equals('take1'));
        expect(slices[1].takeId, equals('take2'));

        // Click 1-click Commit Comp -> dispatches canonical render_comp_takes & writes into .tona!
        final beforeEvents = controller.studioEventLog.length;
        await tester.tap(find.byKey(const Key('timeline_commit_comp_btn_vox')));
        await tester.pumpAndSettle();

        final renderEvents =
            controller.studioEventLog
                .skip(beforeEvents)
                .where(
                  (Map<String, dynamic> e) =>
                      e['event_kind'] == 'render_comp_takes',
                )
                .toList();
        expect(renderEvents.length, equals(1));
        expect(renderEvents.first['track_id'], equals('vox'));
        expect(
          renderEvents.first['comp_path'],
          equals('audio/rec/vox_comp1.wav'),
        );
        expect(renderEvents.first['crossfade_ms'], closeTo(4.0, 1e-6));
        final segPayloads = renderEvents.first['segments'] as List<dynamic>;
        expect(segPayloads.length, equals(2));

        expect(controller.sourceCode, contains('"audio/rec/vox_comp1.wav"'));
        expect(
          controller.lens.diagnostics.where((d) => d.severity == 'error'),
          isEmpty,
        );
      },
    );

    testWidgets(
      '2. Draggable per-clip warp markers & clip-boundary crossfade handles hydrate from & persist into .tona with 0 errors',
      (WidgetTester tester) async {
        await tester.binding.setSurfaceSize(const Size(1280, 720));
        addTearDown(() => tester.binding.setSurfaceSize(null));

        final controller = _makeTestController();
        addTearDown(controller.dispose);
        final sampleWav = _buildPcm16MonoWav(
          frames: 44100 * 2,
          amplitude: 20000,
        );
        await controller.registerSampleAsset('audio/rec/vox_a.wav', sampleWav);
        await controller.registerSampleAsset('audio/rec/vox_b.wav', sampleWav);
        controller.loadScript('''bpm: 120
vox = Audio()
song {
  vox 1 "audio/rec/vox_a.wav" dur: 1bar warp: #beats name: "vox_a" warp_markers: "0->0, 1.5->2, 4->4"
  vox 2 "audio/rec/vox_b.wav" dur: 1bar warp: #beats name: "vox_b"
}
''');

        final voxClips = controller.clipsForTrack('vox');
        expect(voxClips.length, equals(2));
        final firstClip = voxClips[0];
        final secondClip = voxClips[1];

        // Hydrates custom 1.5->2.0 warp marker straight from Rust AST SSOT (no setClipWarpMarkers!)
        final hydratedMarkers = controller.warpMarkersForClip(
          firstClip.clipId,
          clip: firstClip,
        );
        expect(hydratedMarkers.length, equals(3));
        expect(hydratedMarkers[1].timelineBeat, closeTo(2.0, 1e-4));
        expect(hydratedMarkers[1].sampleFrame, closeTo(36000, 2));

        controller.selectArrangementClip(firstClip.clipId, trackId: 'vox');

        tester.view.physicalSize = const Size(1280, 720);
        tester.view.devicePixelRatio = 1.0;
        addTearDown(() {
          tester.view.resetPhysicalSize();
          tester.view.resetDevicePixelRatio();
        });
        await tester.pumpWidget(
          MaterialApp(
            home: Scaffold(
              body: SizedBox(
                width: 1200,
                height: 600,
                child: CenterArrangementTimeline(
                  controller: controller,
                  studioTheme: StudioThemeData.nordicObsidian,
                  initialPxPerBeat: 48.0,
                ),
              ),
            ),
          ),
        );
        await tester.pumpAndSettle();

        // Toggle Warp tool via timeline overflow menu
        await tester.tap(find.byKey(const Key('timeline_tools_overflow_menu')));
        await tester.pumpAndSettle();
        await tester.tap(find.byKey(const Key('timeline_warp_overflow_item')));
        await tester.pumpAndSettle();
        expect(controller.activeEditTool, equals('warp'));

        final markerFinder = find.byKey(
          Key('clip_warp_marker_${firstClip.clipId}_wm_2'),
        );
        expect(markerFinder, findsOneWidget);

        final eventStartIdx = controller.studioEventLog.length;
        await tester.drag(markerFinder, const Offset(36.0, 0.0));
        await tester.pumpAndSettle();

        final moveEvents =
            controller.studioEventLog
                .skip(eventStartIdx)
                .where(
                  (Map<String, dynamic> e) =>
                      e['event_kind'] == 'move_warp_marker',
                )
                .toList();
        expect(moveEvents, isNotEmpty);
        expect(moveEvents.last['marker_id'], equals('wm_2'));
        final draggedBeat = (moveEvents.last['beat'] as num).toDouble();
        expect(draggedBeat, greaterThan(2.0));
        expect(controller.sourceCode, contains('warp_markers: "0->0, 1.5->'));
        expect(
          controller.lens.diagnostics.where((d) => d.severity == 'error'),
          isEmpty,
        );

        // Adjacent crossfade junction handle between clip 1 [0..4] and clip 2 [4..8]
        final liveClips = controller.clipsForTrack('vox');
        expect(liveClips.length, equals(2));
        final outId = liveClips[0].clipId;
        final inId = liveClips[1].clipId;
        final xfadeFinder = find.byKey(
          Key('clip_crossfade_handle_${outId}_$inId'),
        );
        expect(xfadeFinder, findsOneWidget);
        final xfadeLogIdx = controller.studioEventLog.length;
        await tester.drag(xfadeFinder, const Offset(48.0, 0.0));
        await tester.pumpAndSettle();

        final updatedClips = controller.clipsForTrack('vox');
        final outClip = updatedClips[0];
        final inClip = updatedClips[1];
        expect(secondClip.startBeat, closeTo(4.0, 1e-3));
        expect(outClip.fadeOutBeats, greaterThan(0.25));
        expect(inClip.fadeInBeats, closeTo(outClip.fadeOutBeats, 1e-4));
        final xfadeEvents =
            controller.studioEventLog
                .skip(xfadeLogIdx)
                .where(
                  (Map<String, dynamic> e) =>
                      e['event_kind'] == 'set_clip_crossfade',
                )
                .toList();
        expect(xfadeEvents.length, equals(1));
        expect(controller.sourceCode, contains('fade_out:'));
        expect(controller.sourceCode, contains('fade_in:'));
        expect(controller.sourceCode, contains('crossfade: #equal_power'));
        expect(controller.sourceCode, contains('warp_markers: "0->0, 1.5->'));
        expect(
          controller.lens.diagnostics.where((d) => d.severity == 'error'),
          isEmpty,
        );
      },
    );

    test(
      '3. Distinct Read / Touch / Latch / Write automation merges underlying curves into .tona without wiping outside spans',
      () {
        final c = _makeTestController(
          script: '''bpm: 120
lead = PolySynth(cutoff: 1.2khz, res: 0.35)
pad = PolySynth(cutoff: 800hz).reverb(mix: 0.25)
#main 4bars {
  lead[C4 _ E4 _]
  pad[C3 _ G3 _]
}
song {
  #main
}
''',
        );
        addTearDown(c.dispose);

        // Seed underlying curve [0..12]
        c.seedUnderlyingAutomationLane(
          'lead.cutoff',
          const <({double beat, double value, String curve})>[
            (beat: 0.0, value: 400.0, curve: '#smooth'),
            (beat: 4.0, value: 400.0, curve: '#smooth'),
            (beat: 8.0, value: 400.0, curve: '#smooth'),
            (beat: 12.0, value: 400.0, curve: '#smooth'),
          ],
        );

        // READ: never records or emits
        expect(c.automationRecordMode, equals(StudioAutomationRecordMode.read));
        c.recordLiveAutomationSample('lead.cutoff', 2400.0, beatOverride: 2.0);
        expect(c.bufferedLiveAutomationPointsFor('lead.cutoff'), isEmpty);

        // TOUCH: records during gesture, returns to underlying 400.0 on release,
        // and preserves pre-existing keyframes at beats 0, 8, and 12!
        c.setAutomationRecordMode(StudioAutomationRecordMode.touch);
        c.recordLiveAutomationSample('lead.cutoff', 1800.0, beatOverride: 2.0);
        c.recordLiveAutomationSample('lead.cutoff', 3200.0, beatOverride: 4.0);
        final beforeTouch = c.studioEventLog.length;
        c.releaseLiveAutomationTouch(
          'lead.cutoff',
          releaseBeat: 4.0,
          returnRampBeats: 0.5,
        );
        final touchCommits =
            c.studioEventLog
                .skip(beforeTouch)
                .where(
                  (e) => e['event_kind'] == 'commit_touch_automation_envelope',
                )
                .toList();
        expect(touchCommits.length, equals(1));
        expect(touchCommits.first.containsKey('record_mode'), isFalse);
        expect(touchCommits.first.containsKey('return_to_value'), isFalse);
        expect(touchCommits.first.containsKey('overwrite_span'), isFalse);
        final touchPts =
            (touchCommits.first['points'] as List<dynamic>)
                .cast<List<dynamic>>();
        // Complete merged curve: [0->400, 2->1800, 4->3200, 4.5->400, 8->400, 12->400]
        expect(touchPts.length, equals(6));
        expect((touchPts.first[0] as num).toDouble(), closeTo(0.0, 1e-6));
        expect((touchPts.first[1] as num).toDouble(), closeTo(400.0, 1e-6));
        expect((touchPts[3][0] as num).toDouble(), closeTo(4.5, 1e-6));
        expect((touchPts[3][1] as num).toDouble(), closeTo(400.0, 1e-6));
        expect((touchPts.last[0] as num).toDouble(), closeTo(12.0, 1e-6));
        expect((touchPts.last[1] as num).toDouble(), closeTo(400.0, 1e-6));
        expect(c.sourceCode, contains('lead.cutoff'));

        // LATCH: holds value on knob release during active playback, flushes ONLY on transport stop
        c.setAutomationRecordMode(StudioAutomationRecordMode.latch);
        c.transport.play();
        final prevCommits =
            c.studioEventLog
                .where(
                  (e) => e['event_kind'] == 'commit_touch_automation_envelope',
                )
                .length;
        c.recordLiveAutomationSample('lead.res', 0.68, beatOverride: 1.0);
        c.releaseLiveAutomationTouch('lead.res', releaseBeat: 1.5);
        expect(c.isAutomationTargetLatched('lead.res'), isTrue);
        expect(c.latchedAutomationValueFor('lead.res'), closeTo(0.68, 1e-6));
        expect(
          c.studioEventLog.where(
            (e) =>
                e['event_kind'] == 'commit_touch_automation_envelope' &&
                e['target'] == 'lead.res',
          ),
          isEmpty,
        );
        c.advanceLiveAutomationPlayhead(6.0);
        c.flushLiveAutomationOnTransportStop(stopBeat: 6.0);
        final latchCommits =
            c.studioEventLog
                .where(
                  (e) =>
                      e['event_kind'] == 'commit_touch_automation_envelope' &&
                      e['target'] == 'lead.res',
                )
                .toList();
        expect(prevCommits, greaterThanOrEqualTo(1));
        expect(latchCommits.length, equals(1));
        final latchPts = latchCommits.first['points'] as List<dynamic>;
        expect((latchPts.last as List<dynamic>)[0], closeTo(6.0, 1e-6));
        expect((latchPts.last as List<dynamic>)[1], closeTo(0.68, 1e-6));
        expect(c.isAutomationTargetLatched('lead.res'), isFalse);

        // WRITE: overwrites all pre-existing points inside the played span [1..7] while preserving 0 & 12
        c.seedUnderlyingAutomationLane(
          'pad.reverb.mix',
          const <({double beat, double value, String curve})>[
            (beat: 0.0, value: 0.10, curve: '#smooth'),
            (beat: 2.0, value: 0.95, curve: '#smooth'),
            (beat: 4.0, value: 0.85, curve: '#smooth'),
            (beat: 6.0, value: 0.75, curve: '#smooth'),
            (beat: 12.0, value: 0.10, curve: '#smooth'),
          ],
        );
        c.setAutomationRecordMode(StudioAutomationRecordMode.write);
        c.armWriteAutomationTarget('pad.reverb.mix', 0.35, beatOverride: 1.0);
        c.advanceLiveAutomationPlayhead(7.0);
        c.flushLiveAutomationOnTransportStop(stopBeat: 7.0);
        final writeCommits =
            c.studioEventLog
                .where(
                  (e) =>
                      e['event_kind'] == 'commit_touch_automation_envelope' &&
                      e['target'] == 'pad.reverb.mix',
                )
                .toList();
        expect(writeCommits.length, equals(1));
        final writePts =
            (writeCommits.first['points'] as List<dynamic>)
                .cast<List<dynamic>>();
        // Complete merged curve sent to Rust: [(0, 0.10), (1, 0.35), (7, 0.35), (12, 0.10)]
        expect(writePts.length, equals(4));
        expect((writePts.first[0] as num).toDouble(), closeTo(0.0, 1e-6));
        expect((writePts.first[1] as num).toDouble(), closeTo(0.10, 1e-6));
        expect((writePts.last[0] as num).toDouble(), closeTo(12.0, 1e-6));
        expect((writePts.last[1] as num).toDouble(), closeTo(0.10, 1e-6));
        expect(c.sourceCode, contains('pad.reverb.mix'));
        expect(c.sourceCode, isNot(contains('0.95')));

        // MIDI-LEARNED CC + EQ/fader commitLiveAutomationPass respect Latch/Touch
        c.loadScript('bpm: 120\nlead = PolySynth(cutoff: 1.2khz)\nsong {}\n');
        c.registerStandardMidiLearnTargets();
        final learn = c.preferencesViewModel.midiLearnManager;
        final volTarget = MidiLearnTarget(
          id: 'track:lead:volume',
          label: 'Lead Volume',
          category: 'Tracks',
          minValue: -60.0,
          maxValue: 6.0,
          defaultValue: 0.0,
          currentValueGetter: () => -6.0,
          onValueChanged: (_) {},
        );
        learn.bindManually(channel: 1, cc: 74, target: volTarget);
        c.setAutomationRecordMode(StudioAutomationRecordMode.latch);
        c.transport.play();
        c.transport.seekToBeat(2.0);
        learn.handleMidiMessage(
          const MidiMessage(
            type: MidiMessageType.controlChange,
            channel: 1,
            data1: 74,
            data2: 100,
            timestampMs: 1000,
          ),
        );
        expect(c.isAutomationTargetLatched('lead.gain'), isTrue);
        c.recordLiveAutomationSample(
          'lead.eq.high_gain',
          3.5,
          beatOverride: 2.5,
        );
        c.commitLiveAutomationPass(targetPath: 'lead.eq.high_gain');
        expect(c.isAutomationTargetLatched('lead.eq.high_gain'), isTrue);
        c.advanceLiveAutomationPlayhead(6.0);
        c.transport.stop();
        expect(
          c.studioEventLog.any(
            (e) =>
                e['event_kind'] == 'commit_touch_automation_envelope' &&
                e['target'] == 'lead.gain',
          ),
          isTrue,
        );
        expect(
          c.studioEventLog.any(
            (e) =>
                e['event_kind'] == 'commit_touch_automation_envelope' &&
                e['target'] == 'lead.eq.high_gain',
          ),
          isTrue,
        );
      },
    );

    testWidgets(
      '4. AutomationLanesView synced bar/beat ruler aligns with timeline & seeks playhead on tap',
      (WidgetTester tester) async {
        double? soughtBeat;
        final lane = AutomationLaneData(
          laneId: 0,
          parameterPath: 'lead.cutoff',
          unit: TonaUnit.hz,
          minValue: 20.0,
          maxValue: 20000.0,
          defaultValue: 1200.0,
          points: <AutomationPointData>[
            const AutomationPointData(beat: 0.0, value: 400.0),
            const AutomationPointData(beat: 8.0, value: 4000.0),
          ],
        );

        await tester.pumpWidget(
          MaterialApp(
            home: Scaffold(
              body: SizedBox(
                width: 640,
                height: 220,
                child: AutomationLanesView(
                  trackId: const TrackId(1),
                  totalTimelineBeats: 16.0,
                  beatsPerBar: 4.0,
                  currentBeat: 2.0,
                  lanes: <AutomationLaneData>[lane],
                  onSeekBeat: (double beat) => soughtBeat = beat,
                ),
              ),
            ),
          ),
        );
        await tester.pumpAndSettle();

        final rulerFinder = find.byKey(
          const ValueKey<String>('automation_synced_bar_beat_ruler'),
        );
        expect(rulerFinder, findsOneWidget);
        final rect = tester.getRect(rulerFinder);
        await tester.tapAt(rect.center);
        await tester.pumpAndSettle();
        expect(soughtBeat, isNotNull);
        expect(soughtBeat!, closeTo(8.0, 0.5));
      },
    );

    testWidgets(
      '5. HardwareDeviceRackStrip derives multi-line macro from Rust lens, preserves all mappings on Edit, & guards Read scrub',
      (WidgetTester tester) async {
        await tester.binding.setSurfaceSize(const Size(1280, 720));
        addTearDown(() => tester.binding.setSurfaceSize(null));

        final controller = _makeTestController(
          script: '''bpm: 120
lead = PolySynth(cutoff: 1.2khz, res: 0.3)
macro energy = 0.45 {
    lead.cutoff: 200hz..8khz,
    lead.res: 0.1..0.85
}
#intro 4bars {
  lead[C4 _ E4 _]
}
song { #intro }
''',
        );
        addTearDown(controller.dispose);
        expect(
          controller.lens.trackModulators.any(
            (m) => m.name == 'energy' && m.kind.toLowerCase() == 'macro',
          ),
          isTrue,
        );
        if (!controller.codeDrawerVisible) {
          controller.toggleCodeDrawer();
        }

        await tester.pumpWidget(
          MaterialApp(
            home: Scaffold(
              body: SizedBox(
                width: 1100,
                height: 240,
                child: HardwareDeviceRackStrip(
                  controller: controller,
                  studioTheme: StudioThemeData.nordicObsidian,
                ),
              ),
            ),
          ),
        );
        await tester.pumpAndSettle();

        // Redundant clipped duplicate cutoff scrubber is suppressed in device rack header
        expect(find.byKey(const Key('in_code_cutoff_scrubber')), findsNothing);
        final beforeReadScrub = controller.studioEventLog.length;
        await tester.pumpAndSettle();
        expect(
          controller.studioEventLog
              .skip(beforeReadScrub)
              .where(
                (e) => e['event_kind'] == 'commit_touch_automation_envelope',
              ),
          isEmpty,
        );

        await tester.tap(
          find.byKey(const Key('device_rack_macros_toggle_btn')),
        );
        await tester.pumpAndSettle();

        // Multi-line macro value 0.45 -> 45% derived from Rust lens
        expect(find.text('energy 45%'), findsOneWidget);

        // Open Edit dialog on 2-mapping multi-line macro & save -> preserves BOTH mappings!
        await tester.tap(find.byKey(const Key('user_macro_edit_energy')));
        await tester.pumpAndSettle();
        expect(
          find.byKey(const Key('user_macro_editor_dialog')),
          findsOneWidget,
        );
        expect(
          find.byKey(const Key('input_user_macro_target')),
          findsOneWidget,
        );
        expect(
          find.byKey(const Key('input_user_macro_target_1')),
          findsOneWidget,
        );
        await tester.enterText(
          find.byKey(const Key('input_user_macro_min')),
          '300hz',
        );
        await tester.tap(find.byKey(const Key('btn_save_user_macro')));
        await tester.pumpAndSettle();

        expect(controller.sourceCode, contains('300hz..8khz'));
        expect(controller.sourceCode, contains('lead.res: 0.1..0.85'));
        expect(
          controller.lens.diagnostics.where((d) => d.severity == 'error'),
          isEmpty,
        );

        // Switch to Touch & drag macro chip -> records Touch automation
        controller.setAutomationRecordMode(StudioAutomationRecordMode.touch);
        controller.transport.play();
        controller.seekToBeat(2.0);
        final chipFinder = find.byKey(const Key('user_macro_chip_energy'));
        final beforeEvents = controller.studioEventLog.length;
        await tester.drag(chipFinder, const Offset(40.0, 0.0));
        await tester.pumpAndSettle();
        final committed =
            controller.studioEventLog
                .skip(beforeEvents)
                .where(
                  (e) =>
                      e['event_kind'] == 'commit_touch_automation_envelope' &&
                      e['target'] == 'macro.energy',
                )
                .toList();
        expect(committed.length, equals(1));
      },
    );

    testWidgets(
      '6. Built-in sample URL normalization, .tona/samples/ CAS guard, Audio->Upload onto empty Audio() track, & Ctrl+D',
      (WidgetTester tester) async {
        for (final item in defaultBrowserCatalog) {
          if (item.tab != BrowserTab.samples) continue;
          final url = item.webSampleUrl ?? '';
          expect(url, startsWith('/samples/'));
          expect(url, isNot(contains('/samples/assets/samples/')));
          expect(url, isNot(contains('assets/samples/')));
          expect(
            SampleWaveformDecoder.resolveWebFetchUrl(item.samplePath!),
            equals(url),
          );
        }
        expect(
          resolveBuiltinSampleWebUrl('/samples/assets/samples/amen.wav'),
          equals('/samples/amen.wav'),
        );
        expect(
          SampleWaveformDecoder.resolveWebFetchUrl('assets/samples/amen.wav'),
          equals('/samples/amen.wav'),
        );
        expect(
          isLocalCasOrRecordedSamplePath('audio/rec/vox_take1.wav'),
          isTrue,
        );
        expect(
          isLocalCasOrRecordedSamplePath('.tona/samples/ab/deadbeef.wav'),
          isTrue,
        );
        expect(
          SampleWaveformDecoder.resolveWebFetchUrl(
            '.tona/samples/ab/deadbeef.wav',
          ),
          isNull,
        );

        final controller = _makeTestController(
          script: '''bpm: 120
vox = Audio()
lead = PolySynth(cutoff: 1.2khz)
song {
}
''',
        );
        addTearDown(controller.dispose);

        final wav = _buildPcm16MonoWav(frames: 4410, amplitude: 24000);
        final amenPeaks = controller.hydrateSamplePeaksFromCas(
          'assets/samples/amen.wav',
          wavBytes: wav,
          bucketCount: 32,
        );
        expect(amenPeaks.length, equals(32));
        expect(amenPeaks.any((v) => v > 0.3), isTrue);

        final queriedPeaks = controller.getWaveformPeaksForSample(
          'assets/samples/amen.wav',
          bucketCount: 24,
        );
        expect(queriedPeaks.length, equals(24));
        expect(queriedPeaks.any((v) => v > 0.3), isTrue);

        // Route Audio -> Upload onto selected empty Audio() track (`vox`)
        controller.selectInstrument('vox');
        addTearDown(() {
          StudioExportFileSaver.filePickerOverrideForTesting = null;
        });
        StudioExportFileSaver.filePickerOverrideForTesting =
            (String accept) async =>
                PickedStudioFile(name: 'vocal_upload.wav', bytes: wav);
        final beforeEvents = controller.studioEventLog.length;
        final uploaded = await controller.uploadAndLoadSampleFile();
        expect(uploaded, isNotNull);
        final placedEvents =
            controller.studioEventLog
                .skip(beforeEvents)
                .where((e) => e['event_kind'] == 'place_audio_clip_on_timeline')
                .toList();
        expect(
          placedEvents.any((e) => e['track_id'] == 'vox'),
          isTrue,
          reason:
              'Expected upload onto selected empty Audio() track vox: $placedEvents',
        );

        await tester.pumpWidget(
          MaterialApp(
            home: Scaffold(
              body: SizedBox(
                width: 280,
                height: 600,
                child: LeftCollapsibleBrowser(
                  controller: controller,
                  initialExpanded: true,
                ),
              ),
            ),
          ),
        );
        await tester.pumpAndSettle();
        await tester.tap(find.byKey(LeftCollapsibleBrowserKeys.tabSamples));
        await tester.pumpAndSettle();
        expect(
          find.byKey(const Key('browser_sample_waveform_amen_break')),
          findsOneWidget,
        );

        controller.arranger.insertClipBlock(
          const ArrangementClipBlock(
            clipId: 'lead_c1',
            trackId: 'lead',
            label: 'intro',
            startBeat: 0.0,
            lengthBeats: 4.0,
            durationBeats: 4.0,
          ),
        );
        controller.selectArrangementClip('lead_c1', trackId: 'lead');
        await tester.pumpWidget(
          MaterialApp(
            home: Scaffold(
              body: SizedBox(
                width: 1200,
                height: 500,
                child: CenterArrangementTimeline(
                  controller: controller,
                  studioTheme: StudioThemeData.nordicObsidian,
                ),
              ),
            ),
          ),
        );
        await tester.pumpAndSettle();
        final beforeCount = controller.clipsForTrack('lead').length;
        await tester.sendKeyDownEvent(LogicalKeyboardKey.controlLeft);
        await tester.sendKeyDownEvent(LogicalKeyboardKey.keyD);
        await tester.sendKeyUpEvent(LogicalKeyboardKey.keyD);
        await tester.sendKeyUpEvent(LogicalKeyboardKey.controlLeft);
        await tester.pumpAndSettle();
        expect(
          controller.clipsForTrack('lead').length,
          equals(beforeCount + 1),
        );
      },
    );

    testWidgets(
      '7. Full mounted TonaLiveStudioApp: Ctrl+D, device knob Latch->stop auto-flush, & BottomDetailTray dynamic meter Audio Clip & Takes',
      (WidgetTester tester) async {
        tester.view.physicalSize = const Size(1440, 900);
        tester.view.devicePixelRatio = 1.0;
        addTearDown(() {
          tester.view.resetPhysicalSize();
          tester.view.resetDevicePixelRatio();
        });

        final controller = _makeTestController();
        addTearDown(controller.dispose);
        final sampleWav = _buildPcm16MonoWav(
          frames: 44100 * 2,
          amplitude: 18000,
        );
        await controller.registerSampleAsset('audio/rec/vox_1.wav', sampleWav);
        controller.loadScript('''bpm: 120
meter: 3/4
vox = Audio()
lead = PolySynth(cutoff: 1.2khz, res: 0.35)
#intro 2bars {
  lead[C4 _ E4]
}
song {
  #intro
  vox 2 "audio/rec/vox_1.wav" dur: 1bar warp: #beats name: "vox_1"
}
''');

        await tester.pumpWidget(TonaLiveStudioApp(controller: controller));
        await tester.pump(const Duration(milliseconds: 200));

        // Real mounted shell Ctrl+D with single active clip selected
        final leadClipsBefore = controller.clipsForTrack('lead');
        expect(leadClipsBefore, isNotEmpty);
        controller.selectArrangementClip(
          leadClipsBefore.first.clipId,
          trackId: 'lead',
        );
        await tester.pump(const Duration(milliseconds: 100));
        final beforeCount = controller.clipsForTrack('lead').length;
        final beforeDupEvents =
            controller.studioEventLog
                .where((e) => e['event_kind'] == 'duplicate_arrangement_clip')
                .length;
        await tester.sendKeyDownEvent(LogicalKeyboardKey.controlLeft);
        await tester.sendKeyDownEvent(LogicalKeyboardKey.keyD);
        await tester.sendKeyUpEvent(LogicalKeyboardKey.keyD);
        await tester.sendKeyUpEvent(LogicalKeyboardKey.controlLeft);
        await tester.pump(const Duration(milliseconds: 100));
        expect(
          controller.clipsForTrack('lead').length,
          equals(beforeCount + 1),
        );
        final afterDupEvents =
            controller.studioEventLog
                .where((e) => e['event_kind'] == 'duplicate_arrangement_clip')
                .length;
        expect(afterDupEvents, greaterThan(beforeDupEvents));

        // Open Audio tab -> Clip & Takes submode on 3/4 meter (Bar 2.1 · 3.0b, not hardcoded 4/4!)
        await tester.tap(find.byKey(BottomDetailTrayKeys.tabAudio));
        await tester.pump(const Duration(milliseconds: 100));
        await tester.tap(find.byKey(const Key('audio_submode_clip_takes')));
        await tester.pump(const Duration(milliseconds: 100));
        expect(find.textContaining('Bar 2.1 · 3.0b'), findsOneWidget);

        // Verify Latch auto-flush triggered directly by controller.stop() listener
        controller.setAutomationRecordMode(StudioAutomationRecordMode.latch);
        controller.play();
        controller.seekToBeat(1.0);
        controller.recordLiveAutomationSample(
          'lead.cutoff',
          2400.0,
          beatOverride: 1.0,
        );
        controller.releaseLiveAutomationTouch('lead.cutoff', releaseBeat: 1.5);
        expect(controller.isAutomationTargetLatched('lead.cutoff'), isTrue);
        controller.advanceLiveAutomationPlayhead(5.0);
        controller.stop();
        expect(controller.isAutomationTargetLatched('lead.cutoff'), isFalse);
        final flushedLatch = controller.studioEventLog.where(
          (e) =>
              e['event_kind'] == 'commit_touch_automation_envelope' &&
              e['target'] == 'lead.cutoff',
        );
        expect(flushedLatch, isNotEmpty);

        // Mounted Device Rack knob live Touch drag records automation sample & commits
        controller.selectInstrument('lead');
        controller.setAutomationRecordMode(StudioAutomationRecordMode.touch);
        controller.play();
        controller.seekToBeat(2.0);
        await tester.pump(const Duration(milliseconds: 100));
        final cutoffKnob = find.byKey(const Key('device_rack_cutoff_knob'));
        expect(cutoffKnob, findsAtLeastNWidgets(1));
        final beforeTouchCount =
            controller.studioEventLog
                .where(
                  (e) => e['event_kind'] == 'commit_touch_automation_envelope',
                )
                .length;
        final knobDial = find.descendant(
          of: cutoffKnob.first,
          matching: find.byType(GestureDetector),
        );
        final dragTarget =
            knobDial.evaluate().isNotEmpty ? knobDial.first : cutoffKnob.first;
        final rect = tester.getRect(dragTarget);
        await tester.dragFrom(
          Offset(rect.center.dx, rect.top + rect.height * 0.35),
          const Offset(0.0, -36.0),
        );
        await tester.pump(const Duration(milliseconds: 100));
        final afterTouchCount =
            controller.studioEventLog
                .where(
                  (e) => e['event_kind'] == 'commit_touch_automation_envelope',
                )
                .length;
        expect(afterTouchCount, greaterThan(beforeTouchCount));
        controller.stop();
      },
    );
  });
}
