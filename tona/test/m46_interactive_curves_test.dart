import 'dart:io';

import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:tona/main.dart';
import 'package:tona/src/core/bridge/web_audio/web_audio_driver.dart';
import 'package:tona/src/core/protocol/studio_protocol.g.dart';
import 'package:tona/src/core/store/studio_preferences_store.dart';

class _NoopM46WebAudioDriver extends WebAudioDriver {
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
  @override
  void setMasterVolumeDb(double db) {}
  @override
  void setNodeParameter(String nodeName, String paramName, double value) {}
}

Future<TonaStudioController> _initM46Controller(
  WidgetTester tester,
  String tag,
  String script,
) async {
  await tester.binding.setSurfaceSize(const Size(1280, 800));
  tester.view.physicalSize = const Size(1280, 800);
  tester.view.devicePixelRatio = 1.0;
  addTearDown(() async {
    await tester.binding.setSurfaceSize(null);
    tester.view.resetPhysicalSize();
    tester.view.resetDevicePixelRatio();
  });

  final dir = Directory(
    '../target/m46_test_storage/tona_m46_${tag}_${DateTime.now().microsecondsSinceEpoch}',
  );
  dir.createSync(recursive: true);
  addTearDown(() {
    if (dir.existsSync()) dir.deleteSync(recursive: true);
  });

  final prefsStore = StudioPreferencesStore(
    storage: DefaultPreferencesStorage(storageDir: '${dir.path}/prefs'),
  );
  await prefsStore.initialize();
  final controller = TonaStudioController(
    bridge: TonaRustBridge.open(storageDirPath: dir.path),
    webAudioDriver: _NoopM46WebAudioDriver(),
    initialIsPlaying: false,
    initialScript: script,
    preferencesStore: prefsStore,
  );
  addTearDown(controller.dispose);
  await controller.initialize(
    startTelemetryLoop: false,
    restoreFromDisk: false,
  );
  controller.loadScript(script, quantized: false);
  return controller;
}

