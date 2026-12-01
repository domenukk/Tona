import 'dart:io';

import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:tona/main.dart';
import 'package:tona/src/core/bridge/web_audio/web_audio_driver.dart';
import 'package:tona/src/core/store/studio_preferences_store.dart';
import 'package:tona/src/core/widgets/tactile_rotary_knob.dart';
import 'package:tona/src/features/live_arranger/presentation/widgets/save_state_indicator.dart';
import 'package:tona/src/features/midi/midi.dart';

import 'test_font_loader.dart';

const String _kTestScript = '''
bpm: 124
meter: 4/4
scale: C #minor

sub = PolySynth(waveform: #sine, cutoff: 140hz, res: 0.20)
lead = PolySynth(waveform: #saw, cutoff: 1800hz, q: 3.5)
kick = Drum(#kick, punch: 0.85)
brk = Sample("@drums/snare.wav")

#intro 4bars {
    sub [C2 ~ C2 ~ G1 ~ A1 ~]
    lead [C4 Eb4 G4 Bb4 C5 Bb4 G4 Eb4]
    kick [x ~ ~ ~ x ~ ~ ~ x ~ ~ ~ x ~ ~ ~]
}
''';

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
  @override
  void setMasterVolumeDb(double db) {}
  @override
  void setNodeParameter(String nodeName, String paramName, double value) {}
}

