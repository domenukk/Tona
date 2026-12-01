import 'dart:io';
import 'dart:ui' as ui;

import 'package:flutter/material.dart';
import 'package:flutter/rendering.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:tona/main.dart';
import 'package:tona/src/features/sequencer/sampler_chop_widgets.dart';
import 'package:tona/src/features/studio/automation_lanes_view.dart';

import 'test_font_loader.dart';

final String? _kExplicitScreenshotsDir =
    Platform.environment['TONA_SCREENSHOT_DIR'];

Future<void> _verifyOrMatchGolden(
  WidgetTester tester,
  Key rootKey,
  String fileName,
) async {
  if (_kExplicitScreenshotsDir != null) {
    Directory(_kExplicitScreenshotsDir!).createSync(recursive: true);
    await expectLater(
      find.byKey(rootKey),
      matchesGoldenFile('$_kExplicitScreenshotsDir/$fileName'),
    );
    return;
  }
  final boundary = tester.renderObject<RenderRepaintBoundary>(
    find.byKey(rootKey),
  );
  await tester.runAsync(() async {
    final ui.Image image = await boundary.toImage(pixelRatio: 1.0);
    expect(image.width, equals(1280));
    expect(image.height, equals(800));
    image.dispose();
  });
}

const List<String> _kOwnedProductionFiles = <String>[
  'lib/src/features/sequencer/drum_and_euclidean_row_part.dart',
  'lib/src/features/sequencer/sampler_chop_widgets_browser_part.dart',
  'lib/src/features/studio/center_primary_workspace_mixer_part.dart',
  'lib/src/features/arranger/in_place_arrangement_mixer.dart',
  'lib/src/features/studio/sidechain_picker_card.dart',
  'lib/src/features/studio/bottom_detail_tray_automation_part.dart',
  'lib/src/features/studio/automation_lanes_view.dart',
];

TonaRustBridge _openIsolatedBridge(String tag) {
  final dir = Directory(
    '../target/m14342_test_storage/tona_m14342_${tag}_${DateTime.now().microsecondsSinceEpoch}',
  )..createSync(recursive: true);
  addTearDown(() {
    if (dir.existsSync()) {
      dir.deleteSync(recursive: true);
    }
  });
  return TonaRustBridge.open(storageDirPath: dir.path);
}

void _assertCleanBorderlessBadge(
  WidgetTester tester,
  Key key, {
  required String label,
}) {
  final finder = find.byKey(key, skipOffstage: false);
  expect(finder, findsWidgets, reason: 'Expected $label ($key) to be mounted');
  for (final container in tester.widgetList<Container>(finder)) {
    final box = container.decoration as BoxDecoration?;
    if (box == null) continue;
    expect(box.color, equals(Colors.transparent), reason: '$label color');
    expect(box.borderRadius, equals(BorderRadius.circular(5.0)));
    if (box.border != null) {
      final border = box.border! as Border;
      for (final side in <BorderSide>[
        border.top,
        border.bottom,
        border.left,
        border.right,
      ]) {
        expect(side.color, equals(Colors.transparent), reason: '$label border');
        expect(side.width, closeTo(0.8, 1e-3), reason: '$label border width');
      }
    }
  }
  final textFinder = find.descendant(
    of: finder.first,
    matching: find.byType(Text),
    skipOffstage: false,
  );
  expect(textFinder, findsWidgets, reason: '$label must contain Text');
  final features =
      tester.widget<Text>(textFinder.first).style?.fontFeatures ??
      const <FontFeature>[];
  expect(
    features.contains(const FontFeature.tabularFigures()),
    isTrue,
    reason: '$label text style must include FontFeature.tabularFigures()',
  );
}

Widget _buildBanner(String text) => Container(
  padding: const EdgeInsets.symmetric(horizontal: 12.0, vertical: 7.0),
  decoration: BoxDecoration(
    color: AppConstants.toolbarSurface,
    borderRadius: BorderRadius.circular(5.0),
    border: Border.all(color: AppConstants.subtleDivider, width: 0.8),
  ),
  child: Text(
    text,
    style: const TextStyle(
      fontFamily: AppConstants.monoFontFamily,
      fontSize: 11.0,
      height: 1.0,
      fontWeight: FontWeight.w700,
      color: AppConstants.accentCyan,
      fontFeatures: <FontFeature>[FontFeature.tabularFigures()],
    ),
  ),
);