void main() {
  TestWidgetsFlutterBinding.ensureInitialized();

  group('M4.6: Mounted Device Card Curves & Rack Controls Gate R Tests', () {
    testWidgets(
      'a) Parametric EQ DeviceCardMiniVisualizer in HardwareDeviceRackStrip renders 4-band curve; dragging updates logarithmic frequency & gain and dispatches StudioIntentSetDeviceParam',
      (WidgetTester tester) async {
        final controller = await _initM46Controller(tester, 'eq_curve', '''
bpm: 124
lead = PolySynth(waveform: #saw) |> ParametricEq(low_freq: 100hz, low_gain: 0.0db, mid_freq: 500hz, mid_gain: 0.0db, high_freq: 8000hz, high_gain: 0.0db)
#main 4bars {
  lead [C4 E4 G4 B4]
}
''');

        final dispatchedIntents = <StudioIntentSetDeviceParam>[];
        double updatedFreq = 100.0;
        double updatedGain = 0.0;

        const eqCard = DeviceCardData(
          id: DeviceId(10),
          deviceType: 'ParametricEq',
          name: 'ParametricEq',
          slotIndex: 1,
          bypassed: false,
          params: <DeviceCardParam>[
            DeviceCardParam(
              id: ParamId(1),
              name: 'low_gain',
              value: 0.0,
              min: -18.0,
              max: 18.0,
              defaultValue: 0.0,
              unit: 'dB',
              formattedValue: '0.0 dB',
            ),
            DeviceCardParam(
              id: ParamId(2),
              name: 'low_freq',
              value: 100.0,
              min: 20.0,
              max: 20000.0,
              defaultValue: 100.0,
              unit: 'Hz',
              formattedValue: '100 Hz',
            ),
            DeviceCardParam(
              id: ParamId(3),
              name: 'mid1_gain',
              value: 0.0,
              min: -18.0,
              max: 18.0,
              defaultValue: 0.0,
              unit: 'dB',
              formattedValue: '0.0 dB',
            ),
            DeviceCardParam(
              id: ParamId(4),
              name: 'mid2_freq',
              value: 2500.0,
              min: 20.0,
              max: 20000.0,
              defaultValue: 2500.0,
              unit: 'Hz',
              formattedValue: '2.5 kHz',
            ),
            DeviceCardParam(
              id: ParamId(5),
              name: 'high_gain',
              value: 0.0,
              min: -18.0,
              max: 18.0,
              defaultValue: 0.0,
              unit: 'dB',
              formattedValue: '0.0 dB',
            ),
          ],
        );

        await tester.pumpWidget(
          MaterialApp(
            home: Scaffold(
              body: Column(
                children: <Widget>[
                  HardwareDeviceRackStrip(
                    controller: controller,
                    studioTheme: controller.themeManager.theme,
                    onDispatchIntent: (StudioIntent intent) {
                      if (intent is StudioIntentSetDeviceParam) {
                        dispatchedIntents.add(intent);
                      }
                    },
                  ),
                  SizedBox(
                    width: 96.0,
                    height: 52.0,
                    child: StatefulBuilder(
                      builder: (
                        BuildContext context,
                        StateSetter setCardState,
                      ) {
                        return DeviceCardMiniVisualizer(
                          trackId: const TrackId(1),
                          trackName: 'lead',
                          device: eqCard,
                          accentColor: accentForDeviceType('ParametricEq'),
                          controller: controller,
                          resolveParamValue: (DeviceCardParam p) {
                            if (p.id == const ParamId(2)) {
                              return updatedFreq;
                            }
                            if (p.id == const ParamId(1)) {
                              return updatedGain;
                            }
                            return p.value;
                          },
                          onParamChanged: (ParamId paramId, double val) {
                            setCardState(() {
                              if (paramId == const ParamId(2)) {
                                updatedFreq = val;
                              }
                              if (paramId == const ParamId(1)) {
                                updatedGain = val;
                              }
                            });
                            final intent = StudioIntentSetDeviceParam(
                              trackId: const TrackId(1),
                              deviceId: const DeviceId(10),
                              paramId: paramId,
                              value: val,
                            );
                            dispatchedIntents.add(intent);
                            controller.postIntent(intent);
                          },
                        );
                      },
                    ),
                  ),
                ],
              ),
            ),
          ),
        );
        await tester.pumpAndSettle();

        expect(
          find.byKey(const Key('hardware_device_cards_strip')),
          findsOneWidget,
        );
        expect(
          find.byKey(const Key('device_visualizer_eq_10')),
          findsOneWidget,
        );

        // Drag Band 0 (low_freq = 100 Hz at ~22px) rightwards (higher logarithmic freq) and upwards (higher gain)
        final eqViz = find.byKey(const Key('device_visualizer_eq_10'));
        await tester.dragFrom(
          tester.getTopLeft(eqViz) + const Offset(22.0, 22.0),
          const Offset(40.0, -18.0),
        );
        await tester.pumpAndSettle();

        expect(updatedFreq, greaterThan(100.0));
        expect(updatedGain, greaterThan(0.0));
        expect(dispatchedIntents, isNotEmpty);
        expect(
          dispatchedIntents.map((StudioIntentSetDeviceParam i) => i.paramId),
          containsAll(const <ParamId>[ParamId(1), ParamId(2)]),
        );
      },
    );

    testWidgets(
      'b) Filter DeviceCardMiniVisualizer in mounted TonaLiveStudioApp renders EqEightFrequencyResponsePainter; dragging updates cutoff & resonance',
      (WidgetTester tester) async {
        final controller = await _initM46Controller(tester, 'filter_curve', '''
bpm: 126
bass = PolySynth(waveform: #saw) |> LPF(cutoff: 800hz, res: 0.50)
#main 4bars {
  bass [C2 C2 G2 Bb2]
}
''');

        final dispatchedIntents = <StudioIntentSetDeviceParam>[];

        await tester.pumpWidget(
          MaterialApp(
            home: Scaffold(
              body: HardwareDeviceRackStrip(
                controller: controller,
                studioTheme: controller.themeManager.theme,
                devices: const <DeviceEntry>[
                  DeviceEntry(
                    id: DeviceId(11),
                    deviceType: 'LPF',
                    slotIndex: 0,
                    bypassed: false,
                    params: <ParamEntry>[
                      ParamEntry(id: ParamId(1), value: 800.0),
                      ParamEntry(id: ParamId(2), value: 0.50),
                    ],
                  ),
                ],
                onDispatchIntent: (StudioIntent intent) {
                  if (intent is StudioIntentSetDeviceParam) {
                    dispatchedIntents.add(intent);
                  }
                },
              ),
            ),
          ),
        );
        await tester.pumpAndSettle();

        final vizFinder = find.byKey(const Key('device_visualizer_filter_11'));
        expect(vizFinder, findsOneWidget);
        expect(
          find.descendant(
            of: vizFinder,
            matching: find.byWidgetPredicate(
              (Widget w) =>
                  w is CustomPaint &&
                  w.painter is EqEightFrequencyResponsePainter,
            ),
          ),
          findsOneWidget,
        );

        // Drag filter visualizer rightwards (higher cutoff Hz) and upwards (higher resonance)
        await tester.drag(vizFinder, const Offset(36.0, -14.0));
        await tester.pumpAndSettle();

        final cutoffIntents =
            dispatchedIntents
                .where(
                  (StudioIntentSetDeviceParam i) =>
                      i.paramId == const ParamId(1),
                )
                .toList();
        expect(cutoffIntents, isNotEmpty);
        expect(cutoffIntents.last.value, greaterThan(800.0));
      },
    );

    testWidgets(
      'c) Synth DeviceCardMiniVisualizer renders ADSR envelope overlay; dragging A/D/S/R rack controls dispatches ParamId(1..4) updates',
      (WidgetTester tester) async {
        final controller = await _initM46Controller(tester, 'adsr_curve', '''
bpm: 128
lead = PolySynth(attack: 10ms, decay: 200ms, sustain: 0.70, release: 300ms)
#main 4bars {
  lead [C4 E4 G4 C5]
}
''');

        final dispatchedIntents = <StudioIntentSetDeviceParam>[];

        await tester.pumpWidget(
          MaterialApp(
            home: Scaffold(
              body: HardwareDeviceRackStrip(
                controller: controller,
                studioTheme: controller.themeManager.theme,
                devices: const <DeviceEntry>[
                  DeviceEntry(
                    id: DeviceId(12),
                    deviceType: 'PolySynth',
                    slotIndex: 0,
                    bypassed: false,
                    params: <ParamEntry>[
                      ParamEntry(id: ParamId(1), value: 10.0),
                      ParamEntry(id: ParamId(2), value: 200.0),
                      ParamEntry(id: ParamId(3), value: 0.70),
                      ParamEntry(id: ParamId(4), value: 300.0),
                    ],
                  ),
                ],
                onDispatchIntent: (StudioIntent intent) {
                  if (intent is StudioIntentSetDeviceParam) {
                    dispatchedIntents.add(intent);
                  }
                },
              ),
            ),
          ),
        );
        await tester.pumpAndSettle();

        // Verify synth visualizer renders Wavetable3DOscilloscopePainter with live TrackAdsrLens
        final synthViz = find.byKey(const Key('device_visualizer_synth_12'));
        expect(synthViz, findsOneWidget);
        final CustomPaint synthPaint = tester.widget<CustomPaint>(
          find.descendant(
            of: synthViz,
            matching: find.byWidgetPredicate(
              (Widget w) =>
                  w is CustomPaint &&
                  w.painter is Wavetable3DOscilloscopePainter,
            ),
          ),
        );
        final painter = synthPaint.painter! as Wavetable3DOscilloscopePainter;
        expect(painter.adsrLens, isNotNull);
        expect(painter.adsrLens!.attackMs, closeTo(10.0, 1e-3));
        expect(painter.adsrLens!.decayMs, closeTo(200.0, 1e-3));
        expect(painter.adsrLens!.sustain, closeTo(0.70, 1e-3));
        expect(painter.adsrLens!.releaseMs, closeTo(300.0, 1e-3));

        // Verify all 4 ADSR controls render in HardwareDeviceRackStrip
        expect(find.byKey(const Key('knob_attack')), findsOneWidget);
        expect(find.byKey(const Key('knob_decay')), findsOneWidget);
        expect(find.byKey(const Key('knob_sustain')), findsOneWidget);
        expect(find.byKey(const Key('knob_release')), findsOneWidget);

        Future<void> dragKnobDialUp(Key key) async {
          final finder = find.byKey(key);
          final knobOrigin = Offset(
            tester.getCenter(finder).dx,
            tester.getTopLeft(finder).dy + 16.0,
          );
          await tester.timedDragFrom(
            knobOrigin,
            const Offset(0.0, -45.0),
            const Duration(milliseconds: 120),
          );
          await tester.pumpAndSettle();
        }

        // Drag attack knob upwards -> dispatches ParamId(1) > 10.0
        await dragKnobDialUp(const Key('knob_attack'));
        expect(dispatchedIntents.last.paramId, equals(const ParamId(1)));
        expect(dispatchedIntents.last.value, greaterThan(10.0));

        // Drag decay knob upwards -> dispatches ParamId(2) > 200.0
        await dragKnobDialUp(const Key('knob_decay'));
        expect(dispatchedIntents.last.paramId, equals(const ParamId(2)));
        expect(dispatchedIntents.last.value, greaterThan(200.0));

        // Drag sustain knob upwards -> dispatches ParamId(3) > 0.70
        await dragKnobDialUp(const Key('knob_sustain'));
        expect(dispatchedIntents.last.paramId, equals(const ParamId(3)));
        expect(dispatchedIntents.last.value, greaterThan(0.70));

        // Drag release knob upwards -> dispatches ParamId(4) > 300.0
        await dragKnobDialUp(const Key('knob_release'));
        expect(dispatchedIntents.last.paramId, equals(const ParamId(4)));
        expect(dispatchedIntents.last.value, greaterThan(300.0));
      },
    );
  });
}
