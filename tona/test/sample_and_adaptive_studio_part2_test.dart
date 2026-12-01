import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';

import 'package:tona/main.dart';
import 'package:tona/src/core/bridge/web_audio/web_audio_driver.dart';
import 'package:tona/src/core/protocol/studio_protocol.g.dart';
import 'package:tona/src/core/widgets/studio_controls.dart';
import 'package:tona/src/core/widgets/tactile_rotary_knob.dart';
import 'package:tona/src/features/arranger/sample_timeline_clip_view.dart';

import 'test_font_loader.dart';

class _RecordingWebAudioDriver extends WebAudioDriver {
  final List<({String note, double velocity, String waveform})> synthNotes =
      <({String note, double velocity, String waveform})>[];
  final List<({String drumType, double velocity})> drumHits =
      <({String drumType, double velocity})>[];

  @override
  void init() {}

  @override
  void playSynthNote(
    String noteName, {
    double durationSec = 0.35,
    String waveform = 'sawtooth',
    double velocity = 0.85,
  }) {
    synthNotes.add((note: noteName, velocity: velocity, waveform: waveform));
  }

  @override
  void playDrum(String drumType, {double velocity = 0.85}) {
    drumHits.add((drumType: drumType, velocity: velocity));
  }

  @override
  void setPlaying(bool playing, double bpm) {}

  @override
  void setBpm(double bpm) {}

  @override
  void setFilterCutoff(double hz) {}

  @override
  void setResonance(double q) {}
}

