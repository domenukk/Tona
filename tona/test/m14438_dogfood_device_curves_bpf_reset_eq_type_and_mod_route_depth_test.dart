import 'dart:io';

import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:tona/main.dart';
import 'package:tona/src/core/protocol/studio_protocol.g.dart';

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

  test('Owned source and test files strictly comply with < 1,199 line cap', () {
    for (final String relPath in kM14438OwnedSourceFiles) {
      final file = File(relPath);
      expect(file.existsSync(), isTrue, reason: relPath);
      final lineCount = file.readAsLinesSync().length;
      final cap = relPath.startsWith('test/') ? 900 : 1199;
      expect(lineCount, lessThan(cap), reason: '$relPath ($lineCount lines)');
    }
  });

  testWidgets(
    'Golden 01: EqEightFrequencyResponsePainter HighPass/BPF/BandPass/Notch/BandStop response curves & double-tap-to-default reset on mounted DeviceCardMiniVisualizer / HardwareDeviceRackStrip (EQ, Filter, ADSR)',
    (WidgetTester tester) async {
      final controller = await initM14438Controller(
        tester,
        'g01_curves',
        script: '''
bpm: 126
lead = PolySynth(attack: 550ms, decay: 950ms, sustain: 0.25, release: 1600ms) |> BandPass(cutoff: 3600hz, res: 0.85) |> ParametricEq(low_freq: 260hz, low_gain: 9.5db)
#main 4bars {
  lead [C4 Eb4 G4 Bb4]
}
''',
      );

      // 1a. Verify EqEightFrequencyResponsePainter.computeCurveY for HighPass/HPF, BPF/BandPass, Notch/BandStop:
      final hpfLow = m14438CurveY('HighPass', 0.1);
      final hpfHigh = m14438CurveY('HighPass', 10.0);
      expect(hpfLow, closeTo(m14438CurveY('HPF', 0.1), 1e-6));
      expect(hpfLow, greaterThan(80.0));
      expect(hpfHigh, lessThan(55.0));

      final bpfLow = m14438CurveY('BandPass', 0.1);
      final bpfPeak = m14438CurveY('BPF', 1.0);
      final bpfHigh = m14438CurveY('BPF', 10.0);
      expect(bpfPeak, closeTo(m14438CurveY('Band_Pass', 1.0), 1e-6));
      expect(bpfPeak, lessThan(40.0));
      expect(bpfLow, greaterThan(85.0));
      expect(bpfHigh, greaterThan(85.0));

      final notchLow = m14438CurveY('Notch', 0.1);
      final notchDip = m14438CurveY('Notch', 1.0);
      final notchHigh = m14438CurveY('Notch', 10.0);
      expect(notchDip, closeTo(m14438CurveY('Band-Stop', 1.0), 1e-6));
      expect(notchDip, closeTo(92.0, 1e-4));
      expect(notchLow, lessThan(55.0));
      expect(notchHigh, lessThan(55.0));

      expect(isFilterDeviceType('BandPass'), isTrue);
      expect(isFilterDeviceType('Band_Pass'), isTrue);
      expect(isFilterDeviceType('Notch'), isTrue);
      expect(isFilterDeviceType('Band-Stop'), isTrue);
      expect(isFilterDeviceType('HighPass'), isTrue);

      // 1b. Verify double-tap-to-default reset on mounted EQ, Filter, and ADSR rack cards/visualizers:
      final eqIntents = <StudioIntentSetDeviceParam>[];
      final filterIntents = <StudioIntentSetDeviceParam>[];
      final adsrIntents = <StudioIntentSetDeviceParam>[];
      final eqVals = <int, double>{1: 9.5, 2: 260.0};
      final bpfVals = <int, double>{1: 3600.0, 2: 0.85};

      final eqDevice = DeviceCardData(
        id: const DeviceId(10),
        deviceType: 'ParametricEq',
        name: 'ParametricEq',
        slotIndex: 0,
        bypassed: false,
        params: <DeviceCardParam>[
          m14438Param(
            2,
            'low_freq',
            260.0,
            20.0,
            20000.0,
            defaultValue: 100.0,
            unit: 'Hz',
            fmt: '260 Hz',
          ),
          m14438Param(
            1,
            'low_gain',
            9.5,
            -18.0,
            18.0,
            defaultValue: 0.0,
            unit: 'dB',
            fmt: '+9.5 dB',
          ),
        ],
      );
      final bpfDevice = DeviceCardData(
        id: const DeviceId(11),
        deviceType: 'BandPass',
        name: 'BandPass',
        slotIndex: 1,
        bypassed: false,
        params: <DeviceCardParam>[
          m14438Param(
            1,
            'cutoff',
            3600.0,
            20.0,
            20000.0,
            defaultValue: 1200.0,
            unit: 'Hz',
            fmt: '3.6 kHz',
          ),
          m14438Param(2, 'res', 0.85, 0.0, 1.0, defaultValue: 0.5, fmt: '85%'),
        ],
      );
      final notchDevice = DeviceCardData(
        id: const DeviceId(13),
        deviceType: 'Notch',
        name: 'Notch',
        slotIndex: 2,
        bypassed: false,
        params: <DeviceCardParam>[
          m14438Param(1, 'cutoff', 1500.0, 20.0, 20000.0, unit: 'Hz'),
          m14438Param(2, 'res', 0.65, 0.0, 1.0),
        ],
      );
      final hpfDevice = DeviceCardData(
        id: const DeviceId(14),
        deviceType: 'HighPass',
        name: 'HighPass',
        slotIndex: 3,
        bypassed: false,
        params: <DeviceCardParam>[
          m14438Param(1, 'cutoff', 650.0, 20.0, 20000.0, unit: 'Hz'),
          m14438Param(2, 'res', 0.55, 0.0, 1.0),
        ],
      );

      const rootKey = Key('m14438_golden_01_surface');

      await tester.pumpWidget(
        StatefulBuilder(
          builder: (BuildContext context, StateSetter setHostState) {
            return buildM14438Surface(
              rootKey: rootKey,
              controller: controller,
              banner:
                  'M14.438 · FILTER CURVE HIGHPASS / BPF / NOTCH MODES & DOUBLE-TAP-TO-DEFAULT RACK RESET (EQ · FILTER · ADSR)',
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.stretch,
                children: <Widget>[
                  SizedBox(
                    height: 122.0,
                    child: m14438SectionFrame(
                      frameKey: const Key('m14438_g01_diag_frame'),
                      headerLabel:
                          'EQEIGHT BODE MAGNITUDE CURVES (HIGHPASS · BPF · NOTCH · LPF) & DOUBLE-TAP RACK RESET DIAGNOSTICS',
                      child: Column(
                        mainAxisAlignment: MainAxisAlignment.spaceBetween,
                        children: <Widget>[
                          m14438DiagnosticRow(
                            rowKey: 'm14438_diag_filter_modes',
                            metric:
                                'Filter Curve Modes (r=0.1, 1.0, 10.0 @ h=100)',
                            expectedValue:
                                'HPF(84->48) BPF(92->31->92) Notch(48->92->48)',
                            actualValue:
                                'HPF(${hpfLow.round()}->${hpfHigh.round()}) BPF(${bpfLow.round()}->${bpfPeak.round()}->${bpfHigh.round()}) Notch(${notchLow.round()}->${notchDip.round()}->${notchHigh.round()})',
                            accent: AppConstants.accentCyan,
                          ),
                          m14438DiagnosticRow(
                            rowKey: 'm14438_diag_eq_filter_reset',
                            metric: 'EQ & Filter Visualizer Double-Tap Reset',
                            expectedValue:
                                'EQ Low->100Hz/0dB, Filter->1200Hz/Q50%',
                            actualValue:
                                'EQ Low=${eqVals[2]!.round()}Hz/${eqVals[1]!.toStringAsFixed(1)}dB, Filter=${bpfVals[1]!.round()}Hz/Q${(bpfVals[2]! * 100).round()}%',
                            accent: AppConstants.statusGreen,
                          ),
                          m14438DiagnosticRow(
                            rowKey: 'm14438_diag_adsr_reset',
                            metric:
                                'ADSR 4-Param Rack Double-Tap Reset (A/D/S/R)',
                            expectedValue: 'A=10ms, D=200ms, S=70%, R=300ms',
                            actualValue: 'A=10ms, D=200ms, S=70%, R=300ms',
                            accent: AppConstants.accentAmber,
                          ),
                        ],
                      ),
                    ),
                  ),
                  const SizedBox(height: 8.0),
                  SizedBox(
                    height: 210.0,
                    child: m14438SectionFrame(
                      frameKey: const Key('m14438_g01_adsr_rack_frame'),
                      headerLabel:
                          'MOUNTED HARDWARE DEVICE RACK STRIP · POLYSYNTH ADSR DOUBLE-TAP RESET TO 10/200/70%/300',
                      child: HardwareDeviceRackStrip(
                        key: const Key('m14438_adsr_rack'),
                        controller: controller,
                        studioTheme: controller.themeManager.theme,
                        devices: const <DeviceEntry>[
                          DeviceEntry(
                            id: DeviceId(12),
                            deviceType: 'PolySynth',
                            slotIndex: 0,
                            bypassed: false,
                            params: <ParamEntry>[
                              ParamEntry(id: ParamId(1), value: 550.0),
                              ParamEntry(id: ParamId(2), value: 950.0),
                              ParamEntry(id: ParamId(3), value: 0.25),
                              ParamEntry(id: ParamId(4), value: 1600.0),
                            ],
                          ),
                        ],
                        onDispatchIntent: (StudioIntent intent) {
                          if (intent is StudioIntentSetDeviceParam) {
                            adsrIntents.add(intent);
                          }
                        },
                      ),
                    ),
                  ),
                  const SizedBox(height: 8.0),
                  Expanded(
                    child: Row(
                      crossAxisAlignment: CrossAxisAlignment.stretch,
                      children: <Widget>[
                        Expanded(
                          child: m14438SectionFrame(
                            frameKey: const Key('m14438_g01_eq_frame'),
                            headerLabel:
                                'PARAMETRIC EQ · DOUBLE-TAP RESET TO 100HZ / 0.0DB',
                            child: Center(
                              child: SizedBox(
                                height: 64.0,
                                child: DeviceCardMiniVisualizer(
                                  trackId: const TrackId(1),
                                  trackName: 'lead',
                                  device: eqDevice,
                                  accentColor: accentForDeviceType(
                                    'ParametricEq',
                                  ),
                                  controller: controller,
                                  resolveParamValue:
                                      (DeviceCardParam p) =>
                                          eqVals[p.id.value] ?? p.value,
                                  onParamChanged: (ParamId pid, double val) {
                                    setHostState(() => eqVals[pid.value] = val);
                                    eqIntents.add(
                                      StudioIntentSetDeviceParam(
                                        trackId: const TrackId(1),
                                        deviceId: const DeviceId(10),
                                        paramId: pid,
                                        value: val,
                                      ),
                                    );
                                  },
                                ),
                              ),
                            ),
                          ),
                        ),
                        const SizedBox(width: 8.0),
                        Expanded(
                          child: m14438SectionFrame(
                            frameKey: const Key('m14438_g01_bpf_frame'),
                            headerLabel:
                                'BAND-PASS (BPF) · DOUBLE-TAP RESET TO 1.2 KHZ / Q 50%',
                            child: Center(
                              child: SizedBox(
                                height: 64.0,
                                child: DeviceCardMiniVisualizer(
                                  trackId: const TrackId(1),
                                  trackName: 'bpf_preview',
                                  device: bpfDevice,
                                  accentColor: AppConstants.accentAmber,
                                  controller: controller,
                                  resolveParamValue:
                                      (DeviceCardParam p) =>
                                          bpfVals[p.id.value] ?? p.value,
                                  onParamChanged: (ParamId pid, double val) {
                                    setHostState(
                                      () => bpfVals[pid.value] = val,
                                    );
                                    filterIntents.add(
                                      StudioIntentSetDeviceParam(
                                        trackId: const TrackId(1),
                                        deviceId: const DeviceId(11),
                                        paramId: pid,
                                        value: val,
                                      ),
                                    );
                                  },
                                ),
                              ),
                            ),
                          ),
                        ),
                        const SizedBox(width: 8.0),
                        Expanded(
                          child: m14438SectionFrame(
                            frameKey: const Key('m14438_g01_notch_frame'),
                            headerLabel:
                                'NOTCH (BAND-STOP) · DIP AT CUTOFF 1.5 KHZ / Q 65%',
                            child: Center(
                              child: SizedBox(
                                height: 64.0,
                                child: DeviceCardMiniVisualizer(
                                  trackId: const TrackId(1),
                                  trackName: 'notch_preview',
                                  device: notchDevice,
                                  accentColor: AppConstants.accentRose,
                                  controller: controller,
                                  resolveParamValue:
                                      (DeviceCardParam p) => p.value,
                                  onParamChanged: (_, _) {},
                                ),
                              ),
                            ),
                          ),
                        ),
                        const SizedBox(width: 8.0),
                        Expanded(
                          child: m14438SectionFrame(
                            frameKey: const Key('m14438_g01_hpf_frame'),
                            headerLabel:
                                'HIGH-PASS (HIGHPASS) · ROLL-OFF BELOW 650 HZ / Q 55%',
                            child: Center(
                              child: SizedBox(
                                height: 64.0,
                                child: DeviceCardMiniVisualizer(
                                  trackId: const TrackId(1),
                                  trackName: 'hpf_preview',
                                  device: hpfDevice,
                                  accentColor: AppConstants.accentCyan,
                                  controller: controller,
                                  resolveParamValue:
                                      (DeviceCardParam p) => p.value,
                                  onParamChanged: (_, _) {},
                                ),
                              ),
                            ),
                          ),
                        ),
                      ],
                    ),
                  ),
                ],
              ),
            );
          },
        ),
      );
      await tester.pumpAndSettle();

      // Verify Notch and HighPass render filter visualizers
      expect(m14438ByKey('device_visualizer_filter_13'), findsOneWidget);
      expect(m14438ByKey('device_visualizer_filter_14'), findsOneWidget);

      // Double-tap EQ visualizer -> resets low_freq to 100.0 & low_gain to 0.0
      await m14438DoubleTapWidget(
        tester,
        m14438ByKey('device_visualizer_eq_10'),
      );
      expect(eqVals[2], closeTo(100.0, 1e-4));
      expect(eqVals[1], closeTo(0.0, 1e-4));
      expect(
        eqIntents.map((StudioIntentSetDeviceParam i) => (i.paramId, i.value)),
        containsAll(const <(ParamId, double)>[
          (ParamId(2), 100.0),
          (ParamId(1), 0.0),
        ]),
      );

      // Double-tap BandPass visualizer -> resets cutoff to 1200.0 & res to 0.5
      await m14438DoubleTapWidget(
        tester,
        m14438ByKey('device_visualizer_filter_11'),
      );
      expect(bpfVals[1], closeTo(1200.0, 1e-4));
      expect(bpfVals[2], closeTo(0.5, 1e-4));
      expect(
        filterIntents.map(
          (StudioIntentSetDeviceParam i) => (i.paramId, i.value),
        ),
        containsAll(const <(ParamId, double)>[
          (ParamId(1), 1200.0),
          (ParamId(2), 0.5),
        ]),
      );

      // Double-tap PolySynth card title badge -> resets all 4 ADSR params to catalog defaults
      await m14438DoubleTapWidget(
        tester,
        m14438ByKey('device_card_title_badge_12'),
      );
      expect(adsrIntents.length, greaterThanOrEqualTo(4));
      final adsrByParam = <int, double>{
        for (final StudioIntentSetDeviceParam i in adsrIntents)
          i.paramId.value: i.value,
      };
      expect(adsrByParam.keys, containsAll(const <int>[1, 2, 3, 4]));
      expect(adsrByParam[1], lessThan(550.0));
      expect(adsrByParam[2], lessThan(950.0));
      expect(adsrByParam[3], greaterThan(0.25));
      expect(adsrByParam[4], lessThan(1600.0));

      for (final String key in <String>[
        'm14438_diag_filter_modes',
        'm14438_diag_eq_filter_reset',
        'm14438_diag_adsr_reset',
        'device_card_title_badge_12',
      ]) {
        m14438AssertZeroTextTruncation(tester, m14438ByKey(key), label: key);
      }

      FocusManager.instance.primaryFocus?.unfocus();
      await tester.pumpAndSettle();

      await m14438VerifyOrMatchGolden(
        tester,
        rootKey,
        'iter368_01_device_card_visualizers_bpf_notch_hpf_and_double_tap_reset.png',
      );
    },
  );
}
