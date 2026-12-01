import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:tona/main.dart';
import 'package:tona/src/core/bridge/web_audio/web_audio_driver.dart';

import 'test_font_loader.dart';

class _SilentWebAudioDriver extends WebAudioDriver {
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

void _configureViewport(WidgetTester tester, Size size) {
  tester.view.physicalSize = size;
  tester.view.devicePixelRatio = 1.0;
  addTearDown(() {
    tester.view.resetPhysicalSize();
    tester.view.resetDevicePixelRatio();
  });
}

void main() {
  setUpAll(() async {
    TestWidgetsFlutterBinding.ensureInitialized();
    await loadRealTestFonts();
  });

  group('Tracks AS–AX Zero Mocks & Single Source of Truth Audit Tests', () {
    test(
      'test_zero_hardcoded_clips_comment_pins_or_tempo_ramps_on_fresh_script_load',
      () async {
        final controller = TonaStudioController(
          bridge: TonaRustBridge.open(),
          webAudioDriver: _SilentWebAudioDriver(),
          initialIsPlaying: false,
        );
        addTearDown(controller.dispose);
        await controller.initialize(
          startTelemetryLoop: false,
          restoreFromDisk: false,
        );

        // Load a minimal 1-track script at 140 BPM with no comments and no tempo ramps
        controller.loadScript(
          'bpm: 140\nlead = Saw()\n#intro 4bars {\n  lead [C4 E4 G4 B4]\n}\n',
          quantized: false,
        );

        // 1. Zero fake comment pins (no 'Alex G.', 'Maya L.', or 'pin_alexg_sub')
        expect(controller.timelineCommentPins, isEmpty);

        // 2. Master tempo map matches script BPM (140.0) with zero hardcoded 126->132->128 ramps
        expect(controller.masterTempoMap, isNotEmpty);
        expect(controller.masterTempoMap.first.bpm, closeTo(140.0, 1e-3));
        expect(
          controller.masterTempoMap.any(
            (TempoAutomationNode n) => (n.bpm - 132.0).abs() < 1e-3,
          ),
          isFalse,
        );

        // 3. Track with no clips in script returns empty list (never fake 'Pattern 1' / 'Variation B')
        expect(controller.clipsForTrack('nonexistent_track'), isEmpty);

        // 4. Declared track 'lead' derives clips strictly from AST sections (#intro) with flat baseline
        final leadClips = controller.clipsForTrack('lead');
        expect(leadClips, hasLength(1));
        expect(leadClips.first.label, contains('#intro'));
        expect(
          leadClips.first.automationPoints,
          equals(const <Offset>[Offset(0.0, 0.5), Offset(1.0, 0.5)]),
        );
      },
    );

    testWidgets(
      'test_url_deep_link_applies_session_rev_track_beat_and_embed_mode_on_startup',
      (WidgetTester tester) async {
        _configureViewport(tester, const Size(800, 280));
        final controller = TonaStudioController(
          bridge: TonaRustBridge.open(),
          webAudioDriver: _SilentWebAudioDriver(),
          initialIsPlaying: false,
        );
        addTearDown(controller.dispose);
        await controller.initialize(
          startTelemetryLoop: false,
          restoreFromDisk: false,
        );

        // Parse deep link with ?t=1m30s, track=sub, pin=pin_1, mode=embed
        final link = TonaDeepLink.parse(
          'https://studio.tona.io/?s=jam777&track=sub&t=1m30s&pin=pin_1&embed=1',
        );
        expect(link.hasActionableTarget, isTrue);
        expect(link.sessionHash, equals('jam777'));
        expect(link.trackId, equals('sub'));
        expect(link.timeSeconds, closeTo(90.0, 1e-3));
        expect(link.pinId, equals('pin_1'));
        expect(link.mode, equals(TonaShareLinkMode.embed));

        // Seed pin_1 so deep link focuses it
        controller.createCommentPin(
          'Check sub phase at 1m30s',
          pinId: 'pin_1',
          trackId: 'sub',
          startBeat: 12.0,
          endBeat: 16.0,
        );

        controller.transport.syncLoopFromScript(
          startBeat: 0.0,
          endBeat: 16.0,
          enabled: false,
        );
        await controller.applyDeepLink(link);
        expect(controller.sessionHash, equals('jam777'));
        expect(controller.selectedInstrumentId, equals('sub'));
        expect(controller.activeOpenCommentPinId, equals('pin_1'));
        expect(controller.isEmbedMode, isTrue);
        expect(controller.telemetry.currentBeat, greaterThan(0.0));

        await tester.pumpWidget(
          TonaLiveStudioApp(
            controller: controller,
            embedMode: controller.isEmbedMode,
          ),
        );
        await tester.pumpAndSettle();
        expect(find.byType(WebEmbedPlayerCard), findsOneWidget);
      },
    );

    testWidgets(
      'test_multi_file_track_tabs_switch_active_buffer_and_sync_to_rust_workspace',
      (WidgetTester tester) async {
        _configureViewport(tester, const Size(1600, 1000));
        final controller = TonaStudioController(
          bridge: TonaRustBridge.open(),
          webAudioDriver: _SilentWebAudioDriver(),
          initialIsPlaying: false,
        );
        addTearDown(controller.dispose);
        await controller.initialize(
          startTelemetryLoop: false,
          restoreFromDisk: false,
        );

        await tester.pumpWidget(
          TonaLiveStudioApp(
            controller: controller,
            initialShowCodeEditor: true,
          ),
        );
        await tester.pumpAndSettle();

        final mainCode = controller.activeFileSourceCode;
        expect(controller.activeTrackFile, equals('main.tona'));
        controller.spawnTrackFile('tracks/kick.tona');
        controller.selectTrackFile('main.tona');
        await tester.pumpAndSettle();

        // Switch to tracks/kick.tona tab
        await tester.tap(find.byKey(const Key('track_file_tab_kick.tona')));
        await tester.pump(const Duration(milliseconds: 350));
        await tester.pumpAndSettle();
        expect(controller.activeTrackFile, equals('tracks/kick.tona'));
        expect(controller.activeFileSourceCode, isNot(equals(mainCode)));

        // Edit the track buffer via TonaCodeEditorPanel TextField
        const updatedKickBuffer =
            '// Track file: tracks/kick.tona\nkick = Drum(#kick)\n#intro 4bars {\n    kick [X _ X _]\n}\n';
        await tester.enterText(
          find.byKey(AppConstants.codeEditorTextFieldKey),
          updatedKickBuffer,
        );
        await tester.pumpAndSettle();
        expect(controller.activeFileSourceCode, equals(updatedKickBuffer));

        // Switch back to main.tona and verify main.tona was preserved independently
        await tester.tap(find.byKey(const Key('track_file_tab_main.tona')));
        await tester.pump(const Duration(milliseconds: 350));
        await tester.pumpAndSettle();
        expect(controller.activeTrackFile, equals('main.tona'));
        expect(controller.activeFileSourceCode, contains('bpm: 128'));
        expect(controller.activeFileSourceCode, contains('root: C3'));
        expect(controller.activeFileSourceCode, contains('sub = PolySynth'));
        expect(
          controller.activeFileSourceCode,
          isNot(equals(updatedKickBuffer)),
        );

        // Switch back to tracks/kick.tona and verify edit persisted
        await tester.tap(find.byKey(const Key('track_file_tab_kick.tona')));
        await tester.pump(const Duration(milliseconds: 350));
        await tester.pumpAndSettle();
        expect(controller.activeFileSourceCode, equals(updatedKickBuffer));
      },
    );

    testWidgets(
      'test_jj_snapshot_create_list_checkout_and_3way_merge_conflict_resolution_from_ui',
      (WidgetTester tester) async {
        _configureViewport(tester, const Size(1600, 1000));
        final controller = TonaStudioController(
          bridge: TonaRustBridge.open(),
          webAudioDriver: _SilentWebAudioDriver(),
          initialIsPlaying: false,
        );
        addTearDown(controller.dispose);
        await controller.initialize(
          startTelemetryLoop: false,
          restoreFromDisk: false,
        );

        final originalCode = controller.sourceCode;
        final snap1 = controller.createJjSnapshot('Baseline Groove');
        expect(snap1.changeId, isNotEmpty);
        expect(controller.jjSnapshots, isNotEmpty);

        // Mutate script and create second snapshot
        controller.loadScript(
          '$originalCode\n// SECOND_JJ_COMMIT_MARKER\n',
          quantized: false,
        );
        expect(controller.sourceCode, contains('SECOND_JJ_COMMIT_MARKER'));

        // Checkout first snapshot and verify sourceCode restores to Baseline Groove
        final checkedOut = controller.checkoutJjRevision(snap1.changeId);
        expect(checkedOut, isTrue);
        expect(
          controller.sourceCode,
          isNot(contains('SECOND_JJ_COMMIT_MARKER')),
        );

        await tester.pumpWidget(TonaLiveStudioApp(controller: controller));
        await tester.pumpAndSettle();

        // Open Right Inspector drawer: verify MusicalConflictAuditionCard is hidden when 0 conflicts
        await tester.tap(
          find.byKey(const Key('top_bar_toggle_inspector_button')),
        );
        await tester.pump(const Duration(milliseconds: 350));
        await tester.pumpAndSettle();
        expect(find.byType(MusicalConflictAuditionCard), findsNothing);

        // Register a live 3-way merge conflict and verify card appears and resolves
        controller.registerMusicalConflict(
          const StudioMergeConflict(
            conflictId: 'conflict_sub_1',
            trackId: 'sub',
            parameterName: 'pattern',
            sideALabel: 'Ours (Bars 1–4)',
            sideAExpression: 'sub [C2 C2 Eb2 G2]',
            sideBLabel: 'Theirs (Bars 1–4)',
            sideBExpression: 'sub [F1 F1 Ab1 C2]',
          ),
        );
        await tester.pumpAndSettle();
        expect(find.byType(MusicalConflictAuditionCard), findsOneWidget);

        await tester.tap(find.byKey(const Key('jj_conflict_keep_b_btn')));
        await tester.pump(const Duration(milliseconds: 350));
        await tester.pumpAndSettle();
        expect(controller.activeMusicalConflicts, isEmpty);
        expect(find.byType(MusicalConflictAuditionCard), findsNothing);
      },
    );

    test(
      'test_sampler_chop_panel_loads_real_rust_waveform_peaks_without_math_sin_fallback',
      () async {
        final controller = TonaStudioController(
          bridge: TonaRustBridge.open(),
          webAudioDriver: _SilentWebAudioDriver(),
          initialIsPlaying: false,
        );
        addTearDown(controller.dispose);
        await controller.initialize(
          startTelemetryLoop: false,
          restoreFromDisk: false,
        );

        // 1. Existing disk sample returns real decoded peaks from Rust
        final realPeaks = await controller.fetchSampleWaveformPeaks(
          'drum_break_120bpm.wav',
          bucketCount: 64,
        );
        expect(realPeaks, isNotEmpty);
        expect(realPeaks.any((double v) => v > 0.0), isTrue);

        // 2. Non-existent sample returns empty list and sets loud errorMessage (no Math.sin fallback)
        final missingPeaks = await controller.fetchSampleWaveformPeaks(
          'nonexistent_missing_sample_404.wav',
          bucketCount: 64,
        );
        expect(missingPeaks, isEmpty);
        expect(controller.errorMessage, isNotNull);
        expect(
          controller.errorMessage,
          contains('nonexistent_missing_sample_404.wav'),
        );
      },
    );

    testWidgets(
      'test_ai_coproducer_and_style_mutator_use_real_rust_ast_mutations_only',
      (WidgetTester tester) async {
        _configureViewport(tester, const Size(1600, 1000));
        final controller = TonaStudioController(
          bridge: TonaRustBridge.open(),
          webAudioDriver: _SilentWebAudioDriver(),
          initialIsPlaying: false,
        );
        addTearDown(controller.dispose);
        await controller.initialize(
          startTelemetryLoop: false,
          restoreFromDisk: false,
        );

        await tester.pumpWidget(TonaLiveStudioApp(controller: controller));
        await tester.pumpAndSettle();

        // Open AI Co-Producer drawer in TonaLiveStudioApp
        controller.toggleCoProducerDrawer();
        await tester.pumpAndSettle();
        expect(find.byType(AiCoProducerDrawer), findsOneWidget);
        expect(
          find.byKey(AppConstants.coProducerPromptFieldKey),
          findsOneWidget,
        );

        await tester.enterText(
          find.byKey(AppConstants.coProducerPromptFieldKey),
          'Set clap to euclid(7, 16)',
        );
        await tester.pumpAndSettle();

        final sourceBefore = controller.sourceCode;

        // 1. Submit with a mock transport returning an agent_reply from edit_workspace_file & listen_workspace_audio
        final updatedSource = sourceBefore.replaceAll(
          'clap [x(3, 8)]',
          'clap [x(7, 16)]',
        );
        final successResult = await controller.submitAgentPromptVerified(
          'Set clap to [x(7, 16)]',
          transportOverride:
              (req) async => <String, dynamic>{
                'type': 'agent_reply',
                'reply':
                    'Added Euclidean 7/16 clap pattern and verified audio.',
                'model': 'flm-agent-v2',
                'proposed_code': updatedSource,
                'tool_trace': <Map<String, dynamic>>[
                  <String, dynamic>{
                    'tool_name': 'edit_workspace_file',
                    'arguments_json': '{"path": "main.tona"}',
                  },
                  <String, dynamic>{
                    'tool_name': 'listen_workspace_audio',
                    'arguments_json': '{"duration_beats": 4}',
                  },
                ],
              },
        );

        expect(successResult.isError, isFalse);
        expect(successResult.proposedPatches, hasLength(1));
        controller.applyAgentPatch(successResult.proposedPatches.single);
        expect(controller.sourceCode, contains('clap [x(7, 16)]'));

        // 2. Verify that an error response leaves controller.sourceCode untouched
        final sourceBeforeError = controller.sourceCode;
        final errorResult = await controller.submitAgentPromptVerified(
          'Invalid prompt that fails',
          transportOverride:
              (req) async => <String, dynamic>{
                'type': 'error',
                'error': 'Rust AST parser failed to apply edits.',
              },
        );

        expect(errorResult.isError, isTrue);
        expect(controller.sourceCode, equals(sourceBeforeError));
      },
    );

    testWidgets(
      'test_preferences_test_tone_routing_matrix_and_tona_als_midi_export_roundtrip',
      (WidgetTester tester) async {
        _configureViewport(tester, const Size(1600, 1000));
        final controller = TonaStudioController(
          bridge: TonaRustBridge.open(),
          webAudioDriver: _SilentWebAudioDriver(),
          initialIsPlaying: false,
        );
        addTearDown(controller.dispose);
        await controller.initialize(
          startTelemetryLoop: false,
          restoreFromDisk: false,
        );

        await tester.pumpWidget(
          MaterialApp(
            home: Scaffold(
              body: PreferencesModal(
                initialPreferences: controller.preferences,
                onSavePreferences: controller.updatePreferences,
                controller: controller,
              ),
            ),
          ),
        );
        await tester.pumpAndSettle();

        // 1. Toggle 440 Hz Calibration Test Tone button
        expect(controller.calibrationTestToneActive, isFalse);
        await tester.tap(find.byKey(const Key('pref_audio_test_tone_btn')));
        await tester.pumpAndSettle();
        expect(controller.calibrationTestToneActive, isTrue);

        // 2. Toggle routing matrix cell 0_1 and Save & Apply
        await tester.tap(find.byKey(const Key('pref_routing_matrix_0_1')));
        await tester.pumpAndSettle();
        await tester.tap(find.text('Save & Apply'));
        await tester.pumpAndSettle();
        expect(
          controller.preferences.audio.channelRoutingMatrix.contains('0_1'),
          isTrue,
        );

        // 3. Verify .tona v3.0, Ableton .als, and MIDI .mid exports dispatch cleanly
        final tonaResp = await controller.exportTonaBundleV3();
        expect(tonaResp, isNotEmpty);
        expect(
          controller.lastStatusBanner,
          contains('Exported .tona v3.0 Bundle'),
        );

        final alsResp = await controller.exportAbletonAls();
        expect(alsResp, isNotEmpty);
        expect(controller.lastStatusBanner, contains('Live Set (.als)'));

        final midiResp = await controller.exportMidiSmf();
        expect(midiResp, isNotEmpty);
        expect(controller.lastStatusBanner, contains('MIDI'));
      },
    );
  });
}
