import 'dart:io';

import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:tona/main.dart';
import 'package:tona/src/features/live_arranger/live_scene_clip_launcher_grid.dart';

import 'test_font_loader.dart';

const Size _kDesktopViewport = Size(1440.0, 900.0);

const String _kGroupingTestScript = '''
bpm: 124
kick = Drum(#kick)
snare = Drum(#snare)
hat = Drum(#hat_closed)
lead = PolySynth(waveform: #saw)

#intro 4bars {
    kick [X _ _ _  X _ _ _  X _ _ _  X _ _ _]
    snare [_ _ _ _  X _ _ _  _ _ _ _  X _ _ _]
    hat [x x x x  x x x x  x x x x  x x x x]
    lead [C4 E4 G4 B4]
}

song {
    #intro
}

mix {
    kick -2db
    snare -3db
    hat -5db
    lead -4db
}
''';

TonaStudioController _createTestController(String script) {
  final dir = Directory.systemTemp.createTempSync('tondaw_groups_test_');
  addTearDown(() {
    if (dir.existsSync()) {
      dir.deleteSync(recursive: true);
    }
  });
  final controller = TonaStudioController(
    bridge: TonaRustBridge.open(storageDirPath: dir.path),
    initialIsPlaying: false,
  );
  addTearDown(controller.dispose);
  controller.loadScript(script);
  return controller;
}

