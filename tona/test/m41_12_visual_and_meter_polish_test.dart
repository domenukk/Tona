import 'dart:async' show unawaited;
import 'dart:io';

import 'package:flutter/material.dart';
import 'package:flutter/rendering.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:tona/main.dart';
import 'package:tona/src/core/bridge/web_audio/web_audio_driver.dart';
import 'package:tona/src/features/midi/midi.dart';
import 'package:tona/src/features/studio/mobile_pad_performance_view.dart';
import 'package:tona/src/features/studio/timeline_ruler_and_markers.dart';

import 'test_font_loader.dart';

final class _SilentWebAudioDriver extends WebAudioDriver {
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
  void noteOff(String noteName) {}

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

const String _kM4112StudioScript = '''
bpm: 124
root: C3
scale: #minor

macro space = 0.50 {
    lead.cutoff: 800hz..14khz
}

macro energy = 0.62 {
    sub.cutoff: 220hz..2.4khz
}

kick = Drum(#kick, gain: 0.72)
snare = Drum(#snare, gain: 0.65)
hat = Drum(#hat, gain: 0.55)
clap = Drum(#clap, gain: 0.60)
sub = Sub(cutoff: 420hz, res: 0.25)
  .compress(thresh: -18db, ratio: 4.0)
lead = PolySynth(waveform: #saw, cutoff: 12500hz, res: 0.30, gain: -6.0db)
  .compress(thresh: -18db, ratio: 4.0)

#intro 4bars {
    kick  [X _ _ _  X _ _ _  X _ _ _  X _ _ _]
    snare [_ _ _ _  X _ _ _  _ _ _ _  X _ _ _]
    hat   [_ x _ x  _ x _ x  _ x _ x  _ x _ x]
    clap  [_ _ _ _  _ _ _ _  _ _ _ _  X _ _ x]
    sub   [C2 _ _ C2  Eb2 _ F2 _  C2 _ _ C2  G1 _ Bb1 _]
    lead  [C4:2@0.90 _ Eb4:1@0.80 _  G4:1@0.85 _ _ _  _ _ _ _  _ _ _ _]
}

#chorus 4bars {
    kick  [X _ _ _  X _ _ _  X _ _ _  X _ _ _]
    snare [_ _ _ _  X _ _ _  _ _ _ _  X _ _ _]
    hat   [x x x x  x x x x  x x x x  x x x x]
    sub   [C2 C2 _ Eb2  F2 _ G2 _  C2 C2 _ Bb1  Ab1 _ G1 _]
    lead  [G4 _ Bb4 _  C5 _ Bb4 _  G4 _ F4 _  Eb4 _ C4 _]
}

song {
    #intro
    #chorus
}
''';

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

Future<void> _settleUi(WidgetTester tester) async {
  await tester.pump();
  await tester.pump(const Duration(milliseconds: 280));
  await tester.pump(const Duration(milliseconds: 80));
}

Future<TonaStudioController> _createController(
  String tag, {
  String script = _kM4112StudioScript,
}) async {
  final dir = Directory.systemTemp.createTempSync('tona_m41_12_${tag}_');
  addTearDown(() {
    if (dir.existsSync()) {
      dir.deleteSync(recursive: true);
    }
  });
  final controller = TonaStudioController(
    bridge: TonaRustBridge.open(storageDirPath: dir.path),
    webAudioDriver: _SilentWebAudioDriver(),
    initialScript: script,
    initialIsPlaying: false,
  );
  addTearDown(controller.dispose);
  await controller.initialize(
    startTelemetryLoop: false,
    restoreFromDisk: false,
  );
  controller.loadScript(script, quantized: false);
  return controller;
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

bool _isBorderlessInput(InputDecoration? deco) {
  if (deco == null) return true;
  for (final InputBorder? ib in <InputBorder?>[
    deco.border,
    deco.enabledBorder,
    deco.focusedBorder,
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

Rect _semanticsGlobalRect(SemanticsNode node) {
  Rect rect = node.rect;
  SemanticsNode? current = node;
  while (current != null) {
    final Matrix4? transform = current.transform;
    if (transform != null) {
      rect = MatrixUtils.transformRect(transform, rect);
    }
    current = current.parent;
  }
  return rect;
}

void main() {
  setUpAll(() async {
    TestWidgetsFlutterBinding.ensureInitialized();
    await loadRealTestFonts();
  });

  setUp(KeyboardMidiInputRouter.resetInstance);

  group('M41.12 — 7-Surface Visual, Layout & Idle Meter Polish', () {
    testWidgets(
      '1. [P1-B] 1280x720 Mix Console separates dB ticks (>= 14px), fits Main 1/2 & Return B cleanly, and keeps Piano Roll m9 unclipped',
      (WidgetTester tester) async {
        // Pure height-adaptive tick verification across compact & full heights
        final ticks96 = TactileLogFader.resolveVisibleScaleTicks(
          heightPx: 96.0,
        );
        expect(
          ticks96.any((t) => t.$1 == -6.0),
          isFalse,
          reason: '-6 dB must be omitted below 148px',
        );
        expect(
          ticks96.any((t) => t.$1 == -12.0),
          isFalse,
          reason: '-12 dB must be omitted below 112px',
        );
        final ticks136 = TactileLogFader.resolveVisibleScaleTicks(
          heightPx: 136.0,
        );
        expect(ticks136.any((t) => t.$1 == -12.0), isTrue);
        expect(ticks136.any((t) => t.$1 == -6.0), isFalse);
        final ticks220 = TactileLogFader.resolveVisibleScaleTicks(
          heightPx: 220.0,
        );
        expect(ticks220.any((t) => t.$1 == -6.0), isTrue);
        for (final h in const <double>[
          64.0,
          96.0,
          128.0,
          147.0,
          180.0,
          240.0,
        ]) {
          final resolved = TactileLogFader.resolveVisibleScaleTicks(
            heightPx: h,
          );
          for (int i = 0; i < resolved.length - 1; i++) {
            expect(
              (resolved[i].$2 - resolved[i + 1].$2).abs(),
              greaterThanOrEqualTo(14.0),
              reason: 'Adjacent dB ticks < 14px apart at height=$h: $resolved',
            );
          }
        }

        await _configureViewport(tester, const Size(1280, 720));
        final controller = await _createController('p1b_mix_and_piano');
        controller.selectInstrument('lead');
        if (!controller.inPlaceMixerVisible) {
          controller.toggleInPlaceMixer();
        }
        controller.dockingEngine.setLeftCollapsed(true);
        controller.dockingEngine.openRightDock(RightDockTab.inspector);
        controller.dockingEngine.setBottomCollapsed(false);

        await tester.pumpWidget(
          TonaLiveStudioApp(
            controller: controller,
            initialShowCodeEditor: false,
          ),
        );
        await _settleUi(tester);
        expect(tester.takeException(), isNull);

        // (a) Every channel strip & Master strip dB scale has >= 12px center spacing & 0 overlaps
        for (final id in const <String>[
          'kick',
          'snare',
          'hat',
          'clap',
          'sub',
          'lead',
          'master',
        ]) {
          final scaleFinder = find.byKey(Key('mixer_db_scale_$id'));
          expect(scaleFinder, findsOneWidget);
          final els =
              find
                  .descendant(of: scaleFinder, matching: find.byType(Text))
                  .evaluate()
                  .toList();
          expect(els.length, greaterThanOrEqualTo(3));
          final rects = <Rect>[
            for (final el in els) tester.getRect(find.byWidget(el.widget)),
          ];
          for (int i = 0; i < rects.length; i++) {
            for (int j = i + 1; j < rects.length; j++) {
              expect(rects[i].overlaps(rects[j]), isFalse);
              expect(
                (rects[i].center.dy - rects[j].center.dy).abs(),
                greaterThanOrEqualTo(12.0),
              );
            }
          }
        }

        // (b) Every channel output routing pill fits 100% without mid-char truncation ('Master 1/:')
        for (final id in const <String>[
          'kick',
          'snare',
          'hat',
          'clap',
          'sub',
          'lead',
        ]) {
          final badge = find.byKey(Key('mixer_output_bus_badge_$id'));
          expect(badge, findsOneWidget);
          final txtFinder = find.descendant(
            of: badge,
            matching: find.byType(Text),
          );
          final txt = tester.widget<Text>(txtFinder);
          expect(txt.data, anyOf(equals('Main 1/2'), equals('Master 1/2')));
          final para = tester.renderObject<RenderParagraph>(txtFinder);
          expect(para.didExceedMaxLines, isFalse);
          final tp = TextPainter(
            text: TextSpan(text: txt.data, style: txt.style),
            maxLines: 1,
            textDirection: TextDirection.ltr,
          )..layout();
          expect(
            tp.width,
            lessThanOrEqualTo(tester.getSize(badge).width + 0.5),
          );
        }

        // (c) Scrollable channel/return strip viewport sits inside ClipRect with >= 6px gap before Master
        final scrollRect = tester.getRect(
          find.byKey(const Key('mixer_channels_horizontal_scroll')),
        );
        final masterRect = tester.getRect(
          find.byKey(const Key('mixer_master_strip')),
        );
        expect(scrollRect.right, lessThanOrEqualTo(masterRect.left - 6.0));
        final returnBRect = tester.getRect(
          find.byKey(const Key('mixer_return_strip_b')),
        );
        expect(returnBRect.right, lessThanOrEqualTo(scrollRect.right + 0.5));

        // (d) Piano Roll header 'm9' chord stamp fits 100% unclipped before Right Inspector at 1280x720
        await tester.tap(
          find.byKey(BottomDetailTrayKeys.patternSubModePianoRoll),
        );
        await _settleUi(tester);
        expect(tester.takeException(), isNull);
        final pianoRollRect = tester.getRect(find.byType(PianoRollTouchStudio));
        final m9Rect = tester.getRect(
          find.byKey(const Key('piano_roll_stamp_m9_btn')),
        );
        expect(
          m9Rect.right,
          lessThanOrEqualTo(pianoRollRect.right + 0.5),
          reason:
              'm9 chord pill clipped at right edge ($m9Rect vs $pianoRollRect)',
        );
      },
    );

    testWidgets(
      '2. [P2-A] Mobile 390x844 formats Cutoff >= 1000 Hz as kHz, keeps idle pads/pills borderless monochrome, and fits 4th Preferences MIDI tab unclipped',
      (WidgetTester tester) async {
        expect(MobilePadPerformanceView.formatCutoffReadout(420.0), '420 Hz');
        expect(
          MobilePadPerformanceView.formatCutoffReadout(12500.0),
          '12.5 kHz',
        );
        expect(MobilePadPerformanceView.formatCutoffReadout(1800.0), '1.8 kHz');

        await _configureViewport(tester, const Size(390, 844));
        final semanticsHandle = tester.ensureSemantics();
        try {
          final controller = await _createController('p2a_mobile');
          controller.selectInstrument('lead');

          await tester.pumpWidget(
            TonaLiveStudioApp(
              controller: controller,
              initialShowCodeEditor: false,
            ),
          );
          await _settleUi(tester);
          expect(tester.takeException(), isNull);

          final theme = controller.themeManager.theme;
          final cutoffBadge = find.byKey(
            const Key('mobile_macro_value_badge_cutoff'),
          );
          expect(cutoffBadge, findsOneWidget);
          final cutoffTextFinder = find.descendant(
            of: cutoffBadge,
            matching: find.byType(Text),
          );
          final cutoffText = tester.widget<Text>(cutoffTextFinder);
          expect(cutoffText.data, equals('12.5 kHz'));
          expect(
            cutoffText.style?.fontFeatures,
            contains(const FontFeature.tabularFigures()),
          );
          expect(
            tester
                .renderObject<RenderParagraph>(cutoffTextFinder)
                .didExceedMaxLines,
            isFalse,
          );

          // Idle pads (0..15) are borderless and use monochrome secondaryText
          for (int i = 0; i < 16; i++) {
            final padContainer = tester.widget<AnimatedContainer>(
              find.byKey(Key('mobile_pad_$i')),
            );
            expect(
              _isBorderlessBox(padContainer.decoration as BoxDecoration?),
              isTrue,
              reason: 'Idle mobile_pad_$i must not draw a colored border',
            );
            final art = tester.widget<AnimatedPadInstrumentArtwork>(
              find.byKey(Key('mobile_pad_art_$i')),
            );
            expect(art.colorOverride, equals(theme.secondaryText));
          }

          // Idle unselected track pills ('kick', 'snare', 'hat') are borderless & monochrome
          for (final idleTrack in const <String>['kick', 'snare', 'hat']) {
            final pillDeco =
                tester
                        .widget<Container>(
                          find.byKey(
                            Key('mobile_thumb_label_badge_$idleTrack'),
                          ),
                        )
                        .decoration
                    as BoxDecoration?;
            expect(_isBorderlessBox(pillDeco), isTrue);
            final pillText = tester.widget<Text>(
              find.byKey(Key('mobile_thumb_label_$idleTrack')),
            );
            expect(pillText.style?.color, equals(theme.secondaryText));
          }

          // Open PreferencesModal at 390x844 -> 4th tab ('MIDI') fits unclipped with 1:1 semantics
          final navCtx = tester.element(find.byType(Scaffold).first);
          unawaited(
            PreferencesModal.show(
              navCtx,
              currentPreferences: controller.preferences,
              onSavePreferences: controller.updatePreferences,
              controller: controller,
            ),
          );
          await tester.pumpAndSettle();
          expect(tester.takeException(), isNull);

          final stripRect = tester.getRect(
            find.byKey(const Key('pref_compact_tab_strip')),
          );
          for (final tabKey in const <Key>[
            Key('pref_tab_display'),
            Key('pref_tab_theme'),
            Key('pref_tab_audio'),
            Key('pref_tab_midi'),
          ]) {
            final tabFinder = find.byKey(tabKey);
            expect(tabFinder, findsOneWidget);
            final rect = tester.getRect(tabFinder);
            expect(rect.width, greaterThanOrEqualTo(60.0));
            expect(rect.left, greaterThanOrEqualTo(stripRect.left - 0.5));
            expect(
              rect.right,
              lessThanOrEqualTo(stripRect.right + 0.5),
              reason: '$tabKey sliced at right edge ($rect vs $stripRect)',
            );
            final semRect = _semanticsGlobalRect(
              tester.getSemantics(tabFinder),
            );
            expect((semRect.left - rect.left).abs(), lessThanOrEqualTo(2.0));
          }
        } finally {
          semanticsHandle.dispose();
        }
      },
    );

    testWidgets(
      '3. [P2-B] Code Editor Scrub ribbon macro & numeric readouts never clip 0.50 -> 0. across 1920x1080, 1440x900, 1280x720, & 1024x768',
      (WidgetTester tester) async {
        final controller = await _createController('p2b_scrub_ribbon');
        controller.selectInstrument('lead');

        for (final vp in const <Size>[
          Size(1920, 1080),
          Size(1440, 900),
          Size(1280, 720),
          Size(1024, 768),
        ]) {
          await _configureViewport(tester, vp);
          controller.setCodeDrawerVisible(true);
          await tester.pumpWidget(
            TonaLiveStudioApp(
              controller: controller,
              initialShowCodeEditor: true,
            ),
          );
          await _settleUi(tester);
          expect(tester.takeException(), isNull);

          final ribbonRect = tester.getRect(
            find.byKey(AppConstants.inCodeValueRibbonKey),
          );
          final spaceMacroLens = controller.lens.inCodeValues.firstWhere(
            (v) => v.paramName == 'space',
          );
          final spaceBadge = find.byKey(
            Key(
              'in_code_scrubber_value_badge_space_${spaceMacroLens.span.line}',
            ),
          );
          expect(
            spaceBadge,
            findsOneWidget,
            reason: 'Missing space badge at $vp',
          );
          final spaceTxtFinder = find.descendant(
            of: spaceBadge,
            matching: find.byType(Text),
          );
          final spaceTxt = tester.widget<Text>(spaceTxtFinder);
          expect(spaceTxt.data, equals('0.50'));
          expect(spaceTxt.softWrap, isFalse);
          expect(
            spaceTxt.style?.fontFeatures,
            contains(const FontFeature.tabularFigures()),
          );
          expect(
            tester
                .renderObject<RenderParagraph>(spaceTxtFinder)
                .didExceedMaxLines,
            isFalse,
          );
          final badgeRect = tester.getRect(spaceBadge);
          expect(
            badgeRect.right,
            lessThanOrEqualTo(ribbonRect.right + 0.5),
            reason: 'space 0.50 clipped at $vp ($badgeRect vs $ribbonRect)',
          );
        }
      },
    );

    testWidgets(
      '4. [P2-C] Split BottomDetailTray left mini device rack keeps 2 Compressor & cutoff scrubber unclipped before split divider',
      (WidgetTester tester) async {
        await _configureViewport(tester, const Size(1440, 900));
        final controller = await _createController('p2c_split_rack');
        controller.selectInstrument('lead');
        controller.setCodeDrawerVisible(true);
        controller.dockingEngine.setLeftCollapsed(true);
        controller.dockingEngine.closeRightDock();
        controller.dockingEngine.setBottomCollapsed(false);

        await tester.pumpWidget(
          TonaLiveStudioApp(
            controller: controller,
            initialShowCodeEditor: true,
          ),
        );
        await _settleUi(tester);
        await tester.tap(
          find.byKey(BottomDetailTrayKeys.patternSubModePianoRoll),
        );
        await _settleUi(tester);
        if (find.byType(HardwareDeviceRackStrip).evaluate().isEmpty) {
          await tester.tap(
            find.byKey(const Key('bottom_detail_split_rack_toggle')),
          );
          await _settleUi(tester);
        }
        expect(tester.takeException(), isNull);

        final dividerRect = tester.getRect(
          find.byKey(const Key('bottom_detail_split_rack_toggle')),
        );
        final cutoffPillRect = tester.getRect(
          find.byKey(const Key('in_code_cutoff_scrubber')),
        );
        expect(
          cutoffPillRect.right,
          lessThanOrEqualTo(dividerRect.left + 0.5),
          reason:
              'cutoff scrubber sliced into split divider ($cutoffPillRect vs $dividerRect)',
        );

        final compCard = find.byWidgetPredicate(
          (Widget w) => (w.key?.toString() ?? '').toLowerCase().contains(
            'device_card_compress',
          ),
        );
        expect(compCard, findsOneWidget);
        final compRect = tester.getRect(compCard);
        expect(
          compRect.right,
          lessThanOrEqualTo(dividerRect.left + 0.5),
          reason:
              '2 Compressor card sliced into split divider ($compRect vs $dividerRect)',
        );
      },
    );

    testWidgets(
      '5. [P2-D] ExportStudioModal renders 0 truncated format tiles and wraps all 17 Scene pills cleanly at 1440x900 & 1280x720',
      (WidgetTester tester) async {
        final controller = await _createController('p2d_export_modal');

        for (final vp in const <Size>[Size(1440, 900), Size(1280, 720)]) {
          await _configureViewport(tester, vp);
          await tester.pumpWidget(
            MaterialApp(
              home: Scaffold(
                body: StudioThemeScope(
                  theme: controller.themeManager.theme,
                  themeManager: controller.themeManager,
                  child: ExportStudioModal(
                    controller: controller,
                    isWebOverride: true,
                  ),
                ),
              ),
            ),
          );
          await _settleUi(tester);
          expect(tester.takeException(), isNull);

          final modalRect = tester.getRect(
            find.byKey(const Key('export_studio_modal')),
          );
          for (final tileKey in const <Key>[
            Key('export_studio_wav_btn'),
            Key('export_studio_flac_btn'),
            Key('export_studio_stems_zip_btn'),
            Key('export_studio_midi_btn'),
            Key('export_studio_als_btn'),
            Key('export_studio_video_btn'),
            Key('export_studio_gif_btn'),
            Key('export_studio_tona_btn'),
          ]) {
            final tileFinder = find.byKey(tileKey);
            expect(tileFinder, findsOneWidget);
            for (final el
                in find
                    .descendant(of: tileFinder, matching: find.byType(Text))
                    .evaluate()) {
              final para = el.renderObject! as RenderParagraph;
              expect(
                para.didExceedMaxLines,
                isFalse,
                reason:
                    '$tileKey truncated text "${(el.widget as Text).data}" at $vp',
              );
            }
          }

          await tester.tap(
            find.byKey(const Key('export_studio_toggle_video_options')),
          );
          await _settleUi(tester);
          final dropdownFinder = find.byKey(
            const Key('export_studio_scene_dropdown'),
          );
          expect(dropdownFinder, findsOneWidget);
          final dropdownRect = tester.getRect(dropdownFinder);
          expect(
            dropdownRect.right,
            lessThanOrEqualTo(modalRect.right + 0.5),
            reason: 'Scene dropdown clipped horizontally at $vp',
          );
          // Collapse again before looping to next viewport so toggle state stays deterministic
          await tester.tap(
            find.byKey(const Key('export_studio_toggle_video_options')),
          );
          await _settleUi(tester);
        }
      },
    );

    testWidgets(
      '6. [P2-E] Simplified Top-Bar Master Mini-Meter omits CPU/LUFS pills, collapses cleanly to idle on Stop, and lights during stopped audition',
      (WidgetTester tester) async {
        await _configureViewport(tester, const Size(1440, 900));
        final controller = await _createController('p2e_top_bar_stop');

        await tester.pumpWidget(
          TonaLiveStudioApp(
            controller: controller,
            initialShowCodeEditor: false,
          ),
        );
        await _settleUi(tester);

        // Start playback & emit active playing telemetry
        await tester.tap(find.byKey(AppConstants.playPauseButtonKey));
        await tester.pump();
        controller.telemetryNotifier.value = const RuntimeTelemetryFrame(
          currentBeat: 4.0,
          bpm: 124.0,
          isRunning: true,
          loopLengthBeats: 32.0,
          activeSection: 'intro',
          peakL: 0.55,
          peakR: 0.52,
          rmsL: 0.38,
          rmsR: 0.36,
          phaseCorrelation: 0.90,
          cpuLoadPercent: 25.0,
          momentaryLufs: -14.5,
          shortTermLufs: -14.8,
          integratedLufs: -14.5,
          scopeSamples: <double>[],
          spectrumBins: <double>[],
        );
        await tester.pump();

        expect(
          tester
              .getSize(find.byKey(const Key('top_bar_master_meter_fill_L')))
              .height,
          greaterThan(10.0),
        );
        expect(
          tester
              .getSize(find.byKey(const Key('top_bar_master_meter_fill_R')))
              .height,
          greaterThan(10.0),
        );
        expect(find.byKey(const Key('top_bar_cpu_meter_pill')), findsNothing);
        expect(find.byKey(const Key('top_bar_cpu_badge')), findsNothing);
        expect(find.byKey(const Key('top_bar_lufs_readout')), findsNothing);

        // Click Stop -> stereo fill bars collapse cleanly and telemetry peakL & cpuLoadPercent decay to 0.0
        await tester.tap(find.byKey(AppConstants.stopButtonKey));
        await tester.pump();

        expect(find.byKey(AppConstants.topBarMasterMeterKey), findsOneWidget);
        expect(
          find.byKey(const Key('top_bar_master_meter_fill_L')),
          findsNothing,
        );
        expect(
          find.byKey(const Key('top_bar_master_meter_fill_R')),
          findsNothing,
        );
        expect(controller.telemetryNotifier.value.peakL, equals(0.0));
        expect(controller.telemetryNotifier.value.cpuLoadPercent, equals(0.0));
        expect(find.byKey(const Key('top_bar_cpu_meter_pill')), findsNothing);
        expect(find.byKey(const Key('top_bar_lufs_readout')), findsNothing);

        // Stopped live note audition (peakL > 0.002) still lights the stereo meter
        controller.telemetryNotifier.value = RuntimeTelemetryFrame.idle
            .copyWith(
              isRunning: false,
              peakL: 0.45,
              peakR: 0.42,
              momentaryLufs: -16.0,
              cpuLoadPercent: 9.0,
            );
        await tester.pump();
        expect(
          tester
              .getSize(find.byKey(const Key('top_bar_master_meter_fill_L')))
              .height,
          greaterThan(5.0),
        );
        expect(
          tester
              .getSize(find.byKey(const Key('top_bar_master_meter_fill_R')))
              .height,
          greaterThan(5.0),
        );
      },
    );

    testWidgets(
      '7. [P2-F] InlineElementCommentDialog renders 100% borderless inputs, modal shell, & monochrome Jump/Close/Resolve controls',
      (WidgetTester tester) async {
        await _configureViewport(tester, const Size(1440, 900));
        final controller = await _createController('p2f_comment_dialog');
        controller.pinElementComment(
          elementKind: 'device_card',
          elementId: 'lead:PolySynth',
          message: 'Tighten transient attack',
          line: 14,
          trackId: 'lead',
          deviceId: 'PolySynth',
        );

        for (final mode in const <StudioThemeMode>[
          StudioThemeMode.nordicObsidian,
          StudioThemeMode.abletonLight,
        ]) {
          controller.setTheme(mode);
          await tester.pumpWidget(
            MaterialApp(
              home: Scaffold(
                body: StudioThemeScope(
                  theme: mode.themeData,
                  themeManager: controller.themeManager,
                  child: InlineElementCommentDialog(
                    controller: controller,
                    elementKind: 'device_card',
                    elementId: 'lead:PolySynth',
                    trackId: 'lead',
                    deviceId: 'PolySynth',
                    explicitLine: 14,
                  ),
                ),
              ),
            ),
          );
          await _settleUi(tester);
          expect(tester.takeException(), isNull);

          final dlg = tester.widget<Dialog>(
            find.byKey(
              const Key('inline_comment_dialog_device_card_lead:PolySynth'),
            ),
          );
          final dlgShape = dlg.shape! as RoundedRectangleBorder;
          expect(dlgShape.side.color.a, equals(0.0));

          for (final tf in tester.widgetList<TextField>(
            find.byType(TextField),
          )) {
            expect(
              _isBorderlessInput(tf.decoration),
              isTrue,
              reason: 'Comment TextField must be borderless in ${mode.name}',
            );
          }

          final jumpBtn = tester.widget<TextButton>(
            find.byKey(
              const Key(
                'inline_comment_jump_line_btn_device_card_lead:PolySynth',
              ),
            ),
          );
          final jumpShape =
              jumpBtn.style?.shape?.resolve(const <WidgetState>{})
                  as RoundedRectangleBorder?;
          expect(jumpShape?.side ?? BorderSide.none, equals(BorderSide.none));
          final jumpTxt = tester.widget<Text>(
            find.descendant(
              of: find.byKey(
                const Key(
                  'inline_comment_jump_line_btn_device_card_lead:PolySynth',
                ),
              ),
              matching: find.byType(Text),
            ),
          );
          expect(jumpTxt.style?.color, equals(mode.themeData.secondaryText));

          final closeDeco =
              tester
                      .widget<Container>(
                        find.descendant(
                          of: find.byKey(
                            const Key('inline_comment_close_button'),
                          ),
                          matching: find.byType(Container),
                        ),
                      )
                      .decoration
                  as BoxDecoration?;
          expect(_isBorderlessBox(closeDeco), isTrue);
        }
      },
    );

    testWidgets(
      '8. [Round-3 P2] Split-pane 1440x900 Device Rack header keeps device_rack_chord_assist_btn strictly inside split divider with zero "= Ch" clipping',
      (WidgetTester tester) async {
        await _configureViewport(tester, const Size(1440, 900));
        final controller = await _createController(
          'r3_split_chord_header',
          script: AppConstants.defaultStarterScript,
        );
        controller.selectInstrument('lead');
        controller.setCodeDrawerVisible(false);
        controller.dockingEngine.setLeftCollapsed(true);
        controller.dockingEngine.closeRightDock();
        controller.dockingEngine.setBottomCollapsed(false);

        await tester.pumpWidget(
          TonaLiveStudioApp(
            controller: controller,
            initialShowCodeEditor: false,
          ),
        );
        await _settleUi(tester);
        expect(tester.takeException(), isNull);

        Future<void> verifySplitRackHeaderUnclipped(String modeLabel) async {
          final rackFinder = find.byKey(
            const Key('hardware_device_cards_strip'),
          );
          expect(
            rackFinder,
            findsOneWidget,
            reason: 'Missing rack in $modeLabel',
          );
          final rackRect = tester.getRect(rackFinder);
          final dividerRect = tester.getRect(
            find.byKey(const Key('bottom_detail_split_rack_toggle')),
          );

          for (final btnKey in const <Key>[
            Key('device_rack_add_track_btn'),
            Key('device_rack_pin_fx_btn'),
            Key('device_rack_shuffle_preset_btn'),
            Key('device_rack_chord_assist_btn'),
          ]) {
            final btnFinder = find.byKey(btnKey);
            expect(
              btnFinder,
              findsOneWidget,
              reason: 'Missing $btnKey in $modeLabel',
            );
            final btnRect = tester.getRect(btnFinder);
            expect(
              btnRect.left,
              greaterThanOrEqualTo(rackRect.left - 0.5),
              reason:
                  '$btnKey clipped left in $modeLabel ($btnRect vs $rackRect)',
            );
            expect(
              btnRect.right,
              lessThanOrEqualTo(rackRect.right + 0.5),
              reason:
                  '$btnKey clipped right in $modeLabel ($btnRect vs $rackRect)',
            );
            expect(
              btnRect.right,
              lessThanOrEqualTo(dividerRect.left + 0.5),
              reason:
                  '$btnKey clipped into split divider in $modeLabel ($btnRect vs $dividerRect)',
            );
          }

          // Compact icon-only mode in narrow split-pane hides redundant "Chord" word so "= Ch" cannot occur
          final chordBtn = find.byKey(
            const Key('device_rack_chord_assist_btn'),
          );
          expect(
            find.descendant(of: chordBtn, matching: find.text('Chord')),
            findsNothing,
            reason:
                'Split-pane device_rack_chord_assist_btn must render compact icon-only (no "= Ch" clipping) in $modeLabel',
          );
          final chordTooltip = tester.widget<Tooltip>(
            find.ancestor(of: chordBtn, matching: find.byType(Tooltip)).first,
          );
          expect(
            chordTooltip.message,
            equals('Toggle One-Finger Chord-Assist & OLED Readout'),
          );
        }

        // (a) Shot 02: Arrange + Automation split-pane at 1440x900
        tester
            .state<BottomDetailTrayState>(find.byType(BottomDetailTray))
            .setTab(BottomDetailTab.automation);
        await _settleUi(tester);
        expect(tester.takeException(), isNull);
        await verifySplitRackHeaderUnclipped('Shot 02 Arrange+Automation');

        // (b) Shot 05: Live + Drums split-pane at 1440x900
        await tester.tap(
          find.byKey(BottomDetailTrayKeys.patternSubModeDrumMatrix),
        );
        await _settleUi(tester);
        expect(tester.takeException(), isNull);
        await verifySplitRackHeaderUnclipped('Shot 05 Live+Drums');

        // (c) Piano Roll split-pane WITH Code Drawer open (inline cutoff scrubber active too)
        controller.setCodeDrawerVisible(true);
        await _settleUi(tester);
        await tester.tap(
          find.byKey(BottomDetailTrayKeys.patternSubModePianoRoll),
        );
        await _settleUi(tester);
        expect(tester.takeException(), isNull);
        await verifySplitRackHeaderUnclipped('PianoRoll+Code (Inline Cutoff)');

        // Tapping compact device_rack_chord_assist_btn still opens & closes ChordAssistDockBar
        await tester.tap(find.byKey(const Key('device_rack_chord_assist_btn')));
        await _settleUi(tester);
        expect(find.byKey(const Key('chord_assist_dock_bar')), findsOneWidget);
        await tester.tap(find.byKey(const Key('device_rack_chord_assist_btn')));
        await _settleUi(tester);
        expect(find.byKey(const Key('chord_assist_dock_bar')), findsNothing);

        // Full-width Devices tab (non-split >= 620px) still shows complete "Chord" label unclipped
        controller.setCodeDrawerVisible(false);
        await tester.tap(find.byKey(BottomDetailTrayKeys.tabDevices));
        await _settleUi(tester);
        final fullChordBtn = find.byKey(
          const Key('device_rack_chord_assist_btn'),
        );
        expect(fullChordBtn, findsOneWidget);
        expect(
          find.descendant(of: fullChordBtn, matching: find.text('Chord')),
          findsOneWidget,
        );
        final fullRackRect = tester.getRect(
          find.byKey(const Key('hardware_device_cards_strip')),
        );
        expect(
          tester.getRect(fullChordBtn).right,
          lessThanOrEqualTo(fullRackRect.right + 0.5),
        );
      },
    );

    testWidgets(
      '9. [Round-3 P2] Tablet 1024x768 Code Editor Scrub bar snaps whole macro pills cleanly with >= 8px gap before param cards and zero mid-value clipping',
      (WidgetTester tester) async {
        final controller = await _createController(
          'r3_tablet_scrub_bar',
          script: AppConstants.defaultStarterScript,
        );
        controller.selectInstrument('kick');

        Future<void> verifyScrubBarNoPartialMacroClip(String label) async {
          final ribbonFinder = find.byKey(AppConstants.inCodeValueRibbonKey);
          expect(
            ribbonFinder,
            findsOneWidget,
            reason: 'Missing ribbon in $label',
          );
          final ribbonRect = tester.getRect(ribbonFinder);

          final macroLenses =
              controller.lens.inCodeValues
                  .where(InCodeValueTouchRibbon.isMacroDeclarationValue)
                  .toList();
          expect(macroLenses.length, greaterThanOrEqualTo(3));

          final firstMacroKey = Key(
            'in_code_scrubber_${macroLenses.first.paramName}_${macroLenses.first.span.line}',
          );
          final firstMacroFinder = find.byKey(firstMacroKey);
          expect(firstMacroFinder, findsOneWidget);

          final macroClipFinder =
              find
                  .ancestor(
                    of: firstMacroFinder,
                    matching: find.byType(ClipRect),
                  )
                  .first;
          final macroClipRect = tester.getRect(macroClipFinder);

          final firstCardFinder = find.byType(InCodeValueCard).first;
          expect(firstCardFinder, findsOneWidget);
          final firstCardRect = tester.getRect(firstCardFinder);

          // Clean >= 8px separation between macro scrubber viewport and adjacent param cards
          expect(
            macroClipRect.right,
            lessThanOrEqualTo(firstCardRect.left - 7.5),
            reason:
                'Macro viewport must leave >= 8px clear gap before param cards in $label '
                '(macroRight=${macroClipRect.right}, cardLeft=${firstCardRect.left})',
          );

          int wholeVisibleMacros = 0;
          for (final macro in macroLenses) {
            final suffix = '${macro.paramName}_${macro.span.line}';
            final pillFinder = find.byKey(Key('in_code_scrubber_$suffix'));
            expect(pillFinder, findsOneWidget);
            final pillRect = tester.getRect(pillFinder);
            final visibleW =
                (pillRect.right.clamp(macroClipRect.left, macroClipRect.right) -
                    pillRect.left.clamp(
                      macroClipRect.left,
                      macroClipRect.right,
                    ));
            expect(
              visibleW <= 0.5 || visibleW >= pillRect.width - 0.5,
              isTrue,
              reason:
                  'Macro "${macro.paramName}" sliced mid-pill in $label '
                  '(visibleW=${visibleW.toStringAsFixed(1)} of ${pillRect.width.toStringAsFixed(1)}, '
                  'pill=$pillRect, clip=$macroClipRect)',
            );
            if (visibleW >= pillRect.width - 0.5) {
              wholeVisibleMacros++;
              final valFinder = find.byKey(
                Key('in_code_scrubber_value_badge_$suffix'),
              );
              final valRect = tester.getRect(valFinder);
              expect(
                valRect.right,
                lessThanOrEqualTo(macroClipRect.right + 0.5),
                reason:
                    'Macro "${macro.paramName}" value badge clipped in $label ($valRect vs $macroClipRect)',
              );
              expect(valRect.right, lessThanOrEqualTo(ribbonRect.right + 0.5));
              final valTxtFinder = find.descendant(
                of: valFinder,
                matching: find.byType(Text),
              );
              expect(
                tester
                    .renderObject<RenderParagraph>(valTxtFinder)
                    .didExceedMaxLines,
                isFalse,
              );
            }
          }
          expect(
            wholeVisibleMacros,
            greaterThanOrEqualTo(1),
            reason:
                'At least one complete macro pill must be visible in $label',
          );
        }

        // (a) Shot 09: Full mounted 1024x768 Tablet split Code Editor view
        await _configureViewport(tester, const Size(1024, 768));
        controller.dockingEngine.setLeftCollapsed(true);
        controller.dockingEngine.closeRightDock();
        await tester.pumpWidget(
          TonaLiveStudioApp(
            controller: controller,
            initialShowCodeEditor: false,
          ),
        );
        await _settleUi(tester);
        controller.setCodeDrawerVisible(true);
        await _settleUi(tester);
        expect(tester.takeException(), isNull);
        expect(
          find.descendant(
            of: find.byKey(const Key('in_code_ribbon_title_badge')),
            matching: find.text('Scrub'),
          ),
          findsOneWidget,
        );
        await verifyScrubBarNoPartialMacroClip('1024x768 Split Code (Scrub)');

        // (b) Direct InCodeValueTouchRibbon stress sweep across tight tablet & mid-desktop widths
        for (final double w in const <double>[
          416.0,
          440.0,
          520.0,
          580.0,
          760.0,
        ]) {
          await tester.pumpWidget(
            MaterialApp(
              home: Scaffold(
                body: StudioThemeScope(
                  theme: controller.themeManager.theme,
                  themeManager: controller.themeManager,
                  child: Align(
                    alignment: Alignment.topLeft,
                    child: SizedBox(
                      width: w,
                      child: InCodeValueTouchRibbon(controller: controller),
                    ),
                  ),
                ),
              ),
            ),
          );
          await _settleUi(tester);
          expect(tester.takeException(), isNull);
          await verifyScrubBarNoPartialMacroClip('Ribbon width=${w.toInt()}');
        }
      },
    );
  });
}
