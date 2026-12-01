import 'dart:io';

import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:tona/src/core/bridge/tona_rust_bridge.dart';
import 'package:tona/src/core/models/studio_models.dart';
import 'package:tona/src/features/editor/in_code_scrubber.dart';
import 'package:tona/src/features/editor/tona_code_editor_panel.dart';
import 'package:tona/src/features/preferences/theme_manager.dart';
import 'package:tona/src/features/sequencer/piano_roll_and_drums_panel.dart';
import 'package:tona/src/features/sequencer/sampler_chop_panel.dart';
import 'package:tona/src/features/studio/adaptive_studio_viewport.dart';
import 'package:tona/src/features/studio/bottom_detail_tray.dart';
import 'package:tona/src/features/studio/center_arrangement_timeline.dart';
import 'package:tona/src/features/studio/hardware_device_rack_strip.dart';
import 'package:tona/src/features/studio/timeline_ruler_and_markers.dart';
import 'package:tona/src/features/studio/video_stage_panel.dart';
import 'package:tona/src/features/visualizers_and_collab/visualizers_and_collab_panel.dart';

void main() {
  group(
    'M22.5: 60 FPS Scoped RepaintBoundary Optimization, Dotless Units & Zero-Truncation Layout',
    () {
      testWidgets(
        '1. InCodeScrubberWidget emits canonical dotless SPEC.md units (140hz, 1.45khz, 4bars, -6.00db, 20.0ms) and TonaSyntaxTextController drops Appendix B keywords',
        (WidgetTester tester) async {
          Widget buildScrubber(double rawVal, TonaNumberUnit unit) =>
              MaterialApp(
                home: Scaffold(
                  body: Center(
                    child: InCodeScrubberWidget(
                      tokenSpan: InCodeTokenSpan(
                        lineIndex: 1,
                        startChar: 0,
                        endChar: 8,
                        rawValue: rawVal,
                        unit: unit,
                        targetParamName: 'test_param',
                      ),
                      onValueChanged: (_) {},
                      onScrubEnd: () {},
                    ),
                  ),
                ),
              );

          await tester.pumpWidget(buildScrubber(140.0, TonaNumberUnit.hz));
          expect(find.text('140'), findsOneWidget);
          expect(find.text('hz'), findsOneWidget);
          expect(find.text('.hz'), findsNothing);

          await tester.pumpWidget(buildScrubber(1450.0, TonaNumberUnit.hz));
          expect(find.text('1.45'), findsOneWidget);
          expect(find.text('khz'), findsOneWidget);
          expect(find.text('.khz'), findsNothing);

          await tester.pumpWidget(buildScrubber(4.0, TonaNumberUnit.bars));
          expect(find.text('4'), findsOneWidget);
          expect(find.text('bars'), findsOneWidget);
          expect(find.text('.bars'), findsNothing);

          await tester.pumpWidget(buildScrubber(-6.0, TonaNumberUnit.db));
          expect(find.text('-6.00'), findsOneWidget);
          expect(find.text('db'), findsOneWidget);
          expect(find.text('.db'), findsNothing);

          await tester.pumpWidget(buildScrubber(20.0, TonaNumberUnit.ms));
          expect(find.text('20.0'), findsOneWidget);
          expect(find.text('ms'), findsOneWidget);
          expect(find.text('.ms'), findsNothing);

          // Verify TonaSyntaxTextController drops Appendix B banned keywords while keeping canonical SPEC.md keywords
          const sampleCode =
              'let synth effect section const mod test assert song mix live harmony macro use alias fn over at last pickup every';
          final tokens = TonaSyntaxTextController.tokenizeSource(sampleCode);
          final keywordWords = <String>{
            for (final t in tokens)
              if (t.kind == SemanticTokenKind.keyword)
                sampleCode.substring(t.column - 1, t.column - 1 + t.length),
          };
          for (final banned in const <String>[
            'let',
            'synth',
            'effect',
            'section',
            'const',
            'mod',
            'test',
            'assert',
          ]) {
            expect(
              keywordWords,
              isNot(contains(banned)),
              reason:
                  'Deprecated Appendix B keyword "$banned" must not highlight as keyword',
            );
          }
          for (final canonical in const <String>[
            'song',
            'mix',
            'live',
            'harmony',
            'macro',
            'use',
            'alias',
            'fn',
            'over',
            'at',
            'last',
            'pickup',
            'every',
          ]) {
            expect(
              keywordWords,
              contains(canonical),
              reason: 'Canonical SPEC.md keyword "$canonical" must highlight',
            );
          }
        },
      );

      testWidgets(
        '2. Zero fake VU peaks when trackPeaks is empty & zero inner track-lane rebuild storm across 10 consecutive 60 FPS telemetry ticks',
        (WidgetTester tester) async {
          tester.view.physicalSize = const Size(1440, 900);
          tester.view.devicePixelRatio = 1.0;
          addTearDown(() {
            tester.view.resetPhysicalSize();
            tester.view.resetDevicePixelRatio();
          });

          final tempDir = Directory.systemTemp.createTempSync(
            'tona_m22_5_timeline_',
          );
          addTearDown(() {
            if (tempDir.existsSync()) {
              tempDir.deleteSync(recursive: true);
            }
          });

          final bridge = TonaRustBridge.open(storageDirPath: tempDir.path);
          final controller = TonaStudioController(
            bridge: bridge,
            initialIsPlaying: true,
          );
          addTearDown(controller.dispose);
          await controller.initialize(
            startTelemetryLoop: false,
            restoreFromDisk: false,
          );
          controller.loadScript('''
bpm: 128
sub = PolySynth { waveform: #saw, cutoff: 420hz }
lead = PolySynth { waveform: #square, cutoff: 1400hz }
#intro 4bars {
  sub [C2 _ Eb2 _ G2 _ Bb2 _]
  lead [C4 _ G4 _ Eb4 _ D4 _]
}
song {
  #intro 4bars
}
''', quantized: false);

          // Add a review comment to ensure +Cue double-tap never wipes review comments
          controller.pinCodeLineComment(
            filePath: 'main.tona',
            line: 5,
            message: 'Keep sub tight',
            authorName: 'Alice',
          );
          expect(controller.reviewCommentThreads, isNotEmpty);

          await tester.pumpWidget(
            MaterialApp(
              home: Scaffold(
                body: SizedBox(
                  width: 1280,
                  height: 600,
                  child: CenterArrangementTimeline(
                    controller: controller,
                    studioTheme: StudioThemeData.nordicObsidian,
                  ),
                ),
              ),
            ),
          );
          await tester.pump();

          // Calm track headers use static volume bar with zero 60 Hz blinking VU or sounding dot
          controller.telemetryNotifier.value = RuntimeTelemetryFrame.idle
              .copyWith(
                isRunning: true,
                currentBeat: 0.25,
                activeSection: 'intro',
                trackPeaks: const <String, (double, double)>{},
              );
          await tester.pump();

          expect(
            find.byKey(const Key('track_header_volume_fill_sub')),
            findsOneWidget,
          );
          expect(
            find.byKey(const Key('track_header_live_vu_fill_sub')),
            findsNothing,
          );
          expect(
            find.byKey(const Key('track_header_sounding_dot_sub')),
            findsNothing,
          );

          // Track inner track-lane GestureDetector widget identity across 10 consecutive 60 FPS telemetry ticks
          int trackLaneRebuilds = 0;
          final originalLaneWidget = tester.widget<GestureDetector>(
            find.byKey(const Key('timeline_track_lane_sub')),
          );
          for (int tick = 1; tick <= 10; tick++) {
            controller
                .telemetryNotifier
                .value = RuntimeTelemetryFrame.idle.copyWith(
              isRunning: true,
              currentBeat: 0.25 + tick * 0.05,
              activeSection: 'intro',
              trackPeaks: const <String, (double, double)>{'sub': (0.64, 0.60)},
            );
            await tester.pump();
            final currentLaneWidget = tester.widget<GestureDetector>(
              find.byKey(const Key('timeline_track_lane_sub')),
            );
            if (!identical(currentLaneWidget, originalLaneWidget)) {
              trackLaneRebuilds++;
            }
          }
          expect(
            trackLaneRebuilds,
            equals(0),
            reason:
                'CenterArrangementTimeline must not rebuild inner track lanes on 60 FPS telemetry ticks within the same section/scroll window',
          );

          // Static volume bar stays calm even with live trackPeaks
          expect(
            find.byKey(const Key('track_header_live_vu_fill_sub')),
            findsNothing,
          );

          // Adding a marker via +Cue or timeline_tools_overflow_menu NEVER clears reviewCommentThreads
          await tester.tap(
            find.byKey(const Key('timeline_add_marker_header_btn')),
          );
          await tester.pumpAndSettle();
          await tester.tap(
            find.byKey(const Key('timeline_tools_overflow_menu')),
          );
          await tester.pumpAndSettle();
          await tester.tap(
            find.byKey(const Key('timeline_add_marker_menu_item')),
          );
          await tester.pumpAndSettle();
          expect(controller.reviewCommentThreads, isNotEmpty);
        },
      );

      testWidgets(
        '3. AdaptiveStudioViewport lazy desktopBuilder/tabletBuilder builds 1 shell on Desktop, 1 on Tablet, and 0 on <600px Mobile + Mix & FX polish',
        (WidgetTester tester) async {
          final tempDir = Directory.systemTemp.createTempSync(
            'tona_m22_5_viewport_',
          );
          addTearDown(() {
            if (tempDir.existsSync()) {
              tempDir.deleteSync(recursive: true);
            }
          });

          final bridge = TonaRustBridge.open(storageDirPath: tempDir.path);
          final controller = TonaStudioController(bridge: bridge);
          addTearDown(controller.dispose);
          await controller.initialize(
            startTelemetryLoop: false,
            restoreFromDisk: false,
          );
          controller.loadScript('''
bpm: 126
kick = Drum(#kick)
snare = Drum(#snare)
sub = PolySynth { waveform: #saw, cutoff: 320hz, resonance: 0.15 }
lead = PolySynth { waveform: #square, cutoff: 1800hz, resonance: 0.35 }
#intro 4bars {
  kick [X _ _ _ X _ _ _]
  sub [C2 _ Eb2 _ G2 _ Bb2 _]
}
''', quantized: false);

          int desktopBuilds = 0;
          int tabletBuilds = 0;

          Widget buildHarness() => MaterialApp(
            home: AdaptiveStudioViewport(
              controller: controller,
              desktopBuilder: (_) {
                desktopBuilds++;
                return const Scaffold(
                  key: Key('lazy_desktop_shell'),
                  body: Text('Desktop Shell'),
                );
              },
              tabletBuilder: (_) {
                tabletBuilds++;
                return const Scaffold(
                  key: Key('lazy_tablet_shell'),
                  body: Text('Tablet Shell'),
                );
              },
            ),
          );

          // Desktop (1440x900) -> 1 desktop shell built, 0 tablet shells built
          tester.view.physicalSize = const Size(1440, 900);
          tester.view.devicePixelRatio = 1.0;
          addTearDown(() {
            tester.view.resetPhysicalSize();
            tester.view.resetDevicePixelRatio();
          });

          await tester.pumpWidget(buildHarness());
          await tester.pump();
          expect(desktopBuilds, equals(1));
          expect(tabletBuilds, equals(0));
          expect(find.byKey(const Key('lazy_desktop_shell')), findsOneWidget);
          expect(find.byKey(const Key('lazy_tablet_shell')), findsNothing);

          // Tablet (820x1180) -> 0 additional desktop builds, 1 tablet shell built
          desktopBuilds = 0;
          tabletBuilds = 0;
          tester.view.physicalSize = const Size(820, 1180);
          await tester.pump();
          expect(desktopBuilds, equals(0));
          expect(tabletBuilds, equals(1));
          expect(find.byKey(const Key('lazy_tablet_shell')), findsOneWidget);

          // Mobile (390x844) -> 0 workstation shells built!
          desktopBuilds = 0;
          tabletBuilds = 0;
          tester.view.physicalSize = const Size(390, 844);
          await tester.pumpAndSettle();
          expect(desktopBuilds, equals(0));
          expect(tabletBuilds, equals(0));
          expect(find.byType(IndexedStack), findsOneWidget);

          // Verify TickerMode gates offstage mobile tabs (3 offstage tabs have enabled == false)
          final tickerModes =
              tester
                  .widgetList<TickerMode>(
                    find.byType(TickerMode, skipOffstage: false),
                  )
                  .toList();
          expect(
            tickerModes.where((TickerMode t) => t.enabled).length,
            greaterThanOrEqualTo(1),
          );
          expect(
            tickerModes.where((TickerMode t) => !t.enabled).length,
            greaterThanOrEqualTo(3),
          );

          // Switch to Mix & FX on 390x844 Mobile -> verify 'Mix & FX', '15%' Res, and horizontal scroll affordance
          controller.selectInstrument('sub');
          await tester.tap(find.byKey(const Key('compact_thumb_tab_mixFx')));
          await tester.pump(const Duration(milliseconds: 350));
          await tester.pumpAndSettle();

          expect(find.text('Mix & FX'), findsOneWidget);
          expect(find.text('MIX & DEVICE FX'), findsNothing);
          expect(find.text('15%'), findsWidgets);
          expect(
            find.byKey(const Key('mobile_mix_scroll_affordance_pill')),
            findsOneWidget,
          );
        },
      );

      testWidgets(
        '4. Split-pane HardwareDeviceRackStrip renders all chained FX cards & track pills, PianoRollTouchStudio preserves track across silent sections & disambiguates mobile pills',
        (WidgetTester tester) async {
          tester.view.physicalSize = const Size(1440, 900);
          tester.view.devicePixelRatio = 1.0;
          addTearDown(() {
            tester.view.resetPhysicalSize();
            tester.view.resetDevicePixelRatio();
          });

          final tempDir = Directory.systemTemp.createTempSync(
            'tona_m22_5_rack_piano_',
          );
          addTearDown(() {
            if (tempDir.existsSync()) {
              tempDir.deleteSync(recursive: true);
            }
          });

          final bridge = TonaRustBridge.open(storageDirPath: tempDir.path);
          final controller = TonaStudioController(
            bridge: bridge,
            initialIsPlaying: true,
          );
          addTearDown(controller.dispose);
          await controller.initialize(
            startTelemetryLoop: false,
            restoreFromDisk: false,
          );
          controller.loadScript('''
bpm: 128
kick = Drum(#kick)
snare = Drum(#snare)
hats = Drum(#hihat_closed)
sub = PolySynth { waveform: #saw, cutoff: 340hz }
lead = Saw(cutoff: 1200hz).lpf(1800hz, res: 0.40).chorus(rate: 0.8hz, mix: 0.35).reverb(room: 0.75, mix: 0.28)
#intro 4bars {
  sub [C2 _ Eb2 _]
  lead [C4 E4 G4 B4]
}
#drop 4bars {
  sub [F2 _ Ab2 _]
}
song {
  #intro 4bars
  #drop 4bars
}
''', quantized: false);

          controller.selectInstrument('lead');
          await tester.pumpWidget(
            MaterialApp(
              home: Scaffold(
                body: SizedBox(
                  width: 680,
                  height: 220,
                  child: HardwareDeviceRackStrip(
                    controller: controller,
                    studioTheme: StudioThemeData.nordicObsidian,
                    compactSplitPane: true,
                  ),
                ),
              ),
            ),
          );
          await tester.pump();

          // Chained FX cards (slot >= 1) and all 5 track pills must render in compactSplitPane
          expect(
            find.byKey(const Key('hardware_device_card_synth')),
            findsOneWidget,
          );
          expect(
            find.byKey(const Key('hardware_device_card_filter')),
            findsOneWidget,
          );
          expect(
            find.byKey(const Key('hardware_device_card_fx')),
            findsOneWidget,
          );
          expect(
            find.byKey(const Key('live_studio_track_select_4')),
            findsOneWidget,
          );

          // PianoRollTouchStudio in 240px split-pane tray: 'Vel' legend visible & silent section does NOT hijack track
          final leadIntroIdx = controller.lens.melodicSequences.indexWhere(
            (MelodicSequenceLens s) => s.instrumentId == 'lead',
          );
          expect(leadIntroIdx, greaterThanOrEqualTo(0));
          controller.selectMelodicSequence(leadIntroIdx);
          expect(controller.selectedInstrumentId, equals('lead'));

          await tester.pumpWidget(
            MaterialApp(
              home: Scaffold(
                body: SizedBox(
                  width: 820,
                  height: 210,
                  child: PianoRollTouchStudio(controller: controller),
                ),
              ),
            ),
          );
          await tester.pump();

          // Velocity drawer starts collapsed at 210px height; toggling it reveals velocity_lane_left_legend_label ('Vel') cleanly without exceptions
          expect(
            find.byKey(const Key('velocity_lane_left_legend_label')),
            findsNothing,
          );
          await tester.tap(
            find.byKey(const Key('piano_roll_velocity_drawer_toggle_btn')),
          );
          await tester.pump();
          expect(
            find.byKey(const Key('velocity_lane_left_legend_label')),
            findsOneWidget,
          );
          expect(tester.takeException(), isNull);

          // Advance playback into #drop where 'lead' has NO pattern -> must stay on 'lead', NEVER hijack to 'sub'!
          controller.telemetryNotifier.value = RuntimeTelemetryFrame.idle
              .copyWith(
                isRunning: true,
                currentBeat: 17.0,
                activeSection: 'drop',
              );
          await tester.pump();
          expect(controller.selectedInstrumentId, equals('lead'));
          expect(
            controller.activeMelodicSequence?.instrumentId,
            equals('lead'),
          );

          // On <600px mobile with multi-section sequences, sequence pills are disambiguated (sub·intro, sub·drop)
          tester.view.physicalSize = const Size(390, 844);
          await tester.pumpWidget(
            MaterialApp(
              home: Scaffold(
                body: SizedBox(
                  width: 390,
                  height: 500,
                  child: PianoRollTouchStudio(controller: controller),
                ),
              ),
            ),
          );
          await tester.pump();
          expect(find.text('sub·intro'), findsOneWidget);
          expect(find.text('lead·intro'), findsOneWidget);
          expect(find.text('sub·drop'), findsOneWidget);
        },
      );

      testWidgets(
        '5. SamplerChopStudioPanel short split-pane unclips Slice to Drum Pattern & Filter Mode, and VideoStagePanel uses clean VideoOutNode PARAM_NAMES without p0..p19 or pill truncation',
        (WidgetTester tester) async {
          tester.view.physicalSize = const Size(1440, 900);
          tester.view.devicePixelRatio = 1.0;
          addTearDown(() {
            tester.view.resetPhysicalSize();
            tester.view.resetDevicePixelRatio();
          });

          final tempDir = Directory.systemTemp.createTempSync(
            'tona_m22_5_sampler_video_',
          );
          addTearDown(() {
            if (tempDir.existsSync()) {
              tempDir.deleteSync(recursive: true);
            }
          });

          final bridge = TonaRustBridge.open(storageDirPath: tempDir.path);
          final controller = TonaStudioController(
            bridge: bridge,
            initialIsPlaying: false,
          );
          addTearDown(controller.dispose);
          await controller.initialize(
            startTelemetryLoop: false,
            restoreFromDisk: false,
          );
          controller.loadScript('''
bpm: 128
amen = Sample("drum_break_120bpm.wav").slice(16)
#intro 4bars {
  amen [0 1 2 3 4 5 6 7]
}
''', quantized: false);

          // Render SamplerChopStudioPanel in a 940x210 short split-pane tray (1440x900 with Code drawer open)
          await tester.pumpWidget(
            MaterialApp(
              home: Scaffold(
                body: SizedBox(
                  width: 940,
                  height: 210,
                  child: SamplerChopStudioPanel(controller: controller),
                ),
              ),
            ),
          );
          await tester.pump();
          expect(tester.takeException(), isNull);

          final wfCardRect = tester.getRect(
            find.byKey(const Key('sampler_waveform_card')),
          );
          final sliceBtnRect = tester.getRect(
            find.byKey(const Key('sampler_slice_to_drum_pattern_btn')),
          );
          expect(sliceBtnRect.right, lessThanOrEqualTo(wfCardRect.right + 1.0));

          final trimCardRect = tester.getRect(
            find.byKey(const Key('sampler_trim_filter_card')),
          );
          final bpModeRect = tester.getRect(
            find.byKey(const Key('sampler_filter_mode_bandPass')),
          );
          expect(bpModeRect.right, lessThanOrEqualTo(trimCardRect.right + 1.0));
          expect(
            find.byKey(const Key('sampler_fade_in_slider')),
            findsOneWidget,
          );
          expect(
            find.byKey(const Key('sampler_fade_out_slider')),
            findsOneWidget,
          );

          // Render VideoStagePanel in narrow 760x320 split-pane tray
          controller.updateVideoOutStage(
            controller.videoStageState.copyWith(bloom: 0.42, strobe: 0.77),
          );
          await tester.pumpWidget(
            MaterialApp(
              home: Scaffold(
                body: SizedBox(
                  width: 760,
                  height: 320,
                  child: VideoStagePanel(controller: controller),
                ),
              ),
            ),
          );
          await tester.pump();
          expect(tester.takeException(), isNull);

          // Zero leaked p0..p19 prefixes and clean VideoOutNode labels
          for (int i = 0; i < 20; i++) {
            expect(find.textContaining('p$i '), findsNothing);
          }
          for (final label in const <String>[
            'Bloom',
            'Kaleido',
            'React',
            'Shake',
            'Zoom',
            'Rotate',
            'Spectrum',
            'Scope',
            'Theme',
            'Hue',
            'Chroma',
            'Vignette',
            'Mirror',
            'Speed',
            'Contrast',
            'Strobe',
            'Morph',
            'Target',
            'Mix',
            'Transit',
          ]) {
            expect(find.text(label), findsWidgets);
          }

          // Verify Kaleido (index 1) is NOT clobbered by Strobe (index 15 == 0.77)
          final kaleidoSlider = tester.widget<Slider>(
            find.byKey(const Key('shader_param_p1')),
          );
          final strobeSlider = tester.widget<Slider>(
            find.byKey(const Key('shader_param_p15')),
          );
          expect(strobeSlider.value, closeTo(0.77, 1e-3));
          expect(kaleidoSlider.value, isNot(closeTo(0.77, 1e-3)));

          // Verify ALL Scene and Theme presets are exposed inside the compact dropdown menus without truncation
          await tester.tap(find.byKey(const Key('video_scene_selector')));
          await tester.pumpAndSettle();
          for (final scene in TonaVideoScenePreset.values) {
            expect(find.byKey(Key('video_scene_${scene.id}')), findsOneWidget);
          }
          await tester.tapAt(const Offset(4.0, 4.0));
          await tester.pumpAndSettle();

          await tester.tap(find.byKey(BottomDetailTrayKeys.videoThemeSelector));
          await tester.pumpAndSettle();
          for (final theme in TonaVideoColorTheme.values) {
            expect(find.byKey(Key('video_theme_${theme.id}')), findsOneWidget);
          }
          await tester.tapAt(const Offset(4.0, 4.0));
          await tester.pumpAndSettle();
          expect(
            find.byKey(BottomDetailTrayKeys.videoStageExportBtn),
            findsOneWidget,
          );
        },
      );
    },
  );
}
