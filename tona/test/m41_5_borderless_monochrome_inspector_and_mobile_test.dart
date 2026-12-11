import 'dart:io';
import 'dart:typed_data';

import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:tona/src/core/bridge/tona_rust_bridge.dart';
import 'package:tona/src/core/constants/app_constants.dart';
import 'package:tona/src/core/icons/tona_icons.dart';
import 'package:tona/src/core/models/studio_models.dart';
import 'package:tona/src/core/protocol/studio_protocol.g.dart';
import 'package:tona/src/features/arranger/session_clip_matrix_view.dart';
import 'package:tona/src/features/editor/tona_code_editor_panel.dart';
import 'package:tona/src/features/live_arranger/live_scene_clip_launcher_grid.dart';
import 'package:tona/src/features/preferences/preferences_modal.dart';
import 'package:tona/src/features/preferences/theme_manager.dart';
import 'package:tona/src/features/studio/docking_layout_engine.dart'
    show RightDockTab;
import 'package:tona/src/features/studio/live_studio_app_shell.dart';
import 'package:tona/src/features/studio/mobile_pad_performance_view.dart';
import 'package:tona/src/features/visualizers_and_collab/visualizers_collab_and_agent_panel.dart';

import 'test_font_loader.dart';

const String _kM415StudioScript = '''
bpm: 126
root: C3
scale: #minor

kick = Drum()
sub = Sub(cutoff: 420hz, res: 0.25)
  .eq(low_freq: 110hz, low_gain: 2.0db, peak1_freq: 950hz, peak1_gain: -1.5db, high_freq: 7200hz, high_gain: 1.2db)
  .compress(thresh: -18db, ratio: 4.0)
lead = PolySynth(waveform: #saw, cutoff: 1800hz, res: 0.30)
  .reverb(room_size: 0.55, pre_delay: 18ms, mix: 0.28)
chop = Sample("cyber_synth_chop.wav", slices: 8)
pad = PolySynth(waveform: #triangle, cutoff: 1200hz)
hat = Drum()
snare = Drum()

#intro 4bars {
    kick  [X _ _ _  X _ _ _  X _ _ _  X _ _ _]
    hat   [_ x _ x  _ x _ x  _ x _ x  _ x _ x]
    snare [_ _ _ _  X _ _ _  _ _ _ _  X _ _ _]
    sub   [C2 _ _ C2  Eb2 _ F2 _  C2 _ _ C2  G1 _ Bb1 _]
    lead  [C4 Eb4 G4 Bb4  C5 _ G4 _  F4 Ab4 C5 _  G4 _ Eb4 _]
    pad   [[C3 Eb3 G3] _ _ _  [F3 Ab3 C4] _ _ _]
}

#drop 4bars {
    kick  [X _ _ _  X _ _ _  X _ _ _  X _ _ _]
    snare [_ _ _ _  X _ _ _  _ _ _ _  X _ _ _]
    hat   [x x x x  x x x x  x x x x  x x x x]
    sub   [C2 C2 _ Eb2  F2 _ G2 _  C2 C2 _ Bb1  Ab1 _ G1 _]
    lead  [C5 _ Bb4 G4  F4 G4 Eb4 _  C5 _ D5 Eb5  Bb4 _ G4 _]
    pad   [[C3 G3 C4] _ _ _  [Ab2 Eb3 Ab3] _ _ _]
}

song {
    #intro
    #drop
}
''';

Future<void> _settleUi(WidgetTester tester) async {
  await tester.pump();
  await tester.pump(const Duration(milliseconds: 360));
  await tester.pump(const Duration(milliseconds: 60));
}

Future<void> _configureViewport(WidgetTester tester, Size size) async {
  await tester.binding.setSurfaceSize(size);
  tester.view.physicalSize = size;
  tester.view.devicePixelRatio = 1.0;
  addTearDown(() async {
    await tester.binding.setSurfaceSize(null);
    tester.view.resetPhysicalSize();
    tester.view.resetDevicePixelRatio();
  });
}

Future<TonaStudioController> _createController(
  String tag, {
  String script = _kM415StudioScript,
}) async {
  final dir = Directory.systemTemp.createTempSync('tona_m41_5_${tag}_');
  addTearDown(() {
    if (dir.existsSync()) {
      dir.deleteSync(recursive: true);
    }
  });
  final controller = TonaStudioController(
    bridge: TonaRustBridge.open(storageDirPath: dir.path),
    initialIsPlaying: false,
    initialScript: script,
  );
  addTearDown(controller.dispose);
  await controller.initialize(
    startTelemetryLoop: false,
    restoreFromDisk: false,
  );
  controller.loadScript(script, quantized: false);
  return controller;
}

BoxDecoration? _boxDeco(WidgetTester tester, Key key) {
  final finder = find.byKey(key);
  expect(finder, findsOneWidget, reason: 'Expected Container with key $key');
  return tester.widget<Container>(finder).decoration as BoxDecoration?;
}

bool _isBorderlessBox(BoxDecoration? deco) {
  if (deco == null || deco.border == null) return true;
  final b = deco.border;
  if (b is Border) {
    return b.top.color.a == 0.0 &&
        b.bottom.color.a == 0.0 &&
        b.left.color.a == 0.0 &&
        b.right.color.a == 0.0;
  }
  return false;
}

