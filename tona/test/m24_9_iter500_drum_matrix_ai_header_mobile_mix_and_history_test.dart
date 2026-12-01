import 'dart:io';

import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:tona/main.dart';

import 'test_font_loader.dart';

final Directory _kTestStorageRoot = Directory('../target/m24_9_test_storage');

void _configureViewport(WidgetTester tester, Size size) {
  tester.view.physicalSize = size;
  tester.view.devicePixelRatio = 1.0;
  addTearDown(() {
    tester.view.resetPhysicalSize();
    tester.view.resetDevicePixelRatio();
  });
}

TonaRustBridge _openIsolatedBridge(String tag) {
  final dir = Directory(
    '${_kTestStorageRoot.path}/${tag}_${DateTime.now().microsecondsSinceEpoch}',
  )..createSync(recursive: true);
  addTearDown(() {
    if (dir.existsSync()) {
      dir.deleteSync(recursive: true);
    }
  });
  return TonaRustBridge.open(storageDirPath: dir.path);
}

const String _kSixTrackStudioScript = '''
bpm: 128
meter: 4/4

sub = PolySynth(waveform: #saw, cutoff: 420hz, res: 0.15, gain: 0.28)
lead = PolySynth(waveform: #square, cutoff: 1650hz, res: 0.15, gain: 0.22)
kick = Drum(#kick)
snare = Drum(#snare)
hat = Drum(#hat_closed)
clap = Drum(#clap)

#groove 4bars {
    sub [C2 _ G1 _ C2 _ Eb2 _]
    lead [C4 _ Eb4 G4 _ Bb4 G4 _]
    kick [X _ _ _ X _ _ _ X _ _ _ X _ _ _]
    snare [_ _ _ _ X _ _ _ _ _ _ _ X _ _ _]
    hat [x _ x _ x _ x _ x _ x _ x _ x _]
    clap [x(3, 8)]
}

song {
    #groove
}
''';

