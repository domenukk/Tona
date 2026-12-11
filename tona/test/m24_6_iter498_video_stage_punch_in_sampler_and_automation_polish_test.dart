import 'dart:io';

import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:tona/src/core/bridge/tona_rust_bridge.dart';
import 'package:tona/src/core/constants/app_constants.dart';
import 'package:tona/src/core/models/studio_models.dart';
import 'package:tona/src/features/live_performance/live_arranger_fx_and_library_panel.dart';
import 'package:tona/src/features/preferences/theme_manager.dart';
import 'package:tona/src/features/sequencer/sampler_chop_panel.dart';
import 'package:tona/src/features/studio/automation_lanes_view.dart';
import 'package:tona/src/features/studio/bottom_detail_tray.dart';
import 'package:tona/src/features/studio/video_stage_panel.dart';
import 'package:tona/src/features/visualizers_and_collab/visualizers_and_collab_panel.dart'
    show TonaVideoScenePreset;

import 'test_font_loader.dart';

void _configureViewport(WidgetTester tester, Size size) {
  tester.view.physicalSize = size;
  tester.view.devicePixelRatio = 1.0;
  addTearDown(() {
    tester.view.resetPhysicalSize();
    tester.view.resetDevicePixelRatio();
  });
}

TonaRustBridge _openIsolatedBridge(String tag) {
  final dir = Directory.systemTemp.createTempSync('tona_m24_6_${tag}_');
  addTearDown(() {
    if (dir.existsSync()) {
      dir.deleteSync(recursive: true);
    }
  });
  return TonaRustBridge.open(storageDirPath: dir.path);
}

BoxDecoration _decorationOfKey(WidgetTester tester, Key key) {
  final finder = find.byKey(key);
  expect(finder, findsOneWidget, reason: 'Expected widget with key $key');
  final Element elem = finder.evaluate().single;
  if (elem.widget is Container) {
    final c = elem.widget as Container;
    if (c.decoration is BoxDecoration) {
      return c.decoration! as BoxDecoration;
    }
  }
  final desc = find.descendant(of: finder, matching: find.byType(Container));
  expect(desc, findsWidgets, reason: 'Expected Container inside $key');
  return tester.widget<Container>(desc.first).decoration! as BoxDecoration;
}

Text _firstTextInside(WidgetTester tester, Key key) {
  final finder = find.descendant(
    of: find.byKey(key),
    matching: find.byType(Text),
  );
  expect(finder, findsWidgets, reason: 'Expected Text inside $key');
  return tester.widget<Text>(finder.first);
}

TonaSvgIcon _firstSvgIconInside(WidgetTester tester, Key key) {
  final finder = find.descendant(
    of: find.byKey(key),
    matching: find.byType(TonaSvgIcon),
  );
  expect(finder, findsWidgets, reason: 'Expected TonaSvgIcon inside $key');
  return tester.widget<TonaSvgIcon>(finder.first);
}

const String _kSixTrackScript = '''
bpm: 126
root: C3
scale: #minor
automix: off

kick = Drum(#kick, punch: 0.82, decay: 210.ms)
bass = PolySynth(waveform: #saw, cutoff: 420.hz, res: 0.32)
lead = PolySynth(waveform: #saw, cutoff: 1850.hz, res: 0.22)
snare = Drum(#snare, snappy: 0.72, decay: 180.ms)
hat = Drum(#hihat, decay: 65.ms)
clap = Drum(#clap, decay: 140.ms)

#main 4.bars {
    kick  [X _ _ _  X _ _ _  X _ _ _  X _ _ _]
    snare [_ _ _ _  X _ _ _  _ _ _ _  X _ _ _]
    hat   [X X X X  X X X X  X X X X  X X X X]
    clap  [_ _ _ _  X _ _ _  _ _ _ _  X _ _ _]
    bass  [C2 _ C2 Eb2  _ F2 _ G2  _ Bb1 _ C2  _ Eb2 F2 G2]@0.25
    lead  [C4 _ Eb4 _  G4 _ Bb4 _  C5 _ Bb4 _  G4 _ Eb4 _]@0.25
}
''';

