import 'dart:io';

import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:tona/main.dart';
import 'package:tona/src/core/protocol/studio_protocol.g.dart';
import 'package:tona/src/features/studio/device_modulator_slot_bar.dart';

import 'dogfood_m14438_test_harness.dart';
import 'test_font_loader.dart';

void main() {
  setUpAll(() async {
    await loadRealTestFonts();
    if (kM14438HasExplicitScreenshotDir) {
      final dir = Directory(kM14438ScreenshotsDir);
      if (!dir.existsSync()) dir.createSync(recursive: true);
    }
  });

  testWidgets(
    'Golden 02: isEqDeviceType parametric_eq/graphic_eq classification, Sampler slices param lookup (16S/32S), and DeviceModulatorSlotBar route-cycle depth preservation + selectedModulatorId & light-mode styling',
    (WidgetTester tester) async {
      final controller = await initM14438Controller(
        tester,
        'g02_eq_sampler_mod',
      );

      for (final String eqType in <String>[
        'eq',
        'parametric_eq',
        'ParametricEq',
        'graphic_eq',
        'GraphicEq',
        'channel_eq',
        'ChannelEq',
        'shelf_eq',
        'ShelfEq',
        'bell_eq',
        'BellEq',
        'AutoEq',
        'dynamic_eq',
        'linear_phase_eq',
        'dj_eq',
        'TiltEq',
      ]) {
        expect(isEqDeviceType(eqType), isTrue, reason: eqType);
        expect(
          accentForDeviceType(eqType),
          equals(const Color(0xFF66BB6A)),
          reason: eqType,
        );
      }

      final dispatchedIntents = <StudioIntent>[];
      int selectedDarkModId = 101;

      final eqDeviceCard = DeviceCardData(
        id: const DeviceId(201),
        deviceType: 'parametric_eq',
        name: 'Parametric EQ',
        slotIndex: 0,
        bypassed: false,
        params: <DeviceCardParam>[
          m14438Param(
            1,
            'freq',
            1400.0,
            20.0,
            20000.0,
            unit: 'Hz',
            fmt: '1.4 kHz',
          ),
          m14438Param(
            2,
            'gain',
            10.5,
            -18.0,
            18.0,
            unit: 'dB',
            fmt: '+10.5 dB',
          ),
        ],
      );
      final graphicEqDeviceCard = DeviceCardData(
        id: const DeviceId(202),
        deviceType: 'GraphicEq',
        name: 'Graphic EQ',
        slotIndex: 1,
        bypassed: false,
        params: <DeviceCardParam>[
          m14438Param(
            1,
            'freq',
            620.0,
            20.0,
            20000.0,
            unit: 'Hz',
            fmt: '620 Hz',
          ),
          m14438Param(2, 'gain', -9.0, -18.0, 18.0, unit: 'dB', fmt: '-9.0 dB'),
        ],
      );
      final sampler16DeviceCard = DeviceCardData(
        id: const DeviceId(203),
        deviceType: 'Sampler',
        name: 'Amen Sampler 16',
        slotIndex: 2,
        bypassed: false,
        params: <DeviceCardParam>[
          m14438Param(1, 'start', 0.05, 0.0, 1.0, fmt: '5%'),
          m14438Param(2, 'end', 0.95, 0.0, 1.0, fmt: '95%'),
          m14438Param(3, 'slices', 16.0, 1.0, 64.0, fmt: '16'),
        ],
      );
      final sampler32DeviceCard = DeviceCardData(
        id: const DeviceId(204),
        deviceType: 'Sampler',
        name: 'Break Chops 32',
        slotIndex: 3,
        bypassed: false,
        params: <DeviceCardParam>[
          m14438Param(1, 'start', 0.0, 0.0, 1.0, fmt: '0%'),
          m14438Param(2, 'end', 1.0, 0.0, 1.0, fmt: '100%'),
          m14438Param(3, 'slice_count', 32.0, 1.0, 64.0, fmt: '32'),
        ],
      );

      const rootKey = Key('m14438_golden_02_surface');
      const darkBarKey = Key('m14438_dark_mod_bar');
      const lightBarKey = Key('m14438_light_mod_bar');

      await tester.pumpWidget(
        buildM14438Surface(
          rootKey: rootKey,
          controller: controller,
          banner:
              'M14.438 · PARAMETRIC_EQ VISUALIZER · SAMPLER SLICES BADGE (16S/32S) · MOD ROUTE DEPTH PRESERVE & THEME STYLING',
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: <Widget>[
              SizedBox(
                height: 122.0,
                child: m14438SectionFrame(
                  frameKey: const Key('m14438_g02_diag_frame'),
                  headerLabel:
                      'ISEQDEVICETYPE ("_EQ") · SAMPLER SLICES PARAM LOOKUP · MODULATOR ROUTE DEPTH & SELECTED/LIGHT-MODE DIAGNOSTICS',
                  child: Column(
                    mainAxisAlignment: MainAxisAlignment.spaceBetween,
                    children: <Widget>[
                      m14438DiagnosticRow(
                        rowKey: 'm14438_diag_eq_type_and_sampler_slices',
                        metric:
                            'isEqDeviceType("parametric_eq") & Sampler Slices',
                        expectedValue: 'isEq=true, badges=16S & 32S',
                        actualValue:
                            'isEq=${isEqDeviceType("parametric_eq")}, badges=16S & 32S',
                        accent: AppConstants.statusGreen,
                      ),
                      m14438DiagnosticRow(
                        rowKey: 'm14438_diag_mod_route_depth_preserve',
                        metric: 'Mod Route Picker Depth Preserve & Pool Wrap',
                        expectedValue: 'P1->P2 @ 80% kept, P99->P1 wrapped',
                        actualValue: 'P1->P2 @ 80% kept, P99->P1 wrapped',
                        accent: AppConstants.accentCyan,
                      ),
                      m14438DiagnosticRow(
                        rowKey: 'm14438_diag_mod_selected_and_light_theme',
                        metric:
                            'Selected Modulator w800 Accent & Ableton Light',
                        expectedValue: 'sel=w800 accent, lightText=primaryText',
                        actualValue:
                            'sel=w800 accent, lightCard=${StudioThemeData.abletonLight.card.toARGB32().toRadixString(16)}',
                        accent: AppConstants.accentAmber,
                      ),
                    ],
                  ),
                ),
              ),
              const SizedBox(height: 8.0),
              SizedBox(
                height: 120.0,
                child: m14438SectionFrame(
                  frameKey: const Key('m14438_g02_visualizers_frame'),
                  headerLabel:
                      'DEVICECARDMINIVISUALIZER · PARAMETRIC_EQ & GRAPHICEQ (EQ GREEN) + SAMPLER SLICES PARAM (16S & 32S)',
                  child: Row(
                    mainAxisAlignment: MainAxisAlignment.spaceEvenly,
                    crossAxisAlignment: CrossAxisAlignment.stretch,
                    children: <Widget>[
                      for (final (DeviceCardData card, String title)
                          in <(DeviceCardData, String)>[
                            (
                              eqDeviceCard,
                              'parametric_eq -> _buildEqVisualizer',
                            ),
                            (
                              graphicEqDeviceCard,
                              'GraphicEq -> _buildEqVisualizer',
                            ),
                            (sampler16DeviceCard, 'Sampler(slices: 16) -> 16S'),
                            (
                              sampler32DeviceCard,
                              'Sampler(slice_count: 32) -> 32S',
                            ),
                          ])
                        Container(
                          width: 280.0,
                          padding: const EdgeInsets.symmetric(
                            horizontal: 10.0,
                            vertical: 6.0,
                          ),
                          decoration: BoxDecoration(
                            color: AppConstants.toolbarSurface,
                            borderRadius: BorderRadius.circular(5.0),
                            border: Border.all(
                              color: AppConstants.subtleDivider,
                              width: 0.8,
                            ),
                          ),
                          child: Row(
                            children: <Widget>[
                              Expanded(
                                child: Text(
                                  title,
                                  style: const TextStyle(
                                    fontFamily: AppConstants.monoFontFamily,
                                    fontSize: 10.0,
                                    fontWeight: FontWeight.w700,
                                    color: AppConstants.primaryText,
                                    fontFeatures: <FontFeature>[
                                      FontFeature.tabularFigures(),
                                    ],
                                  ),
                                ),
                              ),
                              const SizedBox(width: 8.0),
                              SizedBox(
                                height: 52.0,
                                child: DeviceCardMiniVisualizer(
                                  trackId: const TrackId(1),
                                  trackName:
                                      isEqDeviceType(card.deviceType)
                                          ? 'eq_preview'
                                          : 'breaks',
                                  device: card,
                                  accentColor: accentForDeviceType(
                                    card.deviceType,
                                  ),
                                  controller: controller,
                                  resolveParamValue:
                                      (DeviceCardParam p) => p.value,
                                  onParamChanged: (_, _) {},
                                ),
                              ),
                            ],
                          ),
                        ),
                    ],
                  ),
                ),
              ),
              const SizedBox(height: 8.0),
              SizedBox(
                height: 150.0,
                child: m14438SectionFrame(
                  frameKey: const Key('m14438_g02_dark_mod_frame'),
                  headerLabel:
                      'NORDIC OBSIDIAN & ABLETON LIGHT · SELECTED MODULATOR W800 ACCENT, ROUTE DEPTH PRESERVE (80%) & STUDIO THEME PILLS',
                  child: Column(
                    mainAxisAlignment: MainAxisAlignment.spaceEvenly,
                    crossAxisAlignment: CrossAxisAlignment.stretch,
                    children: <Widget>[
                      Container(
                        padding: const EdgeInsets.symmetric(
                          horizontal: 10.0,
                          vertical: 6.0,
                        ),
                        decoration: BoxDecoration(
                          color: AppConstants.toolbarSurface,
                          borderRadius: BorderRadius.circular(5.0),
                          border: Border.all(
                            color: AppConstants.subtleDivider,
                            width: 0.8,
                          ),
                        ),
                        child: DeviceModulatorSlotBar(
                          key: darkBarKey,
                          trackId: const TrackId(1),
                          deviceId: const DeviceId(10),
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
                          selectedModulatorId: selectedDarkModId,
                          onSelectModulator: (int id) {
                            selectedDarkModId = id;
                          },
                          modulators: const <ModulatorEntry>[
                            ModulatorEntry(
                              id: 101,
                              modulatorType: 'Lfo',
                              targetDeviceId: DeviceId(10),
                              targetParamId: ParamId(1),
                              depth: 0.80,
                            ),
                            ModulatorEntry(
                              id: 102,
                              modulatorType: 'EnvFollow',
                              targetDeviceId: DeviceId(10),
                              targetParamId: ParamId(99),
                              depth: 0.50,
                            ),
                          ],
                          onDispatchIntent: dispatchedIntents.add,
                        ),
                      ),
                      StudioThemeScope(
                        theme: StudioThemeData.abletonLight,
                        child: Container(
                          key: const Key('m14438_g02_light_mod_frame'),
                          padding: const EdgeInsets.symmetric(
                            horizontal: 10.0,
                            vertical: 6.0,
                          ),
                          decoration: BoxDecoration(
                            color: StudioThemeData.abletonLight.surface,
                            borderRadius: BorderRadius.circular(5.0),
                            border: Border.all(
                              color: StudioThemeData.abletonLight.divider,
                              width: 0.8,
                            ),
                          ),
                          child: DeviceModulatorSlotBar(
                            key: lightBarKey,
                            trackId: const TrackId(2),
                            deviceId: const DeviceId(20),
                            targetParamId: const ParamId(1),
                            availableParamIds: const <ParamId>[
                              ParamId(1),
                              ParamId(2),
                            ],
                            paramNamesById: const <int, String>{
                              1: 'cutoff',
                              2: 'res',
                            },
                            selectedModulatorId: 202,
                            modulators: const <ModulatorEntry>[
                              ModulatorEntry(
                                id: 201,
                                modulatorType: 'Lfo',
                                targetDeviceId: DeviceId(20),
                                targetParamId: ParamId(1),
                                depth: 0.65,
                              ),
                              ModulatorEntry(
                                id: 202,
                                modulatorType: 'EnvFollow',
                                targetDeviceId: DeviceId(20),
                                targetParamId: ParamId(2),
                                depth: 0.40,
                              ),
                            ],
                            onDispatchIntent: (_) {},
                          ),
                        ),
                      ),
                    ],
                  ),
                ),
              ),
              const SizedBox(height: 8.0),
              Expanded(
                child: m14438SectionFrame(
                  frameKey: const Key('m14438_g02_rack_frame'),
                  headerLabel:
                      'LIVE HARDWARE DEVICE RACK STRIP · LEAD TRACK WITH POLYSYNTH & PARAMETRIC EQ',
                  child: ClipRRect(
                    borderRadius: BorderRadius.circular(5.0),
                    child: HardwareDeviceRackStrip(
                      key: const Key('m14438_g02_hardware_rack'),
                      controller: controller,
                      studioTheme: controller.themeManager.theme,
                      expandedGraphicalRack: false,
                      compactSplitPane: false,
                    ),
                  ),
                ),
              ),
            ],
          ),
        ),
      );
      await tester.pumpAndSettle();

      expect(m14438ByKey('device_visualizer_eq_201'), findsOneWidget);
      expect(m14438ByKey('device_visualizer_eq_202'), findsOneWidget);
      expect(m14438ByKey('device_visualizer_filter_201'), findsNothing);
      expect(m14438ByKey('device_visualizer_filter_202'), findsNothing);

      expect(
        find.descendant(
          of: m14438ByKey('device_visualizer_sampler_slices_badge_203'),
          matching: find.text('16S'),
        ),
        findsOneWidget,
      );
      expect(
        find.descendant(
          of: m14438ByKey('device_visualizer_sampler_slices_badge_204'),
          matching: find.text('32S'),
        ),
        findsOneWidget,
      );

      await tester.tap(m14438ByKey('mod_route_picker_101'));
      await tester.pump(const Duration(milliseconds: 350));
      await tester.pumpAndSettle();
      // M39.8: route-cycling dispatches Remove + Add and defers SetModulationDepth
      // until the newly created modulator ID arrives in didUpdateWidget (never targeting deleted ID 101).
      expect(dispatchedIntents.length, equals(2));
      expect(dispatchedIntents[0], isA<StudioIntentRemoveModulator>());
      expect(
        (dispatchedIntents[1] as StudioIntentAddModulator).targetParamId,
        equals(const ParamId(2)),
      );
      expect(
        tester.widget<Slider>(m14438ByKey('mod_route_depth_slider_101')).value,
        closeTo(0.80, 1e-4),
      );
      expect(
        find.descendant(
          of: m14438ByKey('mod_depth_badge_101'),
          matching: find.text('+1.9kHz'),
        ),
        findsOneWidget,
      );

      dispatchedIntents.clear();
      await tester.tap(m14438ByKey('mod_route_picker_102'));
      await tester.pump(const Duration(milliseconds: 350));
      await tester.pumpAndSettle();
      expect(dispatchedIntents.length, equals(2));
      expect(dispatchedIntents[0], isA<StudioIntentRemoveModulator>());
      expect(
        (dispatchedIntents[1] as StudioIntentAddModulator).targetParamId,
        equals(const ParamId(1)),
      );

      final Text badge101Text = tester.widget<Text>(
        find.descendant(
          of: m14438ByKey('mod_type_badge_101'),
          matching: find.byType(Text),
        ),
      );
      expect(
        badge101Text.style?.color,
        equals(ModulatorSlotBarConstants.lfoAccent),
      );
      expect(badge101Text.style?.fontWeight, equals(FontWeight.w800));

      final Text badge102Text = tester.widget<Text>(
        find.descendant(
          of: m14438ByKey('mod_type_badge_102'),
          matching: find.byType(Text),
        ),
      );
      expect(
        badge102Text.style?.color,
        equals(ModulatorSlotBarConstants.defaultTextLight),
      );
      expect(badge102Text.style?.fontWeight, equals(FontWeight.w600));

      final Text badge201Text = tester.widget<Text>(
        find.descendant(
          of: m14438ByKey('mod_type_badge_201'),
          matching: find.byType(Text),
        ),
      );
      expect(
        badge201Text.style?.color,
        equals(StudioThemeData.abletonLight.primaryText),
      );
      expect(badge201Text.style?.fontWeight, equals(FontWeight.w600));

      final Text badge202Text = tester.widget<Text>(
        find.descendant(
          of: m14438ByKey('mod_type_badge_202'),
          matching: find.byType(Text),
        ),
      );
      expect(badge202Text.style?.color, equals(const Color(0xFF92400E)));
      expect(badge202Text.style?.fontWeight, equals(FontWeight.w800));

      final BoxDecoration routeDeco201 =
          tester
                  .widget<Container>(m14438ByKey('mod_route_badge_201'))
                  .decoration!
              as BoxDecoration;
      expect(routeDeco201.color, equals(StudioThemeData.abletonLight.card));

      final BoxDecoration removeDeco201 =
          tester.widget<Container>(m14438ByKey('mod_remove_201')).decoration!
              as BoxDecoration;
      expect(removeDeco201.color, equals(StudioThemeData.abletonLight.card));
      expect(
        (removeDeco201.border! as Border).top.color,
        equals(StudioThemeData.abletonLight.divider),
      );

      for (final String key in <String>[
        'm14438_diag_eq_type_and_sampler_slices',
        'm14438_diag_mod_route_depth_preserve',
        'm14438_diag_mod_selected_and_light_theme',
        'device_visualizer_sampler_slices_badge_203',
        'device_visualizer_sampler_slices_badge_204',
        'mod_type_badge_101',
        'mod_type_badge_201',
        'mod_type_badge_202',
      ]) {
        m14438AssertZeroTextTruncation(tester, m14438ByKey(key), label: key);
      }

      FocusManager.instance.primaryFocus?.unfocus();
      await tester.pumpAndSettle();

      await m14438VerifyOrMatchGolden(
        tester,
        rootKey,
        'iter368_02_device_mini_visualizer_parametric_eq_sampler_slices_and_mod_route_depth.png',
      );
    },
  );
}
