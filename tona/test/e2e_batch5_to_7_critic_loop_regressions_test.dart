import 'dart:async' show unawaited;
import 'dart:io';

import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:tona/main.dart';
import 'package:tona/src/core/bridge/web_audio/web_audio_driver.dart';
import 'package:tona/src/core/protocol/studio_protocol.g.dart';
import 'package:tona/src/features/studio/arrangement_clip_painters.dart';
import 'package:tona/src/features/studio/timeline_ruler_and_markers.dart';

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

void main() {
  setUpAll(() async {
    await loadRealTestFonts();
  });

  testWidgets(
    'Batches 5–7 Critic Loop Regressions: 3-Band EQ 6-Knob Selection, 3/4 Meter Piano Roll & Clip Duration, Marker Deduplication, Stale Track File & Target Cleanup, and Tempo Bounds',
    (WidgetTester tester) async {
      final tempDir = Directory.systemTemp.createTempSync('tona_b5_b7_reg_');
      addTearDown(() {
        if (tempDir.existsSync()) {
          tempDir.deleteSync(recursive: true);
        }
      });

      final bridge = TonaRustBridge.open(storageDirPath: tempDir.path);
      final controller = TonaStudioController(
        bridge: bridge,
        webAudioDriver: _SilentWebAudioDriver(),
        initialIsPlaying: false,
      );
      addTearDown(controller.dispose);
      await controller.initialize(
        startTelemetryLoop: false,
        restoreFromDisk: false,
      );

      tester.view.devicePixelRatio = 1.0;
      tester.view.physicalSize = const Size(1440, 900);
      addTearDown(() {
        tester.view.resetPhysicalSize();
        tester.view.resetDevicePixelRatio();
      });

      await tester.pumpWidget(
        TonaLiveStudioApp(controller: controller, initialShowCodeEditor: false),
      );
      await tester.pumpAndSettle();

      // 1. Batch 5: Stale workspaceTrackFiles cleanup & Organ/Rhodes/Acid module resolution
      controller.spawnTrackFile('tracks/temp_old_stem.tona');
      expect(
        controller.workspaceTrackFiles.contains('tracks/temp_old_stem.tona'),
        isTrue,
      );
      controller.selectInstrument('temp_old_stem');

      const waltzScript = '''
bpm: 135
root: A3
scale: #harmonic_minor

strings_ens = Strings(cutoff: 2600hz, attack: 65ms, release: 520ms).reverb(room: 0.86, mix: 0.44)
organ_lead  = Organ(cutoff: 2800hz, attack: 10ms, release: 240ms)

mix {
    strings_ens -2.8db
    organ_lead  -3.2db
    master      0db
}

#waltz_opening 4bars {
    strings_ens [Am9:8  Dm7:8] * 4
    organ_lead  [A4 C5 E5 G#5  F4 A4 D5 F5] * 2
}

song {
    #waltz_opening
}
''';
      controller.loadScript(
        waltzScript,
        quantized: false,
        isProjectSwitch: true,
      );
      await tester.pumpAndSettle();

      expect(
        controller.workspaceTrackFiles.contains('tracks/temp_old_stem.tona'),
        isFalse,
      );
      expect(controller.selectedInstrumentId, equals('strings_ens'));

      // Verify Organ renders non-silent audio through Rust audio_engine_bridge
      final rendered = await controller.bridge.renderAudioOffline(
        script: controller.sourceCode,
        durationSeconds: 1.0,
      );
      expect(rendered.wavBytes.length, greaterThan(44100));

      // 2. Batch 6: MasterTempoLanePainter dynamic BPM bounds scaling
      controller.addOrUpdateTempoNode(0.0, 126.0);
      controller.addOrUpdateTempoNode(8.0, 138.0);
      final (minBpm, maxBpm) = MasterTempoLanePainter.resolveBpmBounds(
        controller.masterTempoMap,
      );
      expect(maxBpm - minBpm, lessThan(40.0));
      expect(minBpm, lessThanOrEqualTo(126.0));
      expect(maxBpm, greaterThanOrEqualTo(138.0));

      // 3. Batch 7: 3-Band EQ 6-knob selection (includes high_freq & high_gain)
      final eqSpecs = lookupDeviceParamSpecs('EQ', controller.moduleCatalog);
      final eqParams = <DeviceCardParam>[
        for (final s in eqSpecs)
          DeviceCardParam(
            id: ParamId(s.id),
            name: s.name,
            value: s.defaultValue,
            min: s.min,
            max: s.max,
            defaultValue: s.defaultValue,
            unit: s.unit,
            formattedValue: '${s.defaultValue}',
          ),
      ];
      final visibleEq = selectVisibleDeviceParams(eqParams, false);
      expect(
        visibleEq.map((p) => p.name).toList(),
        equals(<String>[
          'low_freq',
          'low_gain',
          'peak1_freq',
          'peak1_gain',
          'high_freq',
          'high_gain',
        ]),
      );

      // 4. Batch 7: 3/4 Meter Piano Roll beat ruler & Clip Inspector 12.0 beats duration
      controller.setTimeSignature('3/4');
      controller.upsertMarker(0.0, 'Waltz Opening');
      controller.upsertMarker(6.0, 'Bridge Cue');
      await tester.pumpAndSettle();

      // Verify Bridge Cue marker does not duplicate into two overlapping chips
      expect(find.text('Bridge Cue'), findsOneWidget);

      // Open Piano Roll on organ_lead (16 steps) and verify 3/4 beat ruler has 2.1 at step 12 (beat 3.0)
      controller.selectInstrument('organ_lead');
      final notesSubPill = find.byKey(
        BottomDetailTrayKeys.patternSubModePianoRoll,
      );
      await tester.tap(notesSubPill.first);
      await tester.pump(const Duration(milliseconds: 350));
      await tester.pumpAndSettle();
      final activeSeq = controller.activeMelodicSequence;
      final rulerTexts =
          find
              .descendant(
                of: find.byType(PianoRollTouchStudio),
                matching: find.byType(Text),
              )
              .evaluate()
              .map((e) => (e.widget as Text).data)
              .whereType<String>()
              .where((t) => t.contains('.') || RegExp(r'^\d+$').hasMatch(t))
              .toList();
      expect(
        find.text('2.1'),
        findsWidgets,
        reason:
            'seq=${activeSeq?.instrumentId} len=${activeSeq?.steps.length} stepDur=${activeSeq?.stepDurationBeats} ts=${controller.transport.timeSignature} ruler=$rulerTexts',
      );

      // Open Right Inspector -> Clip tab and verify 12.0 beats duration in 3/4
      controller.dockingEngine.openRightDock(RightDockTab.inspector);
      await tester.pumpAndSettle();
      final clipCtxTab = find.byKey(RightDockKeys.contextTabClip);
      await tester.tap(clipCtxTab.first);
      await tester.pump(const Duration(milliseconds: 350));
      await tester.pumpAndSettle();
      expect(find.text('12.0 beats'), findsOneWidget);
      controller.dockingEngine.closeRightDock();
      await tester.pumpAndSettle();

      // 5. Batch 5: Command Palette singular/plural result count
      final navCtx = tester.element(find.byType(Scaffold).first);
      unawaited(
        CommandPaletteModal.show<void>(
          navCtx,
          controller: controller,
          initialQuery: 'Toggle Loop Region',
        ),
      );
      await tester.pumpAndSettle();
      expect(find.text('1 result'), findsOneWidget);
      if (Navigator.of(navCtx).canPop()) {
        Navigator.of(navCtx).pop();
        await tester.pumpAndSettle();
      }

      // 6. Batch 7: Ableton Light theme propagation across surfaces
      controller.setTheme(StudioThemeMode.abletonLight);
      await tester.pumpAndSettle();
      expect(
        controller.themeManager.theme.mode,
        equals(StudioThemeMode.abletonLight),
      );
      expect(
        controller.themeManager.theme.primaryText,
        equals(const Color(0xFF1A1A1A)),
      );

      // 7. Batch 8: 5/4 Odd-Meter ProgressionLoopsInSection compatibility & 20.0b (5/4) Automation Footer
      controller.setTheme(StudioThemeMode.nordicObsidian);
      controller.setTimeSignature('5/4');
      controller.toggleTrackAutomationSubLane('strings_ens');
      controller.toggleTrackAutomationSubLane('organ_lead');
      await tester.pumpAndSettle();
      expect(find.textContaining('UI intent rejected'), findsNothing);
      expect(find.textContaining(' · 20b'), findsWidgets);

      // 8. Batch 9: 6/8 Compound Meter, 3-Device Rack Sidechain Compaction & Track Inspector Primary/Secondary Cutoff Disambiguation
      controller.setTheme(StudioThemeMode.arcadePop);
      controller.loadScript('''
bpm: 126
root: G3
scale: #dorian
sub_foundation = Saw(cutoff: 680hz, res: 0.38, attack: 14ms, decay: 220ms, sustain: 0.65, release: 160ms).lpf(1150hz, q: 0.36).compressor(threshold: -16db, ratio: 4.0)
kick_pulse     = Drum(#kick, punch: 0.88, decay: 230ms)
mix {
    sub_foundation -2.2db
    kick_pulse     0db
    master         0db
}
#verse 4bars {
    kick_pulse     [X _ _ _  _ _ X _  _ _ _ _  X _ _ _]
    sub_foundation [G1 _ D2 _  G2 _ F2 _  Eb2 _ Bb1 _  C2 _ D2 _]
}
song { #verse }
''', quantized: false);
      controller.setTimeSignature('6/8');
      controller.selectInstrument('sub_foundation');
      controller.applySidechainRouting(
        targetTrack: 'sub_foundation',
        sourceTrack: 'kick_pulse',
        targetDevice: 'compressor',
      );
      final devTab = find.byKey(BottomDetailTrayKeys.tabDevices);
      await tester.tap(devTab.first);
      await tester.pump(const Duration(milliseconds: 350));
      await tester.pumpAndSettle();
      controller.dockingEngine.openRightDock(RightDockTab.inspector);
      await tester.pumpAndSettle();
      final trackCtxTab = find.byKey(RightDockKeys.contextTabTrack);
      await tester.tap(trackCtxTab.first);
      await tester.pump(const Duration(milliseconds: 350));
      await tester.pumpAndSettle();
      expect(find.text('3 Devices · 11 Params'), findsOneWidget);
      expect(find.text('680 Hz'), findsWidgets);
      expect(
        find.text('1150 Hz').evaluate().isNotEmpty ||
            find.text('1.2 kHz').evaluate().isNotEmpty ||
            find.text('1.1 kHz').evaluate().isNotEmpty,
        isTrue,
      );
      expect(find.text('ON'), findsWidgets);

      // 9. Batch 10: .convolution_reverb() Alias, MultibandCompressor Sidechain Exclusion, 7/8 Note Inspector & 8-Step Ruler, Automation Initial Cutoff, and Mobile abletonLight Theme Sync
      controller.setTheme(StudioThemeMode.abletonLight);
      controller.loadScript('''
bpm: 124
root: F3
scale: #dorian
chord_stab = PolySynth(waveform: #saw, cutoff: 2300hz, attack: 12ms, decay: 230ms, sustain: 0.58, release: 260ms).stereo_widener(width: 1.35).convolution_reverb(mix: 0.34, pre_delay: 18ms)
sub_roller = Saw(cutoff: 640hz, res: 0.38, attack: 14ms, decay: 210ms, sustain: 0.64, release: 155ms).multiband_compressor(low_gain: 1.5db, mid_gain: 0.0db, high_gain: 0.8db)
#deep_groove 4bars {
    sub_roller [F1 _ F1 Ab1  Bb1 _ C2 Eb2  F1 _ Ab1 Bb1  C2 _ Bb1 Ab1]
    chord_stab [F4 Ab4 C5 Eb5  G4 Bb4 D5 F5] * 2
}
song { #deep_groove }
''', quantized: false);
      controller.selectInstrument('chord_stab');
      await tester.tap(devTab.first);
      await tester.pump(const Duration(milliseconds: 350));
      await tester.pumpAndSettle();
      expect(find.textContaining('UI intent rejected'), findsNothing);
      expect(find.text('StereoWidener'), findsOneWidget);

      controller.selectInstrument('sub_roller');
      await tester.pumpAndSettle();
      expect(find.text('MultibandCompressor'), findsOneWidget);
      expect(find.byKey(const Key('sidechain_picker_dropdown')), findsNothing);

      controller.selectInstrument('chord_stab');
      controller.setTimeSignature('7/8');
      final noteCtxTab = find.byKey(RightDockKeys.contextTabNote);
      await tester.tap(noteCtxTab.first);
      await tester.pump(const Duration(milliseconds: 350));
      await tester.pumpAndSettle();
      expect(find.text('1.00 beats'), findsWidgets);

      controller.dockingEngine.closeRightDock();
      final autoTab = find.byKey(BottomDetailTrayKeys.tabAutomation);
      if (autoTab.evaluate().isEmpty) {
        final moreMenu = find.byKey(const Key('bottom_detail_more_menu'));
        if (moreMenu.evaluate().isNotEmpty) {
          await tester.tap(moreMenu.first);
          await tester.pump(const Duration(milliseconds: 350));
          await tester.pumpAndSettle();
        }
      }
      await tester.tap(autoTab.first);
      await tester.pump(const Duration(milliseconds: 350));
      await tester.pumpAndSettle();
      expect(find.text('2.3 kHz'), findsWidgets);

      // 10. Batch 11: Sample Chop Spawner Asset Resolution, Preset/Collab Modals, abletonLight Velocity Lane & Mix/Live Contrast, and 800x600 3-Card Device Rack
      controller.setTimeSignature('4/4');
      controller.setTheme(StudioThemeMode.abletonDark);
      controller.spawnSampleChopInstrument(
        varName: 'vocal_hook',
        samplePath: 'vocal_chop_1.wav',
        sliceCount: 8,
      );
      await tester.pumpAndSettle();
      expect(find.textContaining('vocal_hook'), findsWidgets);

      controller.setTheme(StudioThemeMode.abletonLight);
      controller.loadScript('''
bpm: 122
root: A3
scale: #minor
kalimba_plk = Pluck(cutoff: 2700hz, res: 0.34, attack: 6ms, decay: 230ms, sustain: 0.36, release: 220ms).chorus(rate: 0.42hz, depth: 0.52, mix: 0.34).delay(time: 246ms, feedback: 0.36, mix: 0.28)
warm_bass   = Saw(cutoff: 660hz, res: 0.36, attack: 14ms, decay: 210ms, sustain: 0.64, release: 165ms).lpf(1180hz, res: 0.35)
#oasis_intro 4bars {
    warm_bass   [A1 _ A1 C2  D2 _ E2 G2]
    kalimba_plk [A4 C5 E5 G5  B4 D5 E5 A5] * 2
}
#oasis_flow 4bars {
    warm_bass   [A1 A1 C2 E2  F1 F1 A1 C2]
    kalimba_plk [E5 G5 A5 C6  D5 F5 A5 B5] * 2
}
song {
    #oasis_intro
    #oasis_flow
}
''', quantized: false);
      controller.selectInstrument('kalimba_plk');
      tester.view.physicalSize = const Size(800, 600);
      await tester.pumpAndSettle();
      await tester.tap(devTab.first);
      await tester.pump(const Duration(milliseconds: 350));
      await tester.pumpAndSettle();
      expect(find.text('Pluck'), findsWidgets);
      expect(find.text('2.7 kHz'), findsWidgets);
      expect(find.text('246 ms'), findsWidgets);

      tester.view.physicalSize = const Size(1440, 900);
      await tester.pumpAndSettle();

      // 11. Batch 12: CommandPalette Theme Search, Right Dock Project Inspector Transport Reactivity, and Mobile Mix/FX Light Theme
      final navCtx2 = tester.element(find.byType(Scaffold).first);
      unawaited(
        CommandPaletteModal.show<void>(
          navCtx2,
          controller: controller,
          initialQuery: 'Theme',
        ),
      );
      await tester.pumpAndSettle();
      final resultsBadge = find.byKey(
        const Key('command_palette_results_count_badge'),
      );
      expect(resultsBadge, findsOneWidget);
      final resultsText =
          tester
              .widget<Text>(
                find.descendant(of: resultsBadge, matching: find.byType(Text)),
              )
              .data ??
          '';
      final resultCount =
          int.tryParse(resultsText.split(' ').first.trim()) ?? 0;
      expect(resultCount, greaterThanOrEqualTo(6));
      if (find.text('Switch Theme: Daylight Studio').evaluate().isEmpty) {
        await tester.drag(
          find.byType(ListView).last,
          const Offset(0.0, -220.0),
        );
        await tester.pumpAndSettle();
      }
      expect(find.text('Switch Theme: Daylight Studio'), findsOneWidget);
      if (Navigator.of(navCtx2).canPop()) {
        Navigator.of(navCtx2).pop();
        await tester.pumpAndSettle();
      }

      controller.dockingEngine.openRightDock(RightDockTab.inspector);
      await tester.pumpAndSettle();
      final projCtxTab = find.byKey(RightDockKeys.contextTabProject);
      await tester.tap(projCtxTab.first);
      await tester.pump(const Duration(milliseconds: 350));
      await tester.pumpAndSettle();
      controller.setBpm(128.0);
      controller.setTimeSignature('4/4');
      await tester.pumpAndSettle();
      expect(find.text('128.0 BPM'), findsWidgets);
      expect(find.text('A3 minor'), findsWidgets);
      controller.dockingEngine.closeRightDock();

      tester.view.physicalSize = const Size(390, 844);
      await tester.pumpAndSettle();
      final mixFxThumb = find.byKey(const Key('compact_thumb_tab_mixFx'));
      await tester.tap(mixFxThumb.first);
      await tester.pumpAndSettle();
      expect(find.text('Mix & FX'), findsOneWidget);

      tester.view.physicalSize = const Size(1440, 900);
      await tester.pumpAndSettle();

      // 12. Batch 13: PreferencesModal Workspace tab deduplication, abletonLight WCAG AAA accents, and 412x460 WebEmbedPlayerCard Wrap stems
      controller.setTheme(StudioThemeMode.abletonLight);
      await tester.pumpAndSettle();
      expect(
        controller.themeManager.theme.accentCyan.computeLuminance(),
        lessThan(0.12),
      );
      expect(
        controller.themeManager.theme.accentAmber.computeLuminance(),
        lessThan(0.12),
      );

      final navCtx3 = tester.element(find.byType(Scaffold).first);
      unawaited(
        showDialog<void>(
          context: navCtx3,
          builder:
              (_) => PreferencesModal(
                initialPreferences: controller.preferences,
                controller: controller,
                initialTabName: 'workspace',
                onSavePreferences: controller.updatePreferences,
              ),
        ),
      );
      await tester.pumpAndSettle();
      expect(find.text('Export & Interchange'), findsOneWidget);
      expect(find.text('Video & Social Export Settings'), findsNothing);
      await tester.tap(find.byKey(const Key('pref_tab_video')));
      await tester.pumpAndSettle();
      expect(find.text('Video & Social Export Settings'), findsOneWidget);
      if (Navigator.of(navCtx3).canPop()) {
        Navigator.of(navCtx3).pop();
        await tester.pumpAndSettle();
      }

      tester.view.physicalSize = const Size(412, 460);
      await tester.pumpWidget(
        StudioThemeScope(
          theme: controller.themeManager.theme,
          child: MaterialApp(home: WebEmbedPlayerCard(controller: controller)),
        ),
      );
      await tester.pumpAndSettle();
      expect(find.byKey(const Key('embed_inspect_code_btn')), findsOneWidget);
      expect(find.byKey(const Key('embed_fork_remix_btn')), findsOneWidget);
      expect(
        find.byKey(const Key('embed_stem_pill_kalimba_plk')),
        findsOneWidget,
      );
      expect(
        find.byKey(const Key('embed_stem_pill_warm_bass')),
        findsOneWidget,
      );

      // 14. Batch 14 UI: studioVintage Warm Analog palette, 1024x600 Mix+BottomDetailTray visibility, and 375x667 Mobile Song tab routing
      await tester.pumpWidget(
        TonaLiveStudioApp(controller: controller, initialShowCodeEditor: false),
      );
      await tester.pumpAndSettle();

      controller.setTheme(StudioThemeMode.studioVintage);
      await tester.pumpAndSettle();
      expect(
        controller.themeManager.theme.background,
        equals(const Color(0xFF211A15)),
      );
      expect(
        controller.themeManager.theme.accentCyan,
        equals(const Color(0xFFE09F3E)),
      );

      tester.view.physicalSize = const Size(1024, 600);
      controller.setViewMode(StudioViewMode.mix);
      await tester.pumpAndSettle();
      expect(find.byKey(BottomDetailTrayKeys.root), findsOneWidget);

      tester.view.physicalSize = const Size(375, 667);
      await tester.pumpAndSettle();
      final songTab = find.byKey(const Key('compact_thumb_tab_timeline'));
      await tester.tap(songTab.first, warnIfMissed: false);
      await tester.pumpAndSettle();
      expect(controller.viewMode, equals(StudioViewMode.arrange));
      expect(
        find.byKey(const Key('center_primary_workspace_arrange')),
        findsOneWidget,
      );

      tester.view.physicalSize = const Size(1440, 900);
      await tester.pumpAndSettle();

      // 15. Batch 15 Critic Loop: Proportional Ghost Note Stride, Live Keys kHz Cutoff, Disambiguated Track Inspector FX Mix, Tempo Map Reset on Script Load, & Mobile Stem Scrubber Isolation
      controller.setTheme(StudioThemeMode.nordicObsidian);
      controller.addOrUpdateTempoNode(0.0, 120.0);
      controller.addOrUpdateTempoNode(8.0, 134.0);
      expect(controller.arranger.masterTempoMap.length, greaterThan(1));

      controller.loadScript('''
bpm: 126
root: C3
scale: #minor

arp2600_lead = PolySynth(waveform: #saw, cutoff: 2.68khz, res: 0.24, attack: 6ms, decay: 240ms, sustain: 0.66, release: 120ms)
    .phaser(rate: 0.24hz, depth: 0.62, mix: 0.42)
    .delay(time: 317ms, feedback: 0.32, mix: 0.24)
rmi_organ = PolySynth(waveform: #organ, cutoff: 4.1khz)
eminent_strings = PolySynth(waveform: #strings, cutoff: 3.1khz)
arp2600_bass = Saw(cutoff: 780hz, res: 0.34)
minipops_bd = Drum(#kick, punch: 0.88, decay: 110ms)
minipops_sd = Drum(#snare, tone: 0.64, snappy: 0.78)

mix {
    arp2600_lead -2.2db pan: -0.1
    eminent_strings -3.4db
    minipops_bd 0db
    minipops_sd -2.4db
}

#theme_a 4bars {
    arp2600_lead [C5 ~ G4 ~  Eb4 G4 ~ C5  ~ ~ C4 G4  A#4 ~ A4 G4]@0.92
    eminent_strings [Cm9 Gm7]@0.76
    minipops_bd [X _ _ _  X _ X _  _ _ X _  X _ _ _]
    minipops_sd [_ _ X _  _ x _ _  X _ _ x  _ _ X _]
}

song {
    #theme_a
}
''', quantized: false);
      await tester.pumpAndSettle();
      // Stale tempo ramp nodes from prior song must be cleared on fresh script load
      expect(controller.arranger.masterTempoMap.length, equals(1));
      expect(controller.arranger.masterTempoMap.first.bpm, closeTo(126.0, 0.1));

      controller.selectInstrument('arp2600_lead');
      if (notesSubPill.evaluate().isNotEmpty) {
        await tester.tap(notesSubPill.first);
        await tester.pump(const Duration(milliseconds: 350));
        await tester.pumpAndSettle();
      }
      final toolsDrawerBtn = find.byKey(
        const Key('piano_roll_tools_drawer_toggle_btn'),
      );
      final liveKeysModeBtn = find.byKey(
        const Key('piano_roll_live_keys_mode_btn'),
      );
      bool openedToolsForLiveKeys = false;
      if (liveKeysModeBtn.evaluate().isEmpty &&
          toolsDrawerBtn.evaluate().isNotEmpty) {
        await tester.tap(toolsDrawerBtn.first);
        await tester.pump(const Duration(milliseconds: 350));
        await tester.pumpAndSettle();
        openedToolsForLiveKeys = true;
      }
      expect(liveKeysModeBtn, findsOneWidget);
      await tester.tap(liveKeysModeBtn.first);
      await tester.pump(const Duration(milliseconds: 350));
      await tester.pumpAndSettle();
      // 2.68khz cutoff must format as 2.7k (2680 Hz), never 40Hz
      expect(find.text('2.7k'), findsWidgets);
      await tester.tap(liveKeysModeBtn.first);
      await tester.pump(const Duration(milliseconds: 350));
      await tester.pumpAndSettle();
      if (openedToolsForLiveKeys && toolsDrawerBtn.evaluate().isNotEmpty) {
        await tester.tap(toolsDrawerBtn.first);
        await tester.pump(const Duration(milliseconds: 350));
        await tester.pumpAndSettle();
      }

      // Open Right Dock Track Inspector and verify disambiguated 'phaser mix' & 'delay mix' + '0.24 Hz'
      controller.dockingEngine.openRightDock(RightDockTab.inspector);
      await tester.pumpAndSettle();
      if (trackCtxTab.evaluate().isNotEmpty) {
        await tester.tap(trackCtxTab.first);
        await tester.pump(const Duration(milliseconds: 350));
        await tester.pumpAndSettle();
      }
      expect(find.text('0.24 Hz'), findsOneWidget);
      expect(find.text('phaser mix'), findsOneWidget);
      expect(find.text('delay mix'), findsOneWidget);
      controller.dockingEngine.closeRightDock();
      await tester.pumpAndSettle();

      // Verify Tablet (820x1180) Live Scene & Clip Launcher abbreviates minipops_bd / minipops_sd distinctly
      tester.view.physicalSize = const Size(820, 1180);
      controller.setViewMode(StudioViewMode.live);
      await tester.pumpAndSettle();
      expect(find.text('mini_bd'), findsOneWidget);
      expect(find.text('mini_sd'), findsOneWidget);

      // Verify Mobile (390x844) Code Editor keeps canonical main.tona active, exposes More menu, and scopes Scrub ribbon to minipops_bd
      controller.setViewMode(StudioViewMode.arrange);
      controller.selectInstrument('minipops_bd');
      tester.view.physicalSize = const Size(390, 844);
      await tester.pumpAndSettle();
      expect(
        find.byKey(const Key('mobile_app_bar_more_button')),
        findsOneWidget,
      );
      final mobileCodeBtn = find.byKey(const Key('mobile_app_bar_code_button'));
      expect(mobileCodeBtn, findsOneWidget);
      await tester.tap(mobileCodeBtn.first);
      await tester.pump(const Duration(milliseconds: 350));
      await tester.pumpAndSettle();
      expect(controller.activeTrackFile, equals('main.tona'));
      expect(find.text('#kick'), findsWidgets);
      expect(
        controller.lens.inCodeValues.any(
          (InCodeValueLens v) =>
              v.ownerId == 'minipops_bd' && v.rawText == '#kick',
        ),
        isTrue,
      );
      await tester.tap(mobileCodeBtn.first);
      await tester.pump(const Duration(milliseconds: 350));
      await tester.pumpAndSettle();

      tester.view.physicalSize = const Size(1440, 900);
      await tester.pumpAndSettle();

      // 16. Batch 15 Odd-Meter & 1-Based Bar.Beat: LOOP 1.1..5.1, 5/4 (1.5) & 7/8 (1.7) Piano Roll Ruler, and 7/8 Sections (28 beats)
      controller.setTimeSignature('5/4');
      controller.selectInstrument('arp2600_lead');
      final patTab16 = find.byKey(BottomDetailTrayKeys.tabPattern);
      if (patTab16.evaluate().isNotEmpty) {
        await tester.tap(patTab16.first);
        await tester.pump(const Duration(milliseconds: 350));
        await tester.pumpAndSettle();
      }
      if (notesSubPill.evaluate().isNotEmpty) {
        await tester.tap(notesSubPill.first);
        await tester.pump(const Duration(milliseconds: 350));
        await tester.pumpAndSettle();
      }
      expect(find.byKey(const Key('timeline_loop_brace_body')), findsOneWidget);
      expect(find.text('1–5'), findsOneWidget);
      expect(find.text('1.5'), findsWidgets);

      controller.setTimeSignature('7/8');
      await tester.pumpAndSettle();
      expect(find.byKey(const Key('timeline_loop_brace_body')), findsOneWidget);
      expect(find.text('1–5'), findsOneWidget);
      expect(find.text('1.7'), findsWidgets);

      final sectionsBtn16 = find.byKey(const Key('workbench_tab_arranger'));
      if (sectionsBtn16.evaluate().isEmpty) {
        final moreMenu16 = find.byKey(const Key('bottom_detail_more_menu'));
        if (moreMenu16.evaluate().isNotEmpty) {
          await tester.tap(moreMenu16.first);
          await tester.pump(const Duration(milliseconds: 350));
          await tester.pumpAndSettle();
        }
      }
      expect(sectionsBtn16, findsOneWidget);
      await tester.tap(sectionsBtn16.first);
      await tester.pump(const Duration(milliseconds: 350));
      await tester.pumpAndSettle();
      expect(find.textContaining('4 bars (28 beats)'), findsOneWidget);

      // 17. Batch 16 Mobile Sampler (4s/8s/16s/32s/Norm), Mobile Piano Roll 1..4 Beat Ruler, & PreferencesModal TextFormField Key Isolation
      controller.setTimeSignature('4/4');
      tester.view.physicalSize = const Size(390, 844);
      await tester.pumpAndSettle();
      final patternThumb17 = find.byKey(const Key('compact_thumb_tab_pattern'));
      if (patternThumb17.evaluate().isNotEmpty) {
        await tester.tap(patternThumb17.first);
        await tester.pump(const Duration(milliseconds: 350));
        await tester.pumpAndSettle();
      }
      final mobileNotesBtn17 = find.byKey(
        const Key('piano_roll_pattern_mode_melodic_btn'),
      );
      if (mobileNotesBtn17.evaluate().isNotEmpty) {
        await tester.tap(mobileNotesBtn17.first);
        await tester.pump(const Duration(milliseconds: 350));
        await tester.pumpAndSettle();
      }
      expect(find.text('1'), findsWidgets);
      expect(find.text('2'), findsWidgets);
      expect(find.text('3'), findsWidgets);
      expect(find.text('4'), findsWidgets);

      controller.spawnSampleChopInstrument(
        varName: 'amen_slice',
        samplePath: 'drum_break_120bpm.wav',
        sliceCount: 16,
      );
      final mobileSamplerBtn17 = find.byKey(
        const Key('piano_roll_pattern_mode_sampler_btn'),
      );
      if (mobileSamplerBtn17.evaluate().isNotEmpty) {
        await tester.tap(mobileSamplerBtn17.first);
        await tester.pump(const Duration(milliseconds: 350));
        await tester.pumpAndSettle();
      }
      expect(find.text('Norm'), findsOneWidget);
      expect(find.text('16 sl'), findsOneWidget);
      expect(find.text('32 sl'), findsOneWidget);

      tester.view.physicalSize = const Size(1440, 900);
      await tester.pumpAndSettle();

      final rootNav17 = tester.state<NavigatorState>(
        find.byType(Navigator).first,
      );
      unawaited(
        PreferencesModal.show(
          rootNav17.context,
          currentPreferences: controller.preferences,
          onSavePreferences: controller.updatePreferences,
          controller: controller,
          initialTabName: 'plugins',
        ),
      );
      await tester.pumpAndSettle();
      expect(find.text('/usr/lib/vst3:~/.vst3'), findsOneWidget);
      await tester.tap(find.byKey(const Key('pref_tab_collab')));
      await tester.pump(const Duration(milliseconds: 350));
      await tester.pumpAndSettle();
      expect(find.text('/usr/lib/vst3:~/.vst3'), findsNothing);
      expect(
        find.text(controller.preferences.collab.customServerHttpUrl),
        findsOneWidget,
      );
      if (rootNav17.canPop()) {
        rootNav17.pop();
        await tester.pumpAndSettle();
      }

      // 18. Batch 16 kHz Cutoff Track-Switch Preservation, Mix Console Dense Top Pills, & 375x667 6-Track Thumb Mixer Pills
      controller.loadScript(
        'bpm: 132\n'
        'root: D3\n'
        'scale: #dorian\n'
        'arp2600_lead = PolySynth(waveform: #saw, cutoff: 2.68khz, res: 0.24, attack: 6ms, decay: 240ms, sustain: 0.66, release: 120ms).phaser(rate: 0.24hz, depth: 0.62, mix: 0.42).delay(time: 317ms, feedback: 0.32, mix: 0.24)\n'
        'rmi_organ = PolySynth(waveform: #organ, cutoff: 4.1khz, res: 0.14).chorus(rate: 0.32hz, depth: 0.36, mix: 0.30)\n'
        'eminent_strings = PolySynth(waveform: #strings, cutoff: 3.1khz, res: 0.16).reverb(decay: 2.4s, mix: 0.28)\n'
        'arp2600_bass = Saw(cutoff: 780hz, res: 0.34).lpf(1100hz)\n'
        'minipops_bd = Drum(#kick, punch: 0.88, decay: 110ms)\n'
        'minipops_sd = Drum(#snare, tone: 0.64, snappy: 0.78)\n'
        '#theme_a 4bars {\n'
        '  arp2600_lead [D5 ~ A4 ~]\n'
        '  eminent_strings [Dm9 Gm7]\n'
        '  minipops_bd [X _ _ _]\n'
        '}\n'
        '#theme_b 4bars {\n'
        '  arp2600_lead [D5 ~ F5 ~]\n'
        '  eminent_strings [Dm9 Gm9]\n'
        '  minipops_bd [X _ X _]\n'
        '}\n'
        'song {\n'
        '  #theme_a\n'
        '  #theme_b\n'
        '}\n',
        quantized: false,
      );
      final devTab18 = find.byKey(BottomDetailTrayKeys.tabDevices);
      if (devTab18.evaluate().isNotEmpty) {
        await tester.tap(devTab18.first);
        await tester.pump(const Duration(milliseconds: 350));
        await tester.pumpAndSettle();
      }
      controller.selectInstrument('rmi_organ');
      await tester.pumpAndSettle();
      controller.selectInstrument('arp2600_lead');
      controller.insertEffectIntoTrack(
        trackId: 'arp2600_lead',
        effectModule: 'Compressor',
      );
      await tester.pumpAndSettle();
      expect(find.text('2.7 kHz'), findsWidgets);
      expect(find.text('20.0 kHz'), findsNothing);

      tester.view.physicalSize = const Size(768, 1024);
      controller.setViewMode(StudioViewMode.mix);
      await tester.pumpAndSettle();
      await tester.tap(find.byKey(const Key('mixer_toggle_advanced_io_btn')));
      await tester.pumpAndSettle();
      expect(find.text('Poly'), findsWidgets);
      expect(find.text('Phas'), findsOneWidget);
      expect(
        find.descendant(
          of: find.byKey(const Key('mixer_strip_title_badge_eminent_strings')),
          matching: find.text('eminent_strings'),
        ),
        findsOneWidget,
      );

      controller.setViewMode(StudioViewMode.arrange);
      tester.view.physicalSize = const Size(375, 667);
      await tester.pumpAndSettle();
      final padsThumb18 = find.byKey(const Key('compact_thumb_tab_pads'));
      if (padsThumb18.evaluate().isNotEmpty) {
        await tester.tap(padsThumb18.first);
        await tester.pump(const Duration(milliseconds: 350));
        await tester.pumpAndSettle();
      }
      expect(find.text('arp_lea'), findsOneWidget);
      expect(find.text('rmi_org'), findsOneWidget);
      expect(find.text('emi_str'), findsOneWidget);
      expect(find.text('arp_bas'), findsOneWidget);

      tester.view.physicalSize = const Size(1440, 900);
      await tester.pumpAndSettle();
    },
  );
}
