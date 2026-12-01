import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:tona/src/core/bridge/tona_rust_bridge.dart';
import 'package:tona/src/core/constants/app_constants.dart';
import 'package:tona/src/core/models/studio_collab_models.dart';
import 'package:tona/src/features/editor/tona_code_editor_panel.dart';
import 'package:tona/src/features/preferences/theme_manager.dart';
import 'package:tona/src/features/studio/adaptive_studio_viewport.dart';
import 'package:tona/src/features/studio/live_studio_app_shell.dart';

import 'test_font_loader.dart';
import 'm40_7_visual_craft_brand_free_and_responsive_test_harness.dart';

void main() {
  setUpAll(() async {
    TestWidgetsFlutterBinding.ensureInitialized();
    await loadRealTestFonts();
  });

  group('M40.7 — Visual Craft, Brand-Free Labels & Responsive Perfection', () {
    testWidgets(
      '4. Mounted TonaLiveStudioApp (1440x900 Dark & Daylight): borderless surfaces, monochrome idle states, clean EQ labels, deduplicated More & Semantics, and >= 24px targets',
      (WidgetTester tester) async {
        final semanticsHandle = tester.ensureSemantics();
        await configureViewport(tester, const Size(1440, 900));
        final controller = await createController('desktop_1440');

        await tester.pumpWidget(
          TonaLiveStudioApp(
            controller: controller,
            initialShowCodeEditor: false,
          ),
        );
        await settleUi(tester);
        expect(tester.takeException(), isNull);

        for (final themeMode in <StudioThemeMode>[
          StudioThemeMode.nordicObsidian,
          StudioThemeMode.abletonLight,
        ]) {
          controller.setTheme(themeMode);
          await settleUi(tester);
          expect(tester.takeException(), isNull);
          final theme = controller.themeManager.theme;

          // Verify top-bar borderless clusters, >= 24px targets, and unique button semantics.
          expect(
            isBorderless(
              boxDecorationOf(tester, const Key('top_bar_view_switcher')),
            ),
            isTrue,
          );
          expect(
            isBorderless(
              boxDecorationOf(tester, const Key('top_bar_transport_cluster')),
            ),
            isTrue,
          );
          final topBarButtons = <Key>[
            const Key('top_bar_projects_button'),
            const Key('view_switcher_arrange'),
            const Key('view_switcher_live'),
            const Key('view_switcher_mix'),
            const Key('view_switcher_code'),
            AppConstants.playPauseButtonKey,
            AppConstants.stopButtonKey,
            const Key('top_bar_record_button'),
            const Key('top_bar_loop_button'),
            const Key('top_bar_toggle_browser_button'),
            const Key('top_bar_export_button'),
            const Key('top_bar_more_menu'),
          ];
          expect(
            find.byKey(const Key('top_bar_recording_controls')),
            findsNothing,
          );
          expect(find.byKey(const Key('top_bar_cpu_meter_pill')), findsNothing);
          expect(find.byKey(const Key('top_bar_lufs_readout')), findsNothing);
          final seenSemantics = <String>{};
          for (final key in topBarButtons) {
            final rect = tester.getRect(find.byKey(key));
            expect(
              rect.width,
              greaterThanOrEqualTo(24.0),
              reason: '$key width < 24px in ${themeMode.name}',
            );
            expect(
              rect.height,
              greaterThanOrEqualTo(24.0),
              reason: '$key height < 24px in ${themeMode.name}',
            );
            expect(
              rect.left,
              greaterThanOrEqualTo(0.0),
              reason: '$key clipped left in ${themeMode.name}',
            );
            expect(
              rect.right,
              lessThanOrEqualTo(1440.0),
              reason: '$key clipped right in ${themeMode.name}',
            );
            final sem = tester.getSemantics(find.byKey(key));
            if (sem.label.isNotEmpty) {
              expect(
                sem.label.contains('\n'),
                isFalse,
                reason: '$key has stacked duplicate semantics: "${sem.label}"',
              );
              expect(
                seenSemantics.add(sem.label),
                isTrue,
                reason: 'Duplicate top-bar Semantics label: "${sem.label}"',
              );
            }
          }

          // Unselected view switcher tabs are strictly monochrome.
          for (final idleViewKey in <Key>[
            const Key('view_switcher_live'),
            const Key('view_switcher_mix'),
            const Key('view_switcher_code'),
          ]) {
            final label = tester.widget<Text>(
              find.descendant(
                of: find.byKey(idleViewKey),
                matching: find.byType(Text),
              ),
            );
            expect(label.style?.color, equals(theme.secondaryText));
          }

          // Desktop More menu hosts secondary controls cleanly while omitting live launcher and latency comp.
          await tester.tap(find.byKey(const Key('top_bar_more_menu')));
          await settleUi(tester);
          expect(
            find.byKey(const Key('top_bar_more_live_launcher')),
            findsNothing,
          );
          expect(
            find.byKey(const Key('top_bar_more_latency_comp_toggle')),
            findsNothing,
          );
          expect(
            find.byKey(const Key('top_bar_more_projects_manager')),
            findsOneWidget,
          );
          expect(
            find.byKey(const Key('top_bar_more_monitor_toggle')),
            findsOneWidget,
          );
          expect(
            find.byKey(const Key('top_bar_more_count_in_toggle')),
            findsOneWidget,
          );
          expect(
            find.byKey(const Key('top_bar_more_auto_punch_toggle')),
            findsOneWidget,
          );
          expect(find.byKey(const Key('top_bar_more_export')), findsOneWidget);
          expect(find.byKey(const Key('top_bar_undo_button')), findsOneWidget);
          // Dismiss popup menu.
          await tester.tapAt(const Offset(700.0, 300.0));
          await settleUi(tester);

          // Top bar stereo meter contrast in both Dark & Daylight when playing.
          controller.play();
          controller.telemetryNotifier.value = const RuntimeTelemetryFrame(
            isRunning: true,
            bpm: 126.0,
            currentBeat: 2.0,
            loopLengthBeats: 32.0,
            activeSection: 'intro',
            peakL: 0.55,
            peakR: 0.80,
            rmsL: 0.35,
            rmsR: 0.42,
            phaseCorrelation: 0.85,
            integratedLufs: -14.2,
            cpuLoadPercent: 12.0,
            spectrumBins: <double>[],
            scopeSamples: <double>[],
            trackPeaks: <String, (double, double)>{'sub': (0.60, 0.78)},
          );
          await tester.pump();
          final slotL =
              boxDecorationOf(tester, const Key('top_bar_master_meter_L'))!;
          final fillL =
              boxDecorationOf(
                tester,
                const Key('top_bar_master_meter_fill_L'),
              )!;
          final fillR =
              boxDecorationOf(
                tester,
                const Key('top_bar_master_meter_fill_R'),
              )!;
          expect(isBorderless(slotL), isTrue);
          expect(
            contrastRatio(fillL.color!, slotL.color!),
            greaterThan(3.0),
            reason: 'L green meter contrast < 3:1 in ${themeMode.name}',
          );
          expect(
            contrastRatio(fillR.color!, slotL.color!),
            greaterThan(3.0),
            reason: 'R yellow meter contrast < 3:1 in ${themeMode.name}',
          );
          controller.stop();
          await tester.pump();

          // Devices tab: Slot-0 & EQ/Compressor cards borderless, formatted EQ labels, sidechain ON.
          controller.selectInstrument('sub');
          await tester.tap(find.byKey(BottomDetailTrayKeys.tabDevices));
          await settleUi(tester);
          expect(tester.takeException(), isNull);
          assertAllVisibleTextsClean(tester, 'Devices[${themeMode.name}]');
          expect(find.text('low_freq'), findsNothing);
          expect(find.text('high_freq'), findsNothing);
          expect(find.byKey(const Key('knob_low_freq')), findsOneWidget);
          expect(
            find.text('Low Freq').evaluate().isNotEmpty ||
                find.text('LOW FREQ').evaluate().isNotEmpty,
            isTrue,
          );
          expect(
            isBorderless(boxDecorationOf(tester, const Key('device_card_Sub'))),
            isTrue,
          );
          final slot0Badge = find.byKey(
            const Key('device_rack_slot0_instrument_badge_sub'),
          );
          if (slot0Badge.evaluate().isNotEmpty) {
            expect(
              isBorderless(
                boxDecorationOf(
                  tester,
                  const Key('device_rack_slot0_instrument_badge_sub'),
                ),
              ),
              isTrue,
            );
            expect(
              tester.getSize(slot0Badge).height,
              greaterThanOrEqualTo(24.0),
            );
          }
          for (final rackKey in <Key>[
            const Key('device_rack_add_track_btn'),
            const Key('device_rack_track_select_badge_0'),
            const Key('device_rack_macros_toggle_btn'),
          ]) {
            final rf = find.byKey(rackKey);
            if (rf.evaluate().isNotEmpty) {
              final rSize = tester.getSize(rf.first);
              expect(
                rSize.width,
                greaterThanOrEqualTo(24.0),
                reason: '$rackKey',
              );
              expect(
                rSize.height,
                greaterThanOrEqualTo(24.0),
                reason: '$rackKey',
              );
            }
          }

          // Piano Roll: borderless sequence pills, octave >= 24px, & expression lane badges.
          await tester.tap(
            find.byKey(BottomDetailTrayKeys.patternSubModePianoRoll),
          );
          await settleUi(tester);
          expect(tester.takeException(), isNull);
          assertAllVisibleTextsClean(tester, 'PianoRoll[${themeMode.name}]');
          expect(
            isBorderless(
              boxDecorationOf(tester, const Key('piano_roll_seq_pill_badge_0')),
            ),
            isTrue,
          );
          if (find
              .byKey(const Key('piano_roll_live_keys_mode_btn'))
              .evaluate()
              .isEmpty) {
            await tester.tap(
              find.byKey(const Key('piano_roll_tools_drawer_toggle_btn')),
            );
            await settleUi(tester);
          }
          await tester.tap(
            find.byKey(const Key('piano_roll_live_keys_mode_btn')),
          );
          await settleUi(tester);
          for (final octKey in <Key>[
            const Key('piano_roll_live_octave_down_btn'),
            const Key('piano_roll_live_octave_up_btn'),
          ]) {
            final octSize = tester.getSize(find.byKey(octKey));
            expect(
              octSize.width,
              greaterThanOrEqualTo(24.0),
              reason: '$octKey',
            );
            expect(
              octSize.height,
              greaterThanOrEqualTo(24.0),
              reason: '$octKey',
            );
          }
          await tester.tap(
            find.byKey(const Key('piano_roll_live_keys_mode_btn')),
          );
          await settleUi(tester);
          final propLane = find.byKey(
            const Key('piano_roll_prop_lane_badge_velocity'),
          );
          if (propLane.evaluate().isNotEmpty) {
            expect(
              isBorderless(
                boxDecorationOf(
                  tester,
                  const Key('piano_roll_prop_lane_badge_velocity'),
                ),
              ),
              isTrue,
            );
          }

          // Drum Matrix & DrumRack + Sampler Chop: brand-free titles, monochrome unselected file badge, no '4s'/'8s'.
          controller.selectInstrument('rack');
          await tester.tap(
            find.byKey(BottomDetailTrayKeys.patternSubModeDrumMatrix),
          );
          await settleUi(tester);
          expect(tester.takeException(), isNull);
          assertAllVisibleTextsClean(tester, 'DrumRack[${themeMode.name}]');

          controller.selectInstrument('chop');
          final audioTab = find.byKey(BottomDetailTrayKeys.tabAudio);
          if (audioTab.evaluate().isNotEmpty) {
            await tester.tap(audioTab);
            await settleUi(tester);
            expect(tester.takeException(), isNull);
            assertAllVisibleTextsClean(
              tester,
              'SamplerChop[${themeMode.name}]',
            );
            expect(find.text('4s'), findsNothing);
            expect(find.text('8s'), findsNothing);
            expect(find.text('16s'), findsNothing);
            expect(find.text('32s'), findsNothing);
            final idleFileBadge = find.byKey(
              const Key('disk_sample_file_badge_drum_break_120bpm.wav'),
            );
            if (idleFileBadge.evaluate().isNotEmpty) {
              final badgeTxt = tester.widget<Text>(
                find.descendant(of: idleFileBadge, matching: find.byType(Text)),
              );
              expect(badgeTxt.style?.color, equals(theme.secondaryText));
            }
          }

          // Video Stage: borderless preview, export pill, fullscreen toggle >= 24px.
          final directVideoTab = find.byKey(BottomDetailTrayKeys.tabVideo);
          if (directVideoTab.evaluate().isEmpty) {
            await tester.tap(find.byKey(const Key('bottom_detail_more_menu')));
            await settleUi(tester);
          }
          await tester.tap(find.byKey(BottomDetailTrayKeys.tabVideo));
          await settleUi(tester);
          expect(tester.takeException(), isNull);
          assertAllVisibleTextsClean(tester, 'VideoStage[${themeMode.name}]');
          expect(
            isBorderless(
              boxDecorationOf(tester, BottomDetailTrayKeys.videoStagePreview),
            ),
            isTrue,
          );
          expect(
            isBorderless(
              boxDecorationOf(
                tester,
                const Key('video_stage_export_mp4_badge'),
              ),
            ),
            isTrue,
          );
          final fsSize = tester.getSize(
            find.byKey(BottomDetailTrayKeys.videoFullscreenToggle),
          );
          expect(fsSize.width, greaterThanOrEqualTo(24.0));
          expect(fsSize.height, greaterThanOrEqualTo(24.0));

          // Mix Console: borderless channel pills, monochrome SAFE, 24x24 M/S/R, stereo meter contrast.
          await tester.tap(find.byKey(const Key('view_switcher_mix')));
          await settleUi(tester);
          if (find
              .byKey(const Key('mixer_return_solo_safe_a'))
              .evaluate()
              .isEmpty) {
            await tester.tap(
              find.byKey(const Key('mixer_toggle_advanced_io_btn')),
            );
            await settleUi(tester);
          }
          expect(tester.takeException(), isNull);
          assertAllVisibleTextsClean(tester, 'MixConsole[${themeMode.name}]');
          expect(
            isBorderless(
              boxDecorationOf(tester, const Key('mixer_device_slots_sub')),
            ),
            isTrue,
          );
          expect(
            isBorderless(
              boxDecorationOf(tester, const Key('mixer_return_solo_safe_a')),
            ),
            isTrue,
          );
          final safeText = tester.widget<Text>(
            find.descendant(
              of: find.byKey(const Key('mixer_return_solo_safe_a')),
              matching: find.byType(Text),
            ),
          );
          expect(safeText.style?.color, equals(theme.secondaryText));
          final muteSize = tester.getSize(
            find.byKey(const Key('in_place_mute_sub')),
          );
          expect(muteSize.width, greaterThanOrEqualTo(24.0));
          expect(muteSize.height, greaterThanOrEqualTo(24.0));
          final phaseSize = tester.getSize(
            find.byKey(const Key('mixer_phase_invert_sub')),
          );
          expect(phaseSize.width, greaterThanOrEqualTo(24.0));
          expect(phaseSize.height, greaterThanOrEqualTo(24.0));

          final faderCol =
              boxDecorationOf(tester, const Key('fader_meter_col_L_sub'))!;
          final faderFill =
              boxDecorationOf(tester, const Key('fader_meter_fill_L_sub'))!;
          expect(isBorderless(faderCol), isTrue);
          expect(
            contrastRatio(faderFill.color!, faderCol.color!),
            greaterThan(3.0),
          );

          // Return to Arrange for next theme iteration.
          await tester.tap(find.byKey(const Key('view_switcher_arrange')));
          await settleUi(tester);
        }
        semanticsHandle.dispose();
      },
    );

    testWidgets(
      '5. Responsive zero-overflow at 1280x720 (>= 20 visible code editor lines) and 390x844 mobile (>= 40px touch targets) in Dark & Daylight',
      (WidgetTester tester) async {
        final controller = await createController('responsive_1280_390');

        // --- 1280x720 Desktop (Dark & Daylight) ---
        await configureViewport(tester, const Size(1280, 720));
        await tester.pumpWidget(
          TonaLiveStudioApp(
            controller: controller,
            initialShowCodeEditor: false,
          ),
        );
        await settleUi(tester);
        expect(tester.takeException(), isNull);

        for (final mode in <StudioThemeMode>[
          StudioThemeMode.nordicObsidian,
          StudioThemeMode.abletonLight,
        ]) {
          controller.setTheme(mode);
          await settleUi(tester);
          expect(tester.takeException(), isNull);

          // Export & More menu buttons fit cleanly inside 1280px width without horizontal overflow.
          final moreRect = tester.getRect(
            find.byKey(const Key('top_bar_more_menu')),
          );
          expect(moreRect.right, lessThanOrEqualTo(1280.0));
          expect(moreRect.width, greaterThanOrEqualTo(24.0));
          expect(moreRect.height, greaterThanOrEqualTo(24.0));

          // Switch to Code view and verify >= 20 visible code editor lines at 1280x720.
          await tester.tap(find.byKey(const Key('view_switcher_code')));
          await settleUi(tester);
          expect(tester.takeException(), isNull);
          final editorFinder = find.byType(TonaCodeEditorPanel);
          expect(editorFinder, findsOneWidget);
          final editableFinder = find.descendant(
            of: editorFinder,
            matching: find.byType(EditableText),
          );
          expect(editableFinder, findsOneWidget);
          final editable = tester.widget<EditableText>(editableFinder);
          final editableRect = tester.getRect(editableFinder);
          final fontSize = editable.style.fontSize ?? 13.0;
          final lineHeight = fontSize * (editable.style.height ?? 1.4);
          final visibleLines = editableRect.height / lineHeight;
          expect(
            visibleLines,
            greaterThanOrEqualTo(20.0),
            reason:
                'Expected >= 20 visible code lines at 1280x720 (${mode.name}), got ${visibleLines.toStringAsFixed(1)} (editorH=${editableRect.height}, lineH=$lineHeight)',
          );

          // Switch to Mix Console at 1280x720 -> zero overflow.
          await tester.tap(find.byKey(const Key('view_switcher_mix')));
          await settleUi(tester);
          expect(tester.takeException(), isNull);

          await tester.tap(find.byKey(const Key('view_switcher_arrange')));
          await settleUi(tester);
          expect(tester.takeException(), isNull);
        }

        // --- 390x844 Mobile (Dark & Daylight) ---
        await tester.binding.setSurfaceSize(const Size(390, 844));
        tester.view.physicalSize = const Size(390, 844);
        await settleUi(tester);
        expect(tester.takeException(), isNull);

        for (final mode in <StudioThemeMode>[
          StudioThemeMode.nordicObsidian,
          StudioThemeMode.abletonLight,
        ]) {
          controller.setTheme(mode);
          await settleUi(tester);
          expect(tester.takeException(), isNull);
          assertAllVisibleTextsClean(tester, 'Mobile390x844[${mode.name}]');

          // Verify all 4 mobile thumb navigation targets meet >= 40px touch floor and stay within 390px.
          for (final surface in CompactThumbSurface.values) {
            final tabFinder = find.byKey(
              Key('compact_thumb_tab_${surface.name}'),
            );
            expect(tabFinder, findsOneWidget);
            final rect = tester.getRect(tabFinder);
            expect(
              rect.width,
              greaterThanOrEqualTo(40.0),
              reason:
                  'compact_thumb_tab_${surface.name} width < 40px (${mode.name})',
            );
            expect(
              rect.height,
              greaterThanOrEqualTo(40.0),
              reason:
                  'compact_thumb_tab_${surface.name} height < 40px (${mode.name})',
            );
            expect(rect.left, greaterThanOrEqualTo(0.0));
            expect(rect.right, lessThanOrEqualTo(390.0));
            await tester.tap(tabFinder);
            await settleUi(tester);
            expect(
              tester.takeException(),
              isNull,
              reason: 'Overflow on mobile ${surface.name} in ${mode.name}',
            );
            assertAllVisibleTextsClean(
              tester,
              'Mobile390x844[${mode.name}/${surface.name}]',
            );
          }
        }
      },
    );
  });
}
