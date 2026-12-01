import 'dart:async';
import 'dart:io';

import 'package:flutter/material.dart';
import 'package:flutter/rendering.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:tona/main.dart';
import 'package:tona/src/core/bridge/web_audio/web_audio_driver.dart';
import 'package:tona/src/features/midi/midi.dart';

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

const String _kM41Step4StudioScript = '''
bpm: 124
root: C3
scale: #minor

sub = Sub(cutoff: 380hz, res: 0.25)
lead = PolySynth(waveform: #saw, cutoff: 1800hz, res: 0.30)
kick = Drum(#kick)
snare = Drum(#snare)
hat = Drum(#hat)
clap = Drum(#clap)

#intro 4bars {
    kick  [X _ _ _  X _ _ _  X _ _ _  X _ _ _]
    snare [_ _ _ _  X _ _ _  _ _ _ _  X _ _ _]
    hat   [_ x _ x  _ x _ x  _ x _ x  _ x _ x]
    clap  [_ _ _ _  _ _ _ _  _ _ _ _  X _ _ x]
    sub   [C2 _ _ C2  Eb2 _ F2 _  C2 _ _ C2  G1 _ Bb1 _]
    lead  [C4:2@0.90 _ E4:1@0.80 _  G4:1@0.85 _ _ _  _ _ _ _  _ _ _ _]
}

#chorus 4bars {
    kick  [X _ _ _  X _ _ _  X _ _ _  X _ _ _]
    snare [_ _ _ _  X _ _ _  _ _ _ _  X _ _ _]
    hat   [x x x x  x x x x  x x x x  x x x x]
    clap  [_ _ _ _  X _ _ _  _ _ _ _  X _ x _]
    sub   [C2 C2 _ Eb2  F2 _ G2 _  C2 C2 _ Bb1  Ab1 _ G1 _]
    lead  [G4 _ B4 _  D5 _ B4 _  C5 _ G4 _  Eb4 _ C4 _]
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
  await tester.pump(const Duration(milliseconds: 260));
  await tester.pump(const Duration(milliseconds: 80));
}

Future<TonaStudioController> _createController(String tag) async {
  final dir = Directory.systemTemp.createTempSync('tona_m41_step4_${tag}_');
  addTearDown(() {
    if (dir.existsSync()) {
      dir.deleteSync(recursive: true);
    }
  });
  final controller = TonaStudioController(
    bridge: TonaRustBridge.open(storageDirPath: dir.path),
    webAudioDriver: _SilentWebAudioDriver(),
    initialScript: _kM41Step4StudioScript,
    initialIsPlaying: false,
  );
  addTearDown(controller.dispose);
  await controller.initialize(
    startTelemetryLoop: false,
    restoreFromDisk: false,
  );
  controller.loadScript(_kM41Step4StudioScript, quantized: false);
  return controller;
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

void _assertDbScaleTicksSeparated(WidgetTester tester, Key scaleKey) {
  final scaleFinder = find.byKey(scaleKey);
  expect(scaleFinder, findsOneWidget, reason: 'Expected $scaleKey');
  final tickTexts = find.descendant(
    of: scaleFinder,
    matching: find.byType(Text),
  );
  final elements = tickTexts.evaluate().toList(growable: false);
  expect(elements.length, greaterThanOrEqualTo(3));
  final rects = <Rect>[
    for (final el in elements) tester.getRect(find.byWidget(el.widget)),
  ];
  for (int i = 0; i < rects.length; i++) {
    for (int j = i + 1; j < rects.length; j++) {
      expect(
        rects[i].overlaps(rects[j]),
        isFalse,
        reason:
            'Tick rects overlapped inside $scaleKey: ${rects[i]} vs ${rects[j]}',
      );
      expect(
        (rects[i].center.dy - rects[j].center.dy).abs(),
        greaterThanOrEqualTo(12.0),
        reason:
            'Tick centers < 12px apart inside $scaleKey: ${rects[i]} vs ${rects[j]}',
      );
    }
  }
}

void main() {
  setUpAll(() async {
    TestWidgetsFlutterBinding.ensureInitialized();
    await loadRealTestFonts();
  });

  setUp(KeyboardMidiInputRouter.resetInstance);

  group('M41 Step 4 — Live Browser Multi-Viewport Layout & Semantics Polish', () {
    testWidgets(
      '1. [P1-1] Mix Console dB scale ticks never overlap at 720/768 heights and Master strip stays 100% unclipped inside console at 1280x720 & 1024x768',
      (WidgetTester tester) async {
        final controller = await _createController('mix_console_polish');
        controller.selectInstrument('lead');
        if (!controller.inPlaceMixerVisible) {
          controller.toggleInPlaceMixer();
        }
        controller.dockingEngine.setBottomCollapsed(false);

        final scenarios = <({Size size, bool leftOpen, bool rightOpen})>[
          (size: const Size(1280, 720), leftOpen: false, rightOpen: true),
          (size: const Size(1280, 720), leftOpen: true, rightOpen: true),
          (size: const Size(1024, 768), leftOpen: false, rightOpen: false),
          (size: const Size(1440, 900), leftOpen: false, rightOpen: true),
        ];

        for (final sc in scenarios) {
          await _configureViewport(tester, sc.size);
          controller.dockingEngine.setLeftCollapsed(!sc.leftOpen);
          if (sc.rightOpen) {
            controller.dockingEngine.openRightDock(RightDockTab.inspector);
          } else {
            controller.dockingEngine.closeRightDock();
          }

          await tester.pumpWidget(
            TonaLiveStudioApp(
              controller: controller,
              initialShowCodeEditor: false,
            ),
          );
          await _settleUi(tester);
          expect(tester.takeException(), isNull);

          _assertDbScaleTicksSeparated(
            tester,
            const Key('mixer_db_scale_master'),
          );
          _assertDbScaleTicksSeparated(
            tester,
            const Key('mixer_db_scale_lead'),
          );

          final consoleRect = tester.getRect(
            find.byKey(const Key('center_primary_mixer_console')),
          );
          for (final masterKey in const <Key>[
            Key('mixer_master_strip'),
            Key('mixer_master_title_badge'),
            Key('master_limiter_toggle_pill_box'),
            Key('mixer_tactile_log_fader_master'),
          ]) {
            final itemRect = tester.getRect(find.byKey(masterKey));
            expect(
              itemRect.left,
              greaterThanOrEqualTo(consoleRect.left - 0.5),
              reason:
                  '$masterKey clipped left at $sc ($itemRect vs $consoleRect)',
            );
            expect(
              itemRect.right,
              lessThanOrEqualTo(consoleRect.right + 0.5),
              reason:
                  '$masterKey clipped right at $sc ($itemRect vs $consoleRect)',
            );
          }
        }
      },
    );

    testWidgets(
      '2. [P1-2] 1280x720 Browser + Inspector yields >= 780px CenterPrimaryWorkspace and Piano Roll Humanize/Strum/Legato fit unclipped at 1280x720 & 820x1180',
      (WidgetTester tester) async {
        expect(DockingLayoutEngine.defaultLeftWidth, equals(228.0));
        expect(DockingLayoutEngine.defaultRightWidth, equals(320.0));
        expect(DockingLayoutEngine.minRightWidth, equals(280.0));

        final controller = await _createController('arrange_and_piano_roll');
        controller.selectInstrument('lead');

        await _configureViewport(tester, const Size(1280, 720));
        controller.dockingEngine.setLeftCollapsed(false);
        controller.dockingEngine.openRightDock(RightDockTab.inspector);
        controller.dockingEngine.setBottomCollapsed(false);

        await tester.pumpWidget(
          TonaLiveStudioApp(
            controller: controller,
            initialShowCodeEditor: true,
          ),
        );
        await _settleUi(tester);
        expect(tester.takeException(), isNull);

        expect(
          tester.getSize(find.byKey(const Key('dock_zone_target_right'))).width,
          closeTo(280.0, 0.5),
        );
        final centerW =
            tester.getSize(find.byType(CenterPrimaryWorkspace)).width;
        expect(
          centerW,
          greaterThanOrEqualTo(780.0),
          reason:
              '1280x720 with Browser + Inspector must yield >= 780px CenterPrimaryWorkspace',
        );

        await tester.tap(
          find.byKey(BottomDetailTrayKeys.patternSubModePianoRoll),
        );
        await _settleUi(tester);
        expect(tester.takeException(), isNull);

        Future<void> assertExpressiveButtonsUnclipped(String label) async {
          if (find
              .byKey(const Key('piano_roll_m39_8_tools_strip'))
              .evaluate()
              .isEmpty) {
            await tester.tap(
              find.byKey(const Key('piano_roll_tools_drawer_toggle_btn')),
            );
            await _settleUi(tester);
          }
          final stripRect = tester.getRect(
            find.byKey(const Key('piano_roll_m39_8_tools_strip')),
          );
          for (final btnKey in const <Key>[
            Key('piano_roll_humanize_btn'),
            Key('piano_roll_strum_btn'),
            Key('piano_roll_legato_btn'),
          ]) {
            final btnRect = tester.getRect(find.byKey(btnKey));
            expect(
              btnRect.right,
              lessThanOrEqualTo(stripRect.right + 0.5),
              reason:
                  '$btnKey clipped at right edge in $label ($btnRect vs $stripRect)',
            );
          }
        }

        await assertExpressiveButtonsUnclipped('1280x720 Browser+Inspector');

        await _configureViewport(tester, const Size(820, 1180));
        await _settleUi(tester);
        expect(tester.takeException(), isNull);
        await assertExpressiveButtonsUnclipped('820x1180 Tablet');
      },
    );

    testWidgets(
      '3. [P2-3] Simplified Top Bar omits now-playing section/CPU/LUFS/meter/root-scale badges from y < 52 while updating transport & section state across 1440x900..390x844 with zero overflow',
      (WidgetTester tester) async {
        final controller = await _createController('top_bar_section_badge');

        for (final viewport in const <Size>[
          Size(1440, 900),
          Size(1280, 720),
          Size(1024, 768),
          Size(820, 1180),
          Size(390, 844),
        ]) {
          await _configureViewport(tester, viewport);
          await tester.pumpWidget(
            TonaLiveStudioApp(
              controller: controller,
              initialShowCodeEditor: false,
            ),
          );
          await _settleUi(tester);
          expect(tester.takeException(), isNull);

          expect(
            find.byKey(const Key('top_bar_now_playing_section_badge')),
            findsNothing,
          );
          expect(find.byKey(const Key('top_bar_cpu_badge')), findsNothing);
          expect(find.byKey(const Key('top_bar_cpu_meter_pill')), findsNothing);
          expect(find.byKey(const Key('top_bar_lufs_readout')), findsNothing);

          if (viewport.width < 1024.0) continue;

          expect(find.byKey(const Key('top_bar_meter_badge')), findsNothing);
          expect(
            find.byKey(const Key('top_bar_root_scale_badge')),
            findsNothing,
          );
          expect(
            find.byKey(const Key('top_bar_recording_controls')),
            findsNothing,
          );
          expect(
            find.byKey(const Key('top_bar_computer_midi_toggle')),
            findsOneWidget,
          );
          final posFinder = find.byKey(const Key('top_bar_position_readout'));
          expect(posFinder, findsOneWidget);
          expect(tester.getRect(posFinder).bottom, lessThanOrEqualTo(52.0));

          for (final playing in const <bool>[false, true]) {
            for (final sec in const <String>['intro', 'chorus']) {
              final targetBeat = sec == 'intro' ? 0.0 : 16.0;
              controller.triggerSynchronizedTransport(
                state:
                    playing
                        ? CollabTransportSyncState.playing
                        : CollabTransportSyncState.stopped,
                anchorBeat: targetBeat,
              );
              controller.seekToBeat(targetBeat);
              controller.telemetryNotifier.value = RuntimeTelemetryFrame.idle
                  .copyWith(
                    currentBeat: targetBeat,
                    bpm: 124.0,
                    isRunning: playing,
                    activeSection: sec,
                    peakL: playing ? 0.48 : 0.0,
                    peakR: playing ? 0.45 : 0.0,
                  );
              await tester.pump();
              expect(tester.takeException(), isNull);
              expect(
                find.byKey(const Key('top_bar_now_playing_section_badge')),
                findsNothing,
              );
              expect(controller.isPlaying, equals(playing));
              expect(
                controller.telemetryNotifier.value.activeSection,
                equals(sec),
              );
              expect(
                find.descendant(
                  of: posFinder,
                  matching: find.text(sec == 'intro' ? '1.1.1' : '5.1.1'),
                ),
                findsOneWidget,
              );
            }
          }
        }
      },
    );

    testWidgets(
      '4. [P2-4] Mobile 390x844 PreferencesModal syncs compact tab strip semantics rects 1:1 with painted rects upon dialog settle',
      (WidgetTester tester) async {
        await _configureViewport(tester, const Size(390, 844));
        final semanticsHandle = tester.ensureSemantics();
        try {
          final controller = await _createController('mobile_prefs_semantics');
          await tester.pumpWidget(
            TonaLiveStudioApp(
              controller: controller,
              initialShowCodeEditor: false,
            ),
          );
          await _settleUi(tester);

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

          for (final tabKey in const <Key>[
            Key('pref_tab_display'),
            Key('pref_tab_theme'),
            Key('pref_tab_audio'),
          ]) {
            final finder = find.byKey(tabKey);
            expect(finder, findsOneWidget);
            final paintedRect = tester.getRect(finder);
            final semRect = _semanticsGlobalRect(tester.getSemantics(finder));
            expect(
              (semRect.left - paintedRect.left).abs(),
              lessThanOrEqualTo(2.0),
              reason: '$tabKey X semantics drift: $semRect vs $paintedRect',
            );
            expect(
              (semRect.top - paintedRect.top).abs(),
              lessThanOrEqualTo(2.0),
              reason: '$tabKey Y semantics drift: $semRect vs $paintedRect',
            );
          }
        } finally {
          semanticsHandle.dispose();
        }
      },
    );
  });
}
