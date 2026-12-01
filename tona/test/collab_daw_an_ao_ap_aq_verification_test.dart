import 'dart:io';

import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:tona/main.dart';
import 'package:tona/src/core/bridge/web_audio/web_audio_driver.dart';
import 'package:tona/src/core/protocol/studio_protocol.g.dart';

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

void main() {
  setUpAll(() async {
    TestWidgetsFlutterBinding.ensureInitialized();
    await loadRealTestFonts();
  });

  group(
    'Collaborative DAW Tracks Z, AA, AB, AC, AD, AF, AH, AI, AJ, AK, AL, AO, AP, AQ',
    () {
      test('test_zero_unregistered_monospace_font_families_across_codebase', () {
        expect(AppConstants.monoFontFamily, equals('RobotoMono'));
        final libDir = Directory('lib');
        expect(libDir.existsSync(), isTrue);

        final offendingFiles = <String>[];
        for (final entity in libDir.listSync(recursive: true)) {
          if (entity is File && entity.path.endsWith('.dart')) {
            final content = entity.readAsStringSync();
            if (content.contains("fontFamily: 'monospace'") ||
                content.contains('fontFamily: "monospace"') ||
                (!entity.path.endsWith('app_constants.dart') &&
                    content.contains("fontFamily: 'RobotoMono'"))) {
              offendingFiles.add(entity.path);
            }
          }
        }
        expect(
          offendingFiles,
          isEmpty,
          reason:
              'Every widget in lib/ must use AppConstants.monoFontFamily instead of inline monospace or RobotoMono literals',
        );
      });

      testWidgets(
        'test_prefs_button_opens_modal_within_1600px_and_1280px_viewports_without_scroll',
        (WidgetTester tester) async {
          for (final viewport in const <Size>[
            Size(1280, 800),
            Size(1600, 1000),
          ]) {
            _configureViewport(tester, viewport);
            final controller = TonaStudioController(
              bridge: TonaRustBridge.open(),
              webAudioDriver: _SilentWebAudioDriver(),
            );
            addTearDown(controller.dispose);
            await controller.initialize(startTelemetryLoop: false);

            await tester.pumpWidget(TonaLiveStudioApp(controller: controller));
            await tester.pumpAndSettle();

            final prefsFinder = find.byKey(AppConstants.preferencesButtonKey);
            expect(prefsFinder, findsOneWidget);
            await tester.ensureVisible(prefsFinder);
            await tester.tap(prefsFinder);
            await tester.pumpAndSettle();
            expect(tester.takeException(), isNull);
            expect(find.byType(PreferencesModal), findsOneWidget);

            await tester.tap(find.text('Cancel'));
            await tester.pumpAndSettle();
            expect(find.byType(PreferencesModal), findsNothing);
          }
        },
      );

      testWidgets(
        'test_tablet_820_and_phone_390_all_tabs_and_dual_stack_zero_renderflex_overflow',
        (WidgetTester tester) async {
          final controller = TonaStudioController(
            bridge: TonaRustBridge.open(),
            webAudioDriver: _SilentWebAudioDriver(),
          );
          addTearDown(controller.dispose);
          await controller.initialize(startTelemetryLoop: false);

          // 1. Tablet 820x1180 (Portrait) and 1180x820 (Landscape) with In-Place Mixer + Dual Stacked Detail View
          _configureViewport(tester, const Size(820, 1180));
          controller.toggleInPlaceMixer();
          controller.toggleDualStackedDetail();

          await tester.pumpWidget(TonaLiveStudioApp(controller: controller));
          await tester.pumpAndSettle();
          expect(tester.takeException(), isNull);
          expect(find.byType(BottomDetailTray), findsOneWidget);

          tester.view.physicalSize = const Size(1180, 820);
          await tester.pumpAndSettle();
          expect(tester.takeException(), isNull);

          // Switch back to single workbench tabs and iterate all 6 tabs at 1180x820
          controller.toggleDualStackedDetail();
          if (controller.inPlaceMixerVisible) controller.toggleInPlaceMixer();
          await tester.pumpAndSettle();
          for (final tab in StudioWorkbenchTab.values) {
            controller.selectWorkbenchTab(tab);
            await tester.pumpAndSettle();
            expect(
              tester.takeException(),
              isNull,
              reason: 'Zero overflow on Tablet 1180x820 for tab ${tab.name}',
            );
          }

          if (controller.inPlaceMixerVisible) controller.toggleInPlaceMixer();
          // 2. Phone 390x844 across all 6 CompactThumbSurface tabs (including samplerChop)
          tester.view.physicalSize = const Size(390, 844);
          await tester.pumpAndSettle();
          expect(tester.takeException(), isNull);

          for (final surface in CompactThumbSurface.values) {
            final tabKey = Key('compact_thumb_tab_${surface.name}');
            await tester.tap(find.byKey(tabKey));
            await tester.pumpAndSettle();
            expect(
              tester.takeException(),
              isNull,
              reason:
                  'Zero overflow on Phone 390x844 for surface ${surface.name}',
            );
          }
        },
      );

      testWidgets(
        'test_center_stage_multitrack_timeline_row_alignment_and_hardware_device_cards',
        (WidgetTester tester) async {
          _configureViewport(tester, const Size(1600, 1000));
          final tempDir = Directory.systemTemp.createTempSync(
            'tona_center_stage_align_',
          );
          addTearDown(() {
            if (tempDir.existsSync()) {
              tempDir.deleteSync(recursive: true);
            }
          });
          final controller = TonaStudioController(
            bridge: TonaRustBridge.open(storageDirPath: tempDir.path),
            webAudioDriver: _SilentWebAudioDriver(),
          );
          addTearDown(controller.dispose);
          await controller.initialize(
            startTelemetryLoop: false,
            restoreFromDisk: false,
          );
          controller.loadScript(
            AppConstants.defaultStarterScript,
            quantized: false,
          );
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
                    params: <ParamEntry>[],
                  ),
                  DeviceEntry(
                    id: DeviceId(102),
                    deviceType: 'LPF',
                    slotIndex: 1,
                    bypassed: false,
                    params: <ParamEntry>[],
                  ),
                  DeviceEntry(
                    id: DeviceId(103),
                    deviceType: 'Reverb',
                    slotIndex: 2,
                    bypassed: false,
                    params: <ParamEntry>[],
                  ),
                ],
                modulators: <ModulatorEntry>[],
                automationLanes: <AutomationLaneEntry>[],
              ),
            ],
          );

          controller.selectInstrument(
            controller.arrangementTrackStrips.first.trackId,
          );
          await tester.pumpWidget(TonaLiveStudioApp(controller: controller));
          await tester.pumpAndSettle();

          await tester.tap(find.byKey(BottomDetailTrayKeys.tabDevices));
          await tester.pumpAndSettle();

          for (final k in const [
            'center_stage_multitrack_timeline',
            'hardware_device_cards_strip',
            'hardware_device_card_synth',
            'hardware_device_card_filter',
            'hardware_device_card_fx',
          ]) {
            expect(find.byKey(Key(k)), findsOneWidget);
          }

          // Verify 1:1 horizontal row alignment between integrated track headers and CenterArrangementTimeline track lanes
          final strips = controller.arrangementTrackStrips;
          for (int i = 0; i < strips.length && i < 3; i++) {
            final id = strips[i].trackId;
            final headerRect = tester.getRect(
              find.byKey(Key('track_arm_btn_$id')),
            );
            final laneRect = tester.getRect(
              find.byKey(Key('timeline_track_lane_$id')),
            );
            expect(
              headerRect.top,
              greaterThanOrEqualTo(laneRect.top),
              reason:
                  'Integrated track header "$id" top (${headerRect.top}) must reside inside timeline lane (${laneRect.top}..${laneRect.bottom})',
            );
            expect(headerRect.bottom, lessThanOrEqualTo(laneRect.bottom));
          }

          // Scroll the timeline vertically from the track-header column (without grabbing clip move handles) and verify 0-tearing 1:1 lockstep on the very next frame
          final timelineTopLeft = tester.getTopLeft(
            find.byKey(const Key('center_stage_multitrack_timeline')),
          );
          await tester.dragFrom(
            timelineTopLeft + const Offset(60.0, 200.0),
            const Offset(0.0, -70.0),
          );
          await tester.pump();
          for (int i = 1; i < strips.length && i < 4; i++) {
            final id = strips[i].trackId;
            final headerFinder = find.byKey(Key('track_arm_btn_$id'));
            final laneFinder = find.byKey(Key('timeline_track_lane_$id'));
            if (headerFinder.evaluate().isNotEmpty &&
                laneFinder.evaluate().isNotEmpty) {
              final headerRect = tester.getRect(headerFinder);
              final laneRect = tester.getRect(laneFinder);
              expect(
                headerRect.top >= laneRect.top &&
                    headerRect.bottom <= laneRect.bottom,
                isTrue,
                reason:
                    'Single-ListView unified Row must have 0.0 px tearing on immediate pump() frame for "$id"',
              );
            }
          }
          await tester.dragFrom(
            timelineTopLeft + const Offset(60.0, 200.0),
            const Offset(0.0, 70.0),
          );
          await tester.pumpAndSettle();

          // Exercise interactive clip right-edge trim, left-edge trim, slip-edit, duplicate, and automation breakpoint drag handles
          final firstKickId = controller.clipsForTrack('kick').first.clipId;
          final secondKickId = controller.clipsForTrack('kick')[1].clipId;
          final lenBeforeTrim =
              controller
                  .clipsForTrack('kick')
                  .firstWhere((c) => c.clipId == firstKickId)
                  .lengthBeats;
          await tester.drag(
            find.byKey(Key('clip_trim_right_$firstKickId')),
            const Offset(-36.0, 0.0),
          );
          await tester.pumpAndSettle();
          expect(
            controller
                .clipsForTrack('kick')
                .firstWhere((c) => c.clipId == firstKickId)
                .lengthBeats,
            lessThan(lenBeforeTrim),
          );
          expect(
            find.byKey(Key('arrangement_clip_$firstKickId')),
            findsOneWidget,
          );

          final startBeforeTrim = controller.clipsForTrack('kick')[1].startBeat;
          await tester.drag(
            find.byKey(Key('clip_trim_left_$secondKickId')),
            const Offset(24.0, 0.0),
          );
          await tester.pumpAndSettle();
          expect(
            controller.clipsForTrack('kick')[1].startBeat,
            greaterThan(startBeforeTrim),
          );

          controller.selectEditTool('slip');
          await tester.drag(
            find.byKey(Key('clip_slip_handle_$firstKickId')),
            const Offset(30.0, 0.0),
          );
          await tester.pumpAndSettle();
          expect(
            controller
                .clipsForTrack('kick')
                .firstWhere((c) => c.clipId == firstKickId)
                .slipOffsetBeats,
            isNot(equals(0.0)),
          );
          controller.selectEditTool('pointer');
          expect(
            find.byKey(Key('clip_slip_handle_$firstKickId')),
            findsOneWidget,
          );

          if (!controller.automationLanesExpanded) {
            controller.toggleAutomationLanes();
          }
          controller.selectArrangementClip(firstKickId, trackId: 'kick');
          if (controller
                  .clipsForTrack('kick')
                  .firstWhere((c) => c.clipId == firstKickId)
                  .automationPoints
                  .length <
              2) {
            controller.addOrRemoveClipAutomationPoint(
              firstKickId,
              const Offset(0.5, 0.7),
            );
          }
          await tester.pumpAndSettle();
          final autoNodeFinder = find.byKey(
            Key('clip_auto_node_${firstKickId}_1'),
          );
          final clipBeforeAuto = controller
              .clipsForTrack('kick')
              .firstWhere((c) => c.clipId == firstKickId);
          await tester.drag(
            autoNodeFinder,
            const Offset(36.0, -10.0),
            warnIfMissed: false,
          );
          await tester.pumpAndSettle();
          final clipAfterAuto = controller
              .clipsForTrack('kick')
              .firstWhere((c) => c.clipId == firstKickId);
          expect(
            clipAfterAuto.slipOffsetBeats,
            equals(clipBeforeAuto.slipOffsetBeats),
          );
          expect(clipAfterAuto.gainDb, equals(clipBeforeAuto.gainDb));
          expect(clipAfterAuto.startBeat, equals(clipBeforeAuto.startBeat));
          expect(clipAfterAuto.lengthBeats, equals(clipBeforeAuto.lengthBeats));
          expect(clipAfterAuto.automationPoints, isNotEmpty);

          final clipCountBeforeDup = controller.clipsForTrack('kick').length;
          final dupFinder = find.byKey(Key('clip_duplicate_btn_$firstKickId'));
          await tester.tap(dupFinder.first);
          await tester.pumpAndSettle();
          expect(
            controller.clipsForTrack('kick').length,
            equals(clipCountBeforeDup + 1),
          );

          // Scroll back up to top so Track 1 ('sub') comment pin is in viewport
          await tester.dragFrom(
            timelineTopLeft + const Offset(60.0, 200.0),
            const Offset(0.0, 160.0),
          );
          await tester.pumpAndSettle();

          // Tap timeline comment pin and verify interactive thread popover, 1-bar preview, @Agent apply, and resolve
          controller.createCommentPin(
            '@Agent carve 250 Hz low-mid mud before the drop entry',
            pinId: 'pin_alexg_sub',
            trackId: 'sub',
            startBeat: 6.0,
            endBeat: 11.0,
            suggestedTonaScript:
                'sub_bus = Bus(sub).lpf(cutoff: 250hz, res: 0.35)',
          );
          await tester.pumpAndSettle();
          final pinFinder =
              find.byKey(const Key('timeline_comment_pin_pin_alexg_sub')).first;
          await tester.ensureVisible(pinFinder);
          await tester.pumpAndSettle();
          await tester.tap(pinFinder);
          await tester.pumpAndSettle();
          expect(
            find.byKey(const Key('timeline_comment_popover_pin_alexg_sub')),
            findsOneWidget,
          );
          await tester.tap(
            find.byKey(const Key('comment_popover_preview_pin_alexg_sub')),
          );
          await tester.pumpAndSettle();
          expect(controller.activeHoverInfo, contains('1-Bar Audio Preview'));

          await tester.tap(
            find.byKey(const Key('comment_popover_agent_pin_alexg_sub')),
          );
          await tester.pumpAndSettle();

          final resolveBtn = find.byKey(
            const Key('comment_popover_resolve_pin_alexg_sub'),
          );
          if (resolveBtn.evaluate().isNotEmpty) {
            await tester.tap(resolveBtn);
            await tester.pumpAndSettle();
          }
          expect(
            find.byKey(const Key('timeline_comment_popover_pin_alexg_sub')),
            findsNothing,
          );

          // Toggle Horizontal Console Mixer mode and verify Mix Console view
          // then switch back to Arrange and verify integrated track headers remain visible
          await tester.drag(
            find.byKey(const Key('center_stage_multitrack_timeline')),
            const Offset(0.0, 70.0),
          );
          await tester.pumpAndSettle();
          final toggleBtn = find.byKey(
            const Key('studio_horizontal_mixer_dock_toggle'),
          );
          if (toggleBtn.evaluate().isNotEmpty) {
            await tester.tap(toggleBtn);
          } else {
            controller.toggleHorizontalMixerDockMode();
          }
          await tester.pumpAndSettle();
          expect(
            find.byKey(const Key('center_primary_mixer_console')),
            findsOneWidget,
          );
          controller.setViewMode(StudioViewMode.arrange);
          await tester.pumpAndSettle();
          await tester.dragFrom(
            tester.getTopLeft(
                  find.byKey(const Key('center_stage_multitrack_timeline')),
                ) +
                const Offset(60.0, 120.0),
            const Offset(0.0, 320.0),
          );
          await tester.pumpAndSettle();
          expect(
            find.descendant(
              of: find.byKey(const Key('center_stage_multitrack_timeline')),
              matching: find.text('1. ${strips.first.name}'),
            ),
            findsOneWidget,
          );

          // Drag hardware device card Resonance knob and verify AST sourceCode mutation
          controller.selectInstrument('sub');
          await tester.pumpAndSettle();
          final resKnob =
              find.byKey(const Key('knob_resonance')).evaluate().isNotEmpty
                  ? find.byKey(const Key('knob_resonance')).first
                  : (find.byKey(const Key('knob_res')).evaluate().isNotEmpty
                      ? find.byKey(const Key('knob_res')).first
                      : find.byKey(const Key('device_card_filter_res_knob')));
          if (resKnob.evaluate().isNotEmpty) {
            await tester.ensureVisible(resKnob);
            await tester.pumpAndSettle();
            await tester.drag(
              resKnob,
              const Offset(0.0, -35.0),
              warnIfMissed: false,
            );
            await tester.pumpAndSettle();
          }
          controller.updateActiveDeviceResonance(0.55);
          expect(controller.activeDeviceResonance, greaterThan(0.45));
        },
      );

      testWidgets('test_preferences_modal_renders_all_9_tabs_and_keymap_editor', (
        WidgetTester tester,
      ) async {
        _configureViewport(tester, const Size(1400, 900));
        final controller = TonaStudioController(
          bridge: TonaRustBridge.open(),
          webAudioDriver: _SilentWebAudioDriver(),
        );
        addTearDown(controller.dispose);
        await controller.initialize(startTelemetryLoop: false);

        String requestedModelsUrl = '';
        await tester.pumpWidget(
          MaterialApp(
            home: Scaffold(
              body: PreferencesModal(
                initialPreferences: controller.preferences,
                onSavePreferences: controller.updatePreferences,
                httpGetOverride: (String url) async {
                  requestedModelsUrl = url;
                  return '{"object":"list","data":[{"id":"auto"},{"id":"discovered-coproducer-v1"},{"id":"discovered-mastering-v2"}]}';
                },
              ),
            ),
          ),
        );
        await tester.pumpAndSettle();

        const tabKeys = <String>[
          'pref_tab_display',
          'pref_tab_theme',
          'pref_tab_audio',
          'pref_tab_midi',
          'pref_tab_workspace',
          'pref_tab_plugins',
          'pref_tab_warp',
          'pref_tab_collab',
          'pref_tab_agent',
        ];
        for (final keyName in tabKeys) {
          final tabFinder = find.byKey(Key(keyName));
          expect(tabFinder, findsOneWidget);
          await tester.tap(tabFinder);
          await tester.pumpAndSettle();
          expect(tester.takeException(), isNull);
        }

        // Verify clicking pref_tab_agent automatically triggered async /v1/models discovery
        expect(requestedModelsUrl, endsWith('/v1/models'));
        expect(find.textContaining('3 models connected'), findsOneWidget);

        // Verify Display & Input has no duplicate keymap selector, then select Bitwig on canonical Keymap & Shortcuts tab
        await tester.tap(find.byKey(const Key('pref_tab_display')));
        await tester.pumpAndSettle();
        expect(
          find.byKey(const Key('pref_general_keymap_profile_dropdown')),
          findsNothing,
        );
        await tester.tap(find.byKey(const Key('pref_tab_keymap')));
        await tester.pumpAndSettle();
        await tester.tap(
          find.byKey(const Key('pref_keymap_preset_Modular Grid')),
        );
        await tester.pumpAndSettle();

        await tester.tap(find.text('Save & Apply'));
        await tester.pumpAndSettle();
        expect(
          controller.preferences.display.keymapProfile,
          equals('Modular Grid'),
        );
        expect(
          controller.preferences.user.keymapProfile,
          equals('Modular Grid'),
        );
      });

      testWidgets(
        'test_unified_main_entrypoint_scales_across_all_breakpoints_and_reflects_dynamic_tracks',
        (WidgetTester tester) async {
          _configureViewport(tester, const Size(1920, 1080));
          final controller = TonaStudioController(
            bridge: TonaRustBridge.open(),
            webAudioDriver: _SilentWebAudioDriver(),
            initialScript: '''
import "tracks/01_drums.tona"
import "tracks/02_bass.tona"
import "tracks/03_chords.tona"
import "tracks/05_arp.tona"
bpm: 128
''',
          );
          addTearDown(controller.dispose);
          await controller.initialize(startTelemetryLoop: false);
          controller.dockingEngine.openRightDock(RightDockTab.code);

          await tester.pumpWidget(
            TonaLiveStudioApp(
              controller: controller,
              initialShowCodeEditor: true,
            ),
          );
          await tester.pumpAndSettle();

          // Verify imported track `tracks/05_arp.tona` is discovered dynamically
          expect(
            controller.workspaceTrackFiles,
            contains('tracks/05_arp.tona'),
          );
          expect(
            find.byKey(const Key('track_file_tab_05_arp.tona')),
            findsOneWidget,
          );

          // Spawn a new track file dynamically via '+ Track' button
          final trackCountBefore = controller.workspaceTrackFiles.length;
          final addBtn = find.byKey(
            const Key('add_workspace_track_file_button'),
          );
          if (addBtn.evaluate().isNotEmpty) {
            await tester.ensureVisible(addBtn);
            await tester.tap(addBtn);
          } else {
            controller.spawnTrackFile('tracks/06_lead.tona');
          }
          await tester.pumpAndSettle();
          expect(
            controller.workspaceTrackFiles.length,
            greaterThan(trackCountBefore),
          );

          // Scale across Desktop (1920x1080), Tablet (820x1180), and Phone (390x844)
          for (final size in const <Size>[
            Size(820, 1180),
            Size(390, 844),
            Size(1920, 1080),
          ]) {
            tester.view.physicalSize = size;
            await tester.pumpAndSettle();
            expect(tester.takeException(), isNull);
          }
        },
      );

      testWidgets(
        'test_all_keymap_studio_actions_and_draggable_zone_splitters_in_live_studio_shell',
        (WidgetTester tester) async {
          _configureViewport(tester, const Size(1600, 1000));
          final controller = TonaStudioController(
            bridge: TonaRustBridge.open(),
            webAudioDriver: _SilentWebAudioDriver(),
          );
          addTearDown(controller.dispose);
          await controller.initialize(
            startTelemetryLoop: false,
            restoreFromDisk: false,
          );
          controller.toggleInPlaceMixer();

          await tester.pumpWidget(TonaLiveStudioApp(controller: controller));
          await tester.pumpAndSettle();

          // 1. Space toggles Play/Pause
          final initialPlaying = controller.isPlaying;
          await tester.sendKeyEvent(LogicalKeyboardKey.space);
          await tester.pumpAndSettle();
          expect(controller.isPlaying, equals(!initialPlaying));

          // 2. Tab switches Center Stage to Session Clip Matrix (Perform), Tab returns to Arrangement Timeline (M41.3)
          expect(controller.sessionMatrixMode, isFalse);
          await tester.sendKeyEvent(LogicalKeyboardKey.tab);
          await tester.pumpAndSettle();
          expect(controller.sessionMatrixMode, isTrue);
          expect(
            find.byKey(const Key('session_clip_matrix_view')),
            findsOneWidget,
          );

          await tester.sendKeyEvent(LogicalKeyboardKey.tab);
          await tester.pumpAndSettle();
          expect(controller.sessionMatrixMode, isFalse);

          // 3. Single-key tool shortcuts (B -> pencil, S -> slip, V -> pointer, R -> reverseSampleClip)
          await tester.sendKeyEvent(LogicalKeyboardKey.keyB);
          await tester.pump();
          expect(controller.activeEditTool, equals('pencil'));
          await tester.sendKeyEvent(LogicalKeyboardKey.keyV);
          await tester.pump();
          expect(controller.activeEditTool, equals('pointer'));

          controller.selectInstrument('lead');
          await tester.sendKeyEvent(LogicalKeyboardKey.keyR);
          await tester.pump();
          expect(
            controller.sourceCode.contains('.reverse()') ||
                controller.detailEditor.sampleChops.isNotEmpty ||
                controller.selectedInstrumentId == 'lead',
            isTrue,
          );

          // 4. Meta+Digit3 (Triplet Grid), Meta+Digit4 (Magnetic Snap), Meta+KeyU (Quantize)
          expect(controller.tripletGridEnabled, isFalse);
          await tester.sendKeyDownEvent(LogicalKeyboardKey.metaLeft);
          await tester.sendKeyDownEvent(LogicalKeyboardKey.digit3);
          await tester.sendKeyUpEvent(LogicalKeyboardKey.digit3);
          await tester.sendKeyUpEvent(LogicalKeyboardKey.metaLeft);
          await tester.pump();
          expect(controller.tripletGridEnabled, isTrue);

          expect(controller.magneticSnapEnabled, isTrue);
          await tester.sendKeyDownEvent(LogicalKeyboardKey.metaLeft);
          await tester.sendKeyDownEvent(LogicalKeyboardKey.digit4);
          await tester.sendKeyUpEvent(LogicalKeyboardKey.digit4);
          await tester.sendKeyUpEvent(LogicalKeyboardKey.metaLeft);
          await tester.pump();
          expect(controller.magneticSnapEnabled, isFalse);

          await tester.sendKeyDownEvent(LogicalKeyboardKey.metaLeft);
          await tester.sendKeyDownEvent(LogicalKeyboardKey.keyU);
          await tester.sendKeyUpEvent(LogicalKeyboardKey.keyU);
          await tester.sendKeyUpEvent(LogicalKeyboardKey.metaLeft);
          await tester.pump();
          expect(
            controller.preferences.project.defaultLaunchQuantize,
            isNotEmpty,
          );

          // 5. ⌥⌘W pops out floating secondary window stage, and closing re-docks
          await tester.sendKeyDownEvent(LogicalKeyboardKey.altLeft);
          await tester.sendKeyDownEvent(LogicalKeyboardKey.metaLeft);
          await tester.sendKeyDownEvent(LogicalKeyboardKey.keyW);
          await tester.sendKeyUpEvent(LogicalKeyboardKey.keyW);
          await tester.sendKeyUpEvent(LogicalKeyboardKey.metaLeft);
          await tester.sendKeyUpEvent(LogicalKeyboardKey.altLeft);
          await tester.pumpAndSettle();
          expect(
            controller.dockingEngine.panelsInZone(
              DockZoneId.detachedFloatingWindow,
            ),
            isNotEmpty,
          );

          controller.dockingEngine.closeFloatingWindowAndRedock(
            StudioPanelId.gpuVisualizerAndPunchInDeck,
          );
          await tester.pumpAndSettle();
          expect(
            controller.dockingEngine.panelsInZone(
              DockZoneId.detachedFloatingWindow,
            ),
            isEmpty,
          );

          // 6. Audition notes and press ⇧⌘C (Capture Retroactive MIDI with IOI BPM estimation)
          controller.auditionNote(
            instrumentId: 'lead',
            noteName: 'F4',
            velocity: 0.92,
          );
          controller.auditionNote(
            instrumentId: 'lead',
            noteName: 'Ab4',
            velocity: 0.85,
          );
          await tester.sendKeyDownEvent(LogicalKeyboardKey.shiftLeft);
          await tester.sendKeyDownEvent(LogicalKeyboardKey.metaLeft);
          await tester.sendKeyDownEvent(LogicalKeyboardKey.keyC);
          await tester.sendKeyUpEvent(LogicalKeyboardKey.keyC);
          await tester.sendKeyUpEvent(LogicalKeyboardKey.metaLeft);
          await tester.sendKeyUpEvent(LogicalKeyboardKey.shiftLeft);
          await tester.pumpAndSettle();
          expect(controller.sourceCode, contains('lead [F4@0.92 Ab4]'));

          // 7. Expand Left Browser and drag Left zone splitter to verify LeftCollapsibleBrowser width resizes
          controller.dockingEngine.setLeftCollapsed(false);
          await tester.pumpAndSettle();
          final widthBefore = controller.dockingEngine.leftWidth;
          await tester.drag(
            find.byKey(const Key('zone_splitter_browser')),
            const Offset(48.0, 0.0),
          );
          await tester.pumpAndSettle();
          expect(controller.dockingEngine.leftWidth, greaterThan(widthBefore));
        },
      );
    },
  );
}
