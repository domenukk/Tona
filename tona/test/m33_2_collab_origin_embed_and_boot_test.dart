import 'dart:ui' show PointerDeviceKind;

import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:tona/main.dart';
import 'package:tona/src/core/bridge/web_audio/web_audio_driver.dart';
import 'package:tona/src/core/view_models/collab_view_model.dart';
import 'package:tona/src/features/browser/browser_models.dart';
import 'package:tona/src/features/browser/left_collapsible_browser.dart';
import 'package:tona/src/features/live_arranger/presentation/widgets/save_state_indicator.dart';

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

  group('M33.2 — Collab Origin, Honest Embed, Single-Splash Boot, Icons & UX', () {
    test(
      '1. Dynamic origin URL resolution upgrades legacy :8089 and empty URLs across custom ports (18098, 3000) and https -> wss while preserving explicit custom endpoints and native defaults',
      () {
        final origin18098 = Uri.parse('http://127.0.0.1:18098/#s=jam_alpha');
        final origin3000 = Uri.parse('http://localhost:3000/#s=jam_beta');
        final originHttps = Uri.parse('https://studio.tona.dev/#s=jam_tls');
        final originHttpsCustomPort = Uri.parse(
          'https://studio.tona.dev:8443/#s=jam_tls_port',
        );

        expect(
          AppConstants.resolveServerBaseUrl(baseUri: origin18098),
          equals('http://127.0.0.1:18098'),
        );
        expect(
          AppConstants.resolveWsBaseUrl(baseUri: origin18098),
          equals('ws://127.0.0.1:18098'),
        );

        expect(
          AppConstants.resolveServerBaseUrl(baseUri: origin3000),
          equals('http://localhost:3000'),
        );
        expect(
          AppConstants.resolveWsBaseUrl(baseUri: origin3000),
          equals('ws://localhost:3000'),
        );

        expect(
          AppConstants.resolveServerBaseUrl(baseUri: originHttps),
          equals('https://studio.tona.dev'),
        );
        expect(
          AppConstants.resolveWsBaseUrl(baseUri: originHttps),
          equals('wss://studio.tona.dev'),
        );

        expect(
          AppConstants.resolveServerBaseUrl(baseUri: originHttpsCustomPort),
          equals('https://studio.tona.dev:8443'),
        );
        expect(
          AppConstants.resolveWsBaseUrl(baseUri: originHttpsCustomPort),
          equals('wss://studio.tona.dev:8443'),
        );

        // Hydrating legacy :8089 JSON on custom web port 18098 upgrades cleanly
        final hydratedFromLegacy =
            CollaborationAndServerPreferences.fromJson(const <String, dynamic>{
              'backend_mode': 'customRemoteServer',
              'custom_server_http_url': 'http://127.0.0.1:8089',
              'custom_server_ws_url': 'ws://localhost:8089/',
            }, baseUri: origin18098);
        expect(
          hydratedFromLegacy.customServerHttpUrl,
          equals('http://127.0.0.1:18098'),
        );
        expect(
          hydratedFromLegacy.customServerWsUrl,
          equals('ws://127.0.0.1:18098'),
        );

        // Explicit user-configured custom server URLs are preserved
        const explicitCustom = CollaborationAndServerPreferences(
          backendMode: StudioBackendMode.customRemoteServer,
          customServerHttpUrl: 'https://collab.custom-host.io:9443',
          customServerWsUrl: 'wss://collab.custom-host.io:9443',
        );
        expect(
          explicitCustom.resolveHttpUrl(baseUri: origin18098),
          equals('https://collab.custom-host.io:9443'),
        );
        expect(
          explicitCustom.resolveWsUrl(baseUri: origin18098),
          equals('wss://collab.custom-host.io:9443'),
        );

        // Native non-web context (file:// Uri.base) preserves deterministic :8089 defaults
        const defaultCollab = CollaborationAndServerPreferences();
        expect(
          defaultCollab.resolveHttpUrl(baseUri: Uri.file('/tmp/tona')),
          equals('http://127.0.0.1:8089'),
        );
        expect(
          defaultCollab.resolveWsUrl(baseUri: Uri.file('/tmp/tona')),
          equals('ws://127.0.0.1:8089'),
        );

        // CollabViewModel resolves session WS URI from startupUri without :8089 leak
        final collabVm = CollabViewModel(
          store: StudioStore(),
          dispatchIntent: (_, {clientSeq}) => true,
          dispatchStudioEvent: (_) {},
          dispatchCommand: (_) {},
          startupUri: origin18098,
        );
        addTearDown(collabVm.dispose);
        expect(collabVm.jjWorkingCopyChangeId, isEmpty);
        expect(collabVm.forkCount, equals(0));
        expect(
          collabVm
              .buildSessionWebSocketUri(
                'jam_alpha',
                customWsBaseUrl: 'ws://127.0.0.1:8089',
              )
              .toString(),
          equals('ws://127.0.0.1:18098/ws/session/jam_alpha'),
        );
      },
    );

    testWidgets(
      '2. ?embed=1 WebEmbedPlayerCard renders honest <= 0.03 resting spectrum bars when paused and omits jj @ / kpqxywon / Role clutter',
      (WidgetTester tester) async {
        _configureViewport(tester, const Size(820, 300));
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
        expect(controller.isPlaying, isFalse);
        expect(controller.forkCount, equals(0));
        expect(controller.jjWorkingCopyChangeId, isNot(equals('kpqxywon')));

        await tester.pumpWidget(
          TonaLiveStudioApp(controller: controller, embedMode: true),
        );
        await tester.pumpAndSettle();
        expect(tester.takeException(), isNull);

        final subtitleWidget = tester.widget<Text>(
          find.byKey(const Key('embed_session_subtitle_label')),
        );
        final subtitle = subtitleWidget.data ?? '';
        expect(subtitle, isNot(contains('jj @')));
        expect(subtitle, isNot(contains('kpqxywon')));
        expect(subtitle, isNot(contains('Role:')));
        expect(subtitle, isNot(contains('Forks:')));
        expect(subtitle, equals('23 stems'));

        for (int i = 0; i < 24; i++) {
          final barFinder = find.ancestor(
            of: find.byKey(Key('embed_fft_bar_$i')),
            matching: find.byType(FractionallySizedBox),
          );
          expect(barFinder, findsOneWidget);
          final box = tester.widget<FractionallySizedBox>(barFinder);
          expect(box.heightFactor, isNotNull);
          expect(
            box.heightFactor!,
            lessThanOrEqualTo(0.03),
            reason: 'Paused bar $i must render resting baseline <= 0.03',
          );
        }

        // Forking updates subtitle cleanly to 'Rev <id> · 1 fork' without jj @ or Role clutter
        await tester.tap(find.byKey(const Key('embed_fork_remix_btn')));
        await tester.pumpAndSettle();
        final forkedSubtitle =
            tester
                .widget<Text>(
                  find.byKey(const Key('embed_session_subtitle_label')),
                )
                .data ??
            '';
        expect(forkedSubtitle, startsWith('Rev '));
        expect(forkedSubtitle, endsWith(' · 1 fork'));
        expect(forkedSubtitle, isNot(contains('jj @')));
        expect(forkedSubtitle, isNot(contains('kpqxywon')));
        expect(forkedSubtitle, isNot(contains('Role:')));
      },
    );

    testWidgets(
      '3. TonaSvgIcon renders all M33.2 shared vector glyphs (dice, cameraSnap, curveSmooth, curveLinear, curveExp, curveStep, euclidRing) cleanly and StudioThemeScope.resolveEffective resolves light/dark scopes',
      (WidgetTester tester) async {
        _configureViewport(tester, const Size(640, 240));
        const newIcons = <TonaIcon>[
          TonaIcon.dice,
          TonaIcon.cameraSnap,
          TonaIcon.curveSmooth,
          TonaIcon.curveLinear,
          TonaIcon.curveExp,
          TonaIcon.curveStep,
          TonaIcon.euclidRing,
        ];
        expect(TonaIcon.snapshot, same(TonaIcon.cameraSnap));

        for (final icon in newIcons) {
          final bounds = icon.basePath.getBounds();
          expect(
            bounds.width,
            greaterThan(4.0),
            reason: '${icon.name} SVG path must have non-trivial width',
          );
          expect(
            bounds.height,
            greaterThan(4.0),
            reason: '${icon.name} SVG path must have non-trivial height',
          );
        }

        StudioThemeData? resolvedFromScope;
        StudioThemeData? resolvedFallback;

        await tester.pumpWidget(
          MaterialApp(
            home: Scaffold(
              body: Column(
                children: <Widget>[
                  Row(
                    children: <Widget>[
                      for (final icon in newIcons)
                        Padding(
                          padding: const EdgeInsets.all(4.0),
                          child: TonaSvgIcon(
                            icon,
                            key: Key('test_tona_icon_${icon.name}'),
                            size: 20.0,
                            semanticLabel: icon.semanticLabel,
                          ),
                        ),
                    ],
                  ),
                  StudioThemeScope(
                    theme: StudioThemeData.abletonLight,
                    child: Builder(
                      builder: (BuildContext ctx) {
                        resolvedFromScope = StudioThemeScope.resolveEffective(
                          ctx,
                          fallbackPreset: StudioThemePreset.nordicObsidian,
                          explicit: StudioThemeData.nordicObsidian,
                        );
                        return const SizedBox.shrink();
                      },
                    ),
                  ),
                  Builder(
                    builder: (BuildContext ctx) {
                      resolvedFallback = StudioThemeScope.resolveEffective(
                        ctx,
                        fallbackPreset: StudioThemePreset.studioVintage,
                      );
                      return const SizedBox.shrink();
                    },
                  ),
                ],
              ),
            ),
          ),
        );
        await tester.pumpAndSettle();
        expect(tester.takeException(), isNull);
        for (final icon in newIcons) {
          expect(
            find.byKey(Key('test_tona_icon_${icon.name}')),
            findsOneWidget,
          );
        }
        expect(resolvedFromScope?.mode, equals(StudioThemeMode.abletonLight));
        expect(resolvedFallback?.mode, equals(StudioThemeMode.studioVintage));
      },
    );

    testWidgets(
      '4. PreferencesModal [X] and Esc keep live-previewed theme while Cancel reverts it, and Web hides host VST scan paths',
      (WidgetTester tester) async {
        _configureViewport(tester, const Size(1280, 860));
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
        expect(
          controller.themeManager.theme.mode,
          equals(StudioThemeMode.nordicObsidian),
        );

        StudioPreferences savedPrefs = controller.preferences;
        var modalOpen = true;

        Future<void> pumpModal({
          bool isWebOverride = false,
          String? tab,
        }) async {
          modalOpen = true;
          await tester.pumpWidget(
            MaterialApp(
              home: StatefulBuilder(
                builder: (BuildContext context, StateSetter setLocalState) {
                  return Scaffold(
                    body:
                        modalOpen
                            ? Center(
                              child: PreferencesModal(
                                initialPreferences: savedPrefs,
                                controller: controller,
                                isWebOverride: isWebOverride,
                                initialTabName: tab,
                                availableModels: const <String>[
                                  'gemini-pro',
                                  'gemini-flash',
                                ],
                                onSavePreferences: (StudioPreferences updated) {
                                  savedPrefs = updated;
                                },
                                onClose: () {
                                  setLocalState(() => modalOpen = false);
                                },
                              ),
                            )
                            : const SizedBox.shrink(),
                  );
                },
              ),
            ),
          );
          await tester.pumpAndSettle();
        }

        // (a) Switch to Daylight Studio and click [X] -> keeps Daylight Studio
        await pumpModal(tab: 'theme');
        await tester.tap(find.text('Daylight Studio'));
        await tester.pumpAndSettle();
        expect(
          controller.themeManager.theme.mode,
          equals(StudioThemeMode.abletonLight),
        );

        await tester.tap(find.byKey(const Key('pref_close_btn')));
        await tester.pumpAndSettle();
        expect(modalOpen, isFalse);
        expect(
          controller.themeManager.theme.mode,
          equals(StudioThemeMode.abletonLight),
        );
        expect(
          savedPrefs.theme.themePreset,
          equals(StudioThemePreset.abletonLight),
        );

        // (b) Switch to Cyberpunk Synthwave and click Cancel -> reverts to Ableton Light
        await pumpModal(tab: 'theme');
        await tester.tap(find.text('Cyberpunk Synthwave'));
        await tester.pumpAndSettle();
        expect(
          controller.themeManager.theme.mode,
          equals(StudioThemeMode.cyberpunkSynthwave),
        );

        await tester.tap(find.byKey(const Key('pref_cancel_btn')));
        await tester.pumpAndSettle();
        expect(modalOpen, isFalse);
        expect(
          controller.themeManager.theme.mode,
          equals(StudioThemeMode.abletonLight),
        );
        expect(
          savedPrefs.theme.themePreset,
          equals(StudioThemePreset.abletonLight),
        );

        // (c) Switch to Studio Vintage Slate and press Escape -> keeps Studio Vintage
        await pumpModal(tab: 'theme');
        await tester.tap(find.text('Studio Vintage Slate'));
        await tester.pumpAndSettle();
        await tester.sendKeyEvent(LogicalKeyboardKey.escape);
        await tester.pumpAndSettle();
        expect(modalOpen, isFalse);
        expect(
          controller.themeManager.theme.mode,
          equals(StudioThemeMode.studioVintage),
        );
        expect(
          savedPrefs.theme.themePreset,
          equals(StudioThemePreset.studioVintage),
        );

        // (d) Web mode omits host-only Plugins & Remote VST tab and host Linux VST3 scan paths
        await pumpModal(isWebOverride: true, tab: 'plugins');
        expect(find.byKey(const Key('pref_tab_plugins')), findsNothing);
        expect(find.text('VST3 / CLAP Scan Paths'), findsNothing);
        expect(find.textContaining('/usr/lib/vst3'), findsNothing);
      },
    );

    testWidgets(
      '5. Single-splash Web boot, monochrome LeftCollapsibleBrowser rows until hovered/active, and scrubbed internal strings',
      (WidgetTester tester) async {
        _configureViewport(tester, const Size(1280, 820));
        final controller = TonaStudioController(
          bridge: TonaRustBridge.open(),
          webAudioDriver: _SilentWebAudioDriver(),
          initialIsPlaying: false,
        );
        addTearDown(controller.dispose);

        await tester.pumpWidget(
          TonaStudioBootWrapper(
            controller: controller,
            startTelemetryLoop: false,
            restoreFromDisk: false,
            isWebOverride: true,
          ),
        );
        expect(
          find.byKey(const Key('tona_studio_boot_loading_animation')),
          findsNothing,
        );
        await tester.pumpAndSettle();
        expect(find.byType(TonaLiveStudioApp), findsOneWidget);

        // Verify scrubbed enums/models/widgets
        expect(
          WorkspaceLayoutPreset.codeAndAstFocus.label,
          equals('Code Focus'),
        );
        expect(
          SyncParticipationMode.globalLockstep.description,
          equals('Locks playhead, tempo, and scene launches across peers'),
        );
        final clapItem = defaultBrowserCatalog.firstWhere(
          (b) => b.id == 'tonarack_clap',
        );
        final vst3Item = defaultBrowserCatalog.firstWhere(
          (b) => b.id == 'tonarack_vst3',
        );
        expect(clapItem.name, equals('CLAP Instrument'));
        expect(clapItem.description, equals('External CLAP instrument host'));
        expect(vst3Item.name, equals('VST3 Instrument'));
        expect(vst3Item.description, equals('External VST3 instrument host'));

        controller.saveStatusListenable.value = const SaveStateSavedLocal(
          rev: 7,
        );
        await tester.pumpWidget(
          MaterialApp(
            home: Scaffold(
              body: Row(
                children: <Widget>[
                  LeftCollapsibleBrowser(controller: controller),
                  Expanded(
                    child: Column(
                      children: <Widget>[
                        SaveStateIndicator(controller: controller),
                        const Expanded(
                          child: RemoteVstPluginViewport(
                            initialMode: RemoteVstDisplayMode.modeBPixelStream,
                            framePacket: GuiFramePacket(
                              frameNumber: 1,
                              width: 2,
                              height: 1,
                              ycocgTriplets: <({int y, int co, int cg})>[
                                (y: 128, co: 0, cg: 0),
                                (y: 160, co: 10, cg: -10),
                              ],
                            ),
                          ),
                        ),
                      ],
                    ),
                  ),
                ],
              ),
            ),
          ),
        );
        await tester.pumpAndSettle();

        expect(find.text('Plug-In Window'), findsOneWidget);
        expect(find.text('60 FPS'), findsOneWidget);
        expect(find.textContaining('YCoCg-R ·'), findsNothing);
        final savedTooltip = tester.widget<Tooltip>(
          find.byWidgetPredicate(
            (Widget w) => w is Tooltip && w.message == 'Saved locally (rev 7)',
          ),
        );
        expect(savedTooltip.message, equals('Saved locally (rev 7)'));

        // Verify monochrome-until-active on unselected browser rows
        final theme = controller.themeManager.theme;
        final addIconAtRest = tester.widget<TonaSvgIcon>(
          find.descendant(
            of: find.byKey(const Key('browser_add_button_polysynth')),
            matching: find.byType(TonaSvgIcon),
          ),
        );
        final catIconAtRest = tester.widget<TonaSvgIcon>(
          find.descendant(
            of: find.byKey(const Key('browser_item_category_badge_polysynth')),
            matching: find.byType(TonaSvgIcon),
          ),
        );
        expect(addIconAtRest.color, equals(theme.secondaryText));
        expect(catIconAtRest.color, equals(theme.secondaryText));

        // Hover row -> icons light up with semantic accent color
        final gesture = await tester.createGesture(
          kind: PointerDeviceKind.mouse,
        );
        addTearDown(gesture.removePointer);
        await gesture.addPointer(location: Offset.zero);
        await gesture.moveTo(
          tester.getCenter(find.byKey(const Key('browser_item_row_polysynth'))),
        );
        await tester.pumpAndSettle();

        final addIconHovered = tester.widget<TonaSvgIcon>(
          find.descendant(
            of: find.byKey(const Key('browser_add_button_polysynth')),
            matching: find.byType(TonaSvgIcon),
          ),
        );
        expect(addIconHovered.color, isNot(equals(theme.secondaryText)));
      },
    );
  });
}