void _expectNoBorder(WidgetTester t, String k) =>
    expect(_isBorderlessBox(_boxDeco(t, Key(k))), isTrue);

Future<void> _expectBorderlessCompletion(WidgetTester t) async {
  final btn = find.byKey(const Key('editor_completions_toggle_button'));
  const badgeKey = 'touch_completion_badge_song';
  final toggled =
      find.byKey(const Key(badgeKey)).evaluate().isEmpty &&
      btn.evaluate().isNotEmpty;
  if (toggled) {
    await t.tap(btn);
    await _settleUi(t);
  }
  _expectNoBorder(t, badgeKey);
  if (toggled) {
    await t.tap(btn);
    await _settleUi(t);
  }
}

bool _isBorderlessInput(InputDecoration? deco) {
  if (deco == null) return true;
  for (final InputBorder? ib in <InputBorder?>[
    deco.border,
    deco.enabledBorder,
  ]) {
    if (ib == null || ib == InputBorder.none) continue;
    if (ib is OutlineInputBorder) {
      if (ib.borderSide != BorderSide.none && ib.borderSide.color.a > 0.0) {
        return false;
      }
    }
  }
  return true;
}

Widget _themedModalHost(TonaStudioController controller, Widget child) =>
    MaterialApp(
      home: Scaffold(
        body: StudioThemeScope(
          theme: controller.themeManager.theme,
          themeManager: controller.themeManager,
          child: child,
        ),
      ),
    );

