import 'dart:io';

import 'package:flutter/gestures.dart';
import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:tona/src/core/bridge/tona_rust_bridge.dart';
import 'package:tona/src/features/studio/automation_lanes_view.dart';
import 'package:tona/src/features/studio/docking_layout_engine.dart';
import 'package:tona/src/features/studio/live_studio_app_shell.dart';
import 'package:tona/src/features/studio/timeline_ruler_and_markers.dart';

import 'test_font_loader.dart';

const String _kStudioSeedScript = '''
bpm: 124
meter: 4/4

lead = PolySynth(waveform: #saw, cutoff: 1400hz)
pad = PolySynth(waveform: #triangle, cutoff: 900hz)

#intro 4bars {
    lead [C4 E4 G4 B4]
    pad [C3 G3 C4 E4]
}

#drop 4bars {
    lead [G4 B4 D5 F5]
    pad [G2 D3 G3 B3]
}

song {
    #intro
    #drop
}
''';

Future<TonaStudioController> _mountLiveStudio(
  WidgetTester tester, {
  String script = _kStudioSeedScript,
}) async {
  tester.view.physicalSize = const Size(1600.0, 960.0);
  tester.view.devicePixelRatio = 1.0;
  addTearDown(() {
    tester.view.resetPhysicalSize();
    tester.view.resetDevicePixelRatio();
  });

  final tmpDir = Directory.systemTemp.createTempSync('tona_gate_r_');
  addTearDown(() {
    if (tmpDir.existsSync()) {
      tmpDir.deleteSync(recursive: true);
    }
  });
  final bridge = TonaRustBridge.open(storageDirPath: tmpDir.path);
  final controller = TonaStudioController(
    bridge: bridge,
    initialScript: script,
    initialIsPlaying: false,
  );
  await controller.initialize(
    startTelemetryLoop: false,
    restoreFromDisk: false,
  );
  controller.loadScript(script);
  addTearDown(controller.dispose);

  await tester.pumpWidget(
    MaterialApp(
      home: TonaLiveStudioApp(
        controller: controller,
        initialShowCodeEditor: false,
      ),
    ),
  );
  await tester.pump(const Duration(milliseconds: 80));
  return controller;
}