void main() {
  setUpAll(() async {
    TestWidgetsFlutterBinding.ensureInitialized();
    await loadRealTestFonts();
  });

  tearDownAll(() {
    if (_kTestStorageRoot.existsSync()) {
      _kTestStorageRoot.deleteSync(recursive: true);
    }
  });

  group('M24.9 iter500 UX Simplification & Mobile Mix/History Polish', () {
    testWidgets(
      '1. DrumMatrixTouchStudio shows Euclidean sliders only on Euclidean rows and renders idle + Add Voice monochrome',
      (WidgetTester tester) async {
        _configureViewport(tester, const Size(1280, 720));
        final controller = TonaStudioController(
          bridge: _openIsolatedBridge('drum_euclid_gating'),
          initialIsPlaying: false,
        );
        addTearDown(controller.dispose);
        await controller.initialize(
          startTelemetryLoop: false,
          restoreFromDisk: false,
        );
        controller.loadScript(_kSixTrackStudioScript, quantized: false);

        await tester.pumpWidget(
          MaterialApp(
            debugShowCheckedModeBanner: false,
            home: Scaffold(
              body: StudioThemeScope(
                theme: controller.themeManager.theme,
                themeManager: controller.themeManager,
                child: SizedBox(
                  width: 1280.0,
                  height: 640.0,
                  child: DrumMatrixTouchStudio(controller: controller),
                ),
              ),
            ),
          ),
        );
        await tester.pumpAndSettle();
        expect(tester.takeException(), isNull);

        // Rows 0, 1, 2 (kick, snare, hat) are manual Steps rows -> zero Euclidean sliders!
        for (final manualRowIdx in const <int>[0, 1, 2]) {
          expect(
            find.byKey(Key('drum_euclid_sliders_bar_$manualRowIdx')),
            findsNothing,
            reason:
                'Manual step row $manualRowIdx must omit Euclidean slider bar',
          );
          expect(
            find.byKey(Key('drum_euclid_hits_slider_$manualRowIdx')),
            findsNothing,
          );
          expect(
            find.byKey(Key('drum_euclid_steps_slider_$manualRowIdx')),
            findsNothing,
          );
          expect(
            find.byKey(Key('drum_euclid_rotation_slider_$manualRowIdx')),
            findsNothing,
          );
        }

        // Row 3 (clap [x(3, 8)]) IS Euclidean -> Hits/Steps/Rot sliders are mounted!
        expect(
          find.byKey(const Key('drum_euclid_sliders_bar_3')),
          findsOneWidget,
        );
        expect(
          find.byKey(const Key('drum_euclid_hits_slider_3')),
          findsOneWidget,
        );
        expect(
          find.byKey(const Key('drum_euclid_steps_slider_3')),
          findsOneWidget,
        );
        expect(
          find.byKey(const Key('drum_euclid_rotation_slider_3')),
          findsOneWidget,
        );
        expect(find.text('Hits: 3'), findsOneWidget);
        expect(find.text('Steps: 8'), findsOneWidget);

        // Idle + Add Voice button renders borderless monochrome (interactiveSurface + secondaryText)
        final darkTheme = controller.themeManager.theme;
        final addVoiceBtn = find.byKey(const Key('drum_matrix_add_voice_btn'));
        expect(addVoiceBtn, findsOneWidget);
        final addVoiceContainer = tester.widget<Container>(
          find.descendant(
            of: addVoiceBtn,
            matching: find.byKey(const Key('seq_action_pill_badge_Add Voice')),
          ),
        );
        final addVoiceDeco = addVoiceContainer.decoration! as BoxDecoration;
        expect(addVoiceDeco.color, equals(darkTheme.interactiveSurface));
        expect(addVoiceDeco.border, isNull);
        final addVoiceText = tester.widget<Text>(
          find.descendant(of: addVoiceBtn, matching: find.text('Add Voice')),
        );
        expect(addVoiceText.style?.color, equals(darkTheme.secondaryText));
        final addVoiceIcon = tester.widget<TonaSvgIcon>(
          find.descendant(of: addVoiceBtn, matching: find.byType(TonaSvgIcon)),
        );
        expect(addVoiceIcon.color, equals(darkTheme.secondaryText));

        // Converting manual row 0 (kick) to Euclid reveals its sliders; converting back hides them
        await tester.tap(find.byKey(const Key('drum_convert_mode_0')));
        await tester.pumpAndSettle();
        expect(
          find.byKey(const Key('drum_euclid_hits_slider_0')),
          findsOneWidget,
        );
        await tester.tap(find.byKey(const Key('drum_convert_mode_0')));
        await tester.pumpAndSettle();
        expect(
          find.byKey(const Key('drum_euclid_hits_slider_0')),
          findsNothing,
        );
      },
    );

    testWidgets(
      '2. AiCoProducerDrawer omits duplicate AI Co-Producer Ready heading and top_bar_more_menu highlights only for center Live mode',
      (WidgetTester tester) async {
        _configureViewport(tester, const Size(1440, 900));
        final controller = TonaStudioController(
          bridge: _openIsolatedBridge('ai_header_and_more_pill'),
          initialIsPlaying: false,
        );
        addTearDown(controller.dispose);
        await controller.initialize(
          startTelemetryLoop: false,
          restoreFromDisk: false,
        );
        controller.loadScript(_kSixTrackStudioScript, quantized: false);

        await tester.pumpWidget(
          TonaLiveStudioApp(
            controller: controller,
            initialShowCodeEditor: false,
          ),
        );
        await tester.pumpAndSettle();

        void expectMorePillUnselected() {
          final moreMenu = find.byKey(const Key('top_bar_more_menu'));
          final pillContainer = tester.widget<Container>(
            find
                .descendant(of: moreMenu, matching: find.byType(Container))
                .first,
          );
          final deco = pillContainer.decoration as BoxDecoration?;
          expect(
            deco == null ||
                deco.color == null ||
                deco.color == Colors.transparent,
            isTrue,
          );
          expect(
            deco?.border == null ||
                (deco!.border! as Border).top.color == Colors.transparent,
            isTrue,
          );
        }

        // Open AI Co-Producer via More menu
        await tester.tap(find.byKey(const Key('top_bar_more_menu')));
        await tester.pumpAndSettle();
        await tester.tap(find.byKey(AppConstants.toggleCoProducerButtonKey));
        await tester.pumpAndSettle();

        expect(controller.coProducerDrawerOpen, isTrue);
        expect(find.byType(AiCoProducerDrawer), findsOneWidget);
        expect(
          find.byKey(const Key('co_producer_drawer_title')),
          findsNothing,
          reason:
              'Right Dock AI tab mounts AiCoProducerDrawer(showHeaderRow: false) without duplicate header',
        );
        expect(
          find.byKey(const Key('ai_coproducer_header_badge')),
          findsNothing,
        );
        expect(find.text('AI Co-Producer Ready'), findsNothing);
        expect(find.textContaining('AI Co-Producer Ready'), findsNothing);
        expect(
          find.byKey(const Key('co_producer_ready_desc_badge')),
          findsOneWidget,
        );
        expect(
          find.byKey(const Key('co_producer_active_context_badge')),
          findsOneWidget,
        );

        // Top-bar More (•••) stays unselected when AI Co-Producer is open in Right Inspector
        expectMorePillUnselected();
        expect(find.byKey(const Key('top_bar_more_menu')), findsOneWidget);
        expect(find.text('More · Live'), findsNothing);

        // Switch Right Inspector to History -> Top-bar More (•••) STILL stays unselected
        await tester.tap(find.byKey(RightDockKeys.tabHistory));
        await tester.pumpAndSettle();
        expectMorePillUnselected();

        // Verify M40.7 deduplication: More menu omits 'Live Scene Launcher' while top_bar_view_switcher owns 'view_switcher_live'
        await tester.tap(find.byKey(const Key('top_bar_more_menu')));
        await tester.pumpAndSettle();
        expect(find.text('Live Scene Launcher'), findsNothing);
        await tester.tapAt(const Offset(4.0, 4.0));
        await tester.pumpAndSettle();

        // Activate Live Scene Launcher -> view_switcher_live is selected in top_bar_view_switcher while More (•••) stays monochrome
        await tester.tap(find.byKey(const Key('view_switcher_live')));
        await tester.pumpAndSettle();

        expect(controller.sessionMatrixMode, isTrue);
        expect(find.byKey(const Key('top_bar_more_menu')), findsOneWidget);
        expect(find.text('More · Live'), findsNothing);
        expectMorePillUnselected();

        // Standalone AiCoProducerDrawer(showHeaderRow: true) keeps its clean title header
        await tester.pumpWidget(
          MaterialApp(
            home: Scaffold(
              body: AiCoProducerDrawer(
                controller: controller,
                showHeaderRow: true,
              ),
            ),
          ),
        );
        await tester.pumpAndSettle();
        expect(
          find.byKey(const Key('co_producer_drawer_title')),
          findsOneWidget,
        );
        expect(
          find.byKey(const Key('ai_coproducer_header_badge')),
          findsOneWidget,
        );
      },
    );

    testWidgets(
      '3. Mobile 390x844 Mix/FX eliminates 220px void, scrolls all 6 project tracks horizontally beside pinned Master, and styles Rack Sheet monochrome',
      (WidgetTester tester) async {
        _configureViewport(tester, const Size(390, 844));
        final controller = TonaStudioController(
          bridge: _openIsolatedBridge('mobile_mix_6track_scroll'),
          initialIsPlaying: false,
        );
        addTearDown(controller.dispose);
        await controller.initialize(
          startTelemetryLoop: false,
          restoreFromDisk: false,
        );
        controller.loadScript(_kSixTrackStudioScript, quantized: false);

        await tester.pumpWidget(
          TonaLiveStudioApp(
            controller: controller,
            initialShowCodeEditor: false,
          ),
        );
        await tester.pumpAndSettle();

        await tester.tap(find.byKey(const Key('compact_thumb_tab_mixFx')));
        await tester.pumpAndSettle();
        expect(tester.takeException(), isNull);

        // 1. Idle [Rack Sheet] renders borderless monochrome (interactiveSurface + secondaryText)
        final studioTheme = controller.themeManager.theme;
        final rackSheetBadge = tester.widget<Container>(
          find.byKey(const Key('mobile_open_rack_sheet_badge')),
        );
        final rackDeco = rackSheetBadge.decoration! as BoxDecoration;
        expect(rackDeco.color, equals(studioTheme.interactiveSurface));
        expect(rackDeco.border, isNull);
        final rackText = tester.widget<Text>(
          find.descendant(
            of: find.byKey(const Key('mobile_open_rack_sheet_badge')),
            matching: find.text('Rack Sheet'),
          ),
        );
        expect(rackText.style?.color, equals(studioTheme.secondaryText));

        // 2. Zero 220px black void between mixer console and Bode/FX card!
        final consoleRect = tester.getRect(
          find.byKey(const Key('horizontal_arrangement_mixer_console')),
        );
        final fxCardRect = tester.getRect(
          find.byKey(const Key('mobile_mix_device_fx_card')),
        );
        expect(
          consoleRect.height,
          greaterThan(250.0),
          reason: 'Mobile mixer console must expand vertically beyond 158px',
        );
        expect(
          fxCardRect.height,
          greaterThan(250.0),
          reason: 'Mobile Bode/FX card must expand vertically cleanly',
        );
        expect(
          fxCardRect.top - consoleRect.bottom,
          lessThanOrEqualTo(20.0),
          reason:
              'Gap between mixer console and Bode card must have zero 220px void',
        );

        // 3. All 6 project tracks exist in horizontal SingleChildScrollView beside pinned Master
        for (final trackId in const <String>[
          'sub',
          'lead',
          'kick',
          'snare',
          'hat',
          'clap',
        ]) {
          expect(find.byKey(Key('in_place_strip_$trackId')), findsOneWidget);
          expect(
            find.byKey(Key('mixer_tactile_log_fader_$trackId')),
            findsOneWidget,
          );
        }
        final masterFader = find.byKey(
          const Key('master_bus_tactile_log_fader'),
        );
        expect(masterFader, findsOneWidget);
        final masterRectBefore = tester.getRect(masterFader);
        final clapRectBefore = tester.getRect(
          find.byKey(const Key('in_place_strip_clap')),
        );
        expect(clapRectBefore.left, greaterThan(360.0));

        // Swipe horizontally across mixer strips -> clap enters visible area left of pinned Master!
        await tester.drag(
          find.byKey(const Key('mobile_mix_tracks_scroll')),
          const Offset(-320.0, 0.0),
        );
        await tester.pumpAndSettle();
        await tester.drag(
          find.byKey(const Key('mobile_mix_tracks_scroll')),
          const Offset(-320.0, 0.0),
        );
        await tester.pumpAndSettle();

        final masterRectAfter = tester.getRect(masterFader);
        final clapRectAfter = tester.getRect(
          find.byKey(const Key('in_place_strip_clap')),
        );
        expect(
          masterRectAfter.left,
          closeTo(masterRectBefore.left, 0.01),
          reason:
              'Master strip must remain pinned during horizontal track scroll',
        );
        expect(
          clapRectAfter.right,
          lessThanOrEqualTo(masterRectAfter.left + 8.0),
          reason:
              '6th track (clap) must scroll smoothly into visible strip viewport',
        );

        // Dragging clap fader vertically updates clap volume
        final clapBeforeDb =
            controller.arrangementTrackStrips
                .firstWhere((s) => s.trackId == 'clap')
                .volumeDb;
        await tester.drag(
          find.byKey(const Key('mixer_tactile_log_fader_clap')),
          const Offset(0.0, 42.0),
        );
        await tester.pumpAndSettle();
        final clapAfterDb =
            controller.arrangementTrackStrips
                .firstWhere((s) => s.trackId == 'clap')
                .volumeDb;
        expect(clapAfterDb, lessThan(clapBeforeDb));
      },
    );

    testWidgets(
      '4. Right Inspector History displays clean single-line working-copy summary without raw git noise and styles [Branch / Fork] monochrome',
      (WidgetTester tester) async {
        _configureViewport(tester, const Size(1440, 900));
        final controller = TonaStudioController(
          bridge: _openIsolatedBridge('history_clean_summary'),
          initialIsPlaying: false,
        );
        addTearDown(controller.dispose);
        await controller.initialize(
          startTelemetryLoop: false,
          restoreFromDisk: false,
        );
        controller.dockingEngine.openRightDock(RightDockTab.history);

        await tester.pumpWidget(
          TonaLiveStudioApp(
            controller: controller,
            initialShowCodeEditor: false,
          ),
        );
        await tester.pumpAndSettle();
        expect(tester.takeException(), isNull);

        await tester.ensureVisible(
          find.byKey(RightDockKeys.historyUnifiedDiffPreview),
        );
        await tester.pumpAndSettle();

        // 1. Clean working copy shows calm single-line status with zero raw git headers or 00000000
        expect(
          find.text('Working copy clean · no uncommitted changes'),
          findsOneWidget,
        );
        expect(find.textContaining('00000000'), findsNothing);
        expect(find.textContaining('Root commit'), findsNothing);
        expect(find.textContaining('@@ -1,1 +1,1 @@'), findsNothing);
        expect(find.textContaining('--- a/main.tona'), findsNothing);
        expect(find.textContaining('No differences relative'), findsNothing);

        // 2. Secondary [Branch / Fork] renders monochrome (interactiveSurface + 0.8 divider + primaryText)
        for (final mode in const <StudioThemeMode>[
          StudioThemeMode.nordicObsidian,
          StudioThemeMode.abletonLight,
        ]) {
          controller.themeManager.applyPreset(mode);
          await tester.pumpAndSettle();
          final theme = controller.themeManager.theme;
          final forkBtn = tester.widget<ElevatedButton>(
            find.byKey(RightDockKeys.historyCreateBranchForkButton),
          );
          final bg = forkBtn.style!.backgroundColor!.resolve(
            const <WidgetState>{},
          );
          final fg = forkBtn.style!.foregroundColor!.resolve(
            const <WidgetState>{},
          );
          final shape =
              forkBtn.style!.shape!.resolve(const <WidgetState>{})!
                  as RoundedRectangleBorder;
          expect(bg, equals(theme.interactiveSurface));
          expect(fg, equals(theme.primaryText));
          expect(shape.side.width, closeTo(0.8, 1e-3));
          expect(shape.side.color, equals(theme.divider));
          final forkText = tester.widget<Text>(
            find.descendant(
              of: find.byKey(RightDockKeys.historyCreateBranchForkButton),
              matching: find.text('Branch / Fork'),
            ),
          );
          expect(forkText.style?.color, equals(theme.primaryText));
        }

        // 3. Modifying working copy displays real diff; saving a snapshot returns to clean summary
        controller.loadScript(_kSixTrackStudioScript, quantized: false);
        await tester.pumpAndSettle();
        await tester.ensureVisible(
          find.byKey(RightDockKeys.historyUnifiedDiffPreview),
        );
        await tester.pumpAndSettle();
        expect(
          find.text('Working copy clean · no uncommitted changes'),
          findsNothing,
        );
        expect(find.textContaining('--- a/main.tona'), findsOneWidget);

        await tester.drag(
          find.byKey(RightDockKeys.historyUnifiedDiffPreview),
          const Offset(0.0, 320.0),
        );
        await tester.pumpAndSettle();
        await tester.ensureVisible(
          find.byKey(RightDockKeys.historySaveSnapshotButton),
        );
        await tester.pumpAndSettle();
        await tester.tap(find.byKey(RightDockKeys.historySaveSnapshotButton));
        await tester.pumpAndSettle();
        await tester.ensureVisible(
          find.byKey(RightDockKeys.historyUnifiedDiffPreview),
        );
        await tester.pumpAndSettle();
        expect(
          find.text('Working copy clean · no uncommitted changes'),
          findsOneWidget,
        );
      },
    );
  });
}
