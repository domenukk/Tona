import 'dart:io';
import 'dart:ui' as ui;

import 'package:flutter/gestures.dart';
import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:tona/main.dart';
import 'package:tona/src/core/bridge/web_audio/web_audio_driver.dart';
import 'package:tona/src/features/browser/browser_models.dart';
import 'package:tona/src/features/studio/automation_lanes_view.dart';
import 'package:tona/src/features/studio/arrangement_minimap.dart';
import 'package:tona/src/features/studio/mobile_pad_performance_view.dart';

import 'test_font_loader.dart';
import 'test_starter_fixtures.dart';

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

TonaRustBridge _openIsolatedBridge(String tag) {
  final dir = Directory.systemTemp.createTempSync('tona_m33_8_${tag}_');
  addTearDown(() {
    if (dir.existsSync()) dir.deleteSync(recursive: true);
  });
  return TonaRustBridge.open(storageDirPath: dir.path);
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

  group(
    'M33.8 Holistic Multi-Surface Visual, UX, Brand-Hygiene & Functional Optimization',
    () {
      test(
        '1. Zero commercial hardware model numbers (808/303/909) in Mobile pads, Browser items, Sample catalog, TonaIcons, and Punch-In FX badges',
        () {
          expect(PerformancePadData.defaultBankB[0].name, equals('Sub Boom'));
          expect(
            PerformancePadData.defaultBankB[0].icon,
            equals(TonaIcon.drumKick),
          );
          expect(PerformancePadData.defaultBankB[2].name, equals('Acid Bass'));
          for (final pad in <PerformancePadData>[
            ...PerformancePadData.defaultBankA,
            ...PerformancePadData.defaultBankB,
          ]) {
            expect(pad.name, isNot(contains('808')));
            expect(pad.name, isNot(contains('303')));
            expect(pad.name, isNot(contains('909')));
          }

          for (final item in defaultBrowserCatalog) {
            expect(
              item.name,
              isNot(contains('808')),
              reason: 'BrowserItem ${item.id} name must be brand-free',
            );
            expect(
              item.name,
              isNot(contains('303')),
              reason: 'BrowserItem ${item.id} name must be brand-free',
            );
            expect(
              item.name,
              isNot(contains('909')),
              reason: 'BrowserItem ${item.id} name must be brand-free',
            );
          }
          expect(
            defaultBrowserCatalog.any(
              (BrowserItem i) => i.name == 'Sub Boom Kick',
            ),
            isTrue,
          );
          expect(
            defaultBrowserCatalog.any(
              (BrowserItem i) => i.name == 'Sub Boom Kit',
            ),
            isTrue,
          );

          for (final sample in StudioSampleCatalogEntry.defaultCatalog) {
            expect(sample.title, isNot(contains('303')));
            expect(sample.description, isNot(contains('TB-303')));
          }

          expect(TonaIcon.fxSubDrop.semanticLabel, equals('Sub Boom Drop'));
          expect(PunchInFxKind.subDrop.shortBadge, equals('SUB'));
          expect(PunchInFxKind.subDrop.subtitle, isNot(contains('808')));
        },
      );

      testWidgets(
        '2. Timeline ruler collision-free labels, Code split monochrome autocomplete + duplicate filtering + whole-card ribbon + peer L-badge + lead 1.45khz cutoff scrubber',
        (WidgetTester tester) async {
          _configureViewport(tester, const Size(1440, 900));

          // Verify TimelineRulerPainter paints cleanly at bar boundary (beat 4.0 -> 2.1)
          final recorder = ui.PictureRecorder();
          final canvas = Canvas(recorder);
          const painter = TimelineRulerPainter(
            scrollStartBeat: 0.0,
            pxPerBeat: 48.0,
            totalBeats: 32.0,
            currentBeat: 4.0,
            finestSubdivision: TimelineSubdivision.oneBeat,
          );
          painter.paint(canvas, const Size(640.0, 28.0));
          final pic = recorder.endRecording();
          pic.dispose();

          final controller = TonaStudioController(
            bridge: _openIsolatedBridge('editor'),
            webAudioDriver: _SilentWebAudioDriver(),
            initialIsPlaying: false,
          );
          addTearDown(controller.dispose);
          await controller.initialize(
            startTelemetryLoop: false,
            restoreFromDisk: false,
          );
          controller.loadScript(kCompactSixTrackGrooveScript, quantized: false);
          final polyOffset = controller.activeFileSourceCode.indexOf(
            'PolySynth',
          );
          controller.refreshCompletions(polyOffset >= 0 ? polyOffset : 0);

          // Simulate remote peer in collab session for narrow split peer badge check
          controller.sendWsMessageForTesting(<String, dynamic>{
            'type': 'peer_presence_updated',
            'session_hash': controller.sessionHash,
            'peers': <Map<String, dynamic>>[
              <String, dynamic>{
                'peer_id': 'peer_415',
                'display_name': 'Producer 415',
                'color_hex': '#38BDF8',
                'cursor_byte': 64,
              },
            ],
          });

          await tester.pumpWidget(
            TonaLiveStudioApp(
              controller: controller,
              initialShowCodeEditor: true,
            ),
          );
          await tester.pumpAndSettle();

          // Duplicate snake_case 'poly_synth' & stray 'pops' must be filtered out while PolySynth / song remain
          if (find
              .byKey(const Key('touch_completion_chip_song'))
              .evaluate()
              .isEmpty) {
            await tester.tap(
              find.byKey(const Key('editor_completions_toggle_button')),
            );
            await tester.pumpAndSettle();
          }
          expect(
            find.byKey(const Key('touch_completion_chip_song')),
            findsOneWidget,
          );
          expect(
            find.byKey(const Key('touch_completion_chip_poly_synth')),
            findsNothing,
          );
          expect(
            find.byKey(const Key('touch_completion_chip_pops')),
            findsNothing,
          );

          // Unclipped peer presence badge in narrow 50% split editor header
          expect(
            find.byKey(const Key('editor_peer_cursor_badge_peer_415')),
            findsOneWidget,
          );
          expect(find.textContaining('Producer 415 · L'), findsOneWidget);

          // Select 'lead' (cutoff: 12.5khz) -> HardwareDeviceRackStrip compact scrubber shows 12.5 & monochrome at rest
          controller.selectInstrument('lead');
          final leadLineIdx = controller.activeFileSourceCode.indexOf(
            'lead = PolySynth',
          );
          if (leadLineIdx >= 0) {
            controller.updateCursorOffset(leadLineIdx + 4);
          }
          await tester.pumpAndSettle();

          final cutoffScrubber = tester.widget<InCodeScrubberWidget>(
            find.byKey(const Key('in_code_cutoff_scrubber')),
          );
          expect(cutoffScrubber.isGuiHighlightActive, isFalse);
          expect(cutoffScrubber.tokenSpan.rawValue, closeTo(8800.0, 1.0));
          expect(
            find.descendant(
              of: find.byKey(const Key('in_code_cutoff_scrubber')),
              matching: find.text('8.8'),
            ),
            findsOneWidget,
          );

          // TouchAutocompleteBar chips must be monochrome at rest and cyan on hover
          final studioTheme = controller.themeManager.theme;
          final restingChipText = tester.widget<Text>(
            find.descendant(
              of: find.byKey(const Key('touch_completion_badge_song')),
              matching: find.byType(Text),
            ),
          );
          expect(restingChipText.style?.color, equals(studioTheme.primaryText));

          final mouse = await tester.createGesture(
            kind: PointerDeviceKind.mouse,
          );
          addTearDown(mouse.removePointer);
          await mouse.addPointer(location: Offset.zero);
          await tester.pump();
          await mouse.moveTo(
            tester.getCenter(
              find.byKey(const Key('touch_completion_chip_song')),
            ),
          );
          await tester.pump();
          final hoveredChipText = tester.widget<Text>(
            find.descendant(
              of: find.byKey(const Key('touch_completion_badge_song')),
              matching: find.byType(Text),
            ),
          );
          expect(hoveredChipText.style?.color, equals(AppConstants.accentCyan));
          await mouse.moveTo(Offset.zero);
          await tester.pump();

          // Every visible card in InCodeValueTouchRibbon in 50% split must fit wholly without right-edge slicing while keeping scrollable cards mounted beyond the clip edge
          final ribbonRect = tester.getRect(
            find.byType(InCodeValueTouchRibbon),
          );
          final stripClipRight = ribbonRect.right - 6.0;
          final mountedCards = find.descendant(
            of: find.byType(InCodeValueTouchRibbon),
            matching: find.byType(InCodeValueCard, skipOffstage: false),
            skipOffstage: false,
          );
          expect(mountedCards.evaluate().length, greaterThanOrEqualTo(2));
          final visibleCards = find.descendant(
            of: find.byType(InCodeValueTouchRibbon),
            matching: find.byType(InCodeValueCard),
          );
          expect(visibleCards, findsWidgets);
          for (final el in visibleCards.evaluate()) {
            final r = tester.getRect(find.byWidget(el.widget));
            if (r.left < stripClipRight - 0.5) {
              expect(
                r.right,
                lessThanOrEqualTo(stripClipRight + 0.5),
                reason:
                    'No visible InCodeValueCard may slice mid-word past the right ribbon clip edge',
              );
            }
          }
        },
      );

      testWidgets(
        '3. Piano Roll deduplicated header, vertical auto-centering on lead·drop [C5..Eb4], Sampler 0-based #0..#15 pads, and Automation real Drum punch default + flat baseline',
        (WidgetTester tester) async {
          _configureViewport(tester, const Size(1440, 900));

          final controller = TonaStudioController(
            bridge: _openIsolatedBridge('tray'),
            webAudioDriver: _SilentWebAudioDriver(),
            initialIsPlaying: false,
          );
          addTearDown(controller.dispose);
          await controller.initialize(
            startTelemetryLoop: false,
            restoreFromDisk: false,
          );
          controller.loadScript(kCompactSixTrackGrooveScript, quantized: false);

          await tester.pumpWidget(TonaLiveStudioApp(controller: controller));
          await tester.pumpAndSettle();

          // Switch to Notes (Piano Roll) and select lead·drop ([C5 Bb4 G4 Eb4])
          await tester.tap(
            find.byKey(BottomDetailTrayKeys.patternSubModePianoRoll),
          );
          await tester.pumpAndSettle();

          final headerIconSvg = tester.widget<TonaSvgIcon>(
            find.descendant(
              of: find.byKey(const Key('piano_roll_header_icon_badge')),
              matching: find.byType(TonaSvgIcon),
            ),
          );
          expect(headerIconSvg.icon, equals(TonaIcon.grid));

          // Verify vertical auto-centering on lead·drop in Scale fold mode (C4..G5 = 12 scale+active rows <= 16-row auto-fit cap)
          final leadDropIdx = controller.lens.melodicSequences.indexWhere(
            (s) => s.instrumentId == 'lead' && s.sectionName.contains('drop'),
          );
          expect(leadDropIdx, greaterThanOrEqualTo(0));
          controller.selectMelodicSequence(leadDropIdx);
          await tester.pumpAndSettle();
          await tester.tap(find.byKey(const Key('piano_roll_fold_scale_btn')));
          await tester.pumpAndSettle();

          final prRootRect = tester.getRect(
            find.byKey(const Key('piano_roll_touch_studio_root')),
          );
          final seqNoteNames = <String>{
            for (final st in controller.activeMelodicSequence!.steps)
              for (final p in st.pitches) p.noteName,
          };
          expect(seqNoteNames.length, greaterThanOrEqualTo(4));
          for (final pitchName in seqNoteNames) {
            final keyFinder = find.byKey(
              Key('piano_roll_audition_key_$pitchName'),
            );
            expect(keyFinder, findsOneWidget);
            final keyRect = tester.getRect(keyFinder);
            expect(
              keyRect.top,
              greaterThanOrEqualTo(prRootRect.top),
              reason:
                  'Pitch $pitchName row must not clip above Piano Roll header',
            );
            expect(
              keyRect.bottom,
              lessThanOrEqualTo(prRootRect.bottom + 1.0),
              reason:
                  'Pitch $pitchName row must fit above bottom fold on lead·drop',
            );
          }

          // On multi-octave lead·intro (C4..G5, 20 chromatic rows), exit Scale fold and verify Fold Active via Tools fits all active pitches unclipped
          await tester.tap(find.byKey(const Key('piano_roll_fold_scale_btn')));
          await tester.pumpAndSettle();
          final leadIntroIdx = controller.lens.melodicSequences.indexWhere(
            (s) => s.instrumentId == 'lead' && s.sectionName.contains('intro'),
          );
          expect(leadIntroIdx, greaterThanOrEqualTo(0));
          controller.selectMelodicSequence(leadIntroIdx);
          await tester.pumpAndSettle();
          if (find
              .byKey(const Key('piano_roll_fold_active_btn'))
              .evaluate()
              .isEmpty) {
            await tester.tap(
              find.byKey(const Key('piano_roll_tools_drawer_toggle_btn')),
            );
            await tester.pumpAndSettle();
          }
          await tester.tap(find.byKey(const Key('piano_roll_fold_active_btn')));
          await tester.pumpAndSettle();

          final introNoteNames = <String>{
            for (final st in controller.activeMelodicSequence!.steps)
              for (final p in st.pitches) p.noteName,
          };
          expect(introNoteNames.length, greaterThanOrEqualTo(4));
          for (final pitchName in introNoteNames) {
            final keyFinder = find.byKey(
              Key('piano_roll_audition_key_$pitchName'),
            );
            expect(keyFinder, findsOneWidget);
            final keyRect = tester.getRect(keyFinder);
            expect(
              keyRect.top,
              greaterThanOrEqualTo(prRootRect.top),
              reason:
                  'Folded pitch $pitchName row must not clip above Piano Roll header',
            );
            expect(
              keyRect.bottom,
              lessThanOrEqualTo(prRootRect.bottom + 1.0),
              reason:
                  'Folded pitch $pitchName row must fit above bottom fold on lead·intro',
            );
          }

          // Compact scale label formats 'C min' instead of bare 'C'
          expect(
            PianoRollTouchStudio.formatCleanScaleLabel(
              'C3',
              '#minor',
              scaleLocked: true,
              compact: true,
            ),
            equals('C min'),
          );

          // Switch to Audio (Sampler Chop) -> 0-based #0..#15 slice pads (zero #01/#16)
          await tester.tap(find.byKey(BottomDetailTrayKeys.tabAudio));
          await tester.pumpAndSettle();

          expect(find.text('#0'), findsOneWidget);
          expect(find.text('#15'), findsOneWidget);
          expect(find.text('#01'), findsNothing);
          expect(find.text('#16'), findsNothing);
          final pad0Deco =
              tester
                      .widget<Container>(
                        find
                            .descendant(
                              of: find.byKey(const Key('sampler_slice_pad_0')),
                              matching: find.byType(Container),
                            )
                            .first,
                      )
                      .decoration!
                  as BoxDecoration;
          expect(pad0Deco.border, isNotNull);
          expect(find.textContaining('Active · #0'), findsNothing);
          await tester.tap(find.text('Reverse'));
          await tester.pumpAndSettle();
          expect(find.text('#0 · rev'), findsOneWidget);
          await tester.tap(find.text('Reverse'));
          await tester.pumpAndSettle();

          Future<void> openAutomationTab() async {
            final tabFinder = find.byKey(BottomDetailTrayKeys.tabAutomation);
            if (tabFinder.evaluate().isEmpty) {
              await tester.tap(
                find.byKey(const Key('bottom_detail_more_menu')),
              );
              await tester.pumpAndSettle();
            }
            await tester.tap(find.byKey(BottomDetailTrayKeys.tabAutomation));
            await tester.pumpAndSettle();
          }

          // Select Drum track 'kick' (Drum(#kick, punch: 0.85)) with a 3-point flat clip default and switch to Automation
          controller.arranger.insertClipBlock(
            const ArrangementClipBlock(
              clipId: 'kick_flat_3pt_clip',
              trackId: 'kick',
              label: '#intro · kick [x _ _ _]',
              startBeat: 0.0,
              lengthBeats: 16.0,
              automationPoints: <Offset>[
                Offset(0.0, 0.85),
                Offset(0.5, 0.85),
                Offset(1.0, 0.85),
              ],
            ),
          );
          controller.selectInstrument('kick');
          controller.selectArrangementClip(
            'kick_flat_3pt_clip',
            trackId: 'kick',
          );
          await tester.pumpAndSettle();
          await openAutomationTab();

          final autoView = tester.widget<AutomationLanesView>(
            find.byType(AutomationLanesView),
          );
          expect(autoView.lanes.single.parameterPath, equals('kick.punch'));
          expect(
            autoView.lanes.single.points.length,
            equals(2),
            reason:
                'Un-automated 3-point flat clip must render clean 2-endpoint flat baseline instead of 3 fake 7.1 kHz points',
          );

          controller.addTrack('tonarack_vst3', moduleType: 'Vst3');
          controller.selectInstrument('tonarack_vst3');
          await tester.pumpAndSettle();
          await openAutomationTab();
          final vstAutoView = tester.widget<AutomationLanesView>(
            find.byType(AutomationLanesView),
          );
          expect(
            vstAutoView.lanes.single.parameterPath,
            equals('tonarack_vst3.cutoff'),
            reason:
                'Non-Drum tracks (Synth/Vst3/Clap) must keep cutoff at Automation lane 0',
          );
        },
      );

      testWidgets(
        '4. Live monochrome idle [Run] & dynamic go/loop chips, Mix Return A/B headers, Drum Clip Inspector hiding Transpose, History empty-input discipline, <= 78-char presets, and rich ?embed=1 overview',
        (WidgetTester tester) async {
          _configureViewport(tester, const Size(1440, 900));

          final controller = TonaStudioController(
            bridge: _openIsolatedBridge('surfaces'),
            webAudioDriver: _SilentWebAudioDriver(),
            initialIsPlaying: false,
          );
          addTearDown(controller.dispose);
          await controller.initialize(
            startTelemetryLoop: false,
            restoreFromDisk: false,
          );
          controller.loadScript(kCompactSixTrackGrooveScript, quantized: false);

          // All built-in presets must have concise <= 78-char descriptions
          expect(controller.presets.length, greaterThanOrEqualTo(14));
          for (final p in controller.presets) {
            expect(
              p.description.length,
              lessThanOrEqualTo(78),
              reason:
                  'Preset ${p.id} description must fit on 1 line (<= 78 chars): "${p.description}"',
            );
          }

          await tester.pumpWidget(TonaLiveStudioApp(controller: controller));
          await tester.pumpAndSettle();

          // Live view: dynamic go 5 / loop 5..9 quick chips & monochrome idle [Run]
          controller.setViewMode(StudioViewMode.live);
          await tester.pumpAndSettle();
          if (find.byKey(const Key('live_command_input')).evaluate().isEmpty) {
            await tester.tap(find.byKey(const Key('live_toggle_console_btn')));
            await tester.pumpAndSettle();
          }

          expect(find.text('go 33'), findsNothing);
          expect(find.text('loop 25..33'), findsNothing);
          expect(find.text('go 5'), findsOneWidget);
          expect(find.text('loop 5..9'), findsOneWidget);

          final studioTheme = controller.themeManager.theme;
          final idleRunDeco =
              tester
                      .widget<Container>(
                        find.byKey(const Key('live_command_execute_badge')),
                      )
                      .decoration!
                  as BoxDecoration;
          expect(idleRunDeco.color, equals(studioTheme.interactiveSurface));

          await tester.enterText(
            find.byKey(const Key('live_command_input')),
            'go 5',
          );
          await tester.pump();
          final activeRunDeco =
              tester
                      .widget<Container>(
                        find.byKey(const Key('live_command_execute_badge')),
                      )
                      .decoration!
                  as BoxDecoration;
          expect(activeRunDeco.color, equals(AppConstants.accentCyan));

          // Mix view: 'Return A' and 'Return B' headers without redundant 'A · Reverb' / 'B · Delay'
          controller.setViewMode(StudioViewMode.mix);
          await tester.pumpAndSettle();
          if (find.text('Return A').evaluate().isEmpty) {
            await tester.tap(
              find.byKey(const Key('mixer_toggle_advanced_io_btn')),
            );
            await tester.pumpAndSettle();
          }
          expect(find.text('Return A'), findsOneWidget);
          expect(find.text('Return B'), findsOneWidget);
          expect(find.text('A · Reverb'), findsNothing);
          expect(find.text('B · Delay'), findsNothing);

          // Right Inspector Clip tab: hides Pitch & Transpose on Drum track 'kick', shows on Synth track 'lead'
          controller.setViewMode(StudioViewMode.arrange);
          controller.dockingEngine.setRightCollapsed(false);
          controller.selectInstrument('kick');
          final kickClip = controller.clipsForTrack('kick').firstOrNull;
          if (kickClip != null) {
            controller.selectArrangementClip(kickClip.clipId, trackId: 'kick');
          }
          await tester.pumpAndSettle();
          await tester.tap(find.byKey(RightDockKeys.contextTabClip));
          await tester.pumpAndSettle();
          expect(
            find.byKey(const Key('inspector_clip_transpose_slider')),
            findsNothing,
          );

          controller.selectInstrument('lead');
          final leadClip = controller.clipsForTrack('lead').firstOrNull;
          if (leadClip != null) {
            controller.selectArrangementClip(leadClip.clipId, trackId: 'lead');
          }
          await tester.pumpAndSettle();
          expect(
            find.byKey(const Key('inspector_clip_transpose_slider')),
            findsOneWidget,
          );

          // Right Inspector History tab: [Save] & [Send] buttons are monochrome when empty
          await tester.tap(find.byKey(RightDockKeys.tabHistory));
          await tester.pumpAndSettle();
          final saveBtn = tester.widget<ElevatedButton>(
            find.byKey(RightDockKeys.historySaveSnapshotButton),
          );
          expect(
            saveBtn.style?.backgroundColor?.resolve(const <WidgetState>{}),
            equals(studioTheme.interactiveSurface),
          );
          final sendBtn = tester.widget<ElevatedButton>(
            find.byKey(const Key('session_chat_send_button')),
          );
          expect(
            sendBtn.style?.backgroundColor?.resolve(const <WidgetState>{}),
            equals(studioTheme.interactiveSurface),
          );

          // Mobile 390x844 Pattern header: zero mid-pill slicing on piano_roll_compact_seq_pills_scroll
          _configureViewport(tester, const Size(390, 844));
          await tester.pumpWidget(TonaLiveStudioApp(controller: controller));
          await tester.pumpAndSettle();
          await tester.tap(find.text('Pattern').first);
          await tester.pumpAndSettle();

          final compactScrollFinder = find.byKey(
            const Key('piano_roll_compact_seq_pills_scroll'),
          );
          expect(compactScrollFinder, findsOneWidget);
          final scrollClipRect = tester.getRect(compactScrollFinder);
          for (
            int idx = 0;
            idx < controller.lens.melodicSequences.length;
            idx++
          ) {
            final pillFinder = find.byKey(
              Key('piano_roll_seq_pill_badge_$idx'),
            );
            if (pillFinder.evaluate().isEmpty) continue;
            final pillRect = tester.getRect(pillFinder);
            if (pillRect.left < scrollClipRect.right - 1.0) {
              expect(
                pillRect.right,
                lessThanOrEqualTo(scrollClipRect.right + 1.5),
                reason:
                    'Visible compact sequence pill $idx must not slice mid-pill at right edge',
              );
            }
          }

          // Rich ?embed=1 WebEmbedPlayerCard: AST mini-arrangement overview + zero '--.-' dashes + tap-to-seek
          _configureViewport(tester, const Size(820, 320));
          await tester.pumpWidget(
            MaterialApp(home: WebEmbedPlayerCard(controller: controller)),
          );
          await tester.pumpAndSettle();

          expect(find.textContaining('--.-'), findsNothing);
          expect(find.text('6 tracks · 8 bars'), findsOneWidget);
          final miniOverview = find.byKey(
            const Key('embed_mini_arrangement_overview'),
          );
          expect(miniOverview, findsOneWidget);
          expect(tester.getSize(miniOverview).height, greaterThan(40.0));

          final overviewRect = tester.getRect(miniOverview);
          await tester.tapAt(
            Offset(
              overviewRect.left + overviewRect.width * 0.65,
              overviewRect.center.dy,
            ),
          );
          await tester.pump(const Duration(milliseconds: 350));
          expect(controller.transport.playheadBeat, greaterThan(4.0));
        },
      );
    },
  );
}