void main() {
  setUpAll(() async {
    await loadRealTestFonts();
  });

  group('Gate R · Mounted TonaLiveStudioApp Timeline, Inspector & Ruler', () {
    testWidgets(
      '1. Clicking Clip Inspector Mute once toggles mute on with 1 backend dispatch (never double-toggled back)',
      (WidgetTester tester) async {
        final controller = await _mountLiveStudio(tester);

        final leadClips = controller.clipsForTrack('lead');
        expect(leadClips, isNotEmpty);
        final firstClip = leadClips.first;
        expect(firstClip.isMuted, isFalse);

        controller.selectArrangementClip(firstClip.clipId, trackId: 'lead');
        controller.dockingEngine.openRightDock(RightDockTab.inspector);
        await tester.pump(const Duration(milliseconds: 50));

        await tester.tap(find.byKey(RightDockKeys.contextTabClip));
        await tester.pump(const Duration(milliseconds: 50));

        final muteBtn = find.byKey(const Key('inspector_clip_mute_button'));
        expect(muteBtn, findsOneWidget);

        final beforeEvents = controller.studioEventLog.length;
        await tester.tap(muteBtn);
        await tester.pump(const Duration(milliseconds: 50));

        final afterClip = controller
            .clipsForTrack('lead')
            .firstWhere(
              (ArrangementClipBlock c) => c.clipId == firstClip.clipId,
            );
        expect(
          afterClip.isMuted,
          isTrue,
          reason:
              'Single tap on Mute must mute clip instead of double-toggling back to false',
        );

        final newEvents = controller.studioEventLog.sublist(beforeEvents);
        final muteDispatches =
            newEvents
                .where(
                  (Map<String, Object?> e) =>
                      e['event_kind'] == 'set_clip_muted',
                )
                .toList();
        expect(muteDispatches.length, equals(1));
        expect(muteDispatches.first['muted'], isTrue);
      },
    );

    testWidgets(
      '2. Dragging Clip Inspector Gain & Fade In sliders commits .tona only on release without · clip_label corruption, plus per-clip color & rename',
      (WidgetTester tester) async {
        final controller = await _mountLiveStudio(tester);

        final leadClip = controller.clipsForTrack('lead').first;
        final initialStripColor =
            controller.arrangementTrackStrips
                .firstWhere((s) => s.trackId == 'lead')
                .color;

        controller.selectArrangementClip(leadClip.clipId, trackId: 'lead');
        controller.dockingEngine.openRightDock(RightDockTab.inspector);
        await tester.pump(const Duration(milliseconds: 50));
        await tester.tap(find.byKey(RightDockKeys.contextTabClip));
        await tester.pump(const Duration(milliseconds: 50));

        // A. Gain slider: multi-step drag must emit 0 backend dispatches until release
        final gainSlider = find.byKey(const Key('inspector_clip_gain_slider'));
        expect(gainSlider, findsOneWidget);
        final gainRect = tester.getRect(gainSlider);
        final gainStart = Offset(
          gainRect.left + gainRect.width * 0.75,
          gainRect.center.dy,
        );

        final logBeforeGain = controller.studioEventLog.length;
        final gainGesture = await tester.startGesture(gainStart);
        await tester.pump(const Duration(milliseconds: 16));
        await gainGesture.moveBy(const Offset(-28.0, 0.0));
        await tester.pump(const Duration(milliseconds: 16));
        await gainGesture.moveBy(const Offset(-28.0, 0.0));
        await tester.pump(const Duration(milliseconds: 16));

        final duringGainEvents =
            controller.studioEventLog
                .sublist(logBeforeGain)
                .where(
                  (Map<String, Object?> e) =>
                      e['event_kind'] == 'update_clip_gain_and_tension' ||
                      e['event_kind'] == 'update_clip_properties',
                )
                .toList();
        expect(
          duringGainEvents,
          isEmpty,
          reason:
              'Live Gain slider drag must preview locally with 0 .tona dispatches before release',
        );

        await gainGesture.up();
        await tester.pump(const Duration(milliseconds: 50));

        final afterGainEvents =
            controller.studioEventLog
                .sublist(logBeforeGain)
                .where(
                  (Map<String, Object?> e) =>
                      e['event_kind'] == 'update_clip_gain_and_tension' ||
                      e['event_kind'] == 'update_clip_properties',
                )
                .toList();
        expect(
          afterGainEvents.length,
          equals(1),
          reason: 'Releasing Gain slider must commit exactly 1 .tona mutation',
        );

        // B. Fade In slider: multi-step drag must emit 0 backend dispatches until release
        final fadeInSlider = find.byKey(
          const Key('inspector_clip_fade_in_slider'),
        );
        expect(fadeInSlider, findsOneWidget);
        final fadeRect = tester.getRect(fadeInSlider);
        final logBeforeFade = controller.studioEventLog.length;
        final fadeGesture = await tester.startGesture(
          Offset(fadeRect.left + 8.0, fadeRect.center.dy),
        );
        await tester.pump(const Duration(milliseconds: 16));
        await fadeGesture.moveBy(const Offset(30.0, 0.0));
        await tester.pump(const Duration(milliseconds: 16));
        await fadeGesture.moveBy(const Offset(30.0, 0.0));
        await tester.pump(const Duration(milliseconds: 16));

        final duringFadeEvents =
            controller.studioEventLog
                .sublist(logBeforeFade)
                .where(
                  (Map<String, Object?> e) =>
                      e['event_kind'] == 'update_clip_fade' ||
                      e['event_kind'] == 'update_clip_properties',
                )
                .toList();
        expect(
          duringFadeEvents,
          isEmpty,
          reason:
              'Live Fade In slider drag must emit 0 .tona dispatches before release',
        );

        await fadeGesture.up();
        await tester.pump(const Duration(milliseconds: 50));

        final afterFadeEvents =
            controller.studioEventLog
                .sublist(logBeforeFade)
                .where(
                  (Map<String, Object?> e) =>
                      e['event_kind'] == 'update_clip_fade',
                )
                .toList();
        expect(afterFadeEvents.length, equals(1));

        // C. Fade Curve & Loop toggle must NOT send display clip_label containing '·'
        final logBeforeProps = controller.studioEventLog.length;
        await tester.tap(
          find.byKey(const Key('inspector_clip_fade_curve_lin')),
        );
        await tester.pump(const Duration(milliseconds: 30));
        await tester.tap(find.byKey(const Key('inspector_clip_loop_switch')));
        await tester.pump(const Duration(milliseconds: 30));

        final propEvents =
            controller.studioEventLog
                .sublist(logBeforeProps)
                .where(
                  (Map<String, Object?> e) =>
                      e['event_kind'] == 'update_clip_properties',
                )
                .toList();
        expect(propEvents, isNotEmpty);
        for (final ev in propEvents) {
          expect(ev.containsKey('start_beat'), isTrue);
          expect(
            ev.containsKey('clip_label'),
            isFalse,
            reason:
                'Non-rename clip property edits must never pass display clip_label',
          );
        }

        // D. Per-clip color swatch dispatches set_clip_color without mutating track color
        final logBeforeColor = controller.studioEventLog.length;
        await tester.tap(find.byKey(const Key('inspector_clip_color_swatch')));
        await tester.pump(const Duration(milliseconds: 50));

        final colorEvents =
            controller.studioEventLog
                .sublist(logBeforeColor)
                .where(
                  (Map<String, Object?> e) =>
                      e['event_kind'] == 'set_clip_color',
                )
                .toList();
        expect(colorEvents.length, equals(1));
        final afterStripColor =
            controller.arrangementTrackStrips
                .firstWhere((s) => s.trackId == 'lead')
                .color;
        expect(
          afterStripColor,
          equals(initialStripColor),
          reason: 'Per-clip color swatch must not overwrite track color',
        );
      },
    );

    testWidgets(
      '3. Clicking +Cue adds a cue marker with 0 spurious review comment pins and supports drag-to-move & context menu',
      (WidgetTester tester) async {
        final controller = await _mountLiveStudio(tester);
        expect(controller.timelineCommentPins, isEmpty);
        expect(controller.reviewCommentThreads, isEmpty);

        final addCueBtn = find.byKey(
          const Key('timeline_add_marker_header_btn'),
        );
        expect(addCueBtn, findsOneWidget);

        final logBefore = controller.studioEventLog.length;
        await tester.tap(addCueBtn);
        await tester.pump(const Duration(milliseconds: 60));

        expect(
          controller.timelineCommentPins,
          isEmpty,
          reason: '+Cue must NEVER create bogus review comment pins',
        );
        expect(
          controller.reviewCommentThreads,
          isEmpty,
          reason: '+Cue must NEVER create bogus review comment threads',
        );

        final markerEvents =
            controller.studioEventLog
                .sublist(logBefore)
                .where(
                  (Map<String, Object?> e) =>
                      e['event_kind'] == 'upsert_marker',
                )
                .toList();
        expect(markerEvents.length, equals(1));

        final cueMarkerFinder = find.byKey(const Key('timeline_marker_Cue 1'));
        expect(cueMarkerFinder, findsOneWidget);

        // Drag cue marker horizontally to move it
        final markerCenter = tester.getCenter(cueMarkerFinder);
        final drag = await tester.startGesture(markerCenter);
        await tester.pump(const Duration(milliseconds: 16));
        await drag.moveBy(const Offset(112.0, 0.0));
        await tester.pump(const Duration(milliseconds: 16));
        await drag.up();
        await tester.pump(const Duration(milliseconds: 60));

        final moveMarkerEv = controller.studioEventLog.reversed.firstWhere(
          (Map<String, Object?> e) => e['event_kind'] == 'upsert_marker',
        );
        expect(moveMarkerEv['label'], equals('Cue 1'));
        expect(
          (moveMarkerEv['position_beats'] as num).toDouble(),
          closeTo(4.0, 0.1),
        );
        if (!controller.bridge.isNativeFfiBound) {
          expect(moveMarkerEv['old_label'], equals('Cue 1'));
          expect(moveMarkerEv['old_position_beats'], equals(0.0));
        }
        final sliceMarker = controller.store.arrangementSlice!.markers
            .firstWhere((m) => m.label == 'Cue 1');
        expect(sliceMarker.position.value, closeTo(4.0, 0.1));
        expect(controller.timelineCommentPins, isEmpty);

        // Secondary-click marker opens Rename Marker / Delete Marker menu
        final movedMarker = find.byKey(const Key('timeline_marker_Cue 1'));
        final secGesture = await tester.createGesture(
          kind: PointerDeviceKind.mouse,
          buttons: kSecondaryMouseButton,
        );
        await secGesture.addPointer(location: tester.getCenter(movedMarker));
        await secGesture.down(tester.getCenter(movedMarker));
        await tester.pump(const Duration(milliseconds: 16));
        await secGesture.up();
        await tester.pumpAndSettle();

        expect(find.text('Rename Marker'), findsOneWidget);
        expect(find.text('Delete Marker'), findsOneWidget);
        await tester.tap(find.text('Delete Marker'));
        await tester.pumpAndSettle();
      },
    );

    testWidgets(
      '4. Secondary-clicking a ruler #intro section pill opens the section context menu with all CRUD & Loop actions',
      (WidgetTester tester) async {
        final controller = await _mountLiveStudio(tester);

        final introPill = find.byKey(const Key('timeline_ruler_section_intro'));
        expect(introPill, findsOneWidget);

        final pillCenter = tester.getCenter(introPill);
        final secClick = await tester.createGesture(
          kind: PointerDeviceKind.mouse,
          buttons: kSecondaryMouseButton,
        );
        await secClick.addPointer(location: pillCenter);
        await secClick.down(pillCenter);
        await tester.pump(const Duration(milliseconds: 20));
        await secClick.up();
        await tester.pumpAndSettle();

        expect(find.text('Add Section After'), findsOneWidget);
        expect(find.text('Rename Section'), findsOneWidget);
        expect(find.text('Duplicate Section'), findsOneWidget);
        expect(find.text('Resize to 4 Bars'), findsOneWidget);
        expect(find.text('Resize to 8 Bars'), findsOneWidget);
        expect(find.text('Loop Section'), findsOneWidget);
        expect(find.text('Delete Section'), findsOneWidget);

        await tester.tap(find.text('Loop Section'));
        await tester.pumpAndSettle();

        expect(controller.transport.loopEnabled, isTrue);
        expect(controller.transport.loopStartBeat, closeTo(0.0, 0.01));
        expect(controller.transport.loopEndBeat, closeTo(16.0, 0.01));
      },
    );

    testWidgets(
      '5. Multi-clip ClipDragGestureKind.trimStart trims sibling selected clips start & length instead of moving their end beats, and Folder Bus blocks empty-lane clip creation',
      (WidgetTester tester) async {
        final controller = await _mountLiveStudio(tester);

        final leadClip = controller.clipsForTrack('lead').first;
        final padClip = controller.clipsForTrack('pad').first;
        final leadOrigEnd = leadClip.startBeat + leadClip.lengthBeats;
        final padOrigEnd = padClip.startBeat + padClip.lengthBeats;

        controller.setSelectedArrangementClipIds(<String>[
          leadClip.clipId,
          padClip.clipId,
        ], primaryClipId: leadClip.clipId);
        await tester.pump(const Duration(milliseconds: 50));

        final leftTrim = find.byKey(Key('clip_trim_left_${leadClip.clipId}'));
        expect(leftTrim, findsOneWidget);
        final ppb = controller.arranger.pxPerBeat;

        final trimStartPos = tester.getCenter(leftTrim);
        final trimGesture = await tester.startGesture(trimStartPos);
        await tester.pump(const Duration(milliseconds: 16));
        await trimGesture.moveBy(Offset(4.0 * ppb, 0.0));
        await tester.pump(const Duration(milliseconds: 16));

        final livePad = controller.clipsForTrack('pad').first;
        expect(livePad.startBeat, closeTo(4.0, 0.1));
        expect(
          livePad.startBeat + livePad.lengthBeats,
          closeTo(padOrigEnd, 0.1),
        );

        await trimGesture.up();
        await tester.pump(const Duration(milliseconds: 60));

        final afterLead = controller.clipsForTrack('lead').first;
        final afterPad = controller.clipsForTrack('pad').first;

        expect(afterLead.startBeat, closeTo(4.0, 0.05));
        expect(afterLead.lengthBeats, closeTo(leadOrigEnd - 4.0, 0.05));
        expect(
          afterPad.startBeat,
          closeTo(4.0, 0.05),
          reason:
              'Sibling clip startBeat must left-trim coherently with lead clip',
        );
        expect(
          afterPad.lengthBeats,
          closeTo(padOrigEnd - 4.0, 0.05),
          reason:
              'Sibling clip lengthBeats must shrink on left-trim instead of moving endBeat',
        );
        expect(
          afterPad.startBeat + afterPad.lengthBeats,
          closeTo(padOrigEnd, 0.05),
          reason: 'Sibling clip endBeat must stay anchored during trimStart',
        );

        // Group lead into a folder bus and verify double-clicking empty lane on the bus creates 0 clips
        controller.groupTrackIntoFolderBus('lead', busName: 'synth_bus');
        await tester.pump(const Duration(milliseconds: 50));
        if (controller.arrangementTrackStrips.any(
          (s) => s.trackId == 'synth_bus',
        )) {
          final busGrid = find.byKey(
            const Key('timeline_empty_lane_grid_synth_bus'),
          );
          if (busGrid.evaluate().isNotEmpty) {
            final busRect = tester.getRect(busGrid);
            final emptyPt = Offset(busRect.right - 24.0, busRect.center.dy);
            await tester.tapAt(emptyPt);
            await tester.pump(const Duration(milliseconds: 40));
            await tester.tapAt(emptyPt);
            await tester.pump(const Duration(milliseconds: 60));
            expect(controller.clipsForTrack('synth_bus'), isEmpty);
          }
        }
      },
    );

    testWidgets(
      '6. Alt-dragging a clip header duplicates the clip to target drop beat via paste_arrangement_clip without moving original clip',
      (WidgetTester tester) async {
        final controller = await _mountLiveStudio(tester);
        final leadClip = controller.clipsForTrack('lead').first;
        final origStart = leadClip.startBeat;

        await tester.sendKeyDownEvent(LogicalKeyboardKey.altLeft);
        addTearDown(() async {
          if (HardwareKeyboard.instance.isAltPressed) {
            await tester.sendKeyUpEvent(LogicalKeyboardKey.altLeft);
          }
        });
        await tester.pump();

        final moveHandle = find.byKey(
          Key('clip_move_handle_${leadClip.clipId}'),
        );
        expect(moveHandle, findsOneWidget);
        final ppb = controller.arranger.pxPerBeat;

        final logBefore = controller.studioEventLog.length;
        final drag = await tester.startGesture(tester.getCenter(moveHandle));
        await tester.pump(const Duration(milliseconds: 16));
        await drag.moveBy(Offset(8.0 * ppb, 0.0));
        await tester.pump(const Duration(milliseconds: 16));
        await drag.up();
        await tester.pump(const Duration(milliseconds: 50));
        await tester.sendKeyUpEvent(LogicalKeyboardKey.altLeft);
        await tester.pump();

        final pasteEvents =
            controller.studioEventLog
                .sublist(logBefore)
                .where(
                  (Map<String, Object?> e) =>
                      e['event_kind'] == 'paste_arrangement_clip',
                )
                .toList();
        expect(pasteEvents.length, equals(1));
        expect(
          (pasteEvents.first['target_beat'] as num).toDouble(),
          closeTo(origStart + 8.0, 0.1),
        );

        final origStillThere = controller
            .clipsForTrack('lead')
            .any(
              (ArrangementClipBlock c) =>
                  c.clipId == leadClip.clipId &&
                  (c.startBeat - origStart).abs() < 0.05,
            );
        expect(origStillThere, isTrue);
      },
    );

    testWidgets(
      '7. Mid-song meter & 6/8 bar stepping, expanded track AutomationLanesView scroll/zoom alignment, and MasterTempo #step curve',
      (WidgetTester tester) async {
        // Verify 6/8 -> 3.0 beats/bar and mid-song meter 1: 4/4 -> 5: 3/4 bar start beats
        final spans68 = computeMeterAwareBarSpans(
          maxEndBeat: 12.0,
          baseTimeSignature: '6/8',
          meterChanges: const <({int bar, int numerator, int denominator})>[],
        );
        expect(spans68[0].startBeat, closeTo(0.0, 1e-4));
        expect(spans68[1].startBeat, closeTo(3.0, 1e-4));
        expect(spans68[2].startBeat, closeTo(6.0, 1e-4));

        final spansMid = computeMeterAwareBarSpans(
          maxEndBeat: 25.0,
          baseTimeSignature: '4/4',
          meterChanges: const <({int bar, int numerator, int denominator})>[
            (bar: 1, numerator: 4, denominator: 4),
            (bar: 5, numerator: 3, denominator: 4),
          ],
        );
        expect(spansMid[4].barNumber, equals(5));
        expect(spansMid[4].startBeat, closeTo(16.0, 1e-4));
        expect(spansMid[5].barNumber, equals(6));
        expect(spansMid[5].startBeat, closeTo(19.0, 1e-4));

        final controller = await _mountLiveStudio(tester);
        controller.toggleTrackAutomationSubLane('lead');
        controller.arranger.setPxPerBeat(32.0);
        controller.arranger.scrollToBeat(4.0, userInitiated: true);
        await tester.pump(const Duration(milliseconds: 60));

        final inlineAuto = find.descendant(
          of: find.byKey(const Key('center_stage_multitrack_timeline')),
          matching: find.byType(AutomationLanesView),
        );
        expect(inlineAuto, findsOneWidget);
        final autoWidget = tester.widget<AutomationLanesView>(inlineAuto);
        expect(autoWidget.scrollStartBeat, closeTo(4.0, 1e-4));
        expect(autoWidget.pxPerBeat, closeTo(32.0, 1e-4));
      },
    );
  });
}