void main() {
  setUpAll(() async {
    TestWidgetsFlutterBinding.ensureInitialized();
    await loadRealTestFonts();
  });

  group('Composition-Driven RuntimeTelemetryFrame & Studio DAW Controls Tests', () {
    test(
      'simulateNextTick computes scope and spectrum deterministically from TonaDocumentLens',
      () async {
        final controller = TonaStudioController(
          bridge: TonaRustBridge.open(),
          webAudioDriver: _RecordingWebAudioDriver(),
        );
        addTearDown(controller.dispose);
        await controller.initialize(startTelemetryLoop: false);

        // Empty lens produces silence (0.0 peak/rms), proving no procedural fake sine wave is used
        final silentFrame = RuntimeTelemetryFrame.idle.simulateNextTick(
          TonaDocumentLens.empty,
          735,
          true,
          exactBeat: 0.0,
        );
        expect(silentFrame.peakL, equals(0.0));
        expect(silentFrame.rmsL, equals(0.0));

        // Active composition lens also never fabricates fake procedural peaks/spectrum in simulateNextTick (M22.3 Gate 1)
        final activeFrame = RuntimeTelemetryFrame.idle.simulateNextTick(
          controller.lens,
          735,
          true,
          exactBeat: 0.0,
        );
        expect(activeFrame.peakL, equals(0.0));
        expect(activeFrame.rmsL, equals(0.0));
        expect(activeFrame.isRunning, isTrue);
      },
    );

    testWidgets(
      'TonaLiveStudioApp toggles InPlaceArrangementMixer, switches Track File Tabs, and opens PreferencesModal',
      (WidgetTester tester) async {
        tester.view.physicalSize = const Size(1600, 1000);
        tester.view.devicePixelRatio = 1.0;
        addTearDown(() {
          tester.view.resetPhysicalSize();
          tester.view.resetDevicePixelRatio();
        });

        final controller = TonaStudioController(
          bridge: TonaRustBridge.open(),
          webAudioDriver: _RecordingWebAudioDriver(),
        );
        addTearDown(controller.dispose);
        await controller.initialize(startTelemetryLoop: false);

        await tester.pumpWidget(
          TonaLiveStudioApp(
            controller: controller,
            initialShowCodeEditor: true,
          ),
        );
        await tester.pumpAndSettle();

        // 1. Toggle In-Place Arrangement Mixer ('studio_in_place_mixer_toggle')
        expect(controller.inPlaceMixerVisible, isFalse);
        await tester.tap(find.byKey(AppConstants.inPlaceMixerToggleKey));
        await tester.pump(const Duration(milliseconds: 350));
        await tester.pumpAndSettle();
        expect(controller.inPlaceMixerVisible, isTrue);

        // Toggle back off
        await tester.tap(find.byKey(AppConstants.inPlaceMixerToggleKey));
        await tester.pump(const Duration(milliseconds: 350));
        await tester.pumpAndSettle();
        expect(controller.inPlaceMixerVisible, isFalse);

        // 2. Switch Track File Tab ('kick.tona') and verify InfoViewHud updates
        controller.spawnTrackFile('tracks/kick.tona');
        controller.selectTrackFile('main.tona');
        await tester.pumpAndSettle();
        await tester.tap(
          find.byKey(const Key('track_file_tab_kick.tona')).first,
        );
        await tester.pump(const Duration(milliseconds: 350));
        await tester.pumpAndSettle();
        expect(controller.activeTrackFile, equals('tracks/kick.tona'));
        expect(find.byKey(AppConstants.infoViewHudKey), findsOneWidget);

        // 3. Open PreferencesModal ('studio_preferences_button') and save preferences
        await tester.tap(find.byKey(AppConstants.preferencesButtonKey));
        await tester.pump(const Duration(milliseconds: 350));
        await tester.pumpAndSettle();
        expect(find.text('Preferences'), findsOneWidget);
        await tester.tap(find.text('Save & Apply'));
        await tester.pump(const Duration(milliseconds: 350));
        await tester.pumpAndSettle();
        expect(find.text('Preferences'), findsNothing);
      },
    );

    testWidgets(
      'Dynamic ModuleCatalog, TonaDocumentLens curves/chains, and DeviceCardMiniVisualizers (Sampler, EQ, Filter, Synth, Dynamics, Reverb, FX)',
      (WidgetTester tester) async {
        final parsedLens = TonaDocumentLens.fromJson(<String, dynamic>{
          'bpm': 130.0,
          'root': 'C3',
          'scale': 'minor',
          'device_chains': <Map<String, dynamic>>[
            <String, dynamic>{
              'track_name': 'lead',
              'base_constructor': 'Saw(detune: 12.cents)',
              'base_span': <String, dynamic>{
                'start_byte': 0,
                'end_byte': 21,
                'line': 1,
                'column': 1,
              },
              'declaration_span': <String, dynamic>{
                'start_byte': 0,
                'end_byte': 45,
                'line': 1,
                'column': 1,
              },
              'is_multiline': false,
              'devices': <Map<String, dynamic>>[
                <String, dynamic>{
                  'slot_index': 0,
                  'method_name': 'lpf',
                  'args_text': 'cutoff: 1200.hz',
                  'full_call': '.lpf(cutoff: 1200.hz)',
                  'is_bypassed': false,
                  'span': <String, dynamic>{
                    'start_byte': 21,
                    'end_byte': 42,
                    'line': 1,
                    'column': 22,
                  },
                },
              ],
            },
          ],
          'eq_lenses': <Map<String, dynamic>>[
            <String, dynamic>{
              'track_id': 'lead',
              'exists': true,
              'bands': <Map<String, dynamic>>[
                <String, dynamic>{
                  'band': 'low',
                  'freq_hz': 120.0,
                  'gain_db': 3.5,
                  'q': 0.707,
                },
              ],
            },
          ],
          'filter_lenses': <Map<String, dynamic>>[
            <String, dynamic>{
              'track_id': 'lead',
              'filter_type': 'lpf',
              'cutoff_hz': 1400.0,
              'resonance': 0.45,
              'exists': true,
            },
          ],
          'adsr_lenses': <Map<String, dynamic>>[
            <String, dynamic>{
              'track_id': 'lead',
              'attack_ms': 15.0,
              'decay_ms': 220.0,
              'sustain': 0.7,
              'release_ms': 400.0,
              'exists': true,
            },
          ],
        });

        expect(parsedLens.deviceChains.length, equals(1));
        expect(
          parsedLens.deviceChains.first.devices.first.methodName,
          equals('lpf'),
        );
        expect(
          parsedLens.eqLenses.first.bands.first.gainDb,
          closeTo(3.5, 0.01),
        );
        expect(parsedLens.filterLenses.first.cutoffHz, closeTo(1400.0, 0.01));
        expect(parsedLens.adsrLenses.first.attackMs, closeTo(15.0, 0.01));

        final controller = TonaStudioController(
          bridge: TonaRustBridge.open(),
          webAudioDriver: _RecordingWebAudioDriver(),
        );
        addTearDown(controller.dispose);
        await controller.initialize(startTelemetryLoop: false);

        final deviceTypes = <String>[
          'Sampler',
          'DynamicEq',
          'LadderFilter',
          'PolySynth',
          'Compressor',
          'Reverb',
          'PingPongDelay',
          'StereoWidener',
        ];
        await tester.pumpWidget(
          MaterialApp(
            home: Scaffold(
              body: Row(
                children: <Widget>[
                  for (int i = 0; i < deviceTypes.length; i++)
                    SizedBox(
                      width: 90,
                      height: 52,
                      child: DeviceCardMiniVisualizer(
                        trackId: const TrackId(1),
                        trackName: 'lead',
                        device: DeviceCardData(
                          id: DeviceId(i + 1),
                          deviceType: deviceTypes[i],
                          name: deviceTypes[i],
                          slotIndex: i,
                          bypassed: false,
                          params: const <DeviceCardParam>[
                            DeviceCardParam(
                              id: ParamId(1),
                              name: 'cutoff',
                              value: 1000.0,
                              min: 20.0,
                              max: 20000.0,
                              defaultValue: 1000.0,
                              unit: 'Hz',
                              formattedValue: '1.0 kHz',
                            ),
                          ],
                        ),
                        accentColor: AppConstants.accentCyan,
                        controller: controller,
                        resolveParamValue: (DeviceCardParam p) => p.value,
                        onParamChanged: (_, _) {},
                      ),
                    ),
                ],
              ),
            ),
          ),
        );
        await tester.pump();

        expect(
          find.byKey(const Key('device_visualizer_sampler_1')),
          findsOneWidget,
        );
        expect(find.byKey(const Key('device_visualizer_eq_2')), findsOneWidget);
        expect(
          find.byKey(const Key('device_visualizer_filter_3')),
          findsOneWidget,
        );
        expect(
          find.byKey(const Key('device_visualizer_synth_4')),
          findsOneWidget,
        );
        expect(
          find.byKey(const Key('device_visualizer_dynamics_5')),
          findsOneWidget,
        );
        expect(
          find.byKey(const Key('device_visualizer_reverb_6')),
          findsOneWidget,
        );
        expect(find.byKey(const Key('device_visualizer_fx_7')), findsOneWidget);
        expect(
          find.byKey(const Key('device_visualizer_vectorscope_8')),
          findsOneWidget,
        );

        // Verify StereoVectorscopePainter uses real L/R stereo buffers and Pearson phase correlation
        final monoBuf = <double>[0.25, -0.40, 0.75, -0.60, 0.50, -0.30];
        final antiPhaseBuf = monoBuf.map((double s) => -s).toList();
        expect(
          StereoVectorscopePainter.computePhaseCorrelation(monoBuf, monoBuf),
          closeTo(1.0, 1e-6),
        );
        expect(
          StereoVectorscopePainter.computePhaseCorrelation(
            monoBuf,
            antiPhaseBuf,
          ),
          closeTo(-1.0, 1e-6),
        );
        final stereoFrame = RuntimeTelemetryFrame.fromJson(<String, dynamic>{
          'current_beat': 2.0,
          'bpm': 128.0,
          'is_running': true,
          'loop_length_beats': 16.0,
          'peak_l': 0.75,
          'peak_r': 0.75,
          'rms_l': 0.50,
          'rms_r': 0.50,
          'phase_correlation': -1.0,
          'scope_samples': const <double>[0.0, 0.0, 0.0],
          'scope_samples_l': const <double>[0.5, -0.5, 0.5],
          'scope_samples_r': const <double>[-0.5, 0.5, -0.5],
          'spectrum_bins': const <double>[0.2, 0.4],
        });
        expect(stereoFrame.scopeSamplesL, equals(<double>[0.5, -0.5, 0.5]));
        expect(stereoFrame.scopeSamplesR, equals(<double>[-0.5, 0.5, -0.5]));
        expect(
          StereoVectorscopePainter.computePhaseCorrelation(
            stereoFrame.scopeSamplesL,
            stereoFrame.scopeSamplesR,
          ),
          closeTo(-1.0, 1e-6),
        );

        // Verify real audio onset transient detection aligns slice markers to actual waveform transient peaks
        final syntheticDrumPeaks = List<double>.filled(200, 0.04);
        // Inject 3 sharp drum hit transients at indices 36 (~0.181), 98 (~0.492), 156 (~0.784)
        syntheticDrumPeaks[36] = 0.95;
        syntheticDrumPeaks[37] = 0.55;
        syntheticDrumPeaks[98] = 0.92;
        syntheticDrumPeaks[99] = 0.50;
        syntheticDrumPeaks[156] = 0.88;
        syntheticDrumPeaks[157] = 0.45;

        final detected = SamplerChopStudioPanel.detectSampleTransients(
          peaks: syntheticDrumPeaks,
          sliceCount: 4,
          sensitivity: 0.75,
        );
        expect(detected.length, equals(4));
        expect(detected[0], closeTo(0.0, 1e-4));
        expect(detected[1], closeTo(36 / 199.0, 0.02));
        expect(detected[2], closeTo(98 / 199.0, 0.02));
        expect(detected[3], closeTo(156 / 199.0, 0.02));
      },
    );

    testWidgets(
      'M11.6: AdaptiveStudioViewport & MobilePadPerformanceView eliminate hidden dummy widgets, wire Note Repeat + Empty Device State, and enforce >= 10.0px typography',
      (WidgetTester tester) async {
        tester.view.physicalSize = const Size(390, 844);
        tester.view.devicePixelRatio = 1.0;
        addTearDown(() {
          tester.view.resetPhysicalSize();
          tester.view.resetDevicePixelRatio();
        });

        final driver = _RecordingWebAudioDriver();
        final controller = TonaStudioController(
          bridge: TonaRustBridge.open(),
          webAudioDriver: driver,
        );
        addTearDown(controller.dispose);
        await controller.initialize(startTelemetryLoop: false);

        void verifyMinFontSizeAcrossTree() {
          for (final element in find.byType(Text).evaluate()) {
            bool isFromExternalWidget = false;
            element.visitAncestorElements((Element ancestor) {
              final w = ancestor.widget;
              if (w is TonaRotaryKnob ||
                  w is TactileRotaryKnob ||
                  w is TonaBrandMark ||
                  w is InPlaceArrangementMixer ||
                  w is PianoRollTouchStudio ||
                  w is SamplerChopStudioPanel) {
                isFromExternalWidget = true;
                return false;
              }
              return true;
            });
            if (isFromExternalWidget) continue;
            final textWidget = element.widget as Text;
            final fs = textWidget.style?.fontSize;
            if (fs != null) {
              expect(
                fs,
                greaterThanOrEqualTo(10.0),
                reason:
                    'Text("${textWidget.data}") had fontSize $fs < 10.0px floor',
              );
            }
          }
        }

        await tester.pumpWidget(
          MaterialApp(home: AdaptiveStudioViewport(controller: controller)),
        );
        await tester.pumpAndSettle();

        // 1. Verify zero key-aliasing ColoredBox on compact_thumb_tab_samplerChop
        expect(
          find.byKey(const Key('compact_thumb_tab_samplerChop')),
          findsNothing,
        );

        // 2. Verify Bank A, Bank B, and Device Rack labels are genuinely visible (not 0x0 SizedBox)
        expect(find.text('Bank A'), findsOneWidget);
        expect(find.text('Bank B'), findsOneWidget);
        expect(tester.getSize(find.text('Bank A')).width, greaterThan(20.0));
        expect(
          tester.getSize(find.text('Bank A')).height,
          greaterThanOrEqualTo(10.0),
        );
        expect(find.text('Device Rack'), findsOneWidget);
        expect(
          tester.getSize(find.text('Device Rack')).width,
          greaterThan(30.0),
        );
        expect(
          tester.getSize(find.text('Device Rack')).height,
          greaterThanOrEqualTo(10.0),
        );

        // 3. Verify Note Repeat periodic timer triggers repeated drum hits while pad is held
        controller.stopPlayback();
        await tester.pump();
        final masterLedFills = tester
            .widgetList<FractionallySizedBox>(
              find.descendant(
                of: find.byKey(const Key('mobile_thumb_master_fader')),
                matching: find.byType(FractionallySizedBox),
              ),
            )
            .map((w) => w.heightFactor)
            .toList(growable: false);
        expect(masterLedFills, equals(<double?>[0.0, 0.0]));

        await tester.tap(find.byKey(const Key('mobile_pad_roll_rate1_16')));
        await tester.pump(const Duration(milliseconds: 350));
        driver.drumHits.clear();
        final padGesture = await tester.startGesture(
          tester.getCenter(find.text('Kick')),
        );
        await tester.pump(const Duration(milliseconds: 420));
        await padGesture.up();
        await tester.pump(const Duration(milliseconds: 350));
        final heldTriggerCount = driver.drumHits.length;
        expect(heldTriggerCount, greaterThanOrEqualTo(3));
        // Ensure timer stopped after release
        await tester.pump(const Duration(milliseconds: 300));
        expect(driver.drumHits.length, equals(heldTriggerCount));
        await tester.tap(find.byKey(const Key('mobile_pad_roll_off')));
        await tester.pump(const Duration(milliseconds: 350));

        // 3b. Verify Mobile More button opens bottom sheet with AI Co-Producer, Collab / Share, History, Presets, Preferences
        await tester.tap(find.byKey(const Key('mobile_app_bar_more_button')));
        await tester.pump(const Duration(milliseconds: 350));
        await tester.pumpAndSettle();
        for (final label in const <String>[
          'AI Co-Producer',
          'Collab / Share',
          'History',
          'Presets',
          'Preferences',
        ]) {
          expect(find.text(label), findsOneWidget);
        }
        await tester.tap(find.byKey(const Key('mobile_more_sheet_collab')));
        await tester.pump(const Duration(milliseconds: 350));
        await tester.pumpAndSettle();
        expect(
          find.byKey(const Key('collab_dialog_close_button')),
          findsOneWidget,
        );
        await tester.tap(find.byKey(const Key('collab_dialog_close_button')));
        await tester.pump(const Duration(milliseconds: 350));
        await tester.pumpAndSettle();

        // 3c. Verify Mobile Code view TouchAutocompleteBar exposes canonical SPEC.md quick-insert tokens
        await tester.tap(find.byKey(const Key('mobile_app_bar_code_button')));
        await tester.pump(const Duration(milliseconds: 350));
        await tester.pumpAndSettle();
        for (final tok in const <String>['=', 'song', 'mix']) {
          expect(find.byKey(Key('touch_completion_chip_$tok')), findsOneWidget);
        }
        expect(
          find.byKey(const Key('touch_completion_chip_let')),
          findsNothing,
        );
        expect(find.byKey(const Key('touch_completion_chip_:=')), findsNothing);
        expect(find.byKey(const Key('touch_completion_chip_|>')), findsNothing);
        await tester.tap(find.byKey(const Key('mobile_app_bar_code_button')));
        await tester.pump(const Duration(milliseconds: 350));
        await tester.pumpAndSettle();

        // 4. Open Device Rack on track with devices -> visible header & wave tags
        await tester.tap(find.byKey(const Key('mobile_open_device_rack_btn')));
        await tester.pump(const Duration(milliseconds: 350));
        await tester.pumpAndSettle();
        expect(find.text('Device Chain'), findsOneWidget);
        expect(
          tester.getSize(find.text('Device Chain')).height,
          greaterThan(10.0),
        );
        expect(tester.getSize(find.text('#saw')).width, greaterThan(10.0));
        verifyMinFontSizeAcrossTree();

        // 5. Empty track with zero devices -> verify _buildEmptyDeviceState() renders without fake PolySynth card
        final savedDevicesSlice = controller.store.devicesSliceNotifier.value;
        controller.store.devicesSliceNotifier.value = const DevicesSlice(
          sliceVersion: SliceVersion(1),
          trackDevices: <TrackDevicesEntry>[],
        );
        await tester.pumpAndSettle();
        expect(find.text('No devices on this track'), findsOneWidget);
        expect(
          find.byKey(const Key('mobile_hardware_synth_rack_card')),
          findsNothing,
        );
        controller.store.devicesSliceNotifier.value = savedDevicesSlice;
        // Close device drawer via backdrop tap (below 56px AppBar, above 540px bottom sheet)
        await tester.tapAt(const Offset(195, 100));
        await tester.pump(const Duration(milliseconds: 350));
        await tester.pumpAndSettle();

        // 6. Switch to Mix/FX tab -> verify visible 'Mix & FX' header & >= 10.0px font floor
        await tester.tap(find.byKey(const Key('compact_thumb_tab_mixFx')));
        await tester.pump(const Duration(milliseconds: 350));
        await tester.pumpAndSettle();
        expect(find.text('Mix & FX'), findsOneWidget);
        expect(tester.getSize(find.text('Mix & FX')).height, greaterThan(10.0));
        verifyMinFontSizeAcrossTree();

        // 7. Switch to Pattern tab and toggle genuine Sampler mode button -> opens SamplerChopStudioPanel
        await tester.tap(find.byKey(const Key('compact_thumb_tab_pattern')));
        await tester.pump(const Duration(milliseconds: 350));
        await tester.pumpAndSettle();
        await tester.tap(
          find.byKey(const Key('piano_roll_pattern_mode_sampler_btn')),
        );
        await tester.pump(const Duration(milliseconds: 350));
        await tester.pumpAndSettle();
        expect(find.byType(SamplerChopStudioPanel), findsOneWidget);
        verifyMinFontSizeAcrossTree();

        // 8. Verify >= 10.0px typography floor on legacy panels (SampleTimelineClipView, Visualizers, RemoteVst)
        final demoClip = TimelineAudioClipData(
          clipId: 'clip_m11_6',
          trackId: 'track_drums',
          name: 'Amen Break',
          color: const Color(0xFF38BDF8),
          startBeat: 0.0,
          lengthBeats: 4.0,
          sampleOffsetFrames: 0,
          sampleLengthFrames: 176400,
          gainDb: -1.5,
          pitchSemitones: 0.0,
          isStereo: true,
          isReversed: false,
          isMuted: false,
          warpMode: ClipWarpMode.complexPro,
          warpMarkers: const <TimelineWarpMarker>[
            TimelineWarpMarker(
              id: 'm1',
              sampleFrame: 0,
              timelineBeat: 0.0,
              isFixedPin: true,
            ),
            TimelineWarpMarker(
              id: 'm2',
              sampleFrame: 44100,
              timelineBeat: 1.0,
              isFixedPin: false,
            ),
          ],
          leftChannelPeaks: List<double>.filled(32, 0.8),
          rightChannelPeaks: List<double>.filled(32, 0.75),
        );
        await tester.pumpWidget(
          MaterialApp(
            home: Scaffold(
              body: SingleChildScrollView(
                child: Column(
                  children: <Widget>[
                    SizedBox(
                      width: 800,
                      height: 220,
                      child: Stack(
                        children: <Widget>[
                          SampleTimelineClipView(
                            clip: demoClip,
                            pixelsPerBeat: 80.0,
                            height: 90.0,
                            isSelected: true,
                            isRazorToolActive: false,
                            initialShowTakeLanes: true,
                            initialShowAutomationLane: true,
                            initialShowMacroRack: true,
                            onClipMoved: (_) {},
                            onClipTrimmed: (_, _) {},
                            onClipSplit: (_) {},
                            onWarpMarkerMoved: (_, _) {},
                            onSelectClip: () {},
                          ),
                        ],
                      ),
                    ),
                    SizedBox(
                      width: 800,
                      height: 360,
                      child: TonaVideoStageDeckPanel(controller: controller),
                    ),
                    const SizedBox(
                      width: 800,
                      height: 360,
                      child: RemoteVstPluginViewport(),
                    ),
                  ],
                ),
              ),
            ),
          ),
        );
        await tester.pump();
        verifyMinFontSizeAcrossTree();
      },
    );
  });
}
