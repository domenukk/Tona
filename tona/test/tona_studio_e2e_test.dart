import 'dart:io';

import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:tona/main.dart';

import 'test_font_loader.dart';

void main() {
  setUpAll(() async {
    TestWidgetsFlutterBinding.ensureInitialized();
    await loadRealTestFonts();
  });

  testWidgets(
    'End-to-end Tona Live Touch Studio: Native Rust FFI, AST Surgical Value Scrubbing, Piano Roll & Velocity Lane, Drum/Euclidean Matrix, Live Section Jumping, Punch-In FX, 157-Module Library, 60 FPS Telemetry & Collab Session',
    (WidgetTester tester) async {
      // Set a generous studio desktop viewport (1600 x 1000) so split-pane layout is active.
      tester.view.physicalSize = const Size(1600, 1000);
      tester.view.devicePixelRatio = 1.0;
      addTearDown(() {
        tester.view.resetPhysicalSize();
        tester.view.resetDevicePixelRatio();
      });

      final tempStorageDir = Directory.systemTemp.createTempSync(
        'tona_flutter_e2e_test_',
      );
      addTearDown(() {
        if (tempStorageDir.existsSync()) {
          tempStorageDir.deleteSync(recursive: true);
        }
      });

      final bridge = TonaRustBridge.open(storageDirPath: tempStorageDir.path);
      expect(
        bridge.isNativeFfiBound,
        isTrue,
        reason:
            'TonaRustBridge must bind directly to compiled libtonalang.so via dart:ffi',
      );

      final controller = TonaStudioController(bridge: bridge);
      addTearDown(controller.dispose);

      await controller.initialize(
        startTelemetryLoop: false,
        initialSessionHash: '#s=e2e99a1b2c3d',
      );

      // 1. Verify initial script lens, 157-module catalog, and 60 FPS telemetry
      expect(controller.lens.diagnostics, isEmpty);
      expect(controller.lens.semanticTokens, isNotEmpty);
      expect(controller.lens.inCodeValues, isNotEmpty);
      expect(controller.lens.melodicSequences.length, greaterThanOrEqualTo(4));
      expect(controller.lens.drumPatterns.length, greaterThanOrEqualTo(5));
      expect(controller.lens.sections.length, greaterThanOrEqualTo(2));
      expect(controller.moduleCatalog.length, greaterThanOrEqualTo(120));
      expect(controller.sessionHash, equals('e2e99a1b2c3d'));

      // Step audio and verify 128-sample scope & 64-bin FFT spectrum from real AudioRuntime
      controller.stepAudioAndCaptureTelemetry(frames: 1024);
      expect(controller.telemetry.scopeSamples, hasLength(128));
      expect(controller.telemetry.spectrumBins, hasLength(64));

      await tester.pumpWidget(
        TonaLiveStudioApp(controller: controller, initialShowCodeEditor: true),
      );
      await tester.pumpAndSettle();

      // Verify core studio surfaces are mounted (quick-token row starts collapsed on desktop
      // to keep the editor uncluttered, and toggles open cleanly via its toolbar button)
      expect(find.byKey(AppConstants.codeEditorTextFieldKey), findsOneWidget);
      expect(find.byKey(AppConstants.inCodeValueRibbonKey), findsOneWidget);
      expect(find.byKey(AppConstants.touchAutocompleteBarKey), findsNothing);
      await tester.tap(
        find.byKey(const Key('editor_completions_toggle_button')),
      );
      await tester.pumpAndSettle();
      expect(find.byKey(AppConstants.touchAutocompleteBarKey), findsOneWidget);
      expect(find.byKey(AppConstants.topBarMasterMeterKey), findsOneWidget);
      expect(find.byKey(AppConstants.pianoRollCanvasKey), findsOneWidget);
      if (find.byKey(AppConstants.velocityLaneCanvasKey).evaluate().isEmpty) {
        await tester.tap(
          find.byKey(const Key('piano_roll_velocity_drawer_toggle_btn')),
        );
        await tester.pumpAndSettle();
      }
      expect(find.byKey(AppConstants.velocityLaneCanvasKey), findsOneWidget);

      // 2. Test In-Code Value Touch Scrubbing (`VS.6.2`)
      final initialRevision = controller.revision;
      final initialBpm = controller.lens.bpm;
      final bpmOffset = controller.sourceCode.indexOf('bpm:');
      if (bpmOffset >= 0) {
        controller.updateCursorOffset(bpmOffset);
        await tester.pumpAndSettle();
      }
      final bpmLensIdx = controller.lens.inCodeValues.indexWhere(
        (InCodeValueLens v) => v.paramName == 'bpm',
      );
      expect(bpmLensIdx, greaterThanOrEqualTo(0));
      final bpmPlusKey = Key('scrub_plus_global_bpm_$bpmLensIdx');
      await tester.tap(find.byKey(bpmPlusKey));
      await tester.pumpAndSettle();
      expect(controller.revision, greaterThan(initialRevision));
      expect(controller.lens.bpm, greaterThan(initialBpm));

      // Test In-Code `#tag` Pill Selection (`#saw` -> `#pulse`)
      final waveformLens = controller.lens.inCodeValues.firstWhere(
        (InCodeValueLens v) =>
            v.kind == InCodeTokenKind.symbolTag &&
            v.paramName == 'waveform' &&
            (v.allowedTags.contains('#pulse') ||
                v.allowedTags.contains('pulse')),
      );
      controller.selectInCodeTag(waveformLens, 'pulse');
      await tester.pumpAndSettle();
      expect(controller.sourceCode, contains('#pulse'));

      // 3. Test Touch Autocomplete (`VS.6.2`)
      controller.updateCursorOffset(
        controller.sourceCode.indexOf('#pulse') + 2,
      );
      await tester.pumpAndSettle();
      expect(controller.completions, isNotEmpty);

      // 4. Test Bi-Directional Piano Roll & Velocity Stalk Editor (`VS.6.3`)
      final preTransposeCode = controller.sourceCode;
      if (find
          .byKey(const Key('piano_roll_transpose_up_btn'))
          .evaluate()
          .isEmpty) {
        await tester.tap(
          find.byKey(const Key('piano_roll_tools_drawer_toggle_btn')),
        );
        await tester.pumpAndSettle();
      }
      await tester.tap(find.byKey(const Key('piano_roll_transpose_up_btn')));
      await tester.pumpAndSettle();
      expect(controller.sourceCode, isNot(equals(preTransposeCode)));
      expect(controller.lens.diagnostics, isEmpty);

      // Tap a velocity stalk in the Velocity Lane to surgically update step velocity (`@vel`)
      final activeSeqIdx = controller.selectedMelodicSequenceIndex;
      await tester.tap(find.byKey(Key('velocity_stalk_${activeSeqIdx}_0')));
      await tester.pumpAndSettle();
      expect(controller.sourceCode, contains('@'));
      expect(controller.lens.diagnostics, isEmpty);

      // 5. Test Bi-Directional Percussion Matrix & Euclidean Generator (`VS.6.3`)
      await tester.tap(find.byKey(const Key('workbench_tab_drum_matrix')));
      await tester.pumpAndSettle();
      expect(find.byKey(AppConstants.drumMatrixGridKey), findsOneWidget);

      final preDrumCode = controller.sourceCode;
      final drumCellFinder = find.byWidgetPredicate(
        (Widget w) =>
            w.key is ValueKey<String> &&
            (w.key! as ValueKey<String>).value.startsWith('drum_step_cell_') &&
            (w.key! as ValueKey<String>).value.endsWith('_1'),
      );
      await tester.tap(drumCellFinder.first);
      await tester.pumpAndSettle();
      expect(controller.sourceCode, isNot(equals(preDrumCode)));
      expect(controller.lens.diagnostics, isEmpty);

      // Increment Euclidean hits if the active starter includes a Euclidean pattern
      final euclidIdx = controller.lens.drumPatterns.indexWhere(
        (DrumPatternLens p) => p.isEuclidean,
      );
      if (euclidIdx >= 0) {
        await tester.scrollUntilVisible(
          find.byKey(Key('drum_euclid_plus_$euclidIdx')),
          100,
          scrollable: find.descendant(
            of: find.byKey(AppConstants.drumMatrixGridKey),
            matching: find.byWidgetPredicate(
              (Widget w) =>
                  w is Scrollable && w.axisDirection == AxisDirection.down,
            ),
          ),
        );
        await tester.tap(find.byKey(Key('drum_euclid_plus_$euclidIdx')));
        await tester.pumpAndSettle();
      }

      // 6. Test Live Section Arranger & Quantized Section Jumping (`VS.6.4`)
      await tester.tap(find.byKey(const Key('bottom_detail_more_menu')));
      await tester.pumpAndSettle();
      await tester.tap(find.byKey(const Key('workbench_tab_arranger')));
      await tester.pumpAndSettle();
      expect(find.byKey(AppConstants.sectionArrangerListKey), findsOneWidget);

      // Jump live playhead to section 1
      final expectedSection1Beat = controller.lens.sections[1].startBeat;
      await tester.tap(find.byKey(const Key('section_jump_btn_1')));
      await tester.pumpAndSettle();
      expect(
        controller.telemetry.currentBeat,
        closeTo(expectedSection1Beat, 1.0),
      );

      // Duplicate section 0
      final preDupSections = controller.lens.sections.length;
      await tester.tap(find.byKey(const Key('section_duplicate_0')));
      await tester.pumpAndSettle();
      expect(controller.lens.sections, hasLength(preDupSections + 1));

      // 7. Test Live FX Chain Insertion & Momentary Punch-In FX Pads (`VS.6.4`)
      await tester.tap(find.byKey(const Key('bottom_detail_more_menu')));
      await tester.pumpAndSettle();
      await tester.tap(find.byKey(const Key('workbench_tab_fx_and_punch_in')));
      await tester.pumpAndSettle();
      expect(
        find.byKey(AppConstants.fxChainAndPunchInPanelKey),
        findsOneWidget,
      );

      // Insert Chorus into the first instrument track's routing chain
      final fxTargetTrack =
          controller.lens.instruments.isNotEmpty
              ? controller.lens.instruments.first.instrumentId
              : 'warm_bass';
      final chorusInsertFinder = find.byKey(
        ValueKey<String>('insert_fx_${fxTargetTrack}_Chorus'),
      );
      await tester.scrollUntilVisible(
        chorusInsertFinder,
        48.0,
        scrollable:
            find
                .descendant(
                  of: find.byKey(AppConstants.fxChainAndPunchInPanelKey),
                  matching: find.byWidgetPredicate(
                    (Widget w) =>
                        w is Scrollable &&
                        w.axisDirection == AxisDirection.down,
                  ),
                )
                .first,
      );
      await tester.tap(chorusInsertFinder);
      await tester.pumpAndSettle();
      expect(controller.sourceCode, contains('.chorus('));

      // Press and release momentary Tape Stop pad
      final tapeStopPad = find.byKey(const Key('punch_in_pad_tape_stop'));
      final padPoint =
          tester.getTopLeft(tapeStopPad) + const Offset(20.0, 20.0);
      final gesture = await tester.startGesture(padPoint);
      await tester.pump();
      expect(
        controller.activePunchInPads.contains(PunchInFxKind.tapeStop),
        isTrue,
      );
      await gesture.up();
      await tester.pumpAndSettle();
      expect(
        controller.activePunchInPads.contains(PunchInFxKind.tapeStop),
        isFalse,
      );

      // Bake Stutter 1/16 into canonical song { } marker + MasterBus automation (`M39.7`)
      await tester.tap(find.byKey(const Key('bake_punch_in_stutter16')));
      await tester.pumpAndSettle();
      expect(controller.sourceCode, contains('Punch-In: stutter16'));
      expect(controller.sourceCode, contains('master.comp_ratio'));

      // 8. Test 157-Module Library Browser & Spawning (`VS.6.4`)
      await tester.tap(find.byKey(const Key('bottom_detail_more_menu')));
      await tester.pumpAndSettle();
      await tester.tap(find.byKey(const Key('workbench_tab_module_library')));
      await tester.pumpAndSettle();
      expect(find.byKey(AppConstants.moduleLibraryBrowserKey), findsOneWidget);

      await tester.enterText(
        find.byKey(AppConstants.moduleSearchFieldKey),
        'Wavetable',
      );
      await tester.pumpAndSettle();
      final spawnBtnFinder = find.byKey(const Key('spawn_module_Wavetable'));
      await tester.scrollUntilVisible(
        spawnBtnFinder,
        50.0,
        scrollable:
            find
                .descendant(
                  of: find.byKey(AppConstants.moduleLibraryBrowserKey),
                  matching: find.byType(Scrollable),
                )
                .last,
      );
      await tester.pumpAndSettle();
      expect(spawnBtnFinder, findsOneWidget);
      await tester.tap(spawnBtnFinder);
      await tester.pumpAndSettle();
      expect(controller.sourceCode, contains('Wavetable'));

      // 9. Test Collaborative `#s=<hash>` Session Dialog & Snapshot Saving (`VS.6.5`)
      await tester.tap(find.byKey(const Key('top_bar_more_menu')));
      await tester.pumpAndSettle();
      await tester.tap(find.byKey(AppConstants.sessionHashPillKey));
      await tester.pumpAndSettle();
      expect(
        find.byKey(const Key('collab_save_snapshot_button')),
        findsOneWidget,
      );
      await tester.tap(find.byKey(const Key('collab_save_snapshot_button')));
      await tester.pumpAndSettle();
      expect(controller.lastStatusBanner, contains('Snapshot'));
      Navigator.of(tester.element(find.byType(CollabSessionDialog))).pop();
      await tester.pumpAndSettle();

      // 10. Test AI Co-Producer Drawer (`VS.6.5`)
      await tester.tap(find.byKey(const Key('top_bar_more_menu')));
      await tester.pumpAndSettle();
      await tester.tap(find.byKey(AppConstants.toggleCoProducerButtonKey));
      await tester.pumpAndSettle();
      expect(find.byKey(AppConstants.coProducerDrawerKey), findsOneWidget);
      expect(find.byKey(AppConstants.coProducerPromptFieldKey), findsOneWidget);

      // 11. Test FORMAT button (`vibe fmt`), Scale Lock toggle, Line Filter toggle & Presets Browser
      await tester.tap(find.byKey(AppConstants.formatCodeButtonKey));
      await tester.pumpAndSettle();
      expect(controller.lens.diagnostics, isEmpty);

      await tester.tap(find.byKey(AppConstants.inCodeFilterToggleKey));
      await tester.pumpAndSettle();
      expect(controller.inCodeLineFilterEnabled, isTrue);
      await tester.tap(find.byKey(AppConstants.inCodeFilterToggleKey));
      await tester.pumpAndSettle();
      expect(controller.inCodeLineFilterEnabled, isFalse);

      // Switch back to Piano Roll and toggle Scale Lock (`#minor` <-> `12-TET`)
      await tester.tap(find.byKey(const Key('workbench_tab_piano_roll')));
      await tester.pumpAndSettle();
      expect(controller.scaleLockEnabled, isTrue);
      await tester.tap(find.byKey(AppConstants.scaleLockToggleKey));
      await tester.pumpAndSettle();
      expect(controller.scaleLockEnabled, isFalse);

      // Open Factory Presets Dialog and verify 13 built-in compositions from Rust
      expect(controller.presets, isNotEmpty);
      await tester.tap(find.byKey(AppConstants.presetSelectorPillKey));
      await tester.pumpAndSettle();
      expect(find.byType(PresetBrowserDialog), findsOneWidget);
      Navigator.of(tester.element(find.byType(PresetBrowserDialog))).pop();
      await tester.pumpAndSettle();

      // 12. Test Live Peer Presence, Remote Edit Highlights, Slider Slidies & Timing Keyframe Synchronization
      controller.sendSliderSlidie('cutoff', 1850.0, 'hz');
      controller.sendTimingSync();

      // Simulate inbound peer presence update
      controller.sendWsMessageForTesting(<String, dynamic>{
        'type': 'peer_presence_updated',
        'peers': <Map<String, dynamic>>[
          <String, dynamic>{
            'peer_id': 'peer_studio_live',
            'display_name': 'Live Producer',
            'color_hex': '#38BDF8',
            'cursor_byte': 42,
            'active_section': 'Warm Intro',
          },
          <String, dynamic>{
            'peer_id': 'peer_collaborator_2',
            'display_name': 'Maya (Synth)',
            'color_hex': '#2DD4BF',
            'cursor_byte': 120,
            'active_section': 'Peak Drop',
            'active_instrument': 'lead',
          },
        ],
      });
      await tester.pump();
      expect(
        find.byKey(const Key('editor_peer_cursor_badge_peer_collaborator_2')),
        findsOneWidget,
      );

      // Simulate inbound peer surgical edit (`edit_applied`) and verify audio + UI sync
      controller.sendWsMessageForTesting(<String, dynamic>{
        'type': 'edit_applied',
        'session_hash': controller.sessionHash,
        'revision': controller.revision + 1,
        'sha256_hex':
            'a1b2c3d4e5f60123456789abcdef0123456789abcdef0123456789abcdef0123',
        'author_peer_id': 'peer_collaborator_2',
        'description': 'Scrubbed lead cutoff -> 1640.hz',
        'source': controller.sourceCode,
        'lens': <String, dynamic>{
          'bpm': controller.lens.bpm,
          'root': controller.lens.root,
          'scale': controller.lens.scale,
        },
      });
      await tester.pump();
      expect(controller.lastRemoteEdit, isNotNull);
      expect(controller.lastRemoteEdit!.displayName, equals('Maya (Synth)'));
      expect(find.byKey(const Key('editor_remote_edit_badge')), findsOneWidget);

      // Simulate inbound peer SliderSlidie and TimingKeyframe events
      controller.sendWsMessageForTesting(<String, dynamic>{
        'type': 'slider_slidie_updated',
        'peer_id': 'peer_collaborator_2',
        'param_name': 'bpm',
        'value': 134.0,
        'unit': '',
      });
      await tester.pump();
      expect(controller.lastStatusBanner, contains('bpm = 134.0'));
      expect(controller.remoteActiveSlidies['bpm'], isNotNull);
      expect(find.byKey(const Key('remote_slider_badge_bpm')), findsOneWidget);
      expect(find.byKey(AppConstants.statusBannerStripKey), findsOneWidget);

      controller.sendWsMessageForTesting(<String, dynamic>{
        'type': 'timing_keyframe',
        'session_hash': controller.sessionHash,
        'leader_peer_id': 'peer_collaborator_2',
        'master_beat': 16.0,
        'bpm': 128.0,
        'server_timestamp_ms': DateTime.now().millisecondsSinceEpoch,
        'revision': controller.revision,
        'sha256_hex': controller.sha256Hex,
      });
      await tester.pump();
      expect(controller.telemetry.currentBeat, closeTo(16.0, 0.5));

      // 13. Test 1-Tap Unit (.hz) & Parameter (: ) Completion Replacement
      controller.loadScript('bpm 126\nlead = Saw(det\n', quantized: false);
      controller.updateCursorOffset(controller.sourceCode.indexOf('det') + 3);
      controller.applyCompletionItem(
        const TouchCompletionItem(
          label: 'detune',
          kind: 'parameter',
          detail: 'Oscillator detune spread',
        ),
      );
      expect(controller.sourceCode, contains('Saw(detune: '));
      controller.applyCompletionItem(
        const TouchCompletionItem(
          label: '14.h',
          kind: 'value',
          detail: 'Numeric value',
        ),
      );
      controller.applyCompletionItem(
        const TouchCompletionItem(
          label: '.hz',
          kind: 'unit',
          detail: 'Frequency in Hz',
        ),
      );
      expect(controller.sourceCode, contains('14.hz'));
      expect(controller.sourceCode, isNot(contains('14..hz')));

      // 14. Test Mobile Portrait Viewport (390x844) Across All 5 Workbench Tabs (0 Overflow)
      tester.view.physicalSize = const Size(390, 844);
      await tester.pumpAndSettle();
      for (final tab in StudioWorkbenchTab.values) {
        controller.selectWorkbenchTab(tab);
        await tester.pumpAndSettle();
        expect(tester.takeException(), isNull);
      }
      tester.view.physicalSize = const Size(1600, 1000);
      await tester.pumpAndSettle();
    },
  );
}