Future<TonaStudioController> _createStudioController(
  WidgetTester tester,
  String tag, {
  String script = _kTestScript,
}) async {
  await loadRealTestFonts();
  const Size size = Size(1600.0, 960.0);
  await tester.binding.setSurfaceSize(size);
  tester.view.physicalSize = size;
  tester.view.devicePixelRatio = 1.0;
  addTearDown(() async {
    await tester.binding.setSurfaceSize(null);
    tester.view.resetPhysicalSize();
    tester.view.resetDevicePixelRatio();
  });

  final Directory tempDir = Directory.systemTemp.createTempSync(
    'tona_m22_4_$tag',
  );
  addTearDown(() {
    if (tempDir.existsSync()) {
      tempDir.deleteSync(recursive: true);
    }
  });

  final StudioPreferencesStore prefsStore = StudioPreferencesStore(
    storage: DefaultPreferencesStorage(storageDir: '${tempDir.path}/prefs'),
  );
  await prefsStore.initialize();

  final TonaStudioController controller = TonaStudioController(
    bridge: TonaRustBridge.open(storageDirPath: tempDir.path),
    webAudioDriver: _SilentWebAudioDriver(),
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
  setUpAll(() async {
    TestWidgetsFlutterBinding.ensureInitialized();
    await loadRealTestFonts();
  });

  testWidgets(
    'M22.4 (1): Opening Inspector, Factory Presets, Preferences, More, and Command Palette produces 0 exceptions; Right Dock unifies with coProducerDrawerOpen and never snaps back to AI',
    (WidgetTester tester) async {
      final TonaStudioController controller = await _createStudioController(
        tester,
        'right_dock_ai_unification',
      );
      await tester.pumpWidget(TonaLiveStudioApp(controller: controller));
      await tester.pumpAndSettle();

      // 1. Open Factory Presets -> close -> 0 exceptions
      await tester.tap(find.byKey(AppConstants.presetSelectorPillKey));
      await tester.pumpAndSettle();
      expect(find.byKey(const Key('preset_browser_dialog')), findsOneWidget);
      await tester.tap(find.byKey(const Key('preset_browser_close_button')));
      await tester.pumpAndSettle();
      expect(tester.takeException(), isNull);

      // 2. Open Preferences -> close -> 0 exceptions
      await tester.tap(find.byKey(AppConstants.preferencesButtonKey));
      await tester.pumpAndSettle();
      expect(find.byType(PreferencesModal), findsOneWidget);
      await tester.tap(find.byKey(const Key('pref_cancel_btn')));
      await tester.pumpAndSettle();
      expect(tester.takeException(), isNull);

      // 3. Open Command Palette -> Esc close -> 0 exceptions
      await tester.tap(find.byKey(const Key('top_bar_more_menu')));
      await tester.pumpAndSettle();
      expect(tester.takeException(), isNull);
      await tester.tap(find.byKey(const Key('top_bar_command_palette_button')));
      await tester.pumpAndSettle();
      expect(find.byKey(const Key('command_palette_modal')), findsOneWidget);
      await tester.sendKeyEvent(LogicalKeyboardKey.escape);
      await tester.pumpAndSettle();
      expect(tester.takeException(), isNull);

      // 4. Open AI Co-Producer via More menu -> coProducerDrawerOpen == true & tab == AI
      await tester.tap(find.byKey(const Key('top_bar_more_menu')));
      await tester.pumpAndSettle();
      await tester.tap(find.byKey(AppConstants.toggleCoProducerButtonKey));
      await tester.pumpAndSettle();
      expect(controller.coProducerDrawerOpen, isTrue);
      expect(
        controller.dockingEngine.activeRightDockTab,
        equals(RightDockTab.ai),
      );
      expect(find.byKey(RightDockKeys.panelAi), findsOneWidget);

      // 5. Switch tabs inside Right Dock: AI -> Inspector -> History (and trigger controller rebuild!)
      await tester.tap(find.byKey(RightDockKeys.tabInspector));
      await tester.pumpAndSettle();
      expect(controller.coProducerDrawerOpen, isFalse);
      expect(
        controller.dockingEngine.activeRightDockTab,
        equals(RightDockTab.inspector),
      );
      controller.notifyStudioChanged();
      await tester.pumpAndSettle();
      expect(find.byKey(RightDockKeys.panelInspector), findsOneWidget);

      await tester.tap(find.byKey(RightDockKeys.tabHistory));
      await tester.pumpAndSettle();
      // Rapid double-tap on History tab must NOT snap back to Inspector!
      await tester.tap(find.byKey(RightDockKeys.tabHistory));
      await tester.pump(const Duration(milliseconds: 40));
      await tester.tap(find.byKey(RightDockKeys.tabHistory));
      await tester.pumpAndSettle();
      expect(
        controller.dockingEngine.activeRightDockTab,
        equals(RightDockTab.history),
      );
      expect(find.byKey(RightDockKeys.panelHistory), findsOneWidget);

      // 6. Re-open AI directly via controller.toggleCoProducerDrawer(), then press Cmd+I
      controller.toggleCoProducerDrawer();
      await tester.pumpAndSettle();
      expect(controller.coProducerDrawerOpen, isTrue);

      await tester.sendKeyDownEvent(LogicalKeyboardKey.meta);
      await tester.sendKeyDownEvent(LogicalKeyboardKey.keyI);
      await tester.sendKeyUpEvent(LogicalKeyboardKey.keyI);
      await tester.sendKeyUpEvent(LogicalKeyboardKey.meta);
      await tester.pumpAndSettle();

      expect(controller.coProducerDrawerOpen, isFalse);
      expect(controller.dockingEngine.isRightCollapsed, isFalse);
      expect(
        controller.dockingEngine.activeRightDockTab,
        equals(RightDockTab.inspector),
      );

      // Pressing Cmd+I again cleanly collapses the right dock!
      await tester.sendKeyDownEvent(LogicalKeyboardKey.meta);
      await tester.sendKeyDownEvent(LogicalKeyboardKey.keyI);
      await tester.sendKeyUpEvent(LogicalKeyboardKey.keyI);
      await tester.sendKeyUpEvent(LogicalKeyboardKey.meta);
      await tester.pumpAndSettle();
      expect(controller.dockingEngine.isRightCollapsed, isTrue);
    },
  );

  testWidgets(
    'M22.4 (2): CapsLock inside focused StudioTextInputRegion does NOT arm Musical Typing, closing modals restores shell focus, and Command Palette opens Automation tab',
    (WidgetTester tester) async {
      KeyboardMidiInputRouter.instance.setArmed(false);
      addTearDown(() => KeyboardMidiInputRouter.instance.setArmed(false));

      final TonaStudioController controller = await _createStudioController(
        tester,
        'capslock_focus_and_automation',
      );
      controller.dockingEngine.openRightDock(RightDockTab.history);

      await tester.pumpWidget(TonaLiveStudioApp(controller: controller));
      await tester.pumpAndSettle();

      // 1. Focus snapshot label TextField (wrapped in StudioTextInputRegion) and press CapsLock
      await tester.tap(find.byKey(RightDockKeys.historySnapshotLabelField));
      await tester.pumpAndSettle();
      expect(TextFocusPolicy.isTextInputFocused(), isTrue);

      await tester.sendKeyDownEvent(LogicalKeyboardKey.capsLock);
      await tester.sendKeyUpEvent(LogicalKeyboardKey.capsLock);
      await tester.pump();
      expect(
        KeyboardMidiInputRouter.instance.explicitlyArmedByUser,
        isFalse,
        reason:
            'CapsLock inside a focused text input must never arm Musical Typing',
      );

      // Escape exits text input back to shell focus
      await tester.sendKeyEvent(LogicalKeyboardKey.escape);
      await tester.pumpAndSettle();
      expect(TextFocusPolicy.isTextInputFocused(), isFalse);

      // 2. Open PreferencesModal, close via Cancel, then press Space -> transport starts playing immediately!
      expect(controller.isPlaying, isFalse);
      await tester.tap(find.byKey(AppConstants.preferencesButtonKey));
      await tester.pumpAndSettle();
      await tester.tap(find.byKey(const Key('pref_cancel_btn')));
      await tester.pumpAndSettle();

      await tester.sendKeyEvent(LogicalKeyboardKey.space);
      await tester.pump();
      expect(
        controller.isPlaying,
        isTrue,
        reason:
            'Shell focus must be restored after closing PreferencesModal so Space works immediately',
      );
      await tester.sendKeyEvent(LogicalKeyboardKey.space);
      await tester.pump();
      expect(controller.isPlaying, isFalse);

      // 3. Collapse bottom dock, open Command Palette, execute "Open Automation Lanes & Envelopes"
      controller.dockingEngine.setBottomCollapsed(true);
      await tester.pumpAndSettle();
      expect(controller.dockingEngine.isBottomCollapsed, isTrue);

      final TonaLiveStudioAppState shellState = tester.state(
        find.byType(TonaLiveStudioApp),
      );
      shellState.openCommandPalette();
      await tester.pumpAndSettle();

      await tester.enterText(
        find.byKey(const Key('command_palette_search_field')),
        'Open Automation Lanes',
      );
      await tester.pumpAndSettle();
      await tester.sendKeyEvent(LogicalKeyboardKey.enter);
      await tester.pumpAndSettle();

      expect(controller.dockingEngine.isBottomCollapsed, isFalse);
      expect(controller.automationLanesExpanded, isTrue);
      expect(
        shellState.bottomTrayController.activeTab,
        equals(BottomDetailTab.automation),
      );

      // Space still works immediately after CommandPaletteModal closes!
      await tester.sendKeyEvent(LogicalKeyboardKey.space);
      await tester.pump();
      expect(controller.isPlaying, isTrue);
    },
  );

  testWidgets(
    'M22.4 (3): Top Header & More menu render real CPU 0% without fake heuristic, format SaveStateIndicator peers cleanly, open History & Snapshots, and separate Root & Scale cycling from Scale Lock',
    (WidgetTester tester) async {
      final TonaStudioController controller = await _createStudioController(
        tester,
        'header_cpu_save_scale',
      );
      await tester.pumpWidget(TonaLiveStudioApp(controller: controller));
      await tester.pumpAndSettle();

      // 1. Simplified Top Bar omits noisy CPU badge while formatHonestCpuPercentLabel stays honest (never fakes load)
      expect(formatHonestCpuPercentLabel(null), equals('CPU --'));
      expect(
        formatHonestCpuPercentLabel(0.0, isRunning: false),
        equals('CPU --'),
      );
      expect(
        formatHonestCpuPercentLabel(0.0, isRunning: true),
        equals('CPU 0%'),
      );
      expect(
        formatHonestCpuPercentLabel(23.0, isRunning: true),
        equals('CPU 23%'),
      );

      controller.play();
      controller.telemetryNotifier.value = const RuntimeTelemetryFrame(
        currentBeat: 2.0,
        bpm: 124.0,
        isRunning: true,
        loopLengthBeats: 16.0,
        activeSection: 'intro',
        peakL: 0.75,
        peakR: 0.75,
        rmsL: 0.50,
        rmsR: 0.50,
        phaseCorrelation: 1.0,
        scopeSamples: <double>[],
        spectrumBins: <double>[],
        cpuLoadPercent: 0.0,
      );
      controller.updateSaveState(const SaveState.synced(rev: 5, peers: 1));
      await tester.pump();

      expect(find.byKey(const Key('top_bar_cpu_badge')), findsNothing);

      await tester.tap(find.byKey(const Key('top_bar_more_menu')));
      await tester.pumpAndSettle();

      final Finder cpuBadge = find.byKey(const Key('top_bar_cpu_badge'));
      expect(cpuBadge, findsOneWidget);
      expect(
        find.descendant(of: cpuBadge, matching: find.text('CPU 0%')),
        findsOneWidget,
        reason:
            'rawCpu == 0.0 while playing must render real CPU 0%, never fake 4 + tracks * 1.8',
      );

      // Update real telemetry cpuLoadPercent to 23.0 -> renders CPU 23%
      controller.telemetryNotifier.value = const RuntimeTelemetryFrame(
        currentBeat: 3.0,
        bpm: 124.0,
        isRunning: true,
        loopLengthBeats: 16.0,
        activeSection: 'intro',
        peakL: 0.75,
        peakR: 0.75,
        rmsL: 0.50,
        rmsR: 0.50,
        phaseCorrelation: 1.0,
        scopeSamples: <double>[],
        spectrumBins: <double>[],
        cpuLoadPercent: 23.0,
      );
      await tester.pump();
      expect(
        find.descendant(of: cpuBadge, matching: find.text('CPU 23%')),
        findsOneWidget,
      );

      // Verify no bare '1' peer badge inside More menu and History & Snapshots opens RightDockTab.history
      expect(
        find.descendant(
          of: find.byKey(const Key('top_bar_sync_and_cpu_menu_item')),
          matching: find.text('1'),
        ),
        findsNothing,
      );
      expect(find.byKey(const Key('top_bar_history_button')), findsOneWidget);
      await tester.tap(find.byKey(const Key('top_bar_history_button')));
      await tester.pumpAndSettle();
      expect(controller.dockingEngine.isRightCollapsed, isFalse);
      expect(
        controller.dockingEngine.activeRightDockTab,
        equals(RightDockTab.history),
      );

      // 2. Single-tap top_bar_root_scale_field inside More menu cycles project scale WITHOUT toggling scaleLockEnabled
      final bool initialLock = controller.scaleLockEnabled;
      final String initialScale = controller.lens.scale;
      await tester.tap(find.byKey(const Key('top_bar_more_menu')));
      await tester.pumpAndSettle();
      await tester.tap(find.byKey(const Key('top_bar_root_scale_field')));
      await tester.pumpAndSettle();
      expect(controller.scaleLockEnabled, equals(initialLock));
      expect(controller.lens.scale, isNot(equals(initialScale)));

      // Separate Scale Lock toggle flips scaleLockEnabled independently
      controller.toggleScaleLock();
      await tester.pumpAndSettle();
      expect(controller.scaleLockEnabled, equals(!initialLock));

      // 3. Standalone compact SaveStateIndicator renders '1 peer' / '3 peers' (never bare '1')
      await tester.pumpWidget(
        MaterialApp(
          home: Scaffold(
            body: StudioThemeScope(
              theme: StudioThemeData.nordicObsidian,
              child: SaveStateIndicator(controller: controller, compact: true),
            ),
          ),
        ),
      );
      controller.updateSaveState(const SaveState.synced(rev: 7, peers: 1));
      await tester.pump();
      expect(find.text('1 peer'), findsOneWidget);
      controller.updateSaveState(const SaveState.synced(rev: 8, peers: 3));
      await tester.pump();
      expect(find.text('3 peers'), findsOneWidget);
    },
  );

  testWidgets(
    'M22.4 (4): PresetBrowserDialog strips duplicate genre/BPM prefixes, AiCoProducerDrawer has zero leaked tool names, TonaSvgIcon suppresses fallback semantics, and RightInspector Track/History/Resonance operate cleanly',
    (WidgetTester tester) async {
      final TonaStudioController controller = await _createStudioController(
        tester,
        'preset_ai_semantics_inspector',
      );

      // 1. PresetBrowserDialog cleanPresetDescription & non-duplicated rendered badges
      expect(
        PresetBrowserDialog.cleanPresetDescription(
          'Lo-Fi Boom-Bap · 88 BPM — Dusty Rhodes chords & vinyl crackle',
          genre: 'Lo-Fi Boom-Bap',
          bpmStr: '88',
        ),
        equals('Dusty Rhodes chords & vinyl crackle'),
      );
      await tester.pumpWidget(
        MaterialApp(
          home: Scaffold(body: PresetBrowserDialog(controller: controller)),
        ),
      );
      await tester.pumpAndSettle();
      if (controller.presets.isNotEmpty) {
        final TonaPresetEntry first = controller.presets.first;
        final Text descText = tester.widget<Text>(
          find.descendant(
            of: find.byKey(Key('factory_preset_desc_badge_${first.id}')),
            matching: find.byType(Text),
          ),
        );
        expect(descText.data ?? '', isNot(contains('BPM — ')));
      }

      // 2. AiCoProducerDrawer empty-state copy has zero leaked tool identifiers
      await tester.pumpWidget(
        MaterialApp(
          home: Scaffold(body: AiCoProducerDrawer(controller: controller)),
        ),
      );
      await tester.pumpAndSettle();
      final Text readyDesc = tester.widget<Text>(
        find.descendant(
          of: find.byKey(const Key('co_producer_ready_desc_badge')),
          matching: find.byType(Text),
        ),
      );
      expect(readyDesc.data ?? '', isNot(contains('edit_workspace_file')));
      expect(readyDesc.data ?? '', isNot(contains('listen_workspace_audio')));

      // 3. TonaSvgIcon suppresses fallback 'Audio Test Tone' / 'Remove / Decrement' semantics unless semanticLabel is provided
      final SemanticsHandle semHandle = tester.ensureSemantics();
      try {
        await tester.pumpWidget(
          const MaterialApp(
            home: Scaffold(
              body: Column(
                children: <Widget>[
                  TonaSvgIcon(TonaIcon.volumeUp, key: Key('decorative_icon')),
                  TonaSvgIcon(
                    TonaIcon.remove,
                    key: Key('labeled_icon'),
                    semanticLabel: 'Zoom Out Step',
                  ),
                ],
              ),
            ),
          ),
        );
        await tester.pump();
        expect(find.bySemanticsLabel('Audio Test Tone'), findsNothing);
        expect(find.bySemanticsLabel('Remove / Decrement'), findsNothing);
        expect(find.bySemanticsLabel('Zoom Out Step'), findsOneWidget);
      } finally {
        semHandle.dispose();
      }

      // 4. Canonical Rust SSOT swap_track_generator across PolySynth, Fm, Wavetable, Drum, and Sample
      const String sampleSrc =
          'bpm: 120\nbrk = Sample("breaks/amen.wav").tape(0.25)\n';
      controller.loadScript(sampleSrc, quantized: false);
      controller.detailEditor.dispatchCommand(<String, dynamic>{
        'cmd': 'bake_punch_in_fx',
        'target_id': 'brk',
        'fx_method': 'swap_track_generator',
        'args_code': 'PolySynth',
      });
      final String toPoly = controller.sourceCode;
      expect(toPoly, contains('PolySynth(waveform: #saw)'));
      expect(toPoly, isNot(contains('"breaks/amen.wav"')));
      expect(toPoly, contains('.tape(0.25)'));

      controller.loadScript(
        'bpm: 120\nlead = PolySynth(waveform: #saw, cutoff: 1200hz)\n',
        quantized: false,
      );
      controller.detailEditor.dispatchCommand(<String, dynamic>{
        'cmd': 'bake_punch_in_fx',
        'target_id': 'lead',
        'fx_method': 'swap_track_generator',
        'args_code': 'Sample',
      });
      final String toSampler = controller.sourceCode;
      expect(toSampler, contains('Sample("@drums/snare.wav"'));
      expect(toSampler, isNot(contains('Sampler(cutoff:')));

      for (final String mod in const <String>[
        'PolySynth',
        'Fm',
        'Wavetable',
        'Drum',
        'Sample',
      ]) {
        controller.loadScript(
          'bpm: 120\nlead = PolySynth(waveform: #saw, cutoff: 1200hz)\n',
          quantized: false,
        );
        controller.detailEditor.dispatchCommand(<String, dynamic>{
          'cmd': 'bake_punch_in_fx',
          'target_id': 'lead',
          'fx_method': 'swap_track_generator',
          'args_code': mod,
        });
        final String rewritten = controller.sourceCode;
        final List<TonaDiagnostic> errors =
            controller.lens.diagnostics
                .where((TonaDiagnostic d) => d.isError)
                .toList();
        expect(
          errors,
          isEmpty,
          reason: 'Rewritten $mod script must compile cleanly: $rewritten',
        );
      }

      // 5. Smooth inspector_track_filter_resonance drag on Q > 1.0 track without 10.0 -> 1.0 jump, and >5 History snapshots visible
      controller.loadScript(_kTestScript, quantized: false);
      controller.selectInstrument('lead');
      for (int i = 1; i <= 7; i++) {
        controller.saveJjSnapshot('Snap $i');
      }
      controller.dockingEngine.openRightDock(RightDockTab.inspector);

      await tester.pumpWidget(
        MaterialApp(
          home: Scaffold(
            body: LiveStudioRightInspector(
              controller: controller,
              initialTab: RightDockTab.inspector,
              initialInspectorContext: 'track',
              width: 360.0,
            ),
          ),
        ),
      );
      await tester.pumpAndSettle();

      final Finder resSliderFinder = find.byKey(
        const Key('inspector_track_filter_resonance'),
      );
      await tester.ensureVisible(resSliderFinder);
      await tester.pumpAndSettle();

      Slider resSlider = tester.widget<Slider>(resSliderFinder);
      expect(resSlider.max, equals(10.0));

      // Drag Q=3.5 left across 1.0 into sub-1.0 territory -> max MUST stay 10.0 (never snap to 1.0)!
      final TestGesture drag = await tester.startGesture(
        tester.getCenter(resSliderFinder),
      );
      await drag.moveBy(const Offset(-155.0, 0.0));
      await tester.pump();
      resSlider = tester.widget<Slider>(resSliderFinder);
      expect(resSlider.value, lessThan(1.0));
      expect(
        resSlider.max,
        equals(10.0),
        reason:
            'Resonance slider max must not snap from 10.0 to 1.0 mid-drag when crossing 1.0',
      );
      await drag.up();
      await tester.pumpAndSettle();
      resSlider = tester.widget<Slider>(resSliderFinder);
      expect(resSlider.max, equals(10.0));

      // Switch to History tab -> all 7+ snapshots are rendered (no .take(5) truncation)
      await tester.tap(find.byKey(RightDockKeys.tabHistory));
      await tester.pumpAndSettle();
      expect(find.text('Snap 1'), findsOneWidget);
      expect(find.text('Snap 7'), findsOneWidget);
    },
  );

  testWidgets(
    'M22.4 (5): PreferencesModal Cancel rolls back live theme, keymap, knob drag mode, and test tone; unwired controls are pruned; and /api/agent/status JSON parses cleanly',
    (WidgetTester tester) async {
      final TonaStudioController controller = await _createStudioController(
        tester,
        'preferences_cancel_rollback',
      );
      controller.setTheme(StudioThemeMode.nordicObsidian);
      controller.keymapController.setProfile(KeymapProfilePreset.abletonLive12);
      TactileRotaryKnob.activeDefaultDragMode = KnobDragMode.vertical;
      expect(controller.calibrationTestToneActive, isFalse);

      bool savedCalled = false;
      await tester.pumpWidget(
        MaterialApp(
          home: Scaffold(
            body: Builder(
              builder:
                  (BuildContext ctx) => ElevatedButton(
                    key: const Key('open_prefs_harness_btn'),
                    onPressed:
                        () => PreferencesModal.show(
                          ctx,
                          currentPreferences: controller.preferences,
                          onSavePreferences: (_) => savedCalled = true,
                          controller: controller,
                        ),
                    child: const Text('Open Prefs'),
                  ),
            ),
          ),
        ),
      );
      await tester.tap(find.byKey(const Key('open_prefs_harness_btn')));
      await tester.pumpAndSettle();

      // 1. Toggle Calibration Test Tone ON
      await tester.tap(find.byKey(const Key('pref_audio_test_tone_btn')));
      await tester.pumpAndSettle();
      expect(controller.calibrationTestToneActive, isTrue);

      // 2. Switch Theme to Live Light
      await tester.tap(find.byKey(const Key('pref_tab_theme')));
      await tester.pumpAndSettle();
      await tester.tap(find.byKey(const Key('pref_theme_card_abletonLight')));
      await tester.pumpAndSettle();
      expect(
        controller.themeManager.theme.mode,
        equals(StudioThemeMode.abletonLight),
      );

      // 3. Switch Keymap to Modular Grid and Knob Drag Mode to Circular
      await tester.tap(find.byKey(const Key('pref_tab_keymap')));
      await tester.pumpAndSettle();
      await tester.tap(
        find.byKey(const Key('pref_keymap_preset_Modular Grid')),
      );
      await tester.pumpAndSettle();
      expect(
        controller.keymapController.activeProfile,
        equals(KeymapProfilePreset.bitwigStudio5),
      );
      TactileRotaryKnob.activeDefaultDragMode = KnobDragMode.circular;

      // 4. Verify unwired controls are pruned from Workspace and Plugins tabs
      await tester.tap(find.byKey(const Key('pref_tab_workspace')));
      await tester.pumpAndSettle();
      expect(find.text('Project Bundle Compression'), findsNothing);
      expect(find.text('Direct Bundle Audio Streaming'), findsNothing);

      await tester.tap(find.byKey(const Key('pref_tab_plugins')));
      await tester.pumpAndSettle();
      expect(find.text('Remote Plug-In Display Mode'), findsNothing);

      // 5. Click Cancel -> all live mutations roll back cleanly!
      await tester.tap(find.byKey(const Key('pref_cancel_btn')));
      await tester.pumpAndSettle();

      expect(savedCalled, isFalse);
      expect(
        controller.themeManager.theme.mode,
        equals(StudioThemeMode.nordicObsidian),
      );
      expect(
        controller.keymapController.activeProfile,
        equals(KeymapProfilePreset.abletonLive12),
      );
      expect(
        TactileRotaryKnob.activeDefaultDragMode,
        equals(KnobDragMode.vertical),
      );
      expect(controller.calibrationTestToneActive, isFalse);

      // 6. Verify /api/agent/status model list parser
      final List<String>
      parsedModels = PreferencesModal.parseAgentStatusOrModelsJson(
        '{"status":"ready","models":["tona-studio-model-a","tona-studio-model-b"]}',
      );
      expect(
        parsedModels,
        equals(<String>['tona-studio-model-a', 'tona-studio-model-b']),
      );
    },
  );
}
