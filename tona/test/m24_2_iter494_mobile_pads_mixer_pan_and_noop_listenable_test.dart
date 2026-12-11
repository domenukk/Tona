import 'dart:io';

import 'package:flutter/foundation.dart';
import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:tona/main.dart';
import 'package:tona/src/core/widgets/studio_controls.dart';
import 'package:tona/src/core/widgets/tactile_rotary_knob.dart';

import 'test_font_loader.dart';
import 'test_starter_fixtures.dart';

TonaRustBridge _openIsolatedBridge(String tag) {
  final dir = Directory.systemTemp.createTempSync('tona_m24_2_${tag}_');
  addTearDown(() {
    if (dir.existsSync()) {
      dir.deleteSync(recursive: true);
    }
  });
  return TonaRustBridge.open(storageDirPath: dir.path);
}

void main() {
  setUpAll(() async {
    TestWidgetsFlutterBinding.ensureInitialized();
    await loadRealTestFonts();
  });

  testWidgets(
    'M24.2 (a): Mobile 390x844 renders single-icon Device Rack, monochrome unselected Sample/Export pills, and Res 15% parity',
    (WidgetTester tester) async {
      await tester.binding.setSurfaceSize(const Size(390, 844));
      tester.view.physicalSize = const Size(390, 844);
      tester.view.devicePixelRatio = 1.0;
      addTearDown(() async {
        await tester.binding.setSurfaceSize(null);
        tester.view.resetPhysicalSize();
        tester.view.resetDevicePixelRatio();
      });

      final controller = TonaStudioController(
        bridge: _openIsolatedBridge('mobile_pads'),
        initialIsPlaying: false,
      );
      addTearDown(controller.dispose);
      await controller.initialize(
        startTelemetryLoop: false,
        restoreFromDisk: false,
      );
      controller.loadScript(kCompactSixTrackGrooveScript, quantized: false);

      await tester.pumpWidget(TonaLiveStudioApp(controller: controller));
      await tester.pumpAndSettle();

      // 1. Device Rack renders exactly 1 TonaSvgIcon + 'Device Rack' label
      final deviceRackBtn = find.byKey(
        const Key('mobile_open_device_rack_btn'),
      );
      expect(deviceRackBtn, findsOneWidget);
      expect(
        find.descendant(of: deviceRackBtn, matching: find.byType(TonaSvgIcon)),
        findsOneWidget,
      );
      expect(
        find.descendant(of: deviceRackBtn, matching: find.text('Device Rack')),
        findsOneWidget,
      );

      // 2. Unselected Sample and Export top-bar buttons use monochrome borderless pills matching Code & More
      final codeBtn = find.byKey(const Key('mobile_app_bar_code_button'));
      final moreBtn = find.byKey(const Key('mobile_app_bar_more_button'));
      final sampleBtn = find.byKey(
        const Key('mobile_app_bar_import_sample_button'),
      );
      final exportBtn = find.byKey(const Key('mobile_app_bar_export_button'));
      expect(
        find.byKey(const Key('mobile_app_bar_tona_brand_mark')),
        findsOneWidget,
      );
      expect(find.byKey(const Key('mobile_app_bar_bpm_badge')), findsOneWidget);
      expect(
        find.byKey(const Key('mobile_app_bar_play_pause_button')),
        findsOneWidget,
      );
      expect(codeBtn, findsOneWidget);
      expect(moreBtn, findsOneWidget);
      expect(sampleBtn, findsOneWidget);
      expect(exportBtn, findsOneWidget);

      final expectedMonoColor =
          tester
              .widget<Text>(
                find.descendant(of: moreBtn, matching: find.text('More')),
              )
              .style!
              .color!;
      final sampleTextColor =
          tester
              .widget<Text>(
                find.descendant(of: sampleBtn, matching: find.text('Sample')),
              )
              .style!
              .color;
      final exportTextColor =
          tester
              .widget<Text>(
                find.descendant(of: exportBtn, matching: find.text('Export')),
              )
              .style!
              .color;
      final sampleIconColor =
          tester
              .widget<TonaSvgIcon>(
                find.descendant(
                  of: sampleBtn,
                  matching: find.byType(TonaSvgIcon),
                ),
              )
              .color;
      final exportIconColor =
          tester
              .widget<TonaSvgIcon>(
                find.descendant(
                  of: exportBtn,
                  matching: find.byType(TonaSvgIcon),
                ),
              )
              .color;

      expect(sampleTextColor, equals(expectedMonoColor));
      expect(exportTextColor, equals(expectedMonoColor));
      expect(sampleIconColor, equals(expectedMonoColor));
      expect(exportIconColor, equals(expectedMonoColor));

      final moreBox =
          tester
                  .widget<Container>(
                    find.byKey(const Key('mobile_app_bar_pill_box_More')),
                  )
                  .decoration!
              as BoxDecoration;
      final sampleBox =
          tester
                  .widget<Container>(
                    find.byKey(const Key('mobile_app_bar_pill_box_Sample')),
                  )
                  .decoration!
              as BoxDecoration;
      final exportBox =
          tester
                  .widget<Container>(
                    find.byKey(const Key('mobile_app_bar_pill_box_Export')),
                  )
                  .decoration!
              as BoxDecoration;
      expect(sampleBox.color, equals(moreBox.color));
      expect(exportBox.color, equals(moreBox.color));
      expect(sampleBox.border, equals(moreBox.border));
      expect(exportBox.border, equals(moreBox.border));

      // Opening the mobile More sheet exposes monochrome secondary actions cleanly
      await tester.tap(moreBtn);
      await tester.pumpAndSettle();
      expect(find.byKey(const Key('mobile_more_sheet_ai')), findsOneWidget);
      expect(
        find.byKey(const Key('mobile_more_sheet_presets')),
        findsOneWidget,
      );
      expect(
        find.byKey(const Key('mobile_more_sheet_preferences')),
        findsOneWidget,
      );
      await tester.tapAt(const Offset(10.0, 10.0));
      await tester.pumpAndSettle();

      // 3. Mobile 4-knob synth strip formats Res as percentage (never decimal '0.00'/'0.40')
      final resValueBadge = find.byKey(
        const Key('mobile_macro_value_badge_res'),
      );
      expect(resValueBadge, findsOneWidget);
      final expectedResPct =
          '${(controller.activeDeviceResonance.clamp(0.0, 1.0) * 100).round()}%';
      expect(
        find.descendant(of: resValueBadge, matching: find.text(expectedResPct)),
        findsOneWidget,
      );
      expect(
        find.descendant(
          of: resValueBadge,
          matching: find.text(
            controller.activeDeviceResonance.toStringAsFixed(2),
          ),
        ),
        findsNothing,
      );

      // Dragging Res knob updates percentage readout cleanly
      final resKnob = find.byKey(const Key('mobile_macro_knob_resonance'));
      await tester.drag(resKnob, const Offset(0.0, -25.0));
      await tester.pumpAndSettle();
      final draggedResText =
          tester
              .widget<Text>(
                find.descendant(of: resValueBadge, matching: find.byType(Text)),
              )
              .data!;
      expect(draggedResText.endsWith('%'), isTrue);
      expect(draggedResText, isNot(equals(expectedResPct)));
    },
  );

  testWidgets(
    'M24.2 (b): Mix Console 1440x900 interactive pan pill/slider (drag L/R + double-tap Center), instant output-bus cycler (Master 1/2 -> Cue 3/4), and single LUFS readout',
    (WidgetTester tester) async {
      await tester.binding.setSurfaceSize(const Size(1440, 900));
      tester.view.physicalSize = const Size(1440, 900);
      tester.view.devicePixelRatio = 1.0;
      addTearDown(() async {
        await tester.binding.setSurfaceSize(null);
        tester.view.resetPhysicalSize();
        tester.view.resetDevicePixelRatio();
      });

      final controller = TonaStudioController(
        bridge: _openIsolatedBridge('mix_console'),
        initialIsPlaying: false,
      );
      addTearDown(controller.dispose);
      await controller.initialize(
        startTelemetryLoop: false,
        restoreFromDisk: false,
      );
      controller.loadScript(kCompactSixTrackGrooveScript, quantized: false);
      controller.setViewMode(StudioViewMode.mix);

      await tester.pumpWidget(TonaLiveStudioApp(controller: controller));
      await tester.pumpAndSettle();

      // 1. Simplified top bar shows compact stereo meter only (no idle '— LUFS' or duplicate subheader LUFS badge)
      expect(find.byKey(const Key('mixer_console_lufs_badge')), findsNothing);
      expect(find.byKey(AppConstants.topBarMasterMeterKey), findsOneWidget);
      expect(find.text(AppConstants.idleLufsReadout), findsNothing);
      expect(find.text('-inf LUFS'), findsNothing);

      // 2. Interactive pan pill/slider: starts Center, drags right to R, drags left to L, double-tap resets to Center
      final panControl = find.byKey(const Key('pan_rotary_sub'));
      final panReadout = find.byKey(const Key('pan_readout_badge_sub'));
      final panBipolarBar = find.byKey(const Key('mixer_pan_bipolar_bar_sub'));
      expect(panControl, findsOneWidget);
      expect(panReadout, findsOneWidget);
      expect(panBipolarBar, findsOneWidget);

      String readSubPanLabel() =>
          tester
              .widget<Text>(
                find.descendant(of: panReadout, matching: find.byType(Text)),
              )
              .data!;

      double readSubPanValue() =>
          controller.arrangementTrackStrips
              .firstWhere((ArrangementTrackStrip s) => s.trackId == 'sub')
              .pan;

      expect(readSubPanLabel(), equals('Center'));
      expect(readSubPanValue(), closeTo(0.0, 1e-6));

      // Drag horizontally right -> pan > 0 ('R')
      await tester.drag(panControl, const Offset(45.0, 0.0));
      await tester.pumpAndSettle();
      expect(readSubPanValue(), greaterThan(0.25));
      expect(readSubPanLabel().endsWith('R'), isTrue);

      // Drag horizontally left past center -> pan < 0 ('L')
      await tester.drag(panControl, const Offset(-90.0, 0.0));
      await tester.pumpAndSettle();
      expect(readSubPanValue(), lessThan(-0.25));
      expect(readSubPanLabel().endsWith('L'), isTrue);

      // Double-tap resets pan to 0.0 ('Center')
      await tester.tap(panControl);
      await tester.pump(const Duration(milliseconds: 50));
      await tester.tap(panControl);
      await tester.pump(const Duration(milliseconds: 350));
      await tester.pumpAndSettle();
      expect(readSubPanValue(), closeTo(0.0, 1e-6));
      expect(readSubPanLabel(), equals('Center'));

      // 3. Output-bus cycler: single tap on 'Master 1/2' immediately cycles sub to 'Cue 3/4'
      final subOutputBus = find.byKey(const Key('in_place_output_bus_sub'));
      expect(subOutputBus, findsOneWidget);
      expect(
        find.descendant(of: subOutputBus, matching: find.text('Master 1/2')),
        findsOneWidget,
      );
      expect(
        controller.arrangementTrackStrips
            .firstWhere((ArrangementTrackStrip s) => s.trackId == 'sub')
            .outputBus,
        equals(HardwareOutputBus.master1_2),
      );

      await tester.tap(
        find.descendant(of: subOutputBus, matching: find.text('Master 1/2')),
      );
      await tester.pump();

      expect(
        controller.arrangementTrackStrips
            .firstWhere((ArrangementTrackStrip s) => s.trackId == 'sub')
            .outputBus,
        equals(HardwareOutputBus.cue3_4),
      );
      expect(
        find.descendant(of: subOutputBus, matching: find.text('Cue 3/4')),
        findsOneWidget,
      );
    },
  );

  testWidgets(
    'M24.2 (c): studio_controls, tactile_rotary_knob, and tactile_log_fader rebuild cleanly with StudioThemeScope absent and 0 ValueNotifier<int> allocations',
    (WidgetTester tester) async {
      final leakedIntNotifiers = <Object>[];
      void allocationListener(ObjectEvent event) {
        if (event is ObjectCreated && event.object is ValueNotifier<int>) {
          leakedIntNotifiers.add(event.object);
        }
      }

      FlutterMemoryAllocations.instance.addListener(allocationListener);
      addTearDown(
        () => FlutterMemoryAllocations.instance.removeListener(
          allocationListener,
        ),
      );

      var sliderNorm = 0.25;
      var knobVal = 0.40;
      var faderDb = -6.0;
      var iconActive = false;
      BuildContext? innerContext;
      late StateSetter rebuildHost;

      await tester.pumpWidget(
        MaterialApp(
          home: Scaffold(
            body: StatefulBuilder(
              builder: (BuildContext context, StateSetter setState) {
                innerContext = context;
                rebuildHost = setState;
                return Column(
                  mainAxisSize: MainAxisSize.min,
                  children: <Widget>[
                    SizedBox(
                      width: 180.0,
                      child: TonaParamSlider(
                        key: const Key('standalone_param_slider'),
                        label: 'Cutoff',
                        normalizedValue: sliderNorm,
                        formattedValue: '${(sliderNorm * 100).round()}%',
                        accentColor: AppConstants.accentCyan,
                        onChanged: (double v) => setState(() => sliderNorm = v),
                      ),
                    ),
                    TonaIconButton(
                      key: const Key('standalone_icon_button'),
                      icon: TonaIcon.sliders,
                      tooltip: 'Toggle',
                      isActive: iconActive,
                      onTap: () => setState(() => iconActive = !iconActive),
                    ),
                    TactileRotaryKnob(
                      key: const Key('standalone_rotary_knob'),
                      label: 'Res',
                      value: knobVal,
                      onChanged: (double v) => setState(() => knobVal = v),
                    ),
                    TactileLogFader(
                      key: const Key('standalone_log_fader'),
                      label: 'Ch 1',
                      volumeDb: faderDb,
                      peakLevelL: 0.2,
                      peakLevelR: 0.2,
                      onChanged: (double db) => setState(() => faderDb = db),
                    ),
                  ],
                );
              },
            ),
          ),
        ),
      );
      await tester.pump();

      expect(innerContext, isNotNull);
      expect(StudioThemeScope.maybeOf(innerContext!), isNull);

      for (int i = 1; i <= 8; i++) {
        rebuildHost(() {
          sliderNorm = (0.1 * i).clamp(0.0, 1.0);
          knobVal = (0.12 * i).clamp(0.0, 1.0);
          faderDb = -12.0 + i.toDouble();
          iconActive = i.isEven;
        });
        await tester.pump();
      }

      expect(tester.takeException(), isNull);
      expect(leakedIntNotifiers, isEmpty);
    },
  );
}