void main() {
  setUpAll(() async {
    TestWidgetsFlutterBinding.ensureInitialized();
    await loadRealTestFonts();
  });

  testWidgets(
    'Golden 01: Mix Console, InPlaceArrangementMixer, SidechainPickerCard & AutomationLanesView clean borderless badges + functional interactive buttons',
    (WidgetTester tester) async {
      await tester.binding.setSurfaceSize(const Size(1280, 800));
      tester.view.physicalSize = const Size(1280, 800);
      tester.view.devicePixelRatio = 1.0;
      addTearDown(() async {
        await tester.binding.setSurfaceSize(null);
        tester.view.resetPhysicalSize();
        tester.view.resetDevicePixelRatio();
      });

      final controller = TonaStudioController(
        bridge: _openIsolatedBridge('g01'),
        initialIsPlaying: false,
      );
      addTearDown(controller.dispose);
      await controller.initialize(
        startTelemetryLoop: false,
        restoreFromDisk: false,
      );
      controller.loadScript('''
bpm: 128
root: C3
scale: #minor
automix: off

kick = Drum(#kick, punch: 0.82, decay: 210.ms)
snare = Drum(#snare, snappy: 0.72, decay: 180.ms)
bass_02 = PolySynth(waveform: #saw, cutoff: 640.hz, res: 0.38).compress(ratio: 4.0, sidechain: kick)
lead_03 = PolySynth(waveform: #saw, cutoff: 1850.hz).reverb(room: 0.75, mix: 0.25)

#groove_01 4.bars {
    kick    [X _ _ _  X _ _ _  X _ _ _  X _ _ _]
    snare   [_ _ _ _  X _ _ _  _ _ _ _  X _ _ _]
    bass_02 [C2 _ C2 Eb2  _ F2 _ G2  _ Bb1 _ C2  _ Eb2 F2 G2]@0.25
    lead_03 [C4 _ Eb4 _  G4 _ Bb4 _  C5 _ Bb4 _  G4 _ Eb4 _]@0.25
}
''', quantized: false);
      controller.selectInstrument('bass_02');
      controller.setViewMode(StudioViewMode.mix);

      final trayController = BottomDetailTrayController(
        initialTab: BottomDetailTab.automation,
        initialExpanded: true,
        initialHeight: 270.0,
      );
      addTearDown(trayController.dispose);
      String? activeSidechainSource = 'kick';

      await tester.pumpWidget(
        MaterialApp(
          debugShowCheckedModeBanner: false,
          theme: ThemeData.dark(useMaterial3: true),
          home: StudioThemeScope(
            theme: controller.themeManager.theme,
            child: Scaffold(
              backgroundColor: AppConstants.workbenchBackground,
              body: RepaintBoundary(
                key: const Key('m14342_golden_01_root'),
                child: StatefulBuilder(
                  builder: (BuildContext context, StateSetter setHostState) {
                    return ListenableBuilder(
                      listenable: controller,
                      builder: (BuildContext context, _) {
                        final strips = controller.arrangementTrackStrips;
                        return Container(
                          width: 1280.0,
                          height: 800.0,
                          color: AppConstants.workbenchBackground,
                          padding: const EdgeInsets.all(10.0),
                          child: Column(
                            crossAxisAlignment: CrossAxisAlignment.stretch,
                            children: <Widget>[
                              _buildBanner(
                                'M14.342 (M17.5) · Clean Borderless Mix Console, InPlaceArrangementMixer, SidechainPickerCard & AutomationLanesView + Functional Buttons',
                              ),
                              const SizedBox(height: 8.0),
                              Expanded(
                                child: Row(
                                  crossAxisAlignment:
                                      CrossAxisAlignment.stretch,
                                  children: <Widget>[
                                    Expanded(
                                      flex: 7,
                                      child: Container(
                                        clipBehavior: Clip.antiAlias,
                                        decoration: BoxDecoration(
                                          color: AppConstants.canvasSurface,
                                          borderRadius: BorderRadius.circular(
                                            5.0,
                                          ),
                                          border: Border.all(
                                            color: AppConstants.subtleDivider,
                                            width: 0.8,
                                          ),
                                        ),
                                        child: CenterPrimaryWorkspace(
                                          controller: controller,
                                        ),
                                      ),
                                    ),
                                    const SizedBox(width: 8.0),
                                    Expanded(
                                      flex: 5,
                                      child: Container(
                                        padding: const EdgeInsets.all(8.0),
                                        decoration: BoxDecoration(
                                          color: AppConstants.canvasSurface,
                                          borderRadius: BorderRadius.circular(
                                            5.0,
                                          ),
                                          border: Border.all(
                                            color: AppConstants.subtleDivider,
                                            width: 0.8,
                                          ),
                                        ),
                                        child: Column(
                                          crossAxisAlignment:
                                              CrossAxisAlignment.stretch,
                                          children: <Widget>[
                                            SidechainPickerCard(
                                              targetTrack: 'bass_02',
                                              targetDevice: 'compress',
                                              availableSources: const <String>[
                                                'kick',
                                                'snare',
                                                'lead_03',
                                              ],
                                              currentSource:
                                                  activeSidechainSource,
                                              isDucking:
                                                  activeSidechainSource != null,
                                              onSourceChanged: (
                                                String? nextSource,
                                              ) {
                                                setHostState(
                                                  () =>
                                                      activeSidechainSource =
                                                          nextSource,
                                                );
                                                controller
                                                    .applySidechainRouting(
                                                      targetTrack: 'bass_02',
                                                      sourceTrack:
                                                          nextSource ?? 'None',
                                                      targetDevice: 'compress',
                                                    );
                                              },
                                            ),
                                            const SizedBox(height: 6.0),
                                            InPlaceArrangementMixer(
                                              tracks: strips,
                                              isVisible: true,
                                              headerOnly: true,
                                              width: 480.0,
                                              onVolumeChanged:
                                                  controller
                                                      .updateTrackVolumeLive,
                                              onPanChanged:
                                                  controller.updateTrackPan,
                                              onToggleMute:
                                                  controller.toggleTrackMute,
                                              onToggleSolo:
                                                  controller.toggleTrackSolo,
                                              onToggleArm:
                                                  controller.toggleTrackArm,
                                            ),
                                            Expanded(
                                              child: InPlaceArrangementMixer(
                                                tracks: strips,
                                                isVisible: true,
                                                horizontalDockMode: true,
                                                onVolumeChanged:
                                                    controller
                                                        .updateTrackVolumeLive,
                                                onPanChanged:
                                                    controller.updateTrackPan,
                                                onToggleMute:
                                                    controller.toggleTrackMute,
                                                onToggleSolo:
                                                    controller.toggleTrackSolo,
                                                onToggleArm:
                                                    controller.toggleTrackArm,
                                              ),
                                            ),
                                          ],
                                        ),
                                      ),
                                    ),
                                  ],
                                ),
                              ),
                              const SizedBox(height: 8.0),
                              SizedBox(
                                height: 270.0,
                                child: BottomDetailTray(
                                  controller: controller,
                                  trayController: trayController,
                                ),
                              ),
                            ],
                          ),
                        );
                      },
                    );
                  },
                ),
              ),
            ),
          ),
        ),
      );
      await tester.pumpAndSettle();

      expect(tester.takeException(), isNull);
      expect(find.byType(CenterPrimaryWorkspace), findsOneWidget);
      expect(find.byType(InPlaceArrangementMixer), findsWidgets);
      expect(find.byType(SidechainPickerCard), findsOneWidget);
      expect(find.byType(BottomDetailTray), findsOneWidget);
      expect(find.byType(AutomationLanesView), findsOneWidget);

      expect(
        find.byKey(const Key('mixer_console_lufs_badge'), skipOffstage: false),
        findsNothing,
      );

      for (final entry
          in <Key, String>{
            const Key('mixer_console_title_badge'): 'Mix Console title badge',
            const Key('mixer_master_title_badge'):
                'Mix Console Master title badge',
            const Key('mixer_master_output_bus_pill'): 'Master Main Out badge',
            const Key('mixer_fader_db_badge_master'): 'Master fader dB badge',
            const Key('in_place_mixer_header_badge'):
                'InPlace mixer header badge',
            const Key('in_place_master_title_badge'):
                'InPlace Master title badge',
            const Key('in_place_master_output_bus_badge'): 'InPlace Master bus',
            const Key('in_place_fader_db_badge_master'):
                'InPlace Master fader dB badge',
            const Key('sidechain_header_title_badge'): 'Sidechain header badge',
            const Key('sidechain_source_label_badge'): 'Sidechain source label',
            const Key('sidechain_item_badge_kick'):
                'Sidechain selected item badge',
            const Key('automation_toolbar_lane_label_badge'):
                'Automation Lane:',
            const ValueKey<String>('automation_lane_path_badge_0'): 'Lane path',
            const ValueKey<String>('automation_yaxis_max_badge_0'):
                'Y-axis max',
            const ValueKey<String>('automation_yaxis_mid_badge_0'):
                'Y-axis mid',
            const ValueKey<String>('automation_yaxis_min_badge_0'):
                'Y-axis min',
          }.entries) {
        _assertCleanBorderlessBadge(tester, entry.key, label: entry.value);
      }

      for (final trackId in const <String>[
        'kick',
        'snare',
        'bass_02',
        'lead_03',
      ]) {
        for (final prefix in const <String>[
          'mixer_strip_title_badge_',
          'mixer_output_bus_badge_',
          'pan_readout_badge_',
          'mixer_fader_db_badge_',
          'mixer_send_badge_a_',
          'mixer_send_badge_b_',
          'in_place_strip_title_badge_',
          'in_place_vertical_bus_badge_',
          'in_place_fader_db_badge_',
        ]) {
          _assertCleanBorderlessBadge(
            tester,
            Key('$prefix$trackId'),
            label: '$prefix$trackId',
          );
        }
      }

      // Functionally test Mute (M), Solo (S), Record Arm (R)
      ArrangementTrackStrip stripById(String id) =>
          controller.arrangementTrackStrips.firstWhere((s) => s.trackId == id);
      expect(stripById('kick').isMuted, isFalse);
      await tester.tap(find.byKey(const Key('in_place_mute_kick')).first);
      await tester.pumpAndSettle();
      expect(stripById('kick').isMuted, isTrue);
      await tester.tap(find.byKey(const Key('in_place_mute_kick')).first);
      await tester.pumpAndSettle();
      expect(stripById('kick').isMuted, isFalse);

      expect(stripById('snare').isSoloed, isFalse);
      await tester.tap(find.byKey(const Key('in_place_solo_snare')).first);
      await tester.pumpAndSettle();
      expect(stripById('snare').isSoloed, isTrue);
      await tester.tap(find.byKey(const Key('in_place_solo_snare')).first);
      await tester.pumpAndSettle();
      expect(stripById('snare').isSoloed, isFalse);

      expect(stripById('bass_02').isArmed, isFalse);
      await tester.tap(find.byKey(const Key('in_place_arm_bass_02')).first);
      await tester.pumpAndSettle();
      expect(stripById('bass_02').isArmed, isTrue);

      // Master Limiter toggle badge (-1.0 dB default -> 0.0 dB -> -1.0 dB)
      final limiterBadgeFinder = find.byKey(
        const Key('master_limiter_toggle_badge'),
      );
      await tester.ensureVisible(limiterBadgeFinder);
      await tester.pumpAndSettle();
      await tester.tap(limiterBadgeFinder);
      await tester.pump(const Duration(milliseconds: 350));
      await tester.pumpAndSettle();
      expect(controller.masterLimiterCeilingDb, closeTo(0.0, 1e-3));
      await tester.tap(limiterBadgeFinder);
      await tester.pump(const Duration(milliseconds: 350));
      await tester.pumpAndSettle();
      expect(controller.masterLimiterCeilingDb, closeTo(-1.0, 1e-3));

      // Automation + Point / - Delete buttons
      final beforePtKeys = <ValueKey<String>>{
        for (int i = 0; i < 16; i++)
          if (find
              .byKey(ValueKey<String>('point_handle_0_$i'))
              .evaluate()
              .isNotEmpty)
            ValueKey<String>('point_handle_0_$i'),
      };
      await tester.tap(find.byKey(BottomDetailTrayKeys.automationAddPointBtn));
      await tester.pumpAndSettle();
      final afterPtKeys = <ValueKey<String>>{
        for (int i = 0; i < 16; i++)
          if (find
              .byKey(ValueKey<String>('point_handle_0_$i'))
              .evaluate()
              .isNotEmpty)
            ValueKey<String>('point_handle_0_$i'),
      };
      expect(afterPtKeys.length, equals(beforePtKeys.length + 1));
      await tester.tap(
        find.byKey(BottomDetailTrayKeys.automationDeletePointBtn),
      );
      await tester.pumpAndSettle();
      final afterDelKeys = <ValueKey<String>>{
        for (int i = 0; i < 16; i++)
          if (find
              .byKey(ValueKey<String>('point_handle_0_$i'))
              .evaluate()
              .isNotEmpty)
            ValueKey<String>('point_handle_0_$i'),
      };
      expect(afterDelKeys.length, equals(beforePtKeys.length));
      await tester.tap(find.byKey(BottomDetailTrayKeys.automationAddPointBtn));
      await tester.pumpAndSettle();
      final afterReAddKeys = <ValueKey<String>>{
        for (int i = 0; i < 16; i++)
          if (find
              .byKey(ValueKey<String>('point_handle_0_$i'))
              .evaluate()
              .isNotEmpty)
            ValueKey<String>('point_handle_0_$i'),
      };
      expect(afterReAddKeys.length, equals(beforePtKeys.length + 1));

      // Sidechain × CLEAR button + dropdown re-route
      expect(controller.sourceCode.contains('sidechain: kick'), isTrue);
      await tester.tap(find.byKey(const Key('sidechain_clear_btn')));
      await tester.pump(const Duration(milliseconds: 350));
      await tester.pumpAndSettle();
      expect(controller.sourceCode.contains('sidechain: kick'), isFalse);
      expect(find.byKey(const Key('sidechain_clear_btn')), findsNothing);
      expect(find.text('OFF'), findsOneWidget);

      await tester.tap(find.byKey(const Key('sidechain_picker_dropdown')));
      await tester.pumpAndSettle();
      await tester.tap(find.byKey(const Key('sidechain_item_badge_kick')).last);
      await tester.pumpAndSettle();
      expect(controller.sourceCode.contains('sidechain: kick'), isTrue);
      expect(find.byKey(const Key('sidechain_clear_btn')), findsOneWidget);

      await _verifyOrMatchGolden(
        tester,
        const Key('m14342_golden_01_root'),
        'iter272_01_clean_borderless_mixer_sidechain_and_automation_lanes.png',
      );

      await tester.pumpWidget(
        MaterialApp(
          home: Scaffold(
            body: SizedBox(
              width: 1280.0,
              height: 800.0,
              child: LiveStudioAppShell(controller: controller),
            ),
          ),
        ),
      );
      await tester.pump();
      expect(find.byKey(const Key('mixer_console_lufs_badge')), findsNothing);
      expect(find.byKey(const Key('top_bar_master_meter')), findsOneWidget);
    },
  );

  testWidgets(
    'Golden 02: DrumMatrixTouchStudio Rows & SamplerDiskBrowserCard Sample Cards clean borderless badges + functional interactive buttons',
    (WidgetTester tester) async {
      await tester.binding.setSurfaceSize(const Size(1280, 800));
      tester.view.physicalSize = const Size(1280, 800);
      tester.view.devicePixelRatio = 1.0;
      addTearDown(() async {
        await tester.binding.setSurfaceSize(null);
        tester.view.resetPhysicalSize();
        tester.view.resetDevicePixelRatio();
      });

      final controller = TonaStudioController(
        bridge: _openIsolatedBridge('g02'),
        initialIsPlaying: false,
      );
      addTearDown(controller.dispose);
      await controller.initialize(
        startTelemetryLoop: false,
        restoreFromDisk: false,
      );
      controller.loadScript('''
bpm: 128
root: C3
scale: #minor
automix: off

kick = Drum(#kick, punch: 0.8, decay: 210ms)
snare = Drum(#snare, snap: 0.72, decay: 180ms)
hats = Drum(#hat_closed, decay: 65ms)
amen_chop = Sample("drum_break_120bpm.wav").slice(16)

#groove_01 4bars {
    kick      [X _ _ _  X _ _ _  X _ _ _  X _ _ _]
    snare     [_ _ _ _  X _ _ _  _ _ _ _  X _ _ _]
    hats      [x x x x  x x x x  x x x x  x x x x]
    amen_chop [0 1 2 3*2  4 5 6 7.rev  8 9 10 11  12 13 14 15]@0.25
}
''', quantized: false);

      await tester.pumpWidget(
        MaterialApp(
          debugShowCheckedModeBanner: false,
          theme: ThemeData.dark(useMaterial3: true),
          home: StudioThemeScope(
            theme: controller.themeManager.theme,
            child: Scaffold(
              backgroundColor: AppConstants.workbenchBackground,
              body: RepaintBoundary(
                key: const Key('m14342_golden_02_root'),
                child: Container(
                  width: 1280.0,
                  height: 800.0,
                  color: AppConstants.workbenchBackground,
                  padding: const EdgeInsets.all(10.0),
                  child: Column(
                    crossAxisAlignment: CrossAxisAlignment.stretch,
                    children: <Widget>[
                      _buildBanner(
                        'M14.342 (M17.5) · Clean Borderless DrumMatrixTouchStudio Rows & SamplerDiskBrowserCard Sample Tiles + Functional Buttons',
                      ),
                      const SizedBox(height: 8.0),
                      Expanded(
                        flex: 4,
                        child: Container(
                          clipBehavior: Clip.antiAlias,
                          decoration: BoxDecoration(
                            color: AppConstants.canvasSurface,
                            borderRadius: BorderRadius.circular(5.0),
                            border: Border.all(
                              color: AppConstants.subtleDivider,
                              width: 0.8,
                            ),
                          ),
                          child: DrumMatrixTouchStudio(controller: controller),
                        ),
                      ),
                      const SizedBox(height: 8.0),
                      Expanded(
                        flex: 6,
                        child: Container(
                          clipBehavior: Clip.antiAlias,
                          decoration: BoxDecoration(
                            color: AppConstants.canvasSurface,
                            borderRadius: BorderRadius.circular(5.0),
                            border: Border.all(
                              color: AppConstants.subtleDivider,
                              width: 0.8,
                            ),
                          ),
                          child: SamplerChopStudioPanel(controller: controller),
                        ),
                      ),
                    ],
                  ),
                ),
              ),
            ),
          ),
        ),
      );
      await tester.pumpAndSettle();

      await tester.tap(
        find.byKey(const Key('sampler_toggle_disk_browser_btn')),
      );
      await tester.pumpAndSettle();

      expect(tester.takeException(), isNull);
      expect(find.byType(DrumMatrixTouchStudio), findsOneWidget);
      expect(find.byType(SamplerChopStudioPanel), findsOneWidget);
      expect(find.byType(SamplerDiskBrowserCard), findsOneWidget);

      for (final voiceId in const <String>['kick', 'snare', 'hats']) {
        _assertCleanBorderlessBadge(
          tester,
          Key('drum_voice_mode_badge_$voiceId'),
          label: 'drum_voice_mode_badge_$voiceId',
        );
        expect(
          find.byKey(Key('drum_voice_name_badge_$voiceId')),
          findsOneWidget,
        );
      }

      for (final entry in controller.allAvailableSamples) {
        _assertCleanBorderlessBadge(
          tester,
          Key('disk_sample_title_badge_${entry.fileName}'),
          label: 'disk_sample_title_badge_${entry.fileName}',
        );
        _assertCleanBorderlessBadge(
          tester,
          Key('disk_sample_desc_badge_${entry.fileName}'),
          label: 'disk_sample_desc_badge_${entry.fileName}',
        );
      }

      // Functionally test drum step cell, Euclid, sample card, Jungle Amen preset, Reverse, and Normalize
      expect(controller.lens.drumPatterns[0].steps[1].state, DrumStepState.off);
      await tester.tap(find.byKey(const Key('drum_step_cell_0_1')));
      await tester.pumpAndSettle();
      expect(controller.lens.drumPatterns[0].steps[1].state, DrumStepState.hit);

      expect(controller.lens.drumPatterns[1].euclideanHits, isNull);
      await tester.tap(find.byKey(const Key('drum_pattern_select_1')));
      await tester.pumpAndSettle();
      await tester.tap(find.byKey(const Key('drum_convert_mode_1')));
      await tester.pumpAndSettle();
      expect(controller.lens.drumPatterns[1].euclideanHits, equals(2));
      expect(controller.sourceCode.contains('[x(2, 16)]'), isTrue);
      for (final prefix in const <String>[
        'drum_euclid_hits_badge_',
        'drum_euclid_steps_badge_',
        'drum_euclid_rot_badge_',
      ]) {
        _assertCleanBorderlessBadge(
          tester,
          Key('${prefix}snare'),
          label: '${prefix}snare',
        );
      }

      expect(controller.activeSampleChop?.samplePath, 'drum_break_120bpm.wav');
      await tester.tap(
        find.byKey(const Key('disk_sample_card_amen_break_168bpm.wav')),
      );
      await tester.pumpAndSettle();
      expect(controller.activeSampleChop?.samplePath, 'amen_break_168bpm.wav');
      expect(controller.sourceCode.contains('amen_break_168bpm.wav'), isTrue);

      final jungleAmenFinder = find.byKey(
        const Key('sampler_preset_jungle_amen'),
      );
      await tester.ensureVisible(jungleAmenFinder);
      await tester.pumpAndSettle();
      await tester.tap(jungleAmenFinder);
      await tester.pumpAndSettle();
      expect(controller.activeSampleChop!.steps[2].sliceIndex, equals(4));
      expect(controller.activeSampleChop!.steps[11].repeatCount, equals(4));

      final reverseToggleFinder = find.byKey(
        const Key('sampler_rev_audition_toggle'),
      );
      await tester.ensureVisible(reverseToggleFinder);
      await tester.pumpAndSettle();
      await tester.tap(reverseToggleFinder);
      await tester.pumpAndSettle();
      final reverseBox = tester.widget<Container>(
        find.byKey(const Key('sampler_reverse_slice_btn')),
      );
      final reverseDeco = reverseBox.decoration! as BoxDecoration;
      expect(
        (reverseDeco.border! as Border).top.color,
        equals(AppConstants.accentLavender),
      );
      expect(find.text('#0 · rev'), findsOneWidget);
      expect(
        find.descendant(
          of: find.byKey(const Key('sampler_reverse_slice_btn')),
          matching: find.text('Reverse'),
        ),
        findsOneWidget,
      );

      await tester.tap(find.byKey(const Key('sampler_normalize_btn')));
      await tester.pumpAndSettle();
      expect(
        controller.preferencesVm.hoverInfoNotifier.value.contains(
          'Normalized amen_break_168bpm.wav',
        ),
        isTrue,
      );

      await tester.ensureVisible(
        find.byKey(const Key('sampler_disk_catalog_card')),
      );
      await tester.pumpAndSettle();

      for (final relPath in _kOwnedProductionFiles) {
        final file = File(relPath);
        expect(file.existsSync(), isTrue, reason: 'Missing $relPath');
        final lineCount = file.readAsStringSync().split('\n').length - 1;
        expect(lineCount, lessThan(1199), reason: '$relPath >= 1,199 lines');
      }

      await _verifyOrMatchGolden(
        tester,
        const Key('m14342_golden_02_root'),
        'iter272_02_clean_borderless_drum_rows_and_sampler_sample_cards.png',
      );
    },
  );
}