void _configureDesktopViewport(WidgetTester tester) {
  tester.view.physicalSize = _kDesktopViewport;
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

  test(
    'New track-group and mixer shortcuts introduce zero keymap conflicts',
    () {
      for (final DawKeymapPreset preset in DawKeymapPreset.values) {
        final conflicts = KeymapConflictDetector.detectConflicts(
          baseBindings: DawKeymapPreset.defaultBindingsFor(preset),
        );
        expect(
          conflicts,
          isEmpty,
          reason: 'Preset ${preset.name} must have zero chord conflicts',
        );
      }
      for (final KeymapProfilePreset profile in KeymapProfilePreset.values) {
        final kc = KeymapController(initialProfile: profile);
        addTearDown(kc.dispose);
        expect(
          kc.conflicts,
          isEmpty,
          reason: 'Profile ${profile.name} must have zero conflicts',
        );
        expect(
          kc.resolveShortcutAction('Meta+KeyG'),
          StudioShortcutAction.groupTracks,
        );
        expect(
          kc.resolveShortcutAction('Meta+Shift+KeyG'),
          StudioShortcutAction.ungroupTracks,
        );
        expect(
          kc.resolveShortcutAction('Meta+Shift+KeyD'),
          StudioShortcutAction.duplicateTrack,
        );
        expect(
          kc.resolveShortcutAction('Alt+Meta+KeyS'),
          StudioShortcutAction.clearAllSolos,
        );
        expect(
          kc.resolveShortcutAction('Alt+Meta+KeyU'),
          StudioShortcutAction.unmuteAllTracks,
        );
      }
    },
  );

  testWidgets(
    'Multi-track selection, grouping (Bus), timeline summary bars, fold sync, member removal, and ungrouping mirror 1:1 in .tona',
    (WidgetTester tester) async {
      _configureDesktopViewport(tester);
      final controller = _createTestController(_kGroupingTestScript);

      await tester.pumpWidget(
        MaterialApp(
          scrollBehavior: const TonaStudioScrollBehavior(),
          home: Scaffold(
            body: CenterArrangementTimeline(
              controller: controller,
              studioTheme: controller.themeManager.theme,
            ),
          ),
        ),
      );
      await tester.pumpAndSettle();

      // 1. Multi-select kick -> Shift+Click hat (selects kick, snare, hat)
      controller.handleTrackHeaderTapSelection(
        'kick',
        toggleModifier: false,
        rangeModifier: false,
      );
      controller.handleTrackHeaderTapSelection(
        'hat',
        toggleModifier: false,
        rangeModifier: true,
      );
      expect(
        controller.multiSelectedTrackIds,
        containsAll(<String>['kick', 'snare', 'hat']),
      );

      // 2. Group selected tracks into drums_bus -> mirrors to canonical .tona Bus(kick, snare, hat)
      controller.groupSelectedTracksIntoFolderBus();
      await tester.pumpAndSettle();

      expect(
        controller.sourceCode,
        contains('drums_bus = Bus(kick, snare, hat)'),
      );
      expect(controller.lens.hasErrors, isFalse);
      expect(
        controller.lens.trackGroups.any(
          (TrackGroupLens g) =>
              g.busId == 'drums_bus' && !g.isScopedKit && g.members.length == 3,
        ),
        isTrue,
      );

      // Visible track order clusters [drums_bus, kick, snare, hat, lead]
      final visibleBeforeFold =
          controller
              .visibleOrderedTrackStrips()
              .map((ArrangementTrackStrip s) => s.trackId)
              .toList();
      expect(
        visibleBeforeFold.sublist(0, 4),
        equals(<String>['drums_bus', 'kick', 'snare', 'hat']),
      );

      // Folder summary overview bar renders on drums_bus while clipsForTrack('drums_bus') stays empty
      expect(controller.clipsForTrack('drums_bus'), isEmpty);
      expect(
        find.byKey(const Key('folder_summary_bar_drums_bus_0')),
        findsOneWidget,
      );

      // 3. Collapse drums_bus -> child lanes hide while folder summary bar remains visible
      await tester.tap(find.byKey(const Key('track_folder_chevron_drums_bus')));
      await tester.pumpAndSettle();
      expect(find.byKey(const Key('timeline_track_lane_kick')), findsNothing);
      expect(find.byKey(const Key('timeline_track_lane_snare')), findsNothing);
      expect(find.byKey(const Key('timeline_track_lane_hat')), findsNothing);
      expect(
        find.byKey(const Key('folder_summary_bar_drums_bus_0')),
        findsOneWidget,
      );

      // Expand drums_bus again
      await tester.tap(find.byKey(const Key('track_folder_chevron_drums_bus')));
      await tester.pumpAndSettle();
      expect(find.byKey(const Key('timeline_track_lane_kick')), findsOneWidget);

      // 4. Remove hat from drums_bus -> Bus(kick, snare) while hat stays intact
      controller.removeTrackFromFolderBus('hat');
      await tester.pumpAndSettle();
      expect(controller.sourceCode, contains('drums_bus = Bus(kick, snare)'));
      expect(controller.parentFolderBusForTrack('hat'), isNull);

      // 5. Ungroup drums_bus -> dissolves Bus(...) while keeping kick, snare, hat, lead
      controller.ungroupFolderBus('drums_bus');
      await tester.pumpAndSettle();
      expect(controller.sourceCode.contains('drums_bus'), isFalse);
      for (final String child in <String>['kick', 'snare', 'hat', 'lead']) {
        expect(
          controller.arrangementTrackStrips.any((s) => s.trackId == child),
          isTrue,
        );
      }
      expect(controller.lens.hasErrors, isFalse);
    },
  );

  testWidgets(
    'Batch multi-track mute/solo, Unmute All Tracks, Clear All Solos, Section Variation (< #base), and Command Palette execute cleanly',
    (WidgetTester tester) async {
      _configureDesktopViewport(tester);
      final controller = _createTestController(_kGroupingTestScript);

      // Multi-select kick and snare and batch-mute + batch-solo them
      controller.handleTrackHeaderTapSelection(
        'kick',
        toggleModifier: false,
        rangeModifier: false,
      );
      controller.handleTrackHeaderTapSelection(
        'snare',
        toggleModifier: true,
        rangeModifier: false,
      );
      controller.toggleMuteSelectedTracksOrSingle('kick');
      controller.toggleSoloSelectedTracksOrSingle('kick');

      expect(controller.hasAnyMutedTracks, isTrue);
      expect(controller.hasAnySoloedTracks, isTrue);

      // Unmute All Tracks clears all mute tokens in .tona mix {} in 1 atomic edit
      controller.unmuteAllTracks();
      expect(controller.hasAnyMutedTracks, isFalse);
      expect(controller.sourceCode.contains(' mute'), isFalse);

      // Clear All Solos clears solo across both tracks
      controller.clearAllSolos();
      expect(controller.hasAnySoloedTracks, isFalse);

      // Create Section Variation emits canonical Tonalang `< #intro` inheritance
      controller.createSectionVariation(sectionIdx: 0);
      expect(controller.sourceCode, contains('#intro_b 4bars < #intro'));
      expect(controller.lens.hasErrors, isFalse);
      expect(
        controller.lens.sections.map((SectionLens s) => s.name).toList(),
        equals(<String>['intro', 'intro_b']),
      );

      // Verify Command Palette surfaces the new actions
      await tester.pumpWidget(
        MaterialApp(
          home: Scaffold(
            body: CommandPaletteModal(
              controller: controller,
              initialQuery: 'Group Selected Tracks',
            ),
          ),
        ),
      );
      await tester.pumpAndSettle();
      expect(find.text('Group Selected Tracks'), findsWidgets);
    },
  );

  testWidgets(
    'Hierarchical folder-bus solo/mute audibility, LiveSceneClipLauncherGrid fold sync, nested folders, and batch Color/Delete work end-to-end',
    (WidgetTester tester) async {
      _configureDesktopViewport(tester);
      final controller = _createTestController('''
bpm: 124
kick = Drum(#kick)
sub_kick = PolySynth(waveform: #sine)
hat = Drum(#hat_closed)
lead = PolySynth(waveform: #saw)
kicks_bus = Bus(kick, sub_kick)
all_drums = Bus(kicks_bus, hat)

#main 4bars {
    kick [X _ X _]
    sub_kick [C2 _ C2 _]
    hat [x x x x]
    lead [C4 E4 G4 B4]
}

song {
    #main
}
''');

      // 1. Nested folder ordering clusters [all_drums, kicks_bus, kick, sub_kick, hat, lead]
      expect(
        controller
            .visibleOrderedTrackStrips()
            .map((ArrangementTrackStrip s) => s.trackId)
            .toList(),
        equals(<String>[
          'all_drums',
          'kicks_bus',
          'kick',
          'sub_kick',
          'hat',
          'lead',
        ]),
      );

      // 2. Transitive summary spans on outer folder all_drums aggregate leaf clips
      expect(controller.folderSummaryBeatSpansForBus('all_drums'), isNotEmpty);

      // 3. Hierarchical solo audibility: soloing outer folder `all_drums` keeps children audible and silences `lead`
      controller.toggleTrackSolo('all_drums');
      expect(controller.isTrackEffectivelyAudible('all_drums'), isTrue);
      expect(controller.isTrackEffectivelyAudible('kicks_bus'), isTrue);
      expect(controller.isTrackEffectivelyAudible('kick'), isTrue);
      expect(controller.isTrackEffectivelyAudible('hat'), isTrue);
      expect(controller.isTrackEffectivelyAudible('lead'), isFalse);

      // Soloing leaf `kick` alone keeps ancestors `kicks_bus` & `all_drums` open while muting sibling `hat` & `lead`
      controller.clearAllSolos();
      controller.toggleTrackSolo('kick');
      expect(controller.isTrackEffectivelyAudible('kick'), isTrue);
      expect(controller.isTrackEffectivelyAudible('kicks_bus'), isTrue);
      expect(controller.isTrackEffectivelyAudible('all_drums'), isTrue);
      expect(controller.isTrackEffectivelyAudible('hat'), isFalse);
      expect(controller.isTrackEffectivelyAudible('lead'), isFalse);
      controller.clearAllSolos();

      // 4. LiveSceneClipLauncherGrid honors visibleOrderedTrackStrips() and transitive nested collapse!
      await tester.pumpWidget(
        MaterialApp(
          scrollBehavior: const TonaStudioScrollBehavior(),
          home: Scaffold(
            body: LiveSceneClipLauncherGrid(controller: controller),
          ),
        ),
      );
      await tester.pumpAndSettle();

      expect(
        find.byKey(const Key('live_launcher_track_header_kick')),
        findsOneWidget,
      );
      await tester.tap(
        find.byKey(const Key('live_launcher_folder_chevron_all_drums')),
      );
      await tester.pumpAndSettle();

      // Collapsing outer `all_drums` transitively hides both `kicks_bus` AND grandchild `kick`!
      expect(
        find.byKey(const Key('live_launcher_track_header_kicks_bus')),
        findsNothing,
      );
      expect(
        find.byKey(const Key('live_launcher_track_header_kick')),
        findsNothing,
      );
      expect(
        find.byKey(const Key('live_launcher_track_header_lead')),
        findsOneWidget,
      );

      // Expand `all_drums` back
      await tester.tap(
        find.byKey(const Key('live_launcher_folder_chevron_all_drums')),
      );
      await tester.pumpAndSettle();

      // 5. Batch multi-track Color & Delete update .tona atomically and prune selection state
      controller.handleTrackHeaderTapSelection(
        'hat',
        toggleModifier: false,
        rangeModifier: false,
      );
      controller.handleTrackHeaderTapSelection(
        'lead',
        toggleModifier: true,
        rangeModifier: false,
      );
      controller.setSelectedTracksOrSingleColor('hat', '#FF4081');
      expect(controller.sourceCode, contains('#FF4081'));

      controller.deleteSelectedTracksOrSingle('hat');
      await tester.pumpAndSettle();
      expect(controller.sourceCode.contains('hat ='), isFalse);
      expect(controller.sourceCode.contains('lead ='), isFalse);
      expect(controller.multiSelectedTrackIds, isEmpty);
      expect(controller.lens.hasErrors, isFalse);
    },
  );

  test(
    'Bus(..., gain: ...) kwargs, 0-arg return buses, multiline folder buses, and upstream solo feeders preserve SSoT audibility',
    () {
      const src = '''
bpm: 124
kick = Drum(#kick)
snare = Drum(#snare)
lead = PolySynth(waveform: #saw)
pad = PolySynth(waveform: #triangle)

drums_bus = Bus( // folder bus with inline comment on opening line (paren)
    kick,
    snare,
    gain: 1.48,
)
space_ret = Bus().reverb(mix: 0.4)

#main 2bars {
    kick [X _ X _]
    snare [_ X _ X]
    lead [C4 E4 G4 B4]
    pad [C3:1bar]
}

mix {
    drums_bus 0db space_ret: -4db
    lead -3db space_ret: -6db
    pad -4db
}
''';
      final controller = _createTestController(src);
      expect(
        controller.folderBusChildrenMap['drums_bus'],
        equals(<String>['kick', 'snare']),
        reason:
            'Bus keyword argument gain: 1.48 and opening-line comment must not become bogus child tracks',
      );
      expect(
        controller.mixer.declaredBuses,
        containsAll(<String>['drums_bus', 'space_ret']),
        reason:
            'Both multiline folder buses and 0-arg return buses must register in declaredBuses',
      );

      // Solo `kick` -> 0-arg return bus `space_ret` stays solo-safe audible, while `pad` is muted.
      controller.toggleTrackSolo('kick');
      expect(controller.isTrackEffectivelyAudible('kick'), isTrue);
      expect(controller.isTrackEffectivelyAudible('drums_bus'), isTrue);
      expect(controller.isTrackEffectivelyAudible('space_ret'), isTrue);
      expect(controller.isTrackEffectivelyAudible('pad'), isFalse);

      // Solo `space_ret` alone -> BOTH direct feeder `lead` AND 2-hop folder feeder `kick -> drums_bus -> space_ret` stay audible!
      controller.clearAllSolos();
      controller.toggleTrackSolo('space_ret');
      expect(controller.isTrackEffectivelyAudible('space_ret'), isTrue);
      expect(
        controller.isTrackEffectivelyAudible('lead'),
        isTrue,
        reason:
            'Track sending > -89.9 dB into a soloed return bus must stay audible',
      );
      expect(
        controller.isTrackEffectivelyAudible('drums_bus'),
        isTrue,
        reason: 'Folder bus sending into soloed return bus must stay audible',
      );
      expect(
        controller.isTrackEffectivelyAudible('kick'),
        isTrue,
        reason:
            'Child track inside folder bus sending into soloed return bus must stay audible',
      );
      expect(controller.isTrackEffectivelyAudible('pad'), isFalse);

      // Solo `drums_bus` and then ungroup `drums_bus` -> ghost solo override must be pruned immediately!
      controller.clearAllSolos();
      controller.toggleTrackSolo('drums_bus');
      expect(controller.hasAnySoloedTracks, isTrue);
      expect(controller.isTrackEffectivelyAudible('pad'), isFalse);
      controller.ungroupFolderBus('drums_bus');
      expect(
        controller.mixer.hasAnySoloedOverride,
        isFalse,
        reason:
            'Ungrouping a soloed folder bus must prune stale _explicitSoloStates/_trackMixOverrides',
      );
      expect(controller.hasAnySoloedTracks, isFalse);
      expect(controller.isTrackEffectivelyAudible('pad'), isTrue);
      expect(controller.isTrackEffectivelyAudible('lead'), isTrue);
    },
  );
}