void main() {
  setUpAll(() async {
    TestWidgetsFlutterBinding.ensureInitialized();
    await loadRealTestFonts();
  });

  group(
    'M41.5 — Borderless Decluttering, Monochrome Idle Chrome, Unclipped Views & Right Inspector',
    () {
      testWidgets(
        '1. [P1-5] Borderless inputs/pills, monochrome idle chrome, un-nested AI diff, human tool labels, Share & Collaborate, & .vibe/.als import in Dark & Daylight',
        (WidgetTester tester) async {
          await _configureViewport(tester, const Size(1440, 900));
          final controller = await _createController('modals_and_panels');

          expect(
            formatAgentToolTraceLabel(
              'apply_span_patch',
              '{"start_byte":12,"end_byte":40}',
            ),
            equals('Edited pattern'),
          );
          expect(
            formatAgentToolTraceLabel('get_arrangement_and_mix_summary'),
            equals('Checked mix headroom'),
          );
          expect(
            formatAgentToolTraceLabel('listen_workspace_audio'),
            equals('Listened to mix'),
          );

          for (final mode in const <StudioThemeMode>[
            StudioThemeMode.nordicObsidian,
            StudioThemeMode.abletonLight,
          ]) {
            controller.setTheme(mode);
            await _settleUi(tester);
            final theme = mode.themeData;

            // 1A. CommandPaletteModal: borderless search/clear, monochrome search icon & unselected row shortcut badges, concise subtitles.
            await tester.pumpWidget(
              _themedModalHost(
                controller,
                CommandPaletteModal(controller: controller),
              ),
            );
            await _settleUi(tester);

            final paletteField = tester.widget<TextField>(
              find.byKey(const Key('command_palette_search_field')),
            );
            expect(
              _isBorderlessInput(paletteField.decoration),
              isTrue,
              reason:
                  'CommandPalette search input must be borderless (${mode.name})',
            );
            final searchIcon = tester.widget<TonaSvgIcon>(
              find.descendant(
                of: find.byKey(const Key('command_palette_search_icon_badge')),
                matching: find.byType(TonaSvgIcon),
              ),
            );
            expect(searchIcon.color, equals(theme.secondaryText));

            // Selected row 0 vs unselected row 1 shortcut badges
            final unselectedBadge = find.byKey(
              const Key('command_palette_shortcut_badge_action_stopAndReturn'),
            );
            expect(unselectedBadge, findsOneWidget);
            final unselectedBadgeText = tester.widget<Text>(
              find.descendant(of: unselectedBadge, matching: find.byType(Text)),
            );
            expect(
              unselectedBadgeText.style?.color,
              equals(theme.secondaryText),
            );

            final stopSub = tester.widget<Text>(
              find.descendant(
                of: find.byKey(
                  const Key('command_palette_subtitle_badge_action_playStop'),
                ),
                matching: find.byType(Text),
              ),
            );
            expect(stopSub.data, isNot(contains('Shortcut')));

            await tester.enterText(
              find.byKey(const Key('command_palette_search_field')),
              'Piano',
            );
            await _settleUi(tester);
            _expectNoBorder(tester, 'command_palette_clear_search_btn');

            // 1B. PresetBrowserDialog & DevicePresetBrowserDialog: borderless search, Load, Save as Preset..., Close, & monochrome icon.
            await tester.pumpWidget(
              _themedModalHost(
                controller,
                PresetBrowserDialog(controller: controller),
              ),
            );
            await _settleUi(tester);
            final presetSearch = tester.widget<TextField>(
              find.byKey(const Key('input_factory_preset_search')),
            );
            expect(_isBorderlessInput(presetSearch.decoration), isTrue);
            final presetTitleIcon = tester.widget<TonaSvgIcon>(
              find.descendant(
                of: find.byKey(const Key('preset_browser_title_badge')),
                matching: find.byType(TonaSvgIcon),
              ),
            );
            expect(presetTitleIcon.color, equals(theme.secondaryText));
            final closeContainer = tester.widget<Container>(
              find.descendant(
                of: find.byKey(const Key('preset_browser_close_button')),
                matching: find.byType(Container),
              ),
            );
            expect(
              _isBorderlessBox(closeContainer.decoration as BoxDecoration?),
              isTrue,
            );

            await tester.pumpWidget(
              _themedModalHost(
                controller,
                const DevicePresetBrowserDialog(deviceType: 'PolySynth'),
              ),
            );
            await _settleUi(tester);
            final savePresetBtn = tester.widget<ElevatedButton>(
              find.byKey(const Key('btn_save_preset')),
            );
            final saveShape =
                savePresetBtn.style?.shape?.resolve(const <WidgetState>{})
                    as RoundedRectangleBorder?;
            expect(saveShape?.side ?? BorderSide.none, equals(BorderSide.none));

            // 1C. CollabSessionDialog: 'Share & Collaborate', monochrome hub icon, borderless fields/buttons/idle Copy Link.
            controller.collab.setSessionHash('m415rawsession99');
            await tester.pumpWidget(
              _themedModalHost(
                controller,
                CollabSessionDialog(controller: controller),
              ),
            );
            await _settleUi(tester);
            expect(find.text('Share & Collaborate'), findsOneWidget);
            expect(find.textContaining('Session ('), findsNothing);
            final hubIcon = tester.widget<TonaSvgIcon>(
              find.descendant(
                of: find.byKey(const Key('collab_dialog_title_badge')),
                matching: find.byType(TonaSvgIcon),
              ),
            );
            expect(hubIcon.color, equals(theme.secondaryText));
            final joinField = tester.widget<TextField>(
              find.byKey(const Key('collab_join_hash_field')),
            );
            expect(_isBorderlessInput(joinField.decoration), isTrue);
            _expectNoBorder(tester, 'collab_copy_deeplink_badge');

            // 1D. ProjectManagerDialog: borderless inputs & .tona / .als bundle import action.
            final exportedTonaBytes = await controller.exportTonaBundleV3();
            expect(exportedTonaBytes, isNotEmpty);
            bool providerCalled = false;
            await tester.pumpWidget(
              _themedModalHost(
                controller,
                ProjectManagerDialog(
                  controller: controller,
                  importBundleFileProvider: () async {
                    providerCalled = true;
                    return PickedStudioFile(
                      name: 'demo_bundle.tona',
                      bytes: Uint8List.fromList(exportedTonaBytes),
                    );
                  },
                ),
              ),
            );
            await _settleUi(tester);
            await tester.tap(
              find.byKey(const Key('project_manager_toggle_import')),
            );
            await _settleUi(tester);
            final importBundleBtn = find.byKey(
              const Key('project_manager_import_bundle_btn'),
            );
            expect(importBundleBtn, findsOneWidget);
            await tester.tap(importBundleBtn);
            await _settleUi(tester);
            expect(providerCalled, isTrue);
            expect(find.text('Imported .tona Bundle'), findsOneWidget);

            // 1E. AiCoProducerDrawer: hidden duplicate header when showHeaderRow=false, un-nested ProposedAgentDiffCard, human tool trace.
            final turn = controller.aiChat.beginStreamingAgentTurn(
              'Tighten sub bass pattern',
              requestId: 'req_m41_5_${mode.name}',
            );
            controller.aiChat.ingestAgentStreamEnvelope(
              ServerEnvelopeAgentStream(
                requestId: turn.requestId,
                chunk:
                    '{"kind":"tool_call","tool_name":"apply_span_patch","arguments_json":"{\\"start_byte\\":0}"}',
                isDone: false,
              ),
            );
            controller.aiChat.ingestAgentStreamEnvelope(
              ServerEnvelopeAgentStream(
                requestId: turn.requestId,
                chunk:
                    '{"kind":"proposed_patch","proposed_code":"bpm: 128\\nkick = Drum()\\n"}',
                isDone: false,
              ),
            );

            await tester.pumpWidget(
              _themedModalHost(
                controller,
                SizedBox(
                  width: 340.0,
                  height: 640.0,
                  child: LiveStudioRightInspector(
                    controller: controller,
                    width: 340.0,
                    initialTab: RightDockTab.ai,
                  ),
                ),
              ),
            );
            await _settleUi(tester);
            expect(
              find.byKey(const Key('ai_coproducer_header_badge')),
              findsNothing,
              reason:
                  'Right Dock AI tab must never stack a duplicate AI Co-Producer header',
            );
            expect(
              _isBorderlessBox(
                _boxDeco(tester, const Key('agent_streaming_turn_card')),
              ),
              isTrue,
            );
            expect(find.byType(ProposedAgentDiffCard), findsOneWidget);
            expect(
              find.descendant(
                of: find.byKey(const Key('agent_streaming_turn_card')),
                matching: find.byType(ProposedAgentDiffCard),
              ),
              findsNothing,
              reason:
                  'ProposedAgentDiffCard must be a sibling below agent_streaming_turn_card (no card-in-card nesting)',
            );
            expect(find.text('Edited pattern'), findsOneWidget);
            expect(find.textContaining('apply_span_patch'), findsNothing);
            final aiPrompt = tester.widget<TextField>(
              find.byKey(AppConstants.coProducerPromptFieldKey),
            );
            expect(_isBorderlessInput(aiPrompt.decoration), isTrue);
            controller.aiChat.cancelActiveAgentTurn();

            // 1F. SessionClipMatrixView, LiveSceneClipLauncherGrid & TonaVideoStageDeckPanel borderless/monochrome idle chrome.
            await tester.pumpWidget(
              _themedModalHost(
                controller,
                SizedBox(
                  width: 1100.0,
                  height: 480.0,
                  child: SessionClipMatrixView(controller: controller),
                ),
              ),
            );
            await _settleUi(tester);
            expect(
              _isBorderlessBox(
                _boxDeco(tester, const Key('session_clip_matrix_view')),
              ),
              isTrue,
            );
            expect(
              _isBorderlessBox(
                _boxDeco(tester, const Key('session_quantize_pill_box_none')),
              ),
              isTrue,
            );
            expect(
              _isBorderlessBox(
                _boxDeco(tester, const Key('session_follow_pill_box_random')),
              ),
              isTrue,
            );

            await tester.pumpWidget(
              _themedModalHost(
                controller,
                SizedBox(
                  width: 1100.0,
                  height: 480.0,
                  child: LiveSceneClipLauncherGrid(controller: controller),
                ),
              ),
            );
            await _settleUi(tester);
            expect(
              _isBorderlessBox(
                _boxDeco(tester, const Key('live_launcher_add_scene_badge')),
              ),
              isTrue,
            );
            expect(
              _isBorderlessBox(
                _boxDeco(tester, const Key('live_back_to_arrangement_badge')),
              ),
              isTrue,
            );

            controller.setVisualizerDeckExpanded(true);
            await tester.pumpWidget(
              _themedModalHost(
                controller,
                SizedBox(
                  width: 1000.0,
                  height: 480.0,
                  child: TonaVideoStageDeckPanel(controller: controller),
                ),
              ),
            );
            await _settleUi(tester);
            expect(
              _isBorderlessBox(
                _boxDeco(tester, const Key('tona_video_stage_deck_panel')),
              ),
              isTrue,
            );
            expect(
              _isBorderlessBox(
                _boxDeco(tester, const Key('visualizer_deck_collapse_badge')),
              ),
              isTrue,
            );
            expect(
              _isBorderlessBox(
                _boxDeco(
                  tester,
                  const Key('video_preset_badge_lotus_zen_garden'),
                ),
              ),
              isTrue,
            );
          }
        },
      );

      testWidgets(
        '2. [VF-4 & P1-5] VibeCodeEditor >= 22 lines at 1440x900 & >= 20 at 1280x720, unclipped SamplerChop sliders, & unclipped Preferences Shortcuts in Dark & Daylight',
        (WidgetTester tester) async {
          final controller = await _createController('desktop_unclipped');

          for (final (Size vp, double minCodeLines) in const <(Size, double)>[
            (Size(1440, 900), 22.0),
            (Size(1280, 720), 20.0),
          ]) {
            await _configureViewport(tester, vp);
            await tester.pumpWidget(
              TonaLiveStudioApp(
                controller: controller,
                initialShowCodeEditor: false,
              ),
            );
            await _settleUi(tester);
            expect(tester.takeException(), isNull);

            for (final mode in const <StudioThemeMode>[
              StudioThemeMode.nordicObsidian,
              StudioThemeMode.abletonLight,
            ]) {
              controller.setTheme(mode);
              await _settleUi(tester);
              expect(tester.takeException(), isNull);
              final theme = mode.themeData;

              // Code Editor visible lines & borderless chrome
              await tester.tap(find.byKey(const Key('view_switcher_code')));
              await _settleUi(tester);
              expect(tester.takeException(), isNull);
              final editableFinder = find.descendant(
                of: find.byType(TonaCodeEditorPanel),
                matching: find.byType(EditableText),
              );
              final editable = tester.widget<EditableText>(editableFinder);
              final editableRect = tester.getRect(editableFinder);
              final lineH =
                  (editable.style.fontSize ?? 13.5) *
                  (editable.style.height ?? 1.36);
              final visibleLines = editableRect.height / lineH;
              expect(
                visibleLines,
                greaterThanOrEqualTo(minCodeLines),
                reason:
                    'Expected >= $minCodeLines visible code lines at $vp (${mode.name}), got ${visibleLines.toStringAsFixed(2)}',
              );
              _expectNoBorder(tester, 'editor_add_track_file_btn');
              if (vp.height > 740.0) await _expectBorderlessCompletion(tester);

              // Return to Arrange and open SamplerChop in Bottom Detail Tray -> all 7 trim/filter sliders fit 100% unclipped!
              await tester.tap(find.byKey(const Key('view_switcher_arrange')));
              await _settleUi(tester);
              controller.selectInstrument('chop');
              await tester.tap(find.byKey(BottomDetailTrayKeys.tabAudio));
              await _settleUi(tester);
              expect(tester.takeException(), isNull);

              final trayRect = tester.getRect(
                find.byKey(BottomDetailTrayKeys.root),
              );
              expect(
                _isBorderlessBox(
                  _boxDeco(tester, const Key('sampler_slice_to_drums_btn')),
                ),
                isTrue,
              );
              expect(
                _isBorderlessBox(
                  _boxDeco(tester, const Key('sampler_filter_mode_hpf')),
                ),
                isTrue,
              );
              final samplerTitleIcon = tester.widget<TonaSvgIcon>(
                find.descendant(
                  of: find.byKey(const Key('sampler_toolbar_title_badge')),
                  matching: find.byType(TonaSvgIcon),
                ),
              );
              expect(samplerTitleIcon.color, equals(theme.secondaryText));

              for (final Key sliderKey in const <Key>[
                Key('sampler_start_trim_slider'),
                Key('sampler_end_trim_slider'),
                Key('sampler_fade_in_slider'),
                Key('sampler_fade_out_slider'),
                Key('sampler_pitch_slider'),
                Key('sampler_cutoff_slider'),
                Key('sampler_resonance_slider'),
              ]) {
                final sFinder = find.byKey(sliderKey);
                expect(
                  sFinder,
                  findsOneWidget,
                  reason: 'Missing $sliderKey at $vp',
                );
                final sRect = tester.getRect(sFinder);
                expect(
                  sRect.bottom,
                  lessThanOrEqualTo(trayRect.bottom + 0.5),
                  reason:
                      '$sliderKey chopped below BottomDetailTray at $vp ($sRect vs $trayRect)',
                );
              }
            }
          }

          // Preferences -> Shortcuts: monochrome headers, borderless controls, no 'VS' badge, & unclipped Paste Clipboard row!
          await _configureViewport(tester, const Size(1440, 900));
          for (final mode in const <StudioThemeMode>[
            StudioThemeMode.nordicObsidian,
            StudioThemeMode.abletonLight,
          ]) {
            controller.setTheme(mode);
            await _settleUi(tester);
            final theme = mode.themeData;
            await tester.pumpWidget(
              _themedModalHost(
                controller,
                PreferencesModal(
                  key: ValueKey<StudioThemeMode>(mode),
                  initialPreferences: controller.preferences,
                  onSavePreferences: controller.updatePreferences,
                  controller: controller,
                  initialTabName: 'keymap',
                ),
              ),
            );
            await _settleUi(tester);
            expect(tester.takeException(), isNull);

            final brandMark = tester.widget<TonaBrandMark>(
              find.descendant(
                of: find.byKey(const Key('pref_modal_brand_mark')),
                matching: find.byType(TonaBrandMark),
              ),
            );
            expect(brandMark.badgeLabel, isNull);

            final sectionHeaderTxt = tester.widget<Text>(
              find.text('DAW Keymap Profiles & Shortcut Bindings'),
            );
            expect(sectionHeaderTxt.style?.color, equals(theme.secondaryText));
            expect(
              _isBorderlessBox(
                _boxDeco(tester, const Key('pref_keymap_rebind_paste')),
              ),
              isTrue,
            );

            final listFinder =
                find
                    .descendant(
                      of: find.byKey(const Key('preferences_modal_card')),
                      matching: find.byType(ListView),
                    )
                    .last;
            final listRect = tester.getRect(listFinder);
            final pasteLabelRect = tester.getRect(
              find.byKey(const Key('pref_keymap_label_badge_paste')),
            );
            expect(
              pasteLabelRect.bottom,
              lessThanOrEqualTo(listRect.bottom),
              reason:
                  'Paste Clipboard row sliced horizontally at Shortcuts viewport bottom (${mode.name})',
            );
          }
        },
      );

      testWidgets(
        '3. [P1-2 & VF-4] Mobile 390x844 unclipped Note-Repeat [1/32] (>= 40x40), Export -> ExportStudioModal, More -> Projects, deduplicated Device Drawer, & live Multitouch Fader sync',
        (WidgetTester tester) async {
          final controller = await _createController('mobile_390_m41_5');

          // 3A. Multitouch Gesture Faders live-sync on initState, toggle, Cancel restore, and Save & Apply.
          TactileLogFader.activeDefaultEnableTouchGestures = true;
          await _configureViewport(tester, const Size(1440, 900));
          await tester.pumpWidget(
            _themedModalHost(
              controller,
              PreferencesModal(
                initialPreferences: controller.preferences.copyWith(
                  display: controller.preferences.display.copyWith(
                    enableTouchGestures: false,
                  ),
                ),
                onSavePreferences: controller.updatePreferences,
                controller: controller,
                initialTabName: 'display',
              ),
            ),
          );
          await _settleUi(tester);
          expect(
            TactileLogFader.activeDefaultEnableTouchGestures,
            isFalse,
            reason: 'initState must sync activeDefaultEnableTouchGestures',
          );
          await tester.tap(
            find.byKey(const Key('pref_switch_Multitouch Gesture Faders')),
          );
          await _settleUi(tester);
          expect(
            TactileLogFader.activeDefaultEnableTouchGestures,
            isTrue,
            reason:
                'Switch toggle must live-sync activeDefaultEnableTouchGestures',
          );
          await tester.tap(find.byKey(const Key('pref_cancel_btn')));
          await _settleUi(tester);
          expect(
            TactileLogFader.activeDefaultEnableTouchGestures,
            isFalse,
            reason: 'Cancel must restore _initialEnableTouchGestures',
          );
          TactileLogFader.activeDefaultEnableTouchGestures = true;

          // 3B. Mounted 390x844 Mobile Studio in Dark & Daylight.
          await _configureViewport(tester, const Size(390, 844));
          await tester.pumpWidget(
            TonaLiveStudioApp(
              controller: controller,
              initialShowCodeEditor: false,
            ),
          );
          await _settleUi(tester);
          expect(tester.takeException(), isNull);

          for (final mode in const <StudioThemeMode>[
            StudioThemeMode.nordicObsidian,
            StudioThemeMode.abletonLight,
          ]) {
            controller.setTheme(mode);
            await _settleUi(tester);
            expect(tester.takeException(), isNull);
            final theme = mode.themeData;

            final mobileBrand = tester.widget<TonaBrandMark>(
              find.byKey(const Key('mobile_app_bar_tona_brand_mark')),
            );
            expect(mobileBrand.badgeLabel, isNull);

            for (final String idlePill in const <String>[
              'Sample',
              'Export',
              'Code',
              'More',
            ]) {
              expect(
                _isBorderlessBox(
                  _boxDeco(tester, Key('mobile_app_bar_pill_box_$idlePill')),
                ),
                isTrue,
                reason:
                    'Mobile AppBar $idlePill pill must be borderless at rest',
              );
            }

            // Live Pads Note-Repeat strip: all 6 rates (including [1/32]) >= 40x40 and 100% unclipped inside 390px!
            await tester.tap(find.byKey(const Key('compact_thumb_tab_pads')));
            await _settleUi(tester);
            for (final rate in RollRepeatRate.values.take(6)) {
              final rf = find.byKey(Key('mobile_pad_roll_${rate.name}'));
              expect(rf, findsOneWidget);
              final rect = tester.getRect(rf);
              expect(rect.width, greaterThanOrEqualTo(40.0));
              expect(rect.height, greaterThanOrEqualTo(40.0));
              expect(
                rect.left,
                greaterThanOrEqualTo(0.0),
                reason: 'mobile_pad_roll_${rate.name} clipped left',
              );
              expect(
                rect.right,
                lessThanOrEqualTo(390.0),
                reason:
                    'mobile_pad_roll_${rate.name} ([${rate.label}]) clipped right at 390px (${rect.right})',
              );
            }

            // Mobile Export button opens ExportStudioModal (never PreferencesModal!)
            await tester.tap(
              find.byKey(const Key('mobile_app_bar_export_button')),
            );
            await _settleUi(tester);
            expect(find.byType(ExportStudioModal), findsOneWidget);
            expect(find.byType(PreferencesModal), findsNothing);
            Navigator.of(tester.element(find.byType(ExportStudioModal))).pop();
            await _settleUi(tester);

            // Mobile More sheet exposes Projects -> ProjectManagerDialog
            await tester.tap(
              find.byKey(const Key('mobile_app_bar_more_button')),
            );
            await _settleUi(tester);
            final projectsItem = find.byKey(
              const Key('mobile_more_sheet_projects'),
            );
            expect(projectsItem, findsOneWidget);
            await tester.tap(projectsItem);
            await _settleUi(tester);
            expect(find.byType(ProjectManagerDialog), findsOneWidget);
            await tester.tap(
              find.byKey(const Key('project_manager_close_btn')),
            );
            await _settleUi(tester);

            // Mobile Device Drawer on 'lead' (PolySynth + Reverb): monochrome icon, NO duplicate fallback card, <= 1 of each knob!
            controller.selectInstrument('lead');
            await tester.tap(
              find.byKey(const Key('mobile_open_device_rack_btn')),
            );
            await _settleUi(tester);
            final drawerHeaderIcon = tester.widget<TonaSvgIcon>(
              find.descendant(
                of: find.byKey(const Key('mobile_device_drawer_title_badge')),
                matching: find.byType(TonaSvgIcon),
              ),
            );
            expect(drawerHeaderIcon.color, equals(theme.secondaryText));
            expect(
              find.byKey(const Key('mobile_hardware_synth_rack_card')),
              findsNothing,
              reason:
                  'Fallback _buildHardwareSynthRackCard must NOT duplicate controls when devices already have synth/filter params',
            );
            expect(
              find.byKey(const Key('mobile_drawer_cutoff_knob')),
              findsOneWidget,
            );
            expect(
              find.byKey(const Key('mobile_drawer_resonance_knob')),
              findsOneWidget,
            );
            expect(
              find.byKey(const Key('mobile_drawer_drive_knob')),
              findsOneWidget,
            );
            expect(
              find.byKey(const Key('mobile_drawer_reverb_knob')),
              findsOneWidget,
            );
            // Close drawer via backdrop tap.
            await tester.tapAt(const Offset(195, 100));
            await _settleUi(tester);
          }
        },
      );

      testWidgets(
        '4. [P1-4] Right Inspector monochrome static info cells, [-60, +6] dB volume range (-inf dB), & real AudioEnginePreferences trackInputRoutes binding',
        (WidgetTester tester) async {
          await _configureViewport(tester, const Size(1440, 900));
          final controller = await _createController('right_inspector_m41_5');
          controller.selectInstrument('lead');
          controller.updateTrackVolume('lead', -48.0);

          await tester.pumpWidget(
            TonaLiveStudioApp(
              controller: controller,
              initialShowCodeEditor: false,
            ),
          );
          await _settleUi(tester);

          if (controller.dockingEngine.isRightCollapsed) {
            await tester.tap(
              find.byKey(const Key('top_bar_toggle_inspector_button')),
            );
            await _settleUi(tester);
          }
          await tester.tap(find.byKey(RightDockKeys.tabInspector));
          await _settleUi(tester);
          await tester.tap(find.byKey(RightDockKeys.contextTabTrack));
          await _settleUi(tester);

          for (final mode in const <StudioThemeMode>[
            StudioThemeMode.nordicObsidian,
            StudioThemeMode.abletonLight,
          ]) {
            controller.setTheme(mode);
            await _settleUi(tester);
            final theme = mode.themeData;

            // Verify Volume slider uses [-60.0, +6.0] dB and preserves -48.0 dB without clamping to -36.0 dB!
            final sliderWidget = tester.widget<Slider>(
              find.byKey(const Key('inspector_track_volume_slider')),
            );
            expect(sliderWidget.min, equals(-60.0));
            expect(sliderWidget.max, equals(6.0));
            expect(sliderWidget.value, closeTo(-48.0, 0.2));
            expect(find.text('-48.0 dB'), findsWidgets);

            controller.updateTrackVolume('lead', -60.0);
            await _settleUi(tester);
            expect(find.text('-inf dB'), findsWidgets);
            controller.updateTrackVolume('lead', -48.0);
            await _settleUi(tester);

            // Real In Routing bound to preferences.audio.availableInputRoutes / trackInputRoutes
            final inRoutingFinder = find.byKey(
              const Key('inspector_track_input_routing'),
            );
            expect(inRoutingFinder, findsOneWidget);
            expect(
              _isBorderlessBox(
                _boxDeco(tester, const Key('inspector_track_input_routing')),
              ),
              isTrue,
            );

            final expectedInitial =
                (controller.preferences.audio.trackInputRoutes['lead'] ??
                        controller.preferences.audio.inputRoute)
                    .displayLabel;
            expect(
              find.descendant(
                of: inRoutingFinder,
                matching: find.text(expectedInitial),
              ),
              findsOneWidget,
            );

            await tester.tap(inRoutingFinder);
            await _settleUi(tester);
            final routedAfterTap =
                controller.preferences.audio.trackInputRoutes['lead'];
            expect(routedAfterTap, isNotNull);
            expect(routedAfterTap!.shortSpec, equals('3/4'));
            expect(
              find.descendant(
                of: inRoutingFinder,
                matching: find.text('Stereo 3/4'),
              ),
              findsOneWidget,
            );

            // Reset to Stereo 1/2 for next theme pass via double-tap
            await tester.tap(inRoutingFinder);
            await tester.pump(const Duration(milliseconds: 40));
            await tester.tap(inRoutingFinder);
            await _settleUi(tester);
            expect(
              controller.preferences.audio.trackInputRoutes.containsKey('lead'),
              isFalse,
            );

            // Note context static info cells are monochrome & borderless
            await tester.tap(find.byKey(RightDockKeys.contextTabNote));
            await _settleUi(tester);
            final noteCountTxt = tester.widget<Text>(
              find.descendant(
                of: find.byKey(const Key('inspector_note_count')),
                matching: find.byType(Text),
              ),
            );
            expect(noteCountTxt.style?.color, equals(theme.secondaryText));
            final rangeValTxt = tester.widget<Text>(
              find.descendant(
                of: find.byKey(const Key('inspector_info_value_badge_Range')),
                matching: find.byType(Text),
              ),
            );
            expect(rangeValTxt.style?.color, equals(theme.secondaryText));

            await tester.tap(find.byKey(RightDockKeys.contextTabTrack));
            await _settleUi(tester);
          }
        },
      );

      testWidgets(
        '5. [B1 & B2 Gate R] Right Dock at 320px default & 300px min width switches Clip/Track/Note/Project/Code/AI/History with 0 RenderFlex overflow and borderless/monochrome idle chrome',
        (WidgetTester tester) async {
          await _configureViewport(tester, const Size(1440, 900));
          final controller = await _createController(
            'right_dock_300px_zero_overflow',
            script: AppConstants.defaultStarterScript,
          );
          controller.arranger.insertClipBlock(
            const ArrangementClipBlock(
              clipId: 'starter_audio_clip',
              trackId: 'lead',
              label: 'amen_loop.wav',
              startBeat: 0.0,
              lengthBeats: 8.0,
              fadeInBeats: 0.5,
              fadeOutBeats: 0.5,
              isAudioClip: true,
            ),
          );
          controller.selectArrangementClip(
            'starter_audio_clip',
            trackId: 'lead',
          );

          await tester.pumpWidget(
            TonaLiveStudioApp(
              controller: controller,
              initialShowCodeEditor: false,
            ),
          );
          await _settleUi(tester);
          expect(tester.takeException(), isNull);

          controller.dockingEngine.openRightDock(RightDockTab.inspector);
          await _settleUi(tester);
          expect(tester.takeException(), isNull);

          for (final double dockWidth in const <double>[320.0, 300.0, 280.0]) {
            controller.dockingEngine.resizeRightZone(dockWidth);
            await _settleUi(tester);
            expect(
              tester.getSize(find.byKey(RightDockKeys.root)).width,
              closeTo(dockWidth, 1.0),
            );
            expect(tester.takeException(), isNull);

            // Inspect -> Clip (valid Smooth/Linear/Exp fade curves wrap cleanly with 0 overflow, no invalid #log)
            await tester.tap(find.byKey(RightDockKeys.tabInspector));
            await _settleUi(tester);
            await tester.tap(find.byKey(RightDockKeys.contextTabClip));
            await _settleUi(tester);
            expect(tester.takeException(), isNull);
            expect(
              find.byKey(const Key('inspector_clip_fade_curve_smooth')),
              findsOneWidget,
            );
            expect(
              find.byKey(const Key('inspector_clip_fade_curve_lin')),
              findsOneWidget,
            );
            expect(
              find.byKey(const Key('inspector_clip_fade_curve_exp')),
              findsOneWidget,
            );
            expect(
              find.byKey(const Key('inspector_clip_fade_curve_log')),
              findsNothing,
            );

            // Rename clip AlertDialog is borderless
            await tester.tap(
              find.byKey(const Key('inspector_clip_name_badge')),
            );
            await _settleUi(tester);
            final renameDlg = tester.widget<AlertDialog>(
              find.byType(AlertDialog),
            );
            expect(
              (renameDlg.shape! as RoundedRectangleBorder).side,
              equals(BorderSide.none),
            );
            final renameInput = tester.widget<TextField>(
              find.byKey(const Key('inspector_rename_dialog_input')),
            );
            expect(_isBorderlessInput(renameInput.decoration), isTrue);
            Navigator.of(tester.element(find.byType(AlertDialog))).pop(false);
            await _settleUi(tester);

            // Inspect -> Track, Note (borderless transpose & unselected lock chips), Project (monochrome Meter & Root & Key)
            await tester.tap(find.byKey(RightDockKeys.contextTabTrack));
            await _settleUi(tester);
            expect(tester.takeException(), isNull);

            await tester.tap(find.byKey(RightDockKeys.contextTabNote));
            await _settleUi(tester);
            expect(tester.takeException(), isNull);
            final transposeBox = tester.widget<Container>(
              find.descendant(
                of: find.byKey(const Key('inspector_note_transpose_plus_1')),
                matching: find.byType(Container),
              ),
            );
            expect(
              _isBorderlessBox(transposeBox.decoration as BoxDecoration?),
              isTrue,
            );
            final lockBox = tester.widget<Container>(
              find.descendant(
                of: find.byKey(const Key('inspector_note_lock_filter')),
                matching: find.byType(Container),
              ),
            );
            expect(
              _isBorderlessBox(lockBox.decoration as BoxDecoration?),
              isTrue,
            );

            await tester.tap(find.byKey(RightDockKeys.contextTabProject));
            await _settleUi(tester);
            expect(tester.takeException(), isNull);
            final theme = controller.themeManager.theme;
            for (final String projLbl in const <String>[
              'Meter',
              'Root & Key',
            ]) {
              final valTxt = tester.widget<Text>(
                find.descendant(
                  of: find.byKey(Key('inspector_info_value_badge_$projLbl')),
                  matching: find.byType(Text),
                ),
              );
              expect(valTxt.style?.color, equals(theme.secondaryText));
            }

            // Code tab (300px/320px LayoutBuilder isCompact -> 'Scrub' + compact macro pills, 0 overflow, monochrome icons, borderless + button)
            await tester.tap(find.byKey(RightDockKeys.tabCode));
            await _settleUi(tester);
            expect(tester.takeException(), isNull);
            expect(find.text('Scrub'), findsOneWidget);
            final addTrackContainer = tester.widget<Container>(
              find.descendant(
                of: find.byKey(
                  const Key('inspector_add_workspace_track_file_button'),
                ),
                matching: find.byType(Container),
              ),
            );
            expect(
              _isBorderlessBox(addTrackContainer.decoration as BoxDecoration?),
              isTrue,
            );
            for (final Key iconBtnKey in const <Key>[
              RightDockKeys.formatCodeButton,
              RightDockKeys.evalCodeButton,
            ]) {
              final ic = tester.widget<TonaSvgIcon>(
                find.descendant(
                  of: find.byKey(iconBtnKey),
                  matching: find.byType(TonaSvgIcon),
                ),
              );
              expect(ic.color, equals(theme.secondaryText));
            }

            // AI tab & History tab (borderless snapshot/branch inputs & idle Save button)
            await tester.tap(find.byKey(RightDockKeys.tabAi));
            await _settleUi(tester);
            expect(tester.takeException(), isNull);

            await tester.tap(find.byKey(RightDockKeys.tabHistory));
            await _settleUi(tester);
            expect(tester.takeException(), isNull);
            final snapField = tester.widget<TextField>(
              find.byKey(RightDockKeys.historySnapshotLabelField),
            );
            expect(_isBorderlessInput(snapField.decoration), isTrue);
            final saveSnapBtn = tester.widget<ElevatedButton>(
              find.byKey(RightDockKeys.historySaveSnapshotButton),
            );
            final saveSnapShape =
                saveSnapBtn.style?.shape?.resolve(const <WidgetState>{})
                    as RoundedRectangleBorder?;
            expect(
              saveSnapShape?.side ?? BorderSide.none,
              equals(BorderSide.none),
            );
          }
        },
      );
    },
  );
}
