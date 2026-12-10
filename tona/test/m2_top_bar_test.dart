import 'dart:io';

import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:tona/main.dart';
import 'package:tona/src/core/bridge/web_audio/web_audio_driver.dart';
import 'package:tona/src/features/browser/left_collapsible_browser.dart';
import 'package:tona/src/features/live_arranger/presentation/widgets/save_state_indicator.dart';

import 'test_font_loader.dart';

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

void _configureViewport(WidgetTester tester, Size size) {
  tester.view.physicalSize = size;
  tester.view.devicePixelRatio = 1.0;
  addTearDown(() {
    tester.view.resetPhysicalSize();
    tester.view.resetDevicePixelRatio();
  });
}

TonaRustBridge _openIsolatedBridge() {
  final dir = Directory.systemTemp.createTempSync('tona_m2_top_bar_');
  addTearDown(() {
    if (dir.existsSync()) dir.deleteSync(recursive: true);
  });
  return TonaRustBridge.open(storageDirPath: dir.path);
}

void main() {
  setUpAll(() async {
    TestWidgetsFlutterBinding.ensureInitialized();
    await loadRealTestFonts();
  });

  group('M2.1 Top Transport & Project Bar Tests', () {
    testWidgets(
      'Group 1 Left: project title, dirty dot, saveState indicator, undo/redo, and view switcher mount & bind',
      (WidgetTester tester) async {
        _configureViewport(tester, const Size(1600, 900));

        final controller = TonaStudioController(
          bridge: _openIsolatedBridge(),
          webAudioDriver: _SilentWebAudioDriver(),
          initialIsPlaying: false,
        );
        addTearDown(controller.dispose);
        await controller.initialize(
          startTelemetryLoop: false,
          restoreFromDisk: false,
        );

        await tester.pumpWidget(TonaLiveStudioApp(controller: controller));
        await tester.pumpAndSettle();

        // 1. Project Title (generic 'Live Studio Session' collapses cleanly to active preset name per M40.10)
        final titleFinder = find.byKey(const Key('top_bar_project_title'));
        expect(titleFinder, findsOneWidget);
        final expectedTitle = resolveCleanTopBarProjectTitle(
          controller.sessionTitle,
          activePresetName: controller.activePresetName,
        );
        expect(tester.widget<Text>(titleFinder).data, equals(expectedTitle));
        expect(find.text(expectedTitle), findsOneWidget);

        // 2. Dirty dot
        final dirtyDotFinder = find.byKey(const Key('top_bar_dirty_dot'));
        expect(dirtyDotFinder, findsOneWidget);

        // Initially clean/saved
        controller.updateSaveState(const SaveState.savedLocal(rev: 1));
        await tester.pump();

        // When offline pending / outbox > 0, project is dirty
        controller.updateSaveState(
          const SaveState.offlinePending(rev: 2, outboxCount: 1),
        );
        await tester.pump();
        final Container dirtyContainer = tester.widget(dirtyDotFinder);
        final boxDecoration = dirtyContainer.decoration as BoxDecoration;
        expect(boxDecoration.color, equals(AppConstants.accentAmber));

        // 3. Primary view switcher + Undo / Redo inside top_bar_more_menu
        final arrangeFinder = find.byKey(const Key('view_switcher_arrange'));
        final liveFinder = find.byKey(const Key('view_switcher_live'));
        final mixFinder = find.byKey(const Key('view_switcher_mix'));
        expect(arrangeFinder, findsOneWidget);
        expect(liveFinder, findsOneWidget);
        expect(mixFinder, findsOneWidget);

        await tester.tap(find.byKey(const Key('top_bar_more_menu')));
        await tester.pumpAndSettle();
        expect(find.byKey(SaveStateKeys.indicatorPill), findsOneWidget);
        expect(find.byKey(const Key('top_bar_undo_button')), findsOneWidget);
        expect(find.byKey(const Key('top_bar_redo_button')), findsOneWidget);

        await tester.tap(find.byKey(const Key('top_bar_undo_button')));
        await tester.pumpAndSettle();

        await tester.tap(find.byKey(const Key('top_bar_more_menu')));
        await tester.pumpAndSettle();
        await tester.tap(find.byKey(const Key('top_bar_redo_button')));
        await tester.pumpAndSettle();

        // Initially in Arrange mode
        expect(controller.sessionMatrixMode, isFalse);

        // Tap promoted Live button directly in top_bar_view_switcher -> switches to session matrix
        await tester.tap(find.byKey(const Key('view_switcher_live')));
        await tester.pumpAndSettle();
        expect(controller.sessionMatrixMode, isTrue);

        // Tap Arrange -> switches back to timeline
        await tester.tap(arrangeFinder);
        await tester.pump(const Duration(milliseconds: 350));
        await tester.pumpAndSettle();
        expect(controller.sessionMatrixMode, isFalse);

        // Tap Mix -> toggles mixer
        await tester.tap(mixFinder);
        await tester.pump(const Duration(milliseconds: 350));
        await tester.pumpAndSettle();
        expect(controller.inPlaceMixerVisible, isTrue);
      },
    );

    testWidgets(
      'Group 2 Center: transport controls, draggable BPM, meter, root/scale, position readout, click, quantize, snap',
      (WidgetTester tester) async {
        _configureViewport(tester, const Size(1600, 900));

        final controller = TonaStudioController(
          bridge: _openIsolatedBridge(),
          webAudioDriver: _SilentWebAudioDriver(),
          initialIsPlaying: false,
        );
        addTearDown(controller.dispose);
        await controller.initialize(
          startTelemetryLoop: false,
          restoreFromDisk: false,
        );

        await tester.pumpWidget(TonaLiveStudioApp(controller: controller));
        await tester.pumpAndSettle();

        // 1. Play / Pause
        final playFinder = find.byKey(AppConstants.playPauseButtonKey);
        expect(playFinder, findsOneWidget);
        expect(controller.isPlaying, isFalse);
        await tester.tap(playFinder);
        await tester.pump(const Duration(milliseconds: 350));
        expect(controller.isPlaying, isTrue);

        // 2. Stop
        final stopFinder = find.byKey(AppConstants.stopButtonKey);
        expect(stopFinder, findsOneWidget);
        await tester.tap(stopFinder);
        await tester.pump(const Duration(milliseconds: 350));
        expect(controller.isPlaying, isFalse);

        // 3. Record (toggles both take recording and XY morph record arm)
        final shellState = tester.state<TonaLiveStudioAppState>(
          find.byType(TonaLiveStudioApp),
        );
        final recordFinder = find.byKey(const Key('top_bar_record_button'));
        expect(recordFinder, findsOneWidget);
        expect(shellState.isTakeRecording, isFalse);
        expect(controller.xyMorphRecordArmed, isFalse);
        await tester.tap(recordFinder);
        await tester.pump(const Duration(milliseconds: 350));
        expect(shellState.isTakeRecording, isTrue);
        expect(controller.xyMorphRecordArmed, isTrue);
        await tester.tap(recordFinder);
        await tester.pump(const Duration(milliseconds: 350));
        expect(shellState.isTakeRecording, isFalse);
        expect(controller.xyMorphRecordArmed, isFalse);

        // 4. Loop
        final loopFinder = find.byKey(const Key('top_bar_loop_button'));
        expect(loopFinder, findsOneWidget);
        final initialLoop = controller.transport.loopEnabled;
        await tester.tap(loopFinder);
        await tester.pump(const Duration(milliseconds: 350));
        expect(controller.transport.loopEnabled, equals(!initialLoop));

        // 5. Draggable BPM field
        final bpmFinder = find.byKey(const Key('top_bar_bpm_field'));
        expect(bpmFinder, findsOneWidget);
        final initialBpm = controller.transport.bpm;
        expect(
          find.text('${initialBpm.toStringAsFixed(1)} BPM'),
          findsOneWidget,
        );

        // Vertical drag to change BPM
        await tester.drag(bpmFinder, const Offset(0.0, -30.0));
        await tester.pump();
        expect(controller.transport.bpm, greaterThan(initialBpm));

        // 6. Meter field (4/4) inside top_bar_more_menu
        await tester.tap(find.byKey(const Key('top_bar_more_menu')));
        await tester.pumpAndSettle();
        final meterFinder = find.byKey(const Key('top_bar_meter_field'));
        expect(meterFinder, findsOneWidget);
        expect(
          find.descendant(
            of: meterFinder,
            matching: find.text('Time Signature: 4/4'),
          ),
          findsOneWidget,
        );
        await tester.tap(meterFinder);
        await tester.pumpAndSettle();
        expect(controller.transport.timeSignature, equals('3/4'));

        // 7. Root & Scale field inside top_bar_more_menu (tap cycles scale without altering scale lock)
        await tester.tap(find.byKey(const Key('top_bar_more_menu')));
        await tester.pumpAndSettle();
        final rootScaleFinder = find.byKey(
          const Key('top_bar_root_scale_field'),
        );
        expect(rootScaleFinder, findsOneWidget);
        final scaleName = controller.lens.scale.replaceAll('#', '');
        final rawRoot = controller.lens.root.trim();
        final rootLabel =
            (rawRoot.isEmpty || (rawRoot == 'C3' && scaleName == 'minor'))
                ? 'C'
                : rawRoot;
        expect(
          find.descendant(
            of: rootScaleFinder,
            matching: find.text('Key & Scale: $rootLabel $scaleName'),
          ),
          findsOneWidget,
        );
        final initialScale = controller.lens.scale;
        final initialScaleLock = controller.scaleLockEnabled;
        await tester.tap(rootScaleFinder);
        await tester.pumpAndSettle();
        expect(controller.lens.scale, isNot(equals(initialScale)));
        expect(controller.scaleLockEnabled, equals(initialScaleLock));
        controller.toggleScaleLock();
        await tester.pumpAndSettle();
        expect(controller.scaleLockEnabled, equals(!initialScaleLock));
        controller.toggleScaleLock();
        await tester.pumpAndSettle();
        expect(controller.scaleLockEnabled, equals(initialScaleLock));

        // 8. Position Readout (Bar.Beat.16th <-> mm:ss.ms)
        final positionFinder = find.byKey(
          const Key('top_bar_position_readout'),
        );
        expect(positionFinder, findsOneWidget);
        // Initially in Bars.Beats.16th
        expect(
          find.descendant(of: positionFinder, matching: find.text('1.1.1')),
          findsOneWidget,
        );
        // Tap to switch to mm:ss.ms
        await tester.tap(positionFinder);
        await tester.pump(const Duration(milliseconds: 350));
        expect(
          find.descendant(of: positionFinder, matching: find.text('00:00.00')),
          findsOneWidget,
        );
        // Tap again to switch back
        await tester.tap(positionFinder);
        await tester.pump(const Duration(milliseconds: 350));
        expect(
          find.descendant(of: positionFinder, matching: find.text('1.1.1')),
          findsOneWidget,
        );

        // 9. Click (Metronome), 10. Quantize selector, 11. Snap button inside top_bar_more_menu
        await tester.tap(find.byKey(const Key('top_bar_more_menu')));
        await tester.pumpAndSettle();
        final clickFinder = find.byKey(const Key('top_bar_click_button'));
        expect(clickFinder, findsOneWidget);
        await tester.tap(clickFinder);
        await tester.pumpAndSettle();

        await tester.tap(find.byKey(const Key('top_bar_more_menu')));
        await tester.pumpAndSettle();
        final quantizeFinder = find.byKey(
          const Key('top_bar_quantize_selector'),
        );
        expect(quantizeFinder, findsOneWidget);
        expect(find.text('Quantize: 1/16'), findsOneWidget);
        await tester.tap(quantizeFinder);
        await tester.pumpAndSettle();

        await tester.tap(find.byKey(const Key('top_bar_more_menu')));
        await tester.pumpAndSettle();
        expect(find.text('Quantize: 1 bar'), findsOneWidget);
        final snapFinder = find.byKey(const Key('top_bar_snap_button'));
        expect(snapFinder, findsOneWidget);
        await tester.tap(snapFinder);
        await tester.pumpAndSettle();
      },
    );

    testWidgets(
      'Group 3 Right: master meter, CPU badge, panel toggles, collab avatars + share, AI drawer, preferences',
      (WidgetTester tester) async {
        _configureViewport(tester, const Size(1920, 1080));

        final controller = TonaStudioController(
          bridge: _openIsolatedBridge(),
          webAudioDriver: _SilentWebAudioDriver(),
          initialIsPlaying: false,
        );
        addTearDown(controller.dispose);
        await controller.initialize(
          startTelemetryLoop: false,
          restoreFromDisk: false,
        );

        // Add a remote peer to verify peer avatar heads
        controller.collab.handleCollabEvent(
          PeerPresenceUpdatedBridgeEvent(<PeerPresence>[
            PeerPresence.fromJson(<String, dynamic>{
              'peer_id': 'peer_studio_live',
              'display_name': 'Live Producer',
              'color_hex': '#38BDF8',
            }),
            PeerPresence.fromJson(<String, dynamic>{
              'peer_id': 'peer_alex_drums',
              'display_name': 'Alex',
              'color_hex': '#56A88A',
              'active_instrument': 'drum_rack',
              'active_section': 'Drop',
            }),
          ]),
        );

        await tester.pumpWidget(TonaLiveStudioApp(controller: controller));
        await tester.pumpAndSettle();

        // 1. Compact stereo master meter (idle LUFS text removed from simplified top bar)
        expect(find.byKey(const Key('top_bar_master_meter')), findsOneWidget);
        expect(find.text(AppConstants.idleLufsReadout), findsNothing);
        expect(find.text('-inf LUFS'), findsNothing);

        // 2. Visible Browser, Code, Detail, Inspector, and Preferences toggles
        final browserBtn = find.byKey(
          const Key('top_bar_toggle_browser_button'),
        );
        final codeBtn = find.byKey(
          const Key('studio_toggle_code_drawer_button'),
        );
        final detailBtn = find.byKey(const Key('top_bar_toggle_detail_button'));
        final inspectorBtn = find.byKey(
          const Key('top_bar_toggle_inspector_button'),
        );
        expect(browserBtn, findsOneWidget);
        expect(codeBtn, findsOneWidget);
        expect(detailBtn, findsOneWidget);
        expect(inspectorBtn, findsOneWidget);
        expect(find.byKey(AppConstants.preferencesButtonKey), findsOneWidget);

        // Toggle code drawer
        expect(controller.codeDrawerVisible, isFalse);
        await tester.tap(codeBtn);
        await tester.pumpAndSettle();
        expect(controller.codeDrawerVisible, isTrue);

        // Toggle detail view (collapses / expands BottomDetailTray)
        expect(controller.dockingEngine.isBottomCollapsed, isFalse);
        await tester.tap(detailBtn);
        await tester.pumpAndSettle();
        expect(controller.dockingEngine.isBottomCollapsed, isTrue);
        await tester.tap(detailBtn);
        await tester.pumpAndSettle();
        expect(controller.dockingEngine.isBottomCollapsed, isFalse);

        // Toggle inspector drawer
        expect(controller.dockingEngine.isRightCollapsed, isTrue);
        await tester.tap(inspectorBtn);
        await tester.pumpAndSettle();
        expect(controller.dockingEngine.isRightCollapsed, isFalse);
        expect(
          controller.dockingEngine.activeRightDockTab,
          equals(RightDockTab.inspector),
        );

        // 3. CPU badge, Collab peer avatar head + Share button, and AI Drawer Toggle inside top_bar_more_menu
        expect(find.byKey(const Key('top_bar_cpu_badge')), findsNothing);
        await tester.tap(find.byKey(const Key('top_bar_more_menu')));
        await tester.pumpAndSettle();
        expect(find.byKey(const Key('top_bar_cpu_badge')), findsOneWidget);
        final peerAvatarFinder = find.byKey(
          const Key('top_bar_peer_avatar_peer_alex_drums'),
        );
        expect(peerAvatarFinder, findsOneWidget);
        expect(
          find.descendant(of: peerAvatarFinder, matching: find.text('A')),
          findsOneWidget,
        );

        final shareFinder = find.byKey(AppConstants.sessionHashPillKey);
        expect(shareFinder, findsOneWidget);
        expect(
          find.descendant(
            of: shareFinder,
            matching: find.byWidgetPredicate(
              (Widget w) => w is TonaSvgIcon && w.icon == TonaIcon.shareNodes,
            ),
          ),
          findsOneWidget,
        );

        final aiToggleFinder = find.byKey(
          AppConstants.toggleCoProducerButtonKey,
        );
        expect(aiToggleFinder, findsOneWidget);
      },
    );

    testWidgets(
      'Clean chrome: dead workspace preset chips, fake 2 Link Peers badge, and Touch Split bar are absent',
      (WidgetTester tester) async {
        _configureViewport(tester, const Size(1600, 900));

        final controller = TonaStudioController(
          bridge: _openIsolatedBridge(),
          webAudioDriver: _SilentWebAudioDriver(),
          initialIsPlaying: false,
        );
        addTearDown(controller.dispose);
        await controller.initialize(
          startTelemetryLoop: false,
          restoreFromDisk: false,
        );

        await tester.pumpWidget(TonaLiveStudioApp(controller: controller));
        await tester.pumpAndSettle();

        // Verify dead chips are absent
        expect(find.text('2 Link Peers'), findsNothing);
        expect(find.text('Full Studio'), findsNothing);
        expect(find.text('Live Coding'), findsNothing);
        expect(find.text('Beat Making'), findsNothing);
        expect(find.text('Mixing & Stem'), findsNothing);
        expect(find.text('Touch Split'), findsNothing);
        expect(find.text('MULTITOUCH SPLIT'), findsNothing);
        expect(find.byKey(const Key('tablet_peer_avatars_bar')), findsNothing);
      },
    );

    testWidgets(
      'Primary View Switcher Code tab, timeline H-/Fit zoom, and non-overlapping track clips',
      (WidgetTester tester) async {
        _configureViewport(tester, const Size(1600, 900));

        final controller = TonaStudioController(
          bridge: _openIsolatedBridge(),
          webAudioDriver: _SilentWebAudioDriver(),
          initialIsPlaying: false,
        );
        addTearDown(controller.dispose);
        await controller.initialize(
          startTelemetryLoop: false,
          restoreFromDisk: false,
        );

        await tester.pumpWidget(TonaLiveStudioApp(controller: controller));
        await tester.pumpAndSettle();

        // 1. Verify Code is in the primary View Switcher, H- lives in timeline overflow menu, Fit is inline
        final codeViewBtn = find.byKey(const Key('view_switcher_code'));
        final arrangeBtn = find.byKey(const Key('view_switcher_arrange'));
        final fitBtn = find.byKey(const Key('timeline_hzoom_fit_btn'));

        expect(codeViewBtn, findsOneWidget);
        expect(fitBtn, findsOneWidget);

        final hMinusBtn = find.byKey(const Key('timeline_hzoom_minus_btn'));
        expect(hMinusBtn, findsOneWidget);
        await tester.tap(hMinusBtn);
        await tester.pumpAndSettle();
        await tester.tap(fitBtn);
        await tester.pumpAndSettle();
        expect(controller.arranger.scrollStartBeat, equals(0.0));

        await tester.tap(codeViewBtn);
        await tester.pumpAndSettle();
        expect(controller.codeDrawerVisible, isTrue);

        await tester.tap(arrangeBtn);
        await tester.pumpAndSettle();
        expect(controller.codeDrawerVisible, isFalse);

        // 2. Verify clips on the same track never overlap when moved, resized, or duplicated
        final kickClips = controller.clipsForTrack('kick');
        expect(kickClips.length, greaterThanOrEqualTo(2));
        final firstId = kickClips[0].clipId;
        final secondId = kickClips[1].clipId;

        controller.moveArrangementClipToBeat(firstId, 6.0, commit: false);
        final afterRightPush = controller.clipsForTrack('kick');
        for (int i = 0; i < afterRightPush.length - 1; i++) {
          final a = afterRightPush[i];
          final b = afterRightPush[i + 1];
          expect(
            a.startBeat + a.durationBeats,
            lessThanOrEqualTo(b.startBeat + 0.001),
          );
        }

        controller.moveArrangementClipToBeat(secondId, 0.0, commit: false);
        final afterLeftClamp = controller.clipsForTrack('kick');
        for (int i = 0; i < afterLeftClamp.length - 1; i++) {
          final a = afterLeftClamp[i];
          final b = afterLeftClamp[i + 1];
          expect(
            a.startBeat + a.durationBeats,
            lessThanOrEqualTo(b.startBeat + 0.001),
          );
        }

        // 3. Verify Undo / Redo restores both local clip state and Rust jj working copy state
        final sourceBeforeEdit = controller.sourceCode;
        final initialBpmLine = 'bpm: ${controller.transport.bpm.round()}';
        final editedBpmLine = 'bpm: ${controller.transport.bpm.round() + 4}';
        expect(sourceBeforeEdit, contains(initialBpmLine));
        final editedSource = sourceBeforeEdit.replaceFirst(
          initialBpmLine,
          editedBpmLine,
        );
        controller.loadScript(editedSource, quantized: false);
        expect(controller.sourceCode, contains(editedBpmLine));

        controller.undoLastStudioAction();
        expect(controller.sourceCode, contains(initialBpmLine));

        controller.dispatchStudioEvent(const <String, dynamic>{
          'event_kind': 'redo',
        });
        expect(controller.sourceCode, contains(editedBpmLine));
        expect(
          controller.lastStatusBanner ?? '',
          isNot(contains('unknown variant')),
        );
        expect(
          controller.lastStatusBanner ?? '',
          isNot(contains('Invalid StudioBridgeRequest')),
        );
        expect(controller.studioEventLog.length, lessThanOrEqualTo(32));

        // 4. Verify copy, paste, cut, and toggle_metronome update clips and store.arrangementSlice
        controller.selectInstrument('kick');
        controller.dispatchStudioEvent(const <String, dynamic>{
          'event_kind': 'select_all',
        });
        expect(controller.arranger.activeClipId, isNotNull);
        final selectedCountBeforePaste = controller.selectedClipIds.length;
        expect(selectedCountBeforePaste, greaterThan(0));
        final countBeforePaste = controller.clipsForTrack('kick').length;
        final sliceCountBeforePaste =
            controller.store.arrangementSlice?.clips.length ?? 0;
        controller.copySelectedClips();
        expect(controller.arranger.clipboardClip, isNotNull);
        final pasteBeat = controller
            .clipsForTrack('kick')
            .fold<double>(
              0.0,
              (prev, c) =>
                  c.startBeat + c.durationBeats > prev
                      ? c.startBeat + c.durationBeats
                      : prev,
            );
        controller.pasteClipsAtBeat(pasteBeat);
        expect(
          controller.clipsForTrack('kick').length,
          equals(countBeforePaste * 2),
        );
        expect(
          controller.store.arrangementSlice?.clips.length,
          equals(sliceCountBeforePaste + selectedCountBeforePaste),
        );
        final selBeforeDel = controller.selectedClipIds.toList();
        final kickBeforeDel =
            controller
                .clipsForTrack('kick')
                .map((c) => '${c.clipId}@${c.startBeat}')
                .toList();
        controller.deleteSelectedClips();
        expect(
          controller.clipsForTrack('kick').length,
          equals(countBeforePaste),
          reason:
              'selBeforeDel=$selBeforeDel kickBeforeDel=$kickBeforeDel kickAfterDel=${controller.clipsForTrack('kick').map((c) => '${c.clipId}@${c.startBeat}').toList()} banner=${controller.lastStatusBanner}',
        );
        expect(
          controller.store.arrangementSlice?.clips.length,
          equals(sliceCountBeforePaste),
        );
        controller.dispatchStudioEvent(const <String, dynamic>{
          'event_kind': 'toggle_metronome',
          'enabled': true,
        });
        expect(controller.preferences.warp.metronomeVolumeDb, equals(-6.0));

        // 5. Verify Tablet (820x1180) keeps LeftCollapsibleBrowser closed at boot and opens it when toggled
        tester.view.physicalSize = const Size(820, 1180);
        await tester.pumpAndSettle();
        expect(find.byType(LeftCollapsibleBrowser), findsNothing);
        controller.dockingEngine.toggleTabletLeftOpen();
        await tester.pumpAndSettle();
        expect(find.byType(LeftCollapsibleBrowser), findsOneWidget);
        controller.dockingEngine.toggleTabletLeftOpen();
        await tester.pumpAndSettle();
        expect(find.byType(LeftCollapsibleBrowser), findsNothing);
      },
    );

    testWidgets(
      'Gate R (M11.1): 1280px desktop shows visible project title, quantize, snap, LUFS text, view labels, non-destructive quantize selector, and dynamic time-signature position',
      (WidgetTester tester) async {
        _configureViewport(tester, const Size(1280, 900));

        final controller = TonaStudioController(
          bridge: _openIsolatedBridge(),
          webAudioDriver: _SilentWebAudioDriver(),
          initialIsPlaying: false,
        );
        addTearDown(controller.dispose);
        await controller.initialize(
          startTelemetryLoop: false,
          restoreFromDisk: false,
        );

        await tester.pumpWidget(TonaLiveStudioApp(controller: controller));
        await tester.pumpAndSettle();

        // Zero SizedBox.shrink hiding on 1280px desktop; compact stereo meter replaces idle LUFS readout
        expect(
          tester.getSize(find.byKey(const Key('top_bar_project_title'))).width,
          greaterThan(0.0),
        );
        expect(
          tester.getSize(find.byKey(const Key('top_bar_master_meter'))).width,
          greaterThan(0.0),
        );
        expect(find.text(AppConstants.idleLufsReadout), findsNothing);

        // Primary view switcher renders visible text labels for Arrange | Live | Mix | Video,
        // while Code sits in its own separated split-pane toggle beside it.
        for (final label in const <String>['Arrange', 'Live', 'Mix', 'Video']) {
          final labelFinder = find.descendant(
            of: find.byKey(const Key('top_bar_view_switcher')),
            matching: find.text(label),
          );
          expect(labelFinder, findsOneWidget);
          expect(tester.getSize(labelFinder).width, greaterThan(0.0));
        }
        final codeLabelFinder = find.descendant(
          of: find.byKey(const Key('top_bar_code_toggle')),
          matching: find.text('Code'),
        );
        expect(codeLabelFinder, findsOneWidget);
        expect(tester.getSize(codeLabelFinder).width, greaterThan(0.0));

        // Dynamic time signature position formatting (3/4 -> 3 beats per bar)
        controller.setTimeSignature('3/4');
        controller.seekToBeat(3.0);
        await tester.pump();
        expect(
          find.descendant(
            of: find.byKey(const Key('top_bar_position_readout')),
            matching: find.text('2.1.1'),
          ),
          findsOneWidget,
        );

        // M12.1: top_bar_root_scale_field inside top_bar_more_menu cycles project scale in .tona source
        final scaleBefore = controller.lens.scale;
        await tester.tap(find.byKey(const Key('top_bar_more_menu')));
        await tester.pumpAndSettle();
        await tester.tap(find.byKey(const Key('top_bar_root_scale_field')));
        await tester.pumpAndSettle();
        expect(controller.lens.scale, isNot(equals(scaleBefore)));
        expect(controller.sourceCode, contains('scale: #major'));

        // Clicking quantize selector inside top_bar_more_menu cycles quantize setting without destructively quantizing track notes
        await tester.tap(find.byKey(const Key('top_bar_more_menu')));
        await tester.pumpAndSettle();
        expect(
          tester
              .getSize(find.byKey(const Key('top_bar_quantize_selector')))
              .width,
          greaterThan(0.0),
        );
        expect(
          tester.getSize(find.byKey(const Key('top_bar_snap_button'))).width,
          greaterThan(0.0),
        );
        final quantizeEventsBefore =
            controller.studioEventLog
                .where(
                  (Map<String, dynamic> e) =>
                      e['event_kind'] == 'quantize_notes',
                )
                .length;
        await tester.tap(find.byKey(const Key('top_bar_quantize_selector')));
        await tester.pumpAndSettle();
        expect(
          controller.studioEventLog
              .where(
                (Map<String, dynamic> e) => e['event_kind'] == 'quantize_notes',
              )
              .length,
          equals(quantizeEventsBefore),
        );
        expect(controller.live.quantizeDivision, equals('1 bar'));
      },
    );
  });
}
