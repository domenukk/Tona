import 'dart:io';

import 'package:flutter/material.dart';
import 'package:flutter/rendering.dart' show RenderParagraph;
import 'package:flutter_test/flutter_test.dart';
import 'package:tona/main.dart';
import 'package:tona/src/features/browser/browser_models.dart';
import 'package:tona/src/features/browser/left_collapsible_browser.dart';

import 'test_font_loader.dart';

void main() {
  setUpAll(() async {
    TestWidgetsFlutterBinding.ensureInitialized();
    await loadRealTestFonts();
  });

  testWidgets(
    'M14.4, M14.6, M14.7: Human-readable browser module titles, unclipped [Bass] category pill, full Row 1 track header titles, banned Appendix B autocomplete tokens, and unclipped 390x844 mobile Sampler Chop',
    (WidgetTester tester) async {
      // 1. Unit assertions for M14.6 formatModuleDisplayName (pure character loop)
      expect(
        LeftCollapsibleBrowser.formatModuleDisplayName('WavetableSynth'),
        equals('Wavetable Synth'),
      );
      expect(
        LeftCollapsibleBrowser.formatModuleDisplayName('Wavetablesynth'),
        equals('Wavetable Synth'),
      );
      expect(
        LeftCollapsibleBrowser.formatModuleDisplayName('DrumMachine'),
        equals('Drum Machine'),
      );
      expect(
        LeftCollapsibleBrowser.formatModuleDisplayName('HiHatSynth'),
        equals('Hi-Hat Synth'),
      );
      expect(
        LeftCollapsibleBrowser.formatModuleDisplayName('ClapSynth'),
        equals('Clap Synth'),
      );
      expect(
        LeftCollapsibleBrowser.formatModuleDisplayName('KickSynth'),
        equals('Kick Synth'),
      );
      expect(
        LeftCollapsibleBrowser.formatModuleDisplayName('ModalSynth'),
        equals('Modal Synth'),
      );
      expect(
        LeftCollapsibleBrowser.formatModuleDisplayName('SnareSynth'),
        equals('Snare Synth'),
      );
      expect(
        LeftCollapsibleBrowser.formatModuleDisplayName('PolySynth'),
        equals('Poly Synth'),
      );
      expect(
        LeftCollapsibleBrowser.formatModuleDisplayName('Fm'),
        equals('FM Synth'),
      );
      expect(
        LeftCollapsibleBrowser.formatModuleDisplayName('ZdfFilter'),
        equals('ZDF Filter'),
      );

      final tempDir = Directory(
        '${Directory.systemTemp.path}/tona_m14_4_6_7_verify',
      );
      if (tempDir.existsSync()) {
        tempDir.deleteSync(recursive: true);
      }
      tempDir.createSync(recursive: true);
      addTearDown(() {
        if (tempDir.existsSync()) {
          tempDir.deleteSync(recursive: true);
        }
      });

      final bridge = TonaRustBridge.open(storageDirPath: tempDir.path);
      final controller = TonaStudioController(
        bridge: bridge,
        initialIsPlaying: false,
      );
      addTearDown(controller.dispose);

      await controller.initialize(
        startTelemetryLoop: false,
        restoreFromDisk: false,
      );

      // Load concrete_monolith preset so tracks 7. sub_rumble and 8. acid_303 are mounted
      final monolithPreset = controller.presets.firstWhere(
        (TonaPresetEntry p) => p.id == 'concrete_monolith',
        orElse: () => controller.presets.first,
      );
      controller.loadPreset(monolithPreset);

      tester.view.physicalSize = const Size(1600, 1000);
      tester.view.devicePixelRatio = 1.0;
      addTearDown(() {
        tester.view.resetPhysicalSize();
        tester.view.resetDevicePixelRatio();
      });

      await tester.pumpWidget(
        TonaLiveStudioApp(controller: controller, initialShowCodeEditor: false),
      );
      await tester.pumpAndSettle();
      controller.dockingEngine.setLeftCollapsed(false);
      await tester.pumpAndSettle();

      // 2. Verify M14.6: [Bass] pill fits inside the 236px browser width without clipping
      final bassPillFinder = find.byKey(
        const Key('browser_category_pill_Bass'),
      );
      expect(bassPillFinder, findsOneWidget);
      final bassPillRight = tester.getTopRight(bassPillFinder).dx;
      expect(
        bassPillRight,
        lessThanOrEqualTo(236.0),
        reason:
            '[Bass] category pill right edge ($bassPillRight) must fit <= 236.0px',
      );

      // Verify human-readable module titles in LeftCollapsibleBrowser
      final browserRoot = find.byKey(LeftCollapsibleBrowserKeys.root);
      expect(browserRoot, findsOneWidget);
      for (final expectedTitle in const <String>[
        'Wavetable Synth',
        'Drum Machine',
        'Hi-Hat Synth',
        'Clap Synth',
        'Poly Synth',
      ]) {
        expect(
          find.descendant(of: browserRoot, matching: find.text(expectedTitle)),
          findsOneWidget,
          reason: 'Browser should render human-readable "$expectedTitle"',
        );
      }
      for (final rawTitle in const <String>[
        'Wavetablesynth',
        'WavetableSynth',
        'DrumMachine',
        'HiHatSynth',
        'ClapSynth',
      ]) {
        expect(
          find.descendant(of: browserRoot, matching: find.text(rawTitle)),
          findsNothing,
          reason: 'Browser must not display unformatted CamelCase "$rawTitle"',
        );
      }

      // 3. Verify M14.7: sub_rumble and acid_303 have full Row 1 width (didExceedMaxLines == false)
      // and [R] [M] [S] [A] buttons are mounted in Row 2 below Row 1
      String indexedTrackTitle(String trackName) {
        final idx = controller.arrangementTrackStrips.indexWhere(
          (s) => s.name == trackName,
        );
        expect(
          idx,
          greaterThanOrEqualTo(0),
          reason: 'Expected $trackName in concrete_monolith track strips',
        );
        return '${idx + 1}. $trackName';
      }

      final subRumbleTitle = indexedTrackTitle('sub_rumble');
      final acidTitle = indexedTrackTitle('acid_303');
      for (final trackTitle in <String>[subRumbleTitle, acidTitle]) {
        final titleFinder = find.text(trackTitle);
        expect(titleFinder, findsOneWidget);
        final renderObj = tester.renderObject(titleFinder);
        expect(renderObj, isA<RenderParagraph>());
        final paragraph = renderObj as RenderParagraph;
        expect(
          paragraph.didExceedMaxLines,
          isFalse,
          reason:
              'Track header "$trackTitle" on Row 1 must not truncate mid-word',
        );
      }
      final subRumbleTitleCenter = tester.getCenter(find.text(subRumbleTitle));
      final subRumbleArmCenter = tester.getCenter(
        find.byKey(const Key('track_arm_btn_sub_rumble')),
      );
      expect(
        subRumbleArmCenter.dy,
        greaterThan(subRumbleTitleCenter.dy + 6.0),
        reason:
            '[R] [M] [S] [A] must be mounted on Row 2 below Row 1 track title',
      );

      // 4. Verify M14.4: Zero Appendix B tokens (:=, |>, track, stage, ~>) in TouchAutocompleteBar & completions
      await tester.pumpWidget(
        TonaLiveStudioApp(controller: controller, initialShowCodeEditor: true),
      );
      await tester.pumpAndSettle();

      const bannedTokens = <String>{':=', '|>', 'track', 'stage', '~>'};
      for (final item in controller.completions) {
        expect(
          bannedTokens.contains(item.label),
          isFalse,
          reason:
              'controller.completions must not contain removed token "${item.label}"',
        );
      }
      final instantPool = TonaStudioControllerDelegates.computeInstantCompletions(
        'bpm: 128\ntrack = Saw()\nstage = Sine()\nsection #verse 16.bars {}\n',
        0,
        modules: controller.moduleCatalog,
      );
      for (final item in instantPool) {
        expect(
          bannedTokens.contains(item.label),
          isFalse,
          reason:
              'computeInstantCompletions must not contain removed token "${item.label}"',
        );
      }
      for (final tok in bannedTokens) {
        expect(
          find.byKey(Key('touch_completion_chip_$tok')),
          findsNothing,
          reason: 'TouchAutocompleteBar must not render chip for "$tok"',
        );
      }
      for (final trackFile in controller.workspaceTrackFiles) {
        final isAllowedWorkspacePath =
            trackFile == 'main.tona' ||
            (trackFile.startsWith('tracks/') && trackFile.endsWith('.tona')) ||
            (trackFile.startsWith('stdlib/') && trackFile.endsWith('.tona'));
        expect(
          isAllowedWorkspacePath,
          isTrue,
          reason:
              'Workspace track file "$trackFile" must be main.tona, tracks/<lane>.tona, or stdlib/.../*.tona',
        );
      }

      // 5. Verify M14.7 Mobile 390x844 SamplerChopStudioPanel renders all 16 slice pads and Step Chopper row without clipping
      tester.view.physicalSize = const Size(390, 844);
      await tester.pumpWidget(
        TonaLiveStudioApp(controller: controller, initialShowCodeEditor: false),
      );
      await tester.pumpAndSettle();

      await tester.tap(find.byKey(const Key('compact_thumb_tab_pattern')));
      await tester.pumpAndSettle();
      await tester.tap(
        find.byKey(const Key('piano_roll_pattern_mode_sampler_btn')),
      );
      await tester.pumpAndSettle();
      expect(tester.takeException(), isNull);

      final bottomNavTopY =
          tester
              .getTopLeft(find.byKey(const Key('compact_thumb_tab_pattern')))
              .dy;
      for (int idx = 0; idx < 16; idx++) {
        final padFinder = find.byKey(Key('sampler_slice_pad_$idx'));
        expect(padFinder, findsOneWidget);
        final padRect = tester.getRect(padFinder);
        expect(
          padRect.bottom,
          lessThanOrEqualTo(bottomNavTopY),
          reason:
              'Slice pad $idx bottom (${padRect.bottom}) must be above mobile bottom bar ($bottomNavTopY)',
        );
      }

      final stepChopperRowFinder = find.byKey(
        const Key('sampler_step_chopper_row'),
      );
      expect(stepChopperRowFinder, findsOneWidget);
      final stepChopperBottomRight = tester.getBottomRight(
        stepChopperRowFinder,
      );
      expect(
        stepChopperBottomRight.dy,
        lessThanOrEqualTo(788.0),
        reason:
            'Step Chopper row bottom (${stepChopperBottomRight.dy}) must fit unclipped <= 788.0px above mobile bottom bar',
      );
      expect(stepChopperBottomRight.dy, lessThanOrEqualTo(bottomNavTopY));
      for (int stepIdx = 0; stepIdx < 5; stepIdx++) {
        final assignBottomY =
            tester
                .getBottomRight(find.byKey(Key('sampler_step_assign_$stepIdx')))
                .dy;
        final pitchBottomY =
            tester
                .getBottomRight(find.byKey(Key('sampler_step_pitch_$stepIdx')))
                .dy;
        expect(assignBottomY, lessThanOrEqualTo(788.0));
        expect(pitchBottomY, lessThanOrEqualTo(788.0));
      }
    },
  );
}
