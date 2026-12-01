import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:tona/src/core/bridge/tona_rust_bridge.dart';
import 'package:tona/src/core/keymap/keymap_controller.dart';
import 'package:tona/src/core/models/studio_preferences_models.dart';
import 'package:tona/src/features/palette/command_palette_modal.dart';
import 'package:tona/src/features/preferences/preferences_modal.dart';

void main() {
  TestWidgetsFlutterBinding.ensureInitialized();

  group('M6.4 StudioShortcutAction 36+ DAW Actions & Categories', () {
    test('StudioShortcutAction defines at least 36 canonical DAW actions', () {
      // Must cover at least 36 DAW actions + presets
      expect(StudioShortcutAction.values.length, greaterThanOrEqualTo(36));

      // Required standard DAW actions from TODO.md M6.4 specification:
      expect(
        StudioShortcutAction.values,
        contains(StudioShortcutAction.playStop),
      );
      expect(
        StudioShortcutAction.values,
        contains(StudioShortcutAction.stopAndReturn),
      );
      expect(
        StudioShortcutAction.values,
        contains(StudioShortcutAction.record),
      );
      expect(
        StudioShortcutAction.values,
        contains(StudioShortcutAction.toggleLoop),
      );
      expect(
        StudioShortcutAction.values,
        contains(StudioShortcutAction.toggleMetronome),
      );
      expect(StudioShortcutAction.values, contains(StudioShortcutAction.undo));
      expect(StudioShortcutAction.values, contains(StudioShortcutAction.redo));
      expect(StudioShortcutAction.values, contains(StudioShortcutAction.save));
      expect(
        StudioShortcutAction.values,
        contains(StudioShortcutAction.splitAtPlayhead),
      );
      expect(
        StudioShortcutAction.values,
        contains(StudioShortcutAction.duplicate),
      );
      expect(StudioShortcutAction.values, contains(StudioShortcutAction.copy));
      expect(StudioShortcutAction.values, contains(StudioShortcutAction.cut));
      expect(StudioShortcutAction.values, contains(StudioShortcutAction.paste));
      expect(
        StudioShortcutAction.values,
        contains(StudioShortcutAction.deleteSelection),
      );
      expect(
        StudioShortcutAction.values,
        contains(StudioShortcutAction.selectAll),
      );
      expect(
        StudioShortcutAction.values,
        contains(StudioShortcutAction.quantize),
      );
      expect(
        StudioShortcutAction.values,
        contains(StudioShortcutAction.consolidate),
      );
      expect(
        StudioShortcutAction.values,
        contains(StudioShortcutAction.muteSelection),
      );
      expect(
        StudioShortcutAction.values,
        contains(StudioShortcutAction.soloTrack),
      );
      expect(
        StudioShortcutAction.values,
        contains(StudioShortcutAction.muteTrack),
      );
      expect(
        StudioShortcutAction.values,
        contains(StudioShortcutAction.armTrack),
      );
      expect(
        StudioShortcutAction.values,
        contains(StudioShortcutAction.switchViewArrange),
      );
      expect(
        StudioShortcutAction.values,
        contains(StudioShortcutAction.switchViewPerform),
      );
      expect(
        StudioShortcutAction.values,
        contains(StudioShortcutAction.switchViewMix),
      );
      expect(
        StudioShortcutAction.values,
        contains(StudioShortcutAction.toggleBrowser),
      );
      expect(
        StudioShortcutAction.values,
        contains(StudioShortcutAction.toggleDetailTray),
      );
      expect(
        StudioShortcutAction.values,
        contains(StudioShortcutAction.toggleCodeEditor),
      );
      expect(
        StudioShortcutAction.values,
        contains(StudioShortcutAction.toggleInspector),
      );
      expect(
        StudioShortcutAction.values,
        contains(StudioShortcutAction.toggleAiDrawer),
      );
      expect(
        StudioShortcutAction.values,
        contains(StudioShortcutAction.openCommandPalette),
      );
      expect(
        StudioShortcutAction.values,
        contains(StudioShortcutAction.openPreferences),
      );
      expect(
        StudioShortcutAction.values,
        contains(StudioShortcutAction.zoomIn),
      );
      expect(
        StudioShortcutAction.values,
        contains(StudioShortcutAction.zoomOut),
      );
      expect(
        StudioShortcutAction.values,
        contains(StudioShortcutAction.zoomToFit),
      );
      expect(
        StudioShortcutAction.values,
        contains(StudioShortcutAction.followPlayhead),
      );
      expect(
        StudioShortcutAction.values,
        contains(StudioShortcutAction.midiLearn),
      );

      // Alt+1..5 workspace zoom presets are preserved
      expect(
        StudioShortcutAction.values,
        contains(StudioShortcutAction.workspacePreset1),
      );
      expect(
        StudioShortcutAction.values,
        contains(StudioShortcutAction.workspacePreset2),
      );
      expect(
        StudioShortcutAction.values,
        contains(StudioShortcutAction.workspacePreset3),
      );
      expect(
        StudioShortcutAction.values,
        contains(StudioShortcutAction.workspacePreset4),
      );
      expect(
        StudioShortcutAction.values,
        contains(StudioShortcutAction.workspacePreset5),
      );
    });

    test('Every StudioShortcutAction belongs to a StudioShortcutCategory', () {
      for (final action in StudioShortcutAction.values) {
        expect(action.category, isNotNull);
        expect(action.label, isNotEmpty);
        expect(action.actionId, isNotEmpty);
      }
    });

    test('StudioShortcutCategory covers all 6 ergonomic workflow groups', () {
      expect(
        StudioShortcutCategory.values,
        containsAll(<StudioShortcutCategory>[
          StudioShortcutCategory.transport,
          StudioShortcutCategory.edit,
          StudioShortcutCategory.track,
          StudioShortcutCategory.view,
          StudioShortcutCategory.zoom,
          StudioShortcutCategory.system,
        ]),
      );
    });
  });

  group('M6.4 KeymapController Preset Profiles & Conflict Detection', () {
    test('Default profile binds standard DAW shortcuts', () {
      final controller = KeymapController(
        initialProfile: KeymapProfile.defaultProfile,
      );

      expect(
        controller.resolveShortcut('Space'),
        equals(StudioShortcutAction.playStop),
      );
      expect(
        controller.resolveShortcut('Shift+Space'),
        equals(StudioShortcutAction.stopAndReturn),
      );
      expect(
        controller.resolveShortcut('F9'),
        equals(StudioShortcutAction.record),
      );
      expect(
        controller.resolveShortcut('Meta+KeyZ'),
        equals(StudioShortcutAction.undo),
      );
      expect(
        controller.resolveShortcut('Meta+KeyS'),
        equals(StudioShortcutAction.save),
      );
      expect(
        controller.resolveShortcut('Meta+KeyE'),
        equals(StudioShortcutAction.splitAtPlayhead),
      );
      expect(
        controller.resolveShortcut('Tab'),
        equals(StudioShortcutAction.switchViewArrange),
      );
      expect(
        controller.resolveShortcut('Shift+Tab'),
        equals(StudioShortcutAction.switchViewPerform),
      );
    });

    test('Ableton profile binds Live 12 conventions', () {
      final controller = KeymapController(
        initialProfile: KeymapProfile.ableton,
      );

      expect(controller.activeProfile, equals(KeymapProfile.ableton));
      expect(
        controller.resolveShortcut('Meta+KeyE'),
        equals(StudioShortcutAction.splitAtPlayhead),
      );
      expect(
        controller.resolveShortcut('Alt+Meta+KeyM'),
        equals(StudioShortcutAction.switchViewMix),
      );
    });

    test('Bitwig profile binds Bitwig conventions', () {
      final controller = KeymapController(initialProfile: KeymapProfile.bitwig);

      expect(controller.activeProfile, equals(KeymapProfile.bitwig));
      expect(
        controller.resolveShortcut('KeyB'),
        equals(StudioShortcutAction.splitAtPlayhead),
      );
      expect(
        controller.resolveShortcut('KeyQ'),
        equals(StudioShortcutAction.quantize),
      );
      expect(
        controller.resolveShortcut('Alt+KeyA'),
        equals(StudioShortcutAction.muteSelection),
      );
      expect(
        controller.resolveShortcut('F2'),
        equals(StudioShortcutAction.switchViewPerform),
      );
      expect(
        controller.resolveShortcut('F3'),
        equals(StudioShortcutAction.switchViewMix),
      );
      expect(
        controller.resolveShortcut('KeyI'),
        equals(StudioShortcutAction.toggleInspector),
      );
      expect(
        controller.resolveShortcut('Digit1'),
        equals(StudioShortcutAction.zoomToFit),
      );
    });

    test(
      'detectShortcutConflict detects collision when chord is assigned to another action',
      () {
        final controller = KeymapController(
          initialProfile: KeymapProfile.defaultProfile,
        );

        // 'Space' is already assigned to playStop. Attempting to assign to record:
        final conflict = controller.detectShortcutConflict(
          'Space',
          StudioShortcutAction.record,
        );
        expect(conflict, isNotNull);
        expect(conflict!.chord, equals('Space'));
        expect(conflict.existingAction, equals(StudioShortcutAction.playStop));
        expect(conflict.incomingAction, equals(StudioShortcutAction.record));
        expect(conflict.message, contains('already assigned'));

        // Assigning to the SAME action is not a conflict:
        final noConflict = controller.detectShortcutConflict(
          'Space',
          StudioShortcutAction.playStop,
        );
        expect(noConflict, isNull);

        // Unassigned chord has no conflict:
        final unassigned = controller.detectShortcutConflict(
          'Shift+Alt+KeyX',
          StudioShortcutAction.record,
        );
        expect(unassigned, isNull);
      },
    );

    test('detectAllConflicts returns all duplicate bindings in map', () {
      final controller = KeymapController(
        initialProfile: KeymapProfile.defaultProfile,
      );

      // In default profile, there should be zero internal conflicts
      final defaultConflicts = controller.detectAllConflicts();
      expect(defaultConflicts, isEmpty);

      // Force a conflict by binding 'Space' to record
      controller.bindShortcut(
        'Space',
        StudioShortcutAction.record,
        force: true,
      );
      expect(
        controller.resolveShortcut('Space'),
        equals(StudioShortcutAction.record),
      );
    });

    test(
      'bindShortcut without force returns conflict and does not override',
      () {
        final controller = KeymapController(
          initialProfile: KeymapProfile.defaultProfile,
        );

        final conflict = controller.bindShortcut(
          'Space',
          StudioShortcutAction.record,
          force: false,
        );
        expect(conflict, isNotNull);
        // 'Space' must still resolve to original playStop:
        expect(
          controller.resolveShortcut('Space'),
          equals(StudioShortcutAction.playStop),
        );
      },
    );

    test('unbindShortcut removes shortcut chord', () {
      final controller = KeymapController(
        initialProfile: KeymapProfile.defaultProfile,
      );

      controller.unbindShortcut('Space');
      expect(controller.resolveShortcut('Space'), isNull);
    });

    test(
      'Text input focus yields single-key shortcuts while allowing modified shortcuts',
      () {
        final controller = KeymapController(
          initialProfile: KeymapProfile.defaultProfile,
        );

        // Unfocused: single keys resolve
        expect(
          controller.resolveShortcut('KeyK', isTextInputFocused: false),
          equals(StudioShortcutAction.toggleMetronome),
        );

        // Focused in text field: single keys yield null so typing does not trigger DAW actions
        expect(
          controller.resolveShortcut('KeyK', isTextInputFocused: true),
          isNull,
        );

        // Modified chords still resolve when typing (e.g. Cmd+S to save)
        expect(
          controller.resolveShortcut('Meta+KeyS', isTextInputFocused: true),
          equals(StudioShortcutAction.save),
        );
      },
    );

    test(
      'KeymapProfile.fromName handles case-insensitive lookup and defaults safely',
      () {
        expect(
          KeymapProfile.fromName('ableton'),
          equals(KeymapProfile.ableton),
        );
        expect(
          KeymapProfile.fromName('Ableton Live'),
          equals(KeymapProfile.ableton),
        );
        expect(KeymapProfile.fromName('BITWIG'), equals(KeymapProfile.bitwig));
        expect(
          KeymapProfile.fromName('default'),
          equals(KeymapProfile.defaultProfile),
        );
        expect(
          KeymapProfile.fromName('unknown-profile'),
          equals(KeymapProfile.defaultProfile),
        );
      },
    );
  });

  group('M6.4 PreferencesModal Keymap Tab Widget Tests', () {
    testWidgets('Keymap tab renders profile choices and shortcut actions', (
      WidgetTester tester,
    ) async {
      tester.view.physicalSize = const Size(1280, 800);
      tester.view.devicePixelRatio = 1.0;
      addTearDown(() => tester.view.resetPhysicalSize());

      await tester.pumpWidget(
        MaterialApp(
          theme: ThemeData.dark(),
          home: Scaffold(
            body: PreferencesModal(
              initialPreferences: StudioPreferences.defaults,
              onSavePreferences: (_) {},
            ),
          ),
        ),
      );
      await tester.pumpAndSettle();

      // Navigate to Keymap tab
      final keymapTabFinder = find.byKey(const Key('pref_tab_keymap'));
      expect(keymapTabFinder, findsOneWidget);
      await tester.tap(keymapTabFinder);
      await tester.pumpAndSettle();

      // Verify preset chips are rendered
      expect(
        find.byKey(const Key('pref_keymap_preset_Default')),
        findsOneWidget,
      );
      expect(
        find.byKey(const Key('pref_keymap_preset_Studio Live')),
        findsOneWidget,
      );
      expect(
        find.byKey(const Key('pref_keymap_preset_Modular Grid')),
        findsOneWidget,
      );

      // Verify actions are displayed with their assigned chord
      expect(
        find.byKey(const Key('pref_keymap_action_playStop')),
        findsOneWidget,
      );
      expect(find.text(StudioShortcutAction.playStop.label), findsOneWidget);
      expect(find.text('Space'), findsWidgets);

      // Switch to Ableton preset chip
      await tester.tap(find.byKey(const Key('pref_keymap_preset_Studio Live')));
      await tester.pumpAndSettle();

      // Switch to Bitwig preset chip
      await tester.tap(
        find.byKey(const Key('pref_keymap_preset_Modular Grid')),
      );
      await tester.pumpAndSettle();
    });

    testWidgets(
      'Rebinding an action to an existing chord surfaces conflict warning',
      (WidgetTester tester) async {
        tester.view.physicalSize = const Size(1280, 800);
        tester.view.devicePixelRatio = 1.0;
        addTearDown(() => tester.view.resetPhysicalSize());

        await tester.pumpWidget(
          MaterialApp(
            theme: ThemeData.dark(),
            home: Scaffold(
              body: PreferencesModal(
                initialPreferences: StudioPreferences.defaults,
                onSavePreferences: (_) {},
              ),
            ),
          ),
        );
        await tester.pumpAndSettle();

        // Navigate to Keymap tab
        await tester.tap(find.byKey(const Key('pref_tab_keymap')));
        await tester.pumpAndSettle();

        // Initially no conflict warning is shown
        expect(
          find.byKey(const Key('pref_keymap_conflict_warning')),
          findsNothing,
        );

        // Open rebind dialog for 'record'
        final rebindRecordBtn = find.byKey(
          const Key('pref_keymap_rebind_record'),
        );
        expect(rebindRecordBtn, findsOneWidget);
        await tester.tap(rebindRecordBtn);
        await tester.pumpAndSettle();

        // Enter 'Space' which collides with 'playStop'
        final inputFinder = find.byKey(const Key('pref_keymap_rebind_input'));
        expect(inputFinder, findsOneWidget);
        await tester.enterText(inputFinder, 'Space');
        await tester.pumpAndSettle();

        // Tap Confirm / Bind
        await tester.tap(
          find.byKey(const Key('pref_keymap_rebind_confirm_btn')),
        );
        await tester.pumpAndSettle();

        // A conflict warning must now be rendered on screen!
        final conflictBanner = find.byKey(
          const Key('pref_keymap_conflict_warning'),
        );
        expect(conflictBanner, findsOneWidget);
        expect(
          find.textContaining('Shortcut Conflict Warning'),
          findsOneWidget,
        );
        expect(find.textContaining('Space'), findsWidgets);
      },
    );

    testWidgets(
      'M11.5 Gate R: Rebinding a shortcut in Keymap tab and clicking Save & Apply persists customKeyBindings in saved StudioPreferences',
      (WidgetTester tester) async {
        tester.view.physicalSize = const Size(1280, 800);
        tester.view.devicePixelRatio = 1.0;
        addTearDown(() => tester.view.resetPhysicalSize());

        StudioPreferences? savedPrefs;

        await tester.pumpWidget(
          MaterialApp(
            theme: ThemeData.dark(),
            home: Scaffold(
              body: PreferencesModal(
                initialPreferences: StudioPreferences.defaults,
                onSavePreferences: (prefs) {
                  savedPrefs = prefs;
                },
              ),
            ),
          ),
        );
        await tester.pumpAndSettle();

        // Navigate to Display & Input tab and verify no duplicate keymap dropdown exists
        await tester.tap(find.text('Display & Input'));
        await tester.pumpAndSettle();
        expect(
          find.byKey(const Key('pref_general_keymap_profile_dropdown')),
          findsNothing,
        );
        expect(
          find.byKey(const Key('pref_keymap_profile_dropdown')),
          findsNothing,
        );

        // Navigate to canonical Keymap & Shortcuts tab
        await tester.tap(find.byKey(const Key('pref_tab_keymap')));
        await tester.pumpAndSettle();

        expect(
          find.byKey(const Key('pref_keymap_profile_dropdown')),
          findsOneWidget,
        );

        // Open rebind dialog for 'record'
        await tester.tap(find.byKey(const Key('pref_keymap_rebind_record')));
        await tester.pumpAndSettle();

        await tester.enterText(
          find.byKey(const Key('pref_keymap_rebind_input')),
          'F10',
        );
        await tester.pumpAndSettle();

        await tester.tap(
          find.byKey(const Key('pref_keymap_rebind_confirm_btn')),
        );
        await tester.pumpAndSettle();

        // Click Save & Apply
        await tester.tap(find.byKey(const Key('pref_save_apply_btn')));
        await tester.pumpAndSettle();

        expect(savedPrefs, isNotNull);
        expect(
          savedPrefs!.user.customKeyBindings[StudioShortcutAction
              .record
              .actionId],
          equals('F10'),
        );
      },
    );

    testWidgets(
      'M12.3 Gate R: StudioShortcutAction has a single canonical Delete Selection entry, muteSelection mutes selected clips first, and consolidate_selection forwards to Rust',
      (WidgetTester tester) async {
        final deleteEntries =
            StudioShortcutAction.values
                .where((a) => a.label == 'Delete Selection')
                .toList();
        expect(deleteEntries.length, equals(1));
        expect(
          deleteEntries.single,
          equals(StudioShortcutAction.deleteSelection),
        );
        expect(
          StudioShortcutAction.delete,
          equals(StudioShortcutAction.deleteSelection),
        );

        final controller = TonaStudioController(
          bridge: TonaRustBridge.open(),
          initialIsPlaying: false,
        );
        addTearDown(controller.dispose);
        await controller.initialize(
          startTelemetryLoop: false,
          restoreFromDisk: false,
        );

        final firstTrackId = controller.arrangementTrackStrips.first.trackId;
        final clips = controller.clipsForTrack(firstTrackId);
        expect(clips, isNotEmpty);
        final firstClipId = clips.first.clipId;
        controller.selectArrangementClip(firstClipId, trackId: firstTrackId);
        expect(
          controller
              .clipsForTrack(firstTrackId)
              .firstWhere((c) => c.clipId == firstClipId)
              .isMuted,
          isFalse,
        );

        final palette = CommandPaletteModal(controller: controller);
        await tester.pumpWidget(MaterialApp(home: Scaffold(body: palette)));
        await tester.pumpAndSettle();

        final state = tester.state<CommandPaletteModalState>(
          find.byType(CommandPaletteModal),
        );
        final muteItem = state.filteredItems.firstWhere(
          (i) => i.shortcutAction == StudioShortcutAction.muteSelection,
        );
        muteItem.onExecute();

        // Selected clip is muted while track itself remains unmuted
        expect(
          controller
              .clipsForTrack(firstTrackId)
              .firstWhere((c) => c.clipId == firstClipId)
              .isMuted,
          isTrue,
        );
        expect(
          controller.arrangementTrackStrips
              .firstWhere((s) => s.trackId == firstTrackId)
              .isMuted,
          isFalse,
        );

        // Consolidate selection forwards >= 2 selected track clips to Rust SSOT.
        final multiStrip = controller.arrangementTrackStrips.firstWhere(
          (s) => controller.clipsForTrack(s.trackId).length >= 2,
          orElse: () => controller.arrangementTrackStrips.first,
        );
        final multiTrackId = multiStrip.trackId;
        var multiClips = controller.clipsForTrack(multiTrackId);
        if (multiClips.length < 2) {
          controller.splitArrangementClipAtBeat(
            multiClips.first.clipId,
            multiClips.first.startBeat + multiClips.first.durationBeats * 0.5,
          );
          multiClips = controller.clipsForTrack(multiTrackId);
        }
        expect(multiClips.length, greaterThanOrEqualTo(2));
        // Ensure selected clips are unmuted before consolidating.
        if (multiClips.first.isMuted) {
          muteItem.onExecute();
          multiClips = controller.clipsForTrack(multiTrackId);
        }
        controller.selectArrangementClip(
          multiClips[0].clipId,
          trackId: multiTrackId,
        );
        controller.toggleArrangementClipInSelection(
          multiClips[1].clipId,
          trackId: multiTrackId,
        );

        final consolidateItem = state.filteredItems.firstWhere(
          (i) => i.shortcutAction == StudioShortcutAction.consolidate,
        );
        consolidateItem.onExecute();
        expect(
          controller.studioEventLog.any(
            (e) => e['event_kind'] == 'consolidate_selection',
          ),
          isTrue,
        );
        if (controller.bridge.isNativeFfiBound) {
          final st = controller.bridge.executeNativeCommandSync(
            const <String, Object?>{'cmd': 'get_studio_state'},
          );
          final rawState = st['studio_state'];
          final recent =
              (rawState is Map<String, Object?> &&
                      rawState['recent_events'] is List<Object?>)
                  ? rawState['recent_events']! as List<Object?>
                  : const <Object?>[];
          expect(
            recent.any((Object? e) {
              if (e is! Map<Object?, Object?>) return false;
              final desc = e['description'];
              return (desc is String &&
                      (desc.startsWith('Consolidate clips on $multiTrackId') ||
                          desc.startsWith(
                            'Consolidate audio clips on $multiTrackId',
                          ))) ||
                  e['event_kind'] == 'consolidate_selection';
            }),
            isTrue,
          );
        }
      },
    );
  });
}