const String _kSamplerAndAutomationScript = '''
bpm: 124
root: C3
scale: #minor
automix: off

amen = SampleChop("drum_break_120bpm.wav", bars: 2, slices: 8)
lead = PolySynth(waveform: #saw, cutoff: 1200.hz, res: 0.25)

#groove 4.bars {
    amen [0 1 2 3  4 5 6 7  0 1 2 3  4 5 6 7]@0.25
    lead [C4 _ Eb4 _  G4 _ Bb4 _  C5 _ Bb4 _  G4 _ Eb4 _]@0.25
}
''';

void main() {
  setUpAll(() async {
    TestWidgetsFlutterBinding.ensureInitialized();
    await loadRealTestFonts();
  });

  group(
    'M24.6 (iter498): VideoStagePanel, LiveFxChainAndPunchInPanel, SamplerChop & Automation Polish',
    () {
      testWidgets(
        '1. VideoStagePanel renders clean Export MP4 (zero MP4 (Desktop)), deduplicates Bloom & Strobe to single Shaders controls, and wraps Scene pills in ClipRect + right padding',
        (WidgetTester tester) async {
          _configureViewport(tester, const Size(1440, 900));
          await tester.binding.setSurfaceSize(const Size(1440, 900));
          addTearDown(() => tester.binding.setSurfaceSize(null));

          final controller = TonaStudioController(
            bridge: _openIsolatedBridge('video_stage_dedup'),
            initialIsPlaying: false,
          );
          addTearDown(controller.dispose);
          await controller.initialize(
            startTelemetryLoop: false,
            restoreFromDisk: false,
          );

          await tester.pumpWidget(
            MaterialApp(
              theme: ThemeData.dark(),
              home: Scaffold(
                body: SizedBox(
                  width: 1440.0,
                  height: 260.0,
                  child: VideoStagePanel(controller: controller),
                ),
              ),
            ),
          );
          await tester.pumpAndSettle();

          // Export button has clean label without '(Desktop)' platform jargon.
          expect(
            find.byKey(BottomDetailTrayKeys.videoStageExportBtn),
            findsOneWidget,
          );
          expect(find.text('MP4 (Desktop)'), findsNothing);
          expect(find.text('Export'), findsOneWidget);
          expect(
            find.descendant(
              of: find.byKey(BottomDetailTrayKeys.videoStageExportBtn),
              matching: find.text('Export'),
            ),
            findsOneWidget,
          );

          // Bloom and Strobe appear ONCE in the Shaders grid with zero duplicate 'Bloom:'/'Strobe:' rows.
          expect(find.text('Bloom:'), findsNothing);
          expect(find.text('Strobe:'), findsNothing);
          expect(find.text('Bloom'), findsOneWidget);
          expect(find.text('Strobe'), findsOneWidget);
          expect(
            find.byKey(BottomDetailTrayKeys.videoBloomSlider),
            findsOneWidget,
          );
          expect(
            find.byKey(BottomDetailTrayKeys.videoStrobeSlider),
            findsOneWidget,
          );
          expect(
            find.byKey(const Key('video_macro_badge_bloom')),
            findsOneWidget,
          );
          expect(
            find.byKey(const Key('video_macro_badge_strobe')),
            findsOneWidget,
          );

          final double prevBloom = controller.videoStageState.bloom;
          await tester.drag(
            find.byKey(BottomDetailTrayKeys.videoBloomSlider),
            const Offset(42.0, 0.0),
          );
          await tester.pumpAndSettle();
          expect(controller.videoStageState.bloom, isNot(equals(prevBloom)));

          final double prevStrobe = controller.videoStageState.strobe;
          final strobeSlider = find.byKey(
            BottomDetailTrayKeys.videoStrobeSlider,
          );
          await tester.ensureVisible(strobeSlider);
          await tester.pumpAndSettle();
          await tester.drag(strobeSlider, const Offset(42.0, 0.0));
          await tester.pumpAndSettle();
          expect(controller.videoStageState.strobe, isNot(equals(prevStrobe)));

          // Scene selector renders a compact PopupMenuButton dropdown that fits cleanly inside the panel and exposes every scene preset.
          final sceneSelectorFinder = find.byKey(
            const Key('video_scene_selector'),
          );
          expect(sceneSelectorFinder, findsOneWidget);
          expect(
            tester.widget<Widget>(sceneSelectorFinder),
            isA<PopupMenuButton<TonaVideoScenePreset>>(),
          );
          final Rect panelRect = tester.getRect(find.byType(VideoStagePanel));
          final Rect selectorRect = tester.getRect(sceneSelectorFinder);
          expect(
            selectorRect.right,
            lessThanOrEqualTo(panelRect.right),
            reason:
                'Scene selector dropdown must fit cleanly without right-edge clipping',
          );
          await tester.ensureVisible(sceneSelectorFinder);
          await tester.pumpAndSettle();
          await tester.tap(sceneSelectorFinder);
          await tester.pumpAndSettle();
          for (final preset in TonaVideoScenePreset.values) {
            expect(
              find.byKey(Key('video_scene_${preset.id}')),
              findsOneWidget,
              reason:
                  'Scene menu item ${preset.id} must be exposed in dropdown',
            );
          }
          await tester.tapAt(const Offset(4.0, 4.0));
          await tester.pumpAndSettle();
        },
      );

      testWidgets(
        '2. LiveFxChainAndPunchInPanel never slices track rows mid-line in 200px bottom tray, scrolls tracks 4-6 cleanly, and renders idle Punch-In pads & Intensity monochrome until held',
        (WidgetTester tester) async {
          _configureViewport(tester, const Size(1440, 900));
          await tester.binding.setSurfaceSize(const Size(1440, 900));
          addTearDown(() => tester.binding.setSurfaceSize(null));

          final controller = TonaStudioController(
            bridge: _openIsolatedBridge('punch_in_tray'),
            initialIsPlaying: false,
          );
          addTearDown(controller.dispose);
          await controller.initialize(
            startTelemetryLoop: false,
            restoreFromDisk: false,
          );
          controller.loadScript(_kSixTrackScript, quantized: false);

          final StudioThemeData studioTheme = controller.themeManager.theme;

          // Mount at exact 172px bottom-tray body height (200px tray minus 28px tab bar).
          await tester.pumpWidget(
            MaterialApp(
              theme: ThemeData.dark(),
              home: Scaffold(
                body: Align(
                  alignment: Alignment.topLeft,
                  child: SizedBox(
                    width: 1440.0,
                    height: 172.0,
                    child: LiveFxChainAndPunchInPanel(controller: controller),
                  ),
                ),
              ),
            ),
          );
          await tester.pumpAndSettle();

          final listViewFinder = find.descendant(
            of: find.byKey(AppConstants.fxChainAndPunchInPanelKey),
            matching: find.byType(ListView),
          );
          expect(listViewFinder, findsOneWidget);
          final Rect listRect = tester.getRect(listViewFinder);

          // Every visible routing row at offset 0 must fit 100% inside listRect (zero mid-row slicing!).
          for (final id in const <String>[
            'kick',
            'bass',
            'lead',
            'snare',
            'hat',
            'clap',
          ]) {
            final rowFinder = find.byKey(Key('routing_row_container_$id'));
            if (rowFinder.evaluate().isNotEmpty) {
              final Rect rowRect = tester.getRect(rowFinder);
              if (rowRect.top < listRect.bottom - 0.5 &&
                  rowRect.bottom > listRect.top + 0.5) {
                expect(
                  rowRect.bottom,
                  lessThanOrEqualTo(listRect.bottom + 0.5),
                  reason:
                      'Track row $id must never be horizontally sliced mid-line against the Punch-In FX divider',
                );
              }
            }
          }

          // Scroll upper list down so tracks 4-6 (snare, hat, clap) scroll smoothly into view.
          await tester.drag(listViewFinder, const Offset(0.0, -80.0));
          await tester.pumpAndSettle();
          final Rect clapRectAfterScroll = tester.getRect(
            find.byKey(const Key('routing_row_container_clap')),
          );
          expect(
            clapRectAfterScroll.bottom,
            lessThanOrEqualTo(listRect.bottom + 0.5),
          );
          expect(
            clapRectAfterScroll.top,
            greaterThanOrEqualTo(listRect.top - 0.5),
          );

          // Idle state: Punch-In FX bolt icon, Intensity label, pad borders/icons, and bake [↓] buttons are monochrome.
          expect(controller.activePunchInPads, isEmpty);
          final TonaSvgIcon idleBolt = _firstSvgIconInside(
            tester,
            const Key('punch_in_fx_title_badge'),
          );
          expect(idleBolt.color, equals(studioTheme.secondaryText));
          final Text idleIntensity = tester.widget<Text>(
            find.byKey(const Key('punch_in_intensity_label')),
          );
          expect(idleIntensity.style?.color, equals(studioTheme.secondaryText));

          for (final fx in PunchInFxKind.values) {
            final padFinder = find.byKey(Key('punch_in_pad_${fx.wireValue}'));
            final padTileContainer = tester.widget<Container>(
              find
                  .ancestor(of: padFinder, matching: find.byType(Container))
                  .first,
            );
            final padDeco = padTileContainer.decoration! as BoxDecoration;
            final padBorder = padDeco.border! as Border;
            expect(
              padBorder.top.color,
              equals(studioTheme.divider),
              reason: 'Idle pad ${fx.wireValue} border must be monochrome',
            );
            final TonaSvgIcon padIcon = _firstSvgIconInside(
              tester,
              Key('punch_in_pad_${fx.wireValue}'),
            );
            expect(
              padIcon.color,
              equals(studioTheme.secondaryText),
              reason: 'Idle pad ${fx.wireValue} icon must be monochrome',
            );
            final BoxDecoration bakeDeco = _decorationOfKey(
              tester,
              Key('bake_punch_in_${fx.wireValue}'),
            );
            expect(
              (bakeDeco.border! as Border).top.color,
              equals(studioTheme.divider),
              reason:
                  'Idle bake button ${fx.wireValue} border must be monochrome',
            );
            final TonaSvgIcon bakeIcon = _firstSvgIconInside(
              tester,
              Key('bake_punch_in_${fx.wireValue}'),
            );
            expect(
              bakeIcon.color,
              equals(studioTheme.secondaryText),
              reason:
                  'Idle bake button ${fx.wireValue} icon must be monochrome',
            );
          }

          // Press and hold tape_stop pad -> active pad + Intensity highlight!
          final TestGesture holdGesture = await tester.startGesture(
            tester.getCenter(
              find.byKey(
                Key('punch_in_pad_${PunchInFxKind.tapeStop.wireValue}'),
              ),
            ),
          );
          await tester.pump();

          expect(
            controller.activePunchInPads.contains(PunchInFxKind.tapeStop),
            isTrue,
          );
          final Text heldIntensity = tester.widget<Text>(
            find.byKey(const Key('punch_in_intensity_label')),
          );
          expect(heldIntensity.style?.color, equals(AppConstants.accentRose));
          final TonaSvgIcon heldPadIcon = _firstSvgIconInside(
            tester,
            Key('punch_in_pad_${PunchInFxKind.tapeStop.wireValue}'),
          );
          expect(heldPadIcon.color, equals(PunchInFxKind.tapeStop.color));
          final TonaSvgIcon unheldOtherIcon = _firstSvgIconInside(
            tester,
            Key('punch_in_pad_${PunchInFxKind.stutter16.wireValue}'),
          );
          expect(unheldOtherIcon.color, equals(studioTheme.secondaryText));

          // Release pointer -> returns to calm monochrome.
          await holdGesture.up();
          await tester.pump(const Duration(milliseconds: 350));
          expect(controller.activePunchInPads, isEmpty);
          final Text releasedIntensity = tester.widget<Text>(
            find.byKey(const Key('punch_in_intensity_label')),
          );
          expect(
            releasedIntensity.style?.color,
            equals(studioTheme.secondaryText),
          );
        },
      );

      testWidgets(
        '3. SamplerChopStudioPanel and AutomationLanesView render idle action pills monochrome while preserving Samples active toggle highlight',
        (WidgetTester tester) async {
          _configureViewport(tester, const Size(1440, 900));
          await tester.binding.setSurfaceSize(const Size(1440, 900));
          addTearDown(() => tester.binding.setSurfaceSize(null));

          final controller = TonaStudioController(
            bridge: _openIsolatedBridge('sampler_and_automation_mono'),
            initialIsPlaying: false,
          );
          addTearDown(controller.dispose);
          await controller.initialize(
            startTelemetryLoop: false,
            restoreFromDisk: false,
          );
          controller.loadScript(_kSamplerAndAutomationScript, quantized: false);

          final StudioThemeData studioTheme = controller.themeManager.theme;

          await tester.pumpWidget(
            MaterialApp(
              theme: ThemeData.dark(),
              home: Scaffold(
                body: SizedBox(
                  width: 1440.0,
                  height: 420.0,
                  child: SamplerChopStudioPanel(controller: controller),
                ),
              ),
            ),
          );
          await tester.pumpAndSettle();

          // Idle SamplerChopStudioPanel action buttons: + New, Upload, Slice to Drum Pattern, and closed Samples (...)
          for (final key in const <Key>[
            Key('sampler_new_btn'),
            Key('sampler_toggle_disk_browser_badge'),
            Key('sampler_load_wav_btn'),
            Key('sampler_slice_to_drums_btn'),
          ]) {
            final BoxDecoration deco = _decorationOfKey(tester, key);
            expect(
              deco.color,
              isIn(<Color>[studioTheme.card, studioTheme.interactiveSurface]),
              reason: '$key idle fill must be neutral monochrome surface',
            );
            expect(
              deco.border,
              isNull,
              reason: '$key idle pill must be borderless (M41.5)',
            );
            expect(
              _firstTextInside(tester, key).style?.color,
              equals(studioTheme.secondaryText),
              reason: '$key idle text must be studioTheme.secondaryText',
            );
            expect(
              _firstSvgIconInside(tester, key).color,
              equals(studioTheme.secondaryText),
              reason: '$key idle icon must be studioTheme.secondaryText',
            );
          }

          // Toggle Samples (...) open -> highlights in activeLavender while + New and Upload stay monochrome!
          await tester.tap(
            find.byKey(const Key('sampler_toggle_disk_browser_btn')),
          );
          await tester.pump(const Duration(milliseconds: 350));
          await tester.pumpAndSettle();

          final BoxDecoration openSamplesDeco = _decorationOfKey(
            tester,
            const Key('sampler_toggle_disk_browser_badge'),
          );
          expect(
            (openSamplesDeco.border! as Border).top.color,
            equals(AppConstants.accentLavender),
          );
          expect(
            _firstTextInside(
              tester,
              const Key('sampler_toggle_disk_browser_badge'),
            ).style?.color,
            equals(AppConstants.accentLavender),
          );
          expect(
            _firstSvgIconInside(
              tester,
              const Key('sampler_toggle_disk_browser_badge'),
            ).color,
            equals(AppConstants.accentLavender),
          );
          expect(
            _firstTextInside(tester, const Key('sampler_new_btn')).style?.color,
            equals(studioTheme.secondaryText),
          );
          expect(
            _firstTextInside(
              tester,
              const Key('sampler_load_wav_btn'),
            ).style?.color,
            equals(studioTheme.secondaryText),
          );

          // Toggle Samples (...) closed -> returns to monochrome.
          await tester.tap(
            find.byKey(const Key('sampler_toggle_disk_browser_btn')),
          );
          await tester.pump(const Duration(milliseconds: 350));
          await tester.pumpAndSettle();
          expect(
            _firstTextInside(
              tester,
              const Key('sampler_toggle_disk_browser_badge'),
            ).style?.color,
            equals(studioTheme.secondaryText),
          );

          // Mount BottomDetailTray on Automation tab to verify + Point, - Delete, and AutomationLanesView collapse chevron.
          final trayKey = GlobalKey<BottomDetailTrayState>();
          await tester.pumpWidget(
            MaterialApp(
              theme: ThemeData.dark(),
              home: Scaffold(
                body: SizedBox(
                  width: 1440.0,
                  height: 320.0,
                  child: BottomDetailTray(key: trayKey, controller: controller),
                ),
              ),
            ),
          );
          await tester.pumpAndSettle();
          trayKey.currentState?.setTab(BottomDetailTab.automation);
          await tester.pumpAndSettle();

          expect(find.byType(AutomationLanesView), findsOneWidget);

          for (final key in <Key>[
            BottomDetailTrayKeys.automationAddPointBtn,
            BottomDetailTrayKeys.automationDeletePointBtn,
          ]) {
            final BoxDecoration deco = _decorationOfKey(tester, key);
            expect(deco.color, equals(studioTheme.interactiveSurface));
            expect(deco.border, isNull);
            expect(
              _firstTextInside(tester, key).style?.color,
              equals(studioTheme.secondaryText),
            );
          }

          final BoxDecoration collapseDeco = _decorationOfKey(
            tester,
            const ValueKey<String>('collapse_toggle_box_0'),
          );
          expect(collapseDeco.color, equals(studioTheme.interactiveSurface));
          expect(collapseDeco.border, isNull);
          expect(
            _firstSvgIconInside(
              tester,
              const ValueKey<String>('collapse_toggle_box_0'),
            ).color,
            equals(studioTheme.secondaryText),
          );
        },
      );
    },
  );
}
