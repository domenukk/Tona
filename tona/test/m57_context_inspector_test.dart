import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:tona/main.dart';
import 'package:tona/src/core/bridge/web_audio/web_audio_driver.dart';
import 'package:tona/src/core/protocol/studio_protocol.g.dart';

import 'test_font_loader.dart';

class _MockWebAudioDriver extends WebAudioDriver {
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

class _RecordingStudioController extends TonaStudioController {
  _RecordingStudioController({
    required super.bridge,
    required super.webAudioDriver,
    super.initialScript,
    super.initialIsPlaying,
  });

  final List<StudioIntent> recordedIntents = <StudioIntent>[];

  @override
  bool postIntent(StudioIntent intent, {ClientSeq? clientSeq}) {
    recordedIntents.add(intent);
    return super.postIntent(intent, clientSeq: clientSeq);
  }
}

void _configureViewport(WidgetTester tester, Size size) {
  tester.view.physicalSize = size;
  tester.view.devicePixelRatio = 1.0;
  addTearDown(() {
    tester.view.resetPhysicalSize();
    tester.view.resetDevicePixelRatio();
  });
}

Future<_RecordingStudioController> _createTestController({
  String? initialScript,
}) async {
  final audioDriver = _MockWebAudioDriver();
  final controller = _RecordingStudioController(
    bridge: TonaRustBridge.open(),
    webAudioDriver: audioDriver,
    initialScript:
        initialScript ??
        '''
bpm: 128
root: C4
scale: #minor

lead = PolySynth(cutoff: 2.4khz)

#lead_riff 8bars {
    lead [C4 E4 G4 B4]
}

song {
    lead  5  #lead_riff  dur: 8bars
}
''',
    initialIsPlaying: false,
  );
  await controller.initialize(
    startTelemetryLoop: false,
    restoreFromDisk: false,
  );
  return controller;
}

void main() {
  setUpAll(() async {
    TestWidgetsFlutterBinding.ensureInitialized();
    await loadRealTestFonts();
  });

  group('M5.7 Context-Sensitive Right Inspector Tests', () {
    testWidgets(
      'Test 1: Context switching driven by selection: Clip, Track, Notes, and Project render corresponding properties',
      (WidgetTester tester) async {
        _configureViewport(tester, const Size(1440, 900));
        final controller = await _createTestController();
        addTearDown(controller.dispose);

        // Populate an arrangement clip on 'lead' track
        controller.arranger.insertClipBlock(
          const ArrangementClipBlock(
            clipId: 'lead_riff',
            trackId: 'lead',
            label: 'lead_riff',
            name: 'lead_riff',
            startBeat: 16.0,
            lengthBeats: 8.0,
            gainDb: 0.0,
            fadeInBeats: 0.5,
            fadeOutBeats: 1.0,
            isAudioClip: true,
          ),
        );

        // Open right dock to Inspector tab
        controller.dockingEngine.openRightDock(RightDockTab.inspector);

        // Select the clip
        controller.selectArrangementClip('lead_riff', trackId: 'lead');

        await tester.pumpWidget(TonaLiveStudioApp(controller: controller));
        await tester.pumpAndSettle();

        // --- 1. Clip Context Active ---
        expect(find.byKey(RightDockKeys.panelInspector), findsOneWidget);
        expect(
          find.byKey(const Key('inspector_clip_name_field')),
          findsOneWidget,
        );
        expect(
          find.byKey(const Key('inspector_clip_color_swatch')),
          findsOneWidget,
        );
        expect(find.byKey(const Key('inspector_clip_start')), findsOneWidget);
        expect(
          find.byKey(const Key('inspector_clip_duration')),
          findsOneWidget,
        );
        expect(find.byKey(const Key('inspector_clip_offset')), findsOneWidget);
        expect(
          find.byKey(const Key('inspector_clip_loop_switch')),
          findsOneWidget,
        );
        expect(
          find.byKey(const Key('inspector_clip_gain_slider')),
          findsOneWidget,
        );
        expect(
          find.byKey(const Key('inspector_clip_fade_in_slider')),
          findsOneWidget,
        );
        expect(
          find.byKey(const Key('inspector_clip_fade_out_slider')),
          findsOneWidget,
        );
        expect(
          find.byKey(const Key('inspector_clip_fade_curve_smooth')),
          findsOneWidget,
        );
        expect(
          find.byKey(const Key('inspector_clip_fade_curve_exp')),
          findsOneWidget,
        );
        expect(
          find.byKey(const Key('inspector_clip_fade_curve_lin')),
          findsOneWidget,
        );
        expect(
          find.byKey(const Key('inspector_clip_mute_button')),
          findsOneWidget,
        );
        // Audio clip properties
        expect(
          find.byKey(const Key('inspector_clip_warp_switch')),
          findsOneWidget,
        );
        expect(
          find.byKey(const Key('inspector_clip_source_bpm')),
          findsOneWidget,
        );
        expect(
          find.byKey(const Key('inspector_clip_transpose_slider')),
          findsOneWidget,
        );
        expect(
          find.byKey(const Key('inspector_clip_reverse_switch')),
          findsOneWidget,
        );

        // --- 2. Switch to Track Context ---
        await tester.tap(find.byKey(RightDockKeys.contextTabTrack));
        await tester.pumpAndSettle();

        expect(
          find.byKey(const Key('inspector_track_name_field')),
          findsOneWidget,
        );
        expect(
          find.byKey(const Key('inspector_track_color_swatch')),
          findsOneWidget,
        );
        expect(
          find.byKey(const Key('inspector_track_type_selector')),
          findsOneWidget,
        );
        expect(
          find.byKey(const Key('inspector_track_input_routing')),
          findsOneWidget,
        );
        expect(
          find.byKey(const Key('inspector_track_output_routing')),
          findsOneWidget,
        );
        expect(
          find.byKey(const Key('inspector_track_volume_slider')),
          findsOneWidget,
        );
        expect(
          find.byKey(const Key('inspector_track_pan_slider')),
          findsOneWidget,
        );
        expect(
          find.byKey(const Key('inspector_track_send_a_slider')),
          findsOneWidget,
        );
        expect(
          find.byKey(const Key('inspector_track_send_b_slider')),
          findsOneWidget,
        );
        expect(
          find.byKey(const Key('inspector_track_device_count')),
          findsOneWidget,
        );
        expect(
          find.byKey(const Key('inspector_track_role_lock')),
          findsOneWidget,
        );

        // --- 3. Switch to Notes Context ---
        await tester.tap(find.byKey(RightDockKeys.contextTabNote));
        await tester.pumpAndSettle();

        expect(find.byKey(const Key('inspector_note_count')), findsOneWidget);
        expect(
          find.byKey(const Key('inspector_note_start_range')),
          findsOneWidget,
        );
        expect(find.byKey(const Key('inspector_note_length')), findsOneWidget);
        expect(
          find.byKey(const Key('inspector_note_velocity_slider')),
          findsOneWidget,
        );
        expect(
          find.byKey(const Key('inspector_note_velocity_spread_slider')),
          findsOneWidget,
        );
        expect(
          find.byKey(const Key('inspector_note_chance_slider')),
          findsOneWidget,
        );
        expect(
          find.byKey(const Key('inspector_note_transpose_plus_1')),
          findsOneWidget,
        );
        expect(
          find.byKey(const Key('inspector_note_transpose_minus_1')),
          findsOneWidget,
        );
        expect(
          find.byKey(const Key('inspector_note_transpose_plus_12')),
          findsOneWidget,
        );
        expect(
          find.byKey(const Key('inspector_note_transpose_minus_12')),
          findsOneWidget,
        );
        expect(
          find.byKey(const Key('inspector_note_lock_filter')),
          findsOneWidget,
        );
        expect(
          find.byKey(const Key('inspector_note_lock_pan')),
          findsOneWidget,
        );
        expect(
          find.byKey(const Key('inspector_note_lock_bend')),
          findsOneWidget,
        );

        // --- 4. Switch to Project Context ---
        await tester.tap(find.byKey(RightDockKeys.contextTabProject));
        await tester.pumpAndSettle();

        expect(find.byKey(const Key('inspector_project_bpm')), findsOneWidget);
        expect(
          find.byKey(const Key('inspector_project_meter_selector')),
          findsOneWidget,
        );
        expect(
          find.byKey(const Key('inspector_project_root_key')),
          findsOneWidget,
        );
        expect(
          find.byKey(const Key('inspector_project_swing_slider')),
          findsOneWidget,
        );
        expect(
          find.byKey(const Key('inspector_project_master_volume')),
          findsOneWidget,
        );
        expect(
          find.byKey(const Key('inspector_project_master_limiter')),
          findsOneWidget,
        );
      },
    );

    testWidgets(
      'Test 2: Selecting clip and editing Gain (-3.0 dB) posts StudioIntentSetClipGainDb, updates clip block, and updates song { } row',
      (WidgetTester tester) async {
        _configureViewport(tester, const Size(1440, 900));
        final controller = await _createTestController();
        addTearDown(controller.dispose);

        controller.arranger.insertClipBlock(
          const ArrangementClipBlock(
            clipId: 'lead_riff',
            trackId: 'lead',
            label: 'lead_riff',
            name: 'lead_riff',
            startBeat: 16.0,
            lengthBeats: 8.0,
            gainDb: 0.0,
            fadeInBeats: 0.0,
            fadeOutBeats: 0.0,
          ),
        );

        controller.dockingEngine.openRightDock(RightDockTab.inspector);
        controller.selectArrangementClip('lead_riff', trackId: 'lead');

        await tester.pumpWidget(TonaLiveStudioApp(controller: controller));
        await tester.pumpAndSettle();

        final gainSliderFinder = find.byKey(
          const Key('inspector_clip_gain_slider'),
        );
        expect(gainSliderFinder, findsOneWidget);

        // Drag gain slider towards -3.0 dB: preview during drag, commit once on release.
        final slider = tester.widget<Slider>(gainSliderFinder);
        final eventsBeforeGain = controller.studioEventLog.length;
        slider.onChanged?.call(-3.0);
        await tester.pumpAndSettle();
        expect(
          controller.studioEventLog.length,
          equals(eventsBeforeGain),
          reason:
              'Slider preview must not emit an AST commit before onChangeEnd',
        );
        slider.onChangeEnd?.call(-3.0);
        await tester.pumpAndSettle();

        // Verify update_clip_gain_and_tension studio event was dispatched on commit
        final gainEvents =
            controller.studioEventLog
                .where((e) => e['event_kind'] == 'update_clip_gain_and_tension')
                .toList();
        expect(gainEvents, isNotEmpty);
        expect(
          (gainEvents.last['gain_db'] as num).toDouble(),
          closeTo(-3.0, 0.01),
        );

        // Verify clip block was updated in ArrangerViewModel
        final updatedClip = controller.arranger.findClipBlock('lead_riff');
        expect(updatedClip, isNotNull);
        expect(updatedClip!.gainDb, closeTo(-3.0, 0.01));

        // Verify song { } block in script is updated
        expect(controller.sourceCode, contains('song {'));
        expect(
          controller.sourceCode,
          anyOf(contains('-3.0'), contains('-3db')),
        );
      },
    );

    testWidgets(
      'Test 3: Selecting clip and editing Fade In (2.beats #exp) posts StudioIntentSetClipFade, updates clip block, and updates song { } row',
      (WidgetTester tester) async {
        _configureViewport(tester, const Size(1440, 900));
        final controller = await _createTestController();
        addTearDown(controller.dispose);

        controller.arranger.insertClipBlock(
          const ArrangementClipBlock(
            clipId: 'lead_riff',
            trackId: 'lead',
            label: 'lead_riff',
            name: 'lead_riff',
            startBeat: 16.0,
            lengthBeats: 8.0,
            gainDb: 0.0,
            fadeInBeats: 0.0,
            fadeOutBeats: 0.0,
          ),
        );

        controller.dockingEngine.openRightDock(RightDockTab.inspector);
        controller.selectArrangementClip('lead_riff', trackId: 'lead');

        await tester.pumpWidget(TonaLiveStudioApp(controller: controller));
        await tester.pumpAndSettle();

        // 1. Adjust Fade In slider to 2.0 beats (preview + release commit)
        final fadeInSliderFinder = find.byKey(
          const Key('inspector_clip_fade_in_slider'),
        );
        expect(fadeInSliderFinder, findsOneWidget);
        final fadeInSlider = tester.widget<Slider>(fadeInSliderFinder);
        fadeInSlider.onChanged?.call(2.0);
        fadeInSlider.onChangeEnd?.call(2.0);
        await tester.pumpAndSettle();

        // 2. Tap #exp curve chip
        final expChipFinder = find.byKey(
          const Key('inspector_clip_fade_curve_exp'),
        );
        expect(expChipFinder, findsOneWidget);
        await tester.tap(expChipFinder);
        await tester.pumpAndSettle();

        // Verify update_clip_fade & update_clip_properties studio events were dispatched
        final fadeEvents =
            controller.studioEventLog
                .where(
                  (e) =>
                      e['event_kind'] == 'update_clip_fade' ||
                      e['event_kind'] == 'update_clip_properties',
                )
                .toList();
        expect(fadeEvents, isNotEmpty);
        expect(
          (fadeEvents.last['fade_in_beats'] as num).toDouble(),
          closeTo(2.0, 0.01),
        );
        expect(fadeEvents.last['fade_curve'], equals('exp'));

        // Verify clip block in arranger was updated
        final updatedClip = controller.arranger.findClipBlock('lead_riff');
        expect(updatedClip, isNotNull);
        expect(updatedClip!.fadeInBeats, closeTo(2.0, 0.01));

        // Verify song { } in script has fade_in with 2.beats or 2.0 and #exp
        expect(controller.sourceCode, contains('song {'));
        expect(controller.sourceCode, contains('fade_in:'));
        expect(controller.sourceCode, contains('#exp'));
      },
    );

    testWidgets(
      'Test 4: Note context manipulations update velocity spread, chance, transpose, and locks',
      (WidgetTester tester) async {
        _configureViewport(tester, const Size(1440, 900));
        final controller = await _createTestController();
        addTearDown(controller.dispose);

        controller.dockingEngine.openRightDock(RightDockTab.inspector);

        await tester.pumpWidget(TonaLiveStudioApp(controller: controller));
        await tester.pumpAndSettle();

        // Switch to Note tab
        await tester.tap(find.byKey(RightDockKeys.contextTabNote));
        await tester.pumpAndSettle();

        // Adjust velocity spread
        final spreadFinder = find.byKey(
          const Key('inspector_note_velocity_spread_slider'),
        );
        expect(spreadFinder, findsOneWidget);
        final spreadSlider = tester.widget<Slider>(spreadFinder);
        spreadSlider.onChanged?.call(16.0);
        await tester.pumpAndSettle();

        // Adjust chance slider
        final chanceFinder = find.byKey(
          const Key('inspector_note_chance_slider'),
        );
        expect(chanceFinder, findsOneWidget);
        final chanceSlider = tester.widget<Slider>(chanceFinder);
        chanceSlider.onChanged?.call(75.0);
        await tester.pumpAndSettle();

        // Tap transpose +1
        final transPlus1 = find.byKey(
          const Key('inspector_note_transpose_plus_1'),
        );
        expect(transPlus1, findsOneWidget);
        await tester.tap(transPlus1);
        await tester.pumpAndSettle();

        // Tap lock filter
        final lockFilter = find.byKey(const Key('inspector_note_lock_filter'));
        expect(lockFilter, findsOneWidget);
        await tester.tap(lockFilter);
        await tester.pumpAndSettle();

        expect(tester.takeException(), isNull);
      },
    );

    testWidgets(
      'Test 5: Track and Project property adjustments dispatch intents and update state',
      (WidgetTester tester) async {
        _configureViewport(tester, const Size(1440, 900));
        final controller = await _createTestController();
        addTearDown(controller.dispose);

        controller.dockingEngine.openRightDock(RightDockTab.inspector);

        await tester.pumpWidget(TonaLiveStudioApp(controller: controller));
        await tester.pumpAndSettle();

        // 1. Track context
        await tester.tap(find.byKey(RightDockKeys.contextTabTrack));
        await tester.pumpAndSettle();

        // Change track volume
        final volFinder = find.byKey(
          const Key('inspector_track_volume_slider'),
        );
        expect(volFinder, findsOneWidget);
        final volSlider = tester.widget<Slider>(volFinder);
        volSlider.onChanged?.call(-6.0);
        volSlider.onChangeEnd?.call(-6.0);
        await tester.pumpAndSettle();

        final trackVolIntents =
            controller.recordedIntents
                .whereType<StudioIntentSetTrackVolumeDb>()
                .toList();
        expect(trackVolIntents, isNotEmpty);
        expect(trackVolIntents.last.volume.value, closeTo(-6.0, 0.01));

        // Change track pan
        final panFinder = find.byKey(const Key('inspector_track_pan_slider'));
        expect(panFinder, findsOneWidget);
        final panSlider = tester.widget<Slider>(panFinder);
        panSlider.onChanged?.call(-0.25);
        panSlider.onChangeEnd?.call(-0.25);
        await tester.pumpAndSettle();

        final trackPanIntents =
            controller.recordedIntents
                .whereType<StudioIntentSetTrackPan>()
                .toList();
        expect(trackPanIntents, isNotEmpty);
        expect(trackPanIntents.last.pan.value, closeTo(-0.25, 0.01));

        // Change Send A
        final sendAFinder = find.byKey(
          const Key('inspector_track_send_a_slider'),
        );
        expect(sendAFinder, findsOneWidget);
        final sendASlider = tester.widget<Slider>(sendAFinder);
        sendASlider.onChanged?.call(-12.0);
        sendASlider.onChangeEnd?.call(-12.0);
        await tester.pumpAndSettle();

        final sendIntents =
            controller.recordedIntents
                .whereType<StudioIntentSetTrackSendLevel>()
                .toList();
        expect(sendIntents, isNotEmpty);
        expect(sendIntents.last.sendIndex, equals(0));
        expect(sendIntents.last.levelDb.value, closeTo(-12.0, 0.01));

        // Change Send B
        final sendBFinder = find.byKey(
          const Key('inspector_track_send_b_slider'),
        );
        expect(sendBFinder, findsOneWidget);
        final sendBSlider = tester.widget<Slider>(sendBFinder);
        sendBSlider.onChanged?.call(-18.0);
        sendBSlider.onChangeEnd?.call(-18.0);
        await tester.pumpAndSettle();

        final sendBIntents =
            controller.recordedIntents
                .whereType<StudioIntentSetTrackSendLevel>()
                .toList();
        expect(sendBIntents.last.sendIndex, equals(1));
        expect(sendBIntents.last.levelDb.value, closeTo(-18.0, 0.01));

        // Toggle role lock to 'locked'
        final lockedRoleFinder = find.byKey(
          const Key('inspector_track_role_locked'),
        );
        expect(lockedRoleFinder, findsOneWidget);
        await tester.tap(lockedRoleFinder);
        await tester.pumpAndSettle();

        // 2. Project context
        await tester.tap(find.byKey(RightDockKeys.contextTabProject));
        await tester.pumpAndSettle();

        // Adjust BPM
        final bpmFinder = find.byKey(const Key('inspector_project_bpm'));
        expect(bpmFinder, findsOneWidget);
        final bpmSlider = tester.widget<Slider>(bpmFinder);
        bpmSlider.onChanged?.call(140.0);
        bpmSlider.onChangeEnd?.call(140.0);
        await tester.pumpAndSettle();

        final tempoIntents =
            controller.recordedIntents
                .whereType<StudioIntentSetTempoBpm>()
                .toList();
        expect(tempoIntents, isNotEmpty);
        expect(tempoIntents.last.bpm, equals(140.0));

        // Adjust Master Limiter ceiling
        final limiterFinder = find.byKey(
          const Key('inspector_project_master_limiter'),
        );
        expect(limiterFinder, findsOneWidget);
        final limiterSlider = tester.widget<Slider>(limiterFinder);
        limiterSlider.onChanged?.call(-0.5);
        limiterSlider.onChangeEnd?.call(-0.5);
        await tester.pumpAndSettle();

        expect(tester.takeException(), isNull);
      },
    );

    testWidgets(
      'Test 6 (M11.5 Gate R): Zero 0x0 SizedBox.shrink text badges, >= 10px font floors, delta-based clip transpose, interactive track selectors, selectable note step without forced quantize, and LCS unified diff',
      (WidgetTester tester) async {
        _configureViewport(tester, const Size(1440, 900));
        final controller = await _createTestController(
          initialScript: '''
bpm: 128
root: C4
scale: #minor

lead = PolySynth(cutoff: 2.4khz)

#lead_riff 8bars {
    lead [C4 E4 G4 B4]
}

song {
    lead  1  #lead_riff  dur: 8bars
}
''',
        );
        addTearDown(controller.dispose);

        controller.arranger.insertClipBlock(
          const ArrangementClipBlock(
            clipId: 'lead_riff',
            trackId: 'lead',
            label: 'lead_riff',
            name: 'lead_riff',
            startBeat: 0.0,
            lengthBeats: 8.0,
            gainDb: 0.0,
            fadeInBeats: 0.5,
            fadeOutBeats: 1.0,
            isAudioClip: true,
          ),
        );

        controller.dockingEngine.openRightDock(RightDockTab.inspector);
        controller.selectArrangementClip('lead_riff', trackId: 'lead');

        await tester.pumpWidget(TonaLiveStudioApp(controller: controller));
        await tester.pumpAndSettle();

        void verifyAllInspectorTextVisibleAndReadable() {
          final dockRoot = find.byKey(RightDockKeys.root);
          final peerChatSubtree = find.byKey(RightDockKeys.historyPeersList);
          final peerChatTextElements =
              peerChatSubtree.evaluate().isEmpty
                  ? const <Element>{}
                  : find
                      .descendant(
                        of: peerChatSubtree,
                        matching: find.byType(Text),
                      )
                      .evaluate()
                      .toSet();
          final textFinders = find.descendant(
            of: dockRoot,
            matching: find.byType(Text),
          );
          for (final element in textFinders.evaluate()) {
            final textWidget = element.widget as Text;
            final renderBox = element.renderObject as RenderBox?;
            expect(
              renderBox != null &&
                  renderBox.hasSize &&
                  renderBox.size.width > 0 &&
                  renderBox.size.height > 0,
              isTrue,
              reason:
                  'Text "${textWidget.data}" inside RightDock must not be hidden in a 0x0 SizedBox.shrink',
            );
            if (!peerChatTextElements.contains(element)) {
              final fontSize = textWidget.style?.fontSize;
              if (fontSize != null) {
                expect(
                  fontSize,
                  greaterThanOrEqualTo(10.0),
                  reason:
                      'Text "${textWidget.data}" has fontSize $fontSize < 10.0',
                );
              }
            }
          }
        }

        // 1. Verify Clip context has no 0x0 text badges and no cumulative transpose drift
        verifyAllInspectorTextVisibleAndReadable();
        final transposeFinder = find.byKey(
          const Key('inspector_clip_transpose_slider'),
        );
        expect(transposeFinder, findsOneWidget);
        final transposeSlider = tester.widget<Slider>(transposeFinder);
        // Simulate dragging across 1 -> 2 -> 3 -> 4 -> 5 semitones
        for (final stepVal in <double>[1.0, 2.0, 3.0, 4.0, 5.0]) {
          transposeSlider.onChanged?.call(stepVal);
          await tester.pump();
        }
        await tester.pumpAndSettle();
        // Starting from C4, +5 semitones must be F4 (NOT D#5 from +15 cumulative drift!)
        expect(controller.sourceCode, contains('F4'));

        // 2. Switch to Track context: verify interactive track type & input routing selectors
        await tester.tap(find.byKey(RightDockKeys.contextTabTrack));
        await tester.pumpAndSettle();
        verifyAllInspectorTextVisibleAndReadable();

        final typeSelector = find.byKey(
          const Key('inspector_track_type_selector'),
        );
        expect(typeSelector, findsOneWidget);
        expect(
          find.descendant(
            of: typeSelector,
            matching: find.text('Synth / MIDI'),
          ),
          findsOneWidget,
        );
        await tester.tap(typeSelector);
        await tester.pumpAndSettle();
        expect(
          find.descendant(
            of: typeSelector,
            matching: find.text('Drum Machine'),
          ),
          findsOneWidget,
        );
        expect(
          controller.sourceCode,
          anyOf(contains('Drum('), contains('DrumRack(')),
        );

        // Restore Synth / MIDI track type before Step 3 tests pitched melodic Piano Roll notes (`SPEC.md` §5.1).
        final drumIdx =
            controller.sourceCode.contains('DrumRack(')
                ? controller.sourceCode.indexOf('DrumRack(')
                : controller.sourceCode.indexOf('Drum(');
        final closeIdx =
            drumIdx >= 0 ? controller.sourceCode.indexOf(')', drumIdx) : -1;
        final restoredSource =
            (drumIdx >= 0 && closeIdx > drumIdx)
                ? controller.sourceCode.replaceRange(
                  drumIdx,
                  closeIdx + 1,
                  'PolySynth(cutoff: 2.4khz)',
                )
                : controller.sourceCode;
        controller.loadScript(restoredSource, quantized: false);
        await tester.pumpAndSettle();

        final inRoutingSelector = find.byKey(
          const Key('inspector_track_input_routing'),
        );
        expect(inRoutingSelector, findsOneWidget);
        final expectedInitialRoute =
            (controller.preferences.audio.trackInputRoutes['lead'] ??
                    controller.preferences.audio.inputRoute)
                .displayLabel;
        expect(expectedInitialRoute, equals('Stereo 1/2'));
        expect(
          find.descendant(
            of: inRoutingSelector,
            matching: find.text(expectedInitialRoute),
          ),
          findsOneWidget,
        );
        await tester.tap(inRoutingSelector);
        await tester.pumpAndSettle();
        final persistedRoute =
            controller.preferences.audio.trackInputRoutes['lead'];
        expect(persistedRoute, isNotNull);
        expect(persistedRoute!.shortSpec, equals('3/4'));
        expect(
          find.descendant(
            of: inRoutingSelector,
            matching: find.text('Stereo 3/4'),
          ),
          findsOneWidget,
        );

        // 3. Switch to Note context: verify selectable step index, non-destructive duration slider, and multi-step velocity spread
        await tester.tap(find.byKey(RightDockKeys.contextTabNote));
        await tester.pumpAndSettle();
        verifyAllInspectorTextVisibleAndReadable();

        final nextStepBtn = find.byKey(const Key('inspector_note_step_next'));
        expect(nextStepBtn, findsOneWidget);
        await tester.tap(nextStepBtn);
        await tester.pumpAndSettle();

        final inspectorState = tester.state<LiveStudioRightInspectorState>(
          find.byType(LiveStudioRightInspector),
        );
        expect(inspectorState.selectedNoteStepIndex, equals(1));

        final eventCountBeforeDuration =
            controller.studioEventLog
                .where((e) => e['event_kind'] == 'quantize_notes')
                .length;
        final durationSliderFinder = find.byKey(
          const Key('inspector_note_duration_slider'),
        );
        expect(durationSliderFinder, findsOneWidget);
        tester.widget<Slider>(durationSliderFinder).onChanged?.call(2.0);
        await tester.pumpAndSettle();
        final eventCountAfterDuration =
            controller.studioEventLog
                .where((e) => e['event_kind'] == 'quantize_notes')
                .length;
        expect(
          eventCountAfterDuration,
          equals(eventCountBeforeDuration),
          reason:
              'Dragging note duration slider must not destructively quantize all active track notes',
        );

        // Ensure multiple active steps exist, then drag velocity spread slider and verify distinct velocities across steps
        controller.updatePianoRollStep(
          seqIndex: 0,
          stepIndex: 0,
          noteNames: const <String>['C4'],
          velocity: 0.80,
          durationBeats: 1.0,
          durationSteps: 4.0,
          probability: 1.0,
        );
        controller.updatePianoRollStep(
          seqIndex: 0,
          stepIndex: 1,
          noteNames: const <String>['E4'],
          velocity: 0.80,
          durationBeats: 1.0,
          durationSteps: 4.0,
          probability: 1.0,
        );
        await tester.pumpAndSettle();
        final spreadSliderFinder = find.byKey(
          const Key('inspector_note_velocity_spread_slider'),
        );
        expect(spreadSliderFinder, findsOneWidget);
        tester.widget<Slider>(spreadSliderFinder).onChanged?.call(32.0);
        await tester.pumpAndSettle();
        final activeVelocities =
            controller.activeMelodicSequence!.steps
                .where((s) => !s.isRest)
                .map((s) => s.velocity)
                .toList();
        expect(activeVelocities.length, greaterThanOrEqualTo(2));
        expect(
          activeVelocities[0],
          isNot(closeTo(activeVelocities[1], 0.01)),
          reason:
              'Velocity spread slider must spread velocities across active steps rather than flattening to one step',
        );

        // 4. Switch to Project context & History panel: verify visible headers, LCS unified diff, and clickable bookmark chip restore
        await tester.tap(find.byKey(RightDockKeys.contextTabProject));
        await tester.pumpAndSettle();
        verifyAllInspectorTextVisibleAndReadable();

        await tester.tap(find.byKey(RightDockKeys.tabHistory));
        await tester.pumpAndSettle();
        verifyAllInspectorTextVisibleAndReadable();

        controller.loadScript('lineA\nlineB\nlineA\n', quantized: false);
        final snap = controller.saveJjSnapshot('base-dup');
        controller.loadScript('lineA\nlineC\nlineA\n', quantized: false);
        await tester.pumpAndSettle();
        final diff = controller.computeUnifiedDiff(changeId: snap.changeId);
        expect(diff, contains('-lineB'));
        expect(diff, contains('+lineC'));
        // Duplicate unchanged 'lineA' must be preserved as context lines
        expect(
          diff.split('\n').where((l) => l == ' lineA').length,
          greaterThanOrEqualTo(2),
        );

        // Tapping the bookmark chip in History must restore the snapshot
        final bookmarkChip = find.byKey(
          const Key('history_bookmark_chip_base-dup'),
        );
        expect(bookmarkChip, findsOneWidget);
        await tester.tap(bookmarkChip);
        await tester.pumpAndSettle();
        expect(controller.sourceCode, contains('lineB'));
      },
    );
  });
}
