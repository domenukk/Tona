import 'dart:io';

import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:tona/src/core/bridge/tona_rust_bridge.dart';
import 'package:tona/src/core/constants/app_constants.dart';
import 'package:tona/src/core/protocol/studio_protocol.g.dart';
import 'package:tona/src/core/widgets/tactile_rotary_knob.dart';
import 'package:tona/src/features/arranger/in_place_arrangement_mixer.dart';
import 'package:tona/src/features/live_performance/remote_vst_viewport.dart';
import 'package:tona/src/features/preferences/preferences_modal.dart';
import 'package:tona/src/features/sequencer/sampler_chop_widgets.dart';
import 'package:tona/src/features/studio/docking_layout_engine.dart';
import 'package:tona/src/features/studio/live_studio_app_shell.dart';

import 'test_font_loader.dart';
import 'test_starter_fixtures.dart';

class _RecordingStudioController extends TonaStudioController {
  _RecordingStudioController({required super.bridge})
    : super(initialIsPlaying: false);

  final List<StudioIntent> dispatchedIntents = <StudioIntent>[];

  @override
  bool postIntent(StudioIntent intent, {ClientSeq? clientSeq}) {
    dispatchedIntents.add(intent);
    return super.postIntent(intent, clientSeq: clientSeq);
  }
}

void _configureViewport(WidgetTester tester, Size size) {
  tester.view.physicalSize = size;
  tester.view.devicePixelRatio = 1.0;
  addTearDown(() {
    tester.view.resetPhysicalSize();
    tester.view.resetDevicePixelRatio();
  });
}

TonaRustBridge _openIsolatedBridge(String tag) {
  final baseDir = Directory('../target/m38_1_test_storage');
  baseDir.createSync(recursive: true);
  final dir = baseDir.createTempSync('case_${tag}_');
  addTearDown(() {
    if (dir.existsSync()) {
      dir.deleteSync(recursive: true);
    }
    if (baseDir.existsSync() && baseDir.listSync().isEmpty) {
      baseDir.deleteSync();
    }
  });
  return TonaRustBridge.open(storageDirPath: dir.path);
}

String _badgeText(WidgetTester tester, Finder badgeFinder) {
  final textFinder = find.descendant(
    of: badgeFinder,
    matching: find.byType(Text),
  );
  expect(textFinder, findsOneWidget);
  return tester.widget<Text>(textFinder).data ?? '';
}

Future<void> _scrollInspectorTo(WidgetTester tester, Finder target) async {
  final inspectorScroll =
      find
          .descendant(
            of: find.byKey(RightDockKeys.root),
            matching: find.byType(Scrollable),
          )
          .first;
  await tester.scrollUntilVisible(target, 90.0, scrollable: inspectorScroll);
  await tester.pumpAndSettle();
}

Future<void> _doubleTapAt(WidgetTester tester, Offset center) async {
  final g1 = await tester.startGesture(center);
  await g1.up();
  await tester.pump(const Duration(milliseconds: 50));
  final g2 = await tester.startGesture(center);
  await g2.up();
  await tester.pumpAndSettle();
}

void main() {
  setUpAll(() async {
    TestWidgetsFlutterBinding.ensureInitialized();
    await loadRealTestFonts();
  });

  tearDown(() {
    TactileRotaryKnob.activeDefaultDoubleClickReset = true;
    TactileLogFader.activeDefaultDoubleClickReset = true;
  });

  group(
    'M38.1: TactileLogFader doubleClickResetToDefault Parity, Live-Drag vs onChangeEnd Separation, Source-Backed Sampler Warp, & Mounted RemoteVstPluginViewport',
    () {
      testWidgets(
        '1. Toggling doubleClickResetToDefault in PreferencesModal disables and re-enables double-tap unity reset on TactileLogFader alongside TactileRotaryKnob',
        (WidgetTester tester) async {
          _configureViewport(tester, const Size(1440, 900));

          final controller = _RecordingStudioController(
            bridge: _openIsolatedBridge('fader_prefs_parity'),
          );
          addTearDown(controller.dispose);
          await controller.initialize(
            startTelemetryLoop: false,
            restoreFromDisk: false,
          );
          controller.loadScript(kCompactSixTrackGrooveScript, quantized: false);
          controller.setViewMode(StudioViewMode.mix);

          await tester.pumpWidget(
            TonaLiveStudioApp(
              controller: controller,
              initialShowCodeEditor: false,
            ),
          );
          await tester.pumpAndSettle();

          final subFader = find.byKey(const Key('mixer_tactile_log_fader_sub'));
          expect(subFader, findsOneWidget);

          // Pull sub fader down below -8 dB
          await tester.drag(subFader, const Offset(0.0, 70.0));
          await tester.pumpAndSettle();
          final pulledDb =
              controller.arrangementTrackStrips
                  .firstWhere((ArrangementTrackStrip s) => s.trackId == 'sub')
                  .volumeDb;
          expect(pulledDb, lessThan(-8.0));

          // Open PreferencesModal -> Display & Input -> toggle Double-Click Reset OFF -> Save & Apply
          final prefsBtn = find.byKey(AppConstants.preferencesButtonKey);
          await tester.tap(prefsBtn);
          await tester.pumpAndSettle();
          expect(find.byType(PreferencesModal), findsOneWidget);

          await tester.tap(find.text('Display & Input'));
          await tester.pumpAndSettle();
          await tester.tap(find.byType(Switch).first);
          await tester.pumpAndSettle();
          expect(TactileRotaryKnob.activeDefaultDoubleClickReset, isFalse);
          expect(TactileLogFader.activeDefaultDoubleClickReset, isFalse);

          await tester.tap(find.byKey(const Key('pref_save_apply_btn')));
          await tester.pumpAndSettle();
          expect(TactileLogFader.activeDefaultDoubleClickReset, isFalse);

          // Double-tapping TactileLogFader while disabled does NOT reset to 0.0 dB unity
          await tester.pump(const Duration(milliseconds: 500));
          await _doubleTapAt(tester, tester.getCenter(subFader));
          final afterDisabledDoubleTapDb =
              controller.arrangementTrackStrips
                  .firstWhere((ArrangementTrackStrip s) => s.trackId == 'sub')
                  .volumeDb;
          expect(afterDisabledDoubleTapDb, closeTo(pulledDb, 0.05));

          // Re-open PreferencesModal -> toggle Double-Click Reset ON -> Save & Apply
          await tester.tap(prefsBtn);
          await tester.pumpAndSettle();
          await tester.tap(find.text('Display & Input'));
          await tester.pumpAndSettle();
          await tester.tap(find.byType(Switch).first);
          await tester.pumpAndSettle();
          await tester.tap(find.byKey(const Key('pref_save_apply_btn')));
          await tester.pumpAndSettle();
          expect(TactileRotaryKnob.activeDefaultDoubleClickReset, isTrue);
          expect(TactileLogFader.activeDefaultDoubleClickReset, isTrue);

          // Double-tapping TactileLogFader now resets sub cleanly to 0.0 dB unity
          await tester.pump(const Duration(milliseconds: 500));
          await _doubleTapAt(tester, tester.getCenter(subFader));
          final resetDb =
              controller.arrangementTrackStrips
                  .firstWhere((ArrangementTrackStrip s) => s.trackId == 'sub')
                  .volumeDb;
          expect(resetDb, closeTo(0.0, 0.05));

          // Explicit per-widget doubleClickResetToDefault: false overrides global true
          double standaloneDb = -12.0;
          await tester.pumpWidget(
            MaterialApp(
              home: Scaffold(
                body: Center(
                  child: StatefulBuilder(
                    builder:
                        (BuildContext context, StateSetter setState) =>
                            TactileLogFader(
                              key: const Key('standalone_override_fader'),
                              label: 'Override',
                              volumeDb: standaloneDb,
                              doubleClickResetToDefault: false,
                              onChanged:
                                  (double v) =>
                                      setState(() => standaloneDb = v),
                            ),
                  ),
                ),
              ),
            ),
          );
          await tester.pumpAndSettle();
          await _doubleTapAt(
            tester,
            tester.getCenter(
              find.byKey(const Key('standalone_override_fader')),
            ),
          );
          expect(standaloneDb, closeTo(-12.0, 1e-4));
        },
      );

      testWidgets(
        '2. Dragging Right Inspector Pan/Send A/Send B and Mobile Mixer Pan updates live state mid-drag with 0 intermediate StudioIntent commits and commits once on pointer release',
        (WidgetTester tester) async {
          _configureViewport(tester, const Size(1440, 1200));

          final controller = _RecordingStudioController(
            bridge: _openIsolatedBridge('live_drag_vs_end'),
          );
          addTearDown(controller.dispose);
          await controller.initialize(
            startTelemetryLoop: false,
            restoreFromDisk: false,
          );
          controller.loadScript(kCompactSixTrackGrooveScript, quantized: false);

          await tester.pumpWidget(
            TonaLiveStudioApp(
              controller: controller,
              initialShowCodeEditor: false,
            ),
          );
          await tester.pumpAndSettle();

          final trackId = controller.arrangementTrackStrips.first.trackId;
          controller.selectInstrument(trackId);
          controller.dockingEngine.openRightDock(RightDockTab.inspector);
          await tester.pumpAndSettle();

          await tester.tap(find.byKey(RightDockKeys.contextTabTrack));
          await tester.pumpAndSettle();

          final panSlider = find.byKey(const Key('inspector_track_pan_slider'));
          final sendASlider = find.byKey(
            const Key('inspector_track_send_a_slider'),
          );
          final sendBSlider = find.byKey(
            const Key('inspector_track_send_b_slider'),
          );
          await _scrollInspectorTo(tester, sendBSlider);

          // (a) Right Inspector Pan: multi-step mid-drag emits 0 StudioIntents & 0 .tona rewrites until release
          controller.dispatchedIntents.clear();
          final sourceBeforePan = controller.sourceCode;
          final panCenter = tester.getCenter(panSlider);
          final panGesture = await tester.startGesture(panCenter);
          for (int i = 0; i < 4; i++) {
            await panGesture.moveBy(const Offset(14.0, 0.0));
            await tester.pump(const Duration(milliseconds: 16));
          }

          expect(
            _badgeText(
              tester,
              find.byKey(const Key('inspector_slider_badge_Pan')),
            ),
            endsWith('R'),
            reason: 'Pan readout must update live during drag',
          );
          expect(
            controller.dispatchedIntents
                .whereType<StudioIntentSetTrackPan>()
                .length,
            equals(0),
            reason: 'Mid-drag Pan pixels must emit 0 StudioIntentSetTrackPan',
          );
          expect(controller.sourceCode, equals(sourceBeforePan));

          await panGesture.up();
          await tester.pumpAndSettle();
          expect(
            controller.dispatchedIntents
                .whereType<StudioIntentSetTrackPan>()
                .length,
            equals(1),
          );
          expect(controller.sourceCode, contains('pan:'));

          // (b) Right Inspector Send A: multi-step mid-drag updates live sendADb with 0 StudioIntents until release
          controller.dispatchedIntents.clear();
          final sourceBeforeSendA = controller.sourceCode;
          final sendALeft =
              tester.getTopLeft(sendASlider) +
              Offset(12.0, tester.getSize(sendASlider).height * 0.5);
          final sendAGesture = await tester.startGesture(sendALeft);
          for (int i = 0; i < 4; i++) {
            await sendAGesture.moveBy(const Offset(24.0, 0.0));
            await tester.pump(const Duration(milliseconds: 16));
          }

          final liveSendADb =
              controller.arrangementTrackStrips
                  .firstWhere((ArrangementTrackStrip s) => s.trackId == trackId)
                  .sendADb;
          expect(liveSendADb, greaterThan(-55.0));
          expect(
            _badgeText(
              tester,
              find.byKey(const Key('inspector_slider_badge_Send A (Reverb)')),
            ),
            isNot(equals('-inf dB')),
          );
          expect(
            controller.dispatchedIntents
                .whereType<StudioIntentSetTrackSendLevel>()
                .length,
            equals(0),
          );
          expect(controller.sourceCode, equals(sourceBeforeSendA));

          await sendAGesture.up();
          await tester.pumpAndSettle();
          final sendAIntents =
              controller.dispatchedIntents
                  .whereType<StudioIntentSetTrackSendLevel>()
                  .toList();
          expect(sendAIntents.length, equals(1));
          expect(sendAIntents.single.sendIndex, equals(0));
          expect(controller.sourceCode, contains('send_1:'));

          // (c) Right Inspector Send B: multi-step mid-drag updates live sendBDb with 0 StudioIntents until release
          await _scrollInspectorTo(tester, sendBSlider);
          controller.dispatchedIntents.clear();
          final sourceBeforeSendB = controller.sourceCode;
          final sendBLeft =
              tester.getTopLeft(sendBSlider) +
              Offset(12.0, tester.getSize(sendBSlider).height * 0.5);
          final sendBGesture = await tester.startGesture(sendBLeft);
          for (int i = 0; i < 4; i++) {
            await sendBGesture.moveBy(const Offset(24.0, 0.0));
            await tester.pump(const Duration(milliseconds: 16));
          }

          final liveSendBDb =
              controller.arrangementTrackStrips
                  .firstWhere((ArrangementTrackStrip s) => s.trackId == trackId)
                  .sendBDb;
          expect(liveSendBDb, greaterThan(-55.0));
          expect(
            _badgeText(
              tester,
              find.byKey(const Key('inspector_slider_badge_Send B (Delay)')),
            ),
            isNot(equals('-inf dB')),
          );
          expect(
            controller.dispatchedIntents
                .whereType<StudioIntentSetTrackSendLevel>()
                .length,
            equals(0),
            reason:
                'Mid-drag Send B moves must emit 0 StudioIntentSetTrackSendLevel commits',
          );
          expect(controller.sourceCode, equals(sourceBeforeSendB));

          await sendBGesture.up();
          await tester.pumpAndSettle();
          final sendBIntents =
              controller.dispatchedIntents
                  .whereType<StudioIntentSetTrackSendLevel>()
                  .toList();
          expect(sendBIntents.length, equals(1));
          expect(sendBIntents.single.sendIndex, equals(1));
          expect(controller.sourceCode, contains('send_2:'));

          // (d) Mobile 390x844 Mixer Pan pill: live drag emits 0 StudioIntents mid-drag, commits once on release
          _configureViewport(tester, const Size(390, 844));
          await tester.pumpWidget(
            TonaLiveStudioApp(
              controller: controller,
              initialShowCodeEditor: false,
            ),
          );
          await tester.pumpAndSettle();

          await tester.tap(find.byKey(const Key('compact_thumb_tab_mixFx')));
          await tester.pumpAndSettle();

          final centeredTrackId =
              controller.arrangementTrackStrips
                  .firstWhere(
                    (ArrangementTrackStrip s) =>
                        s.trackId != trackId && s.pan.abs() < 0.01,
                  )
                  .trackId;
          final mobilePanPill = find.byKey(
            Key('mobile_mix_pan_$centeredTrackId'),
          );
          await tester.ensureVisible(mobilePanPill);
          await tester.pumpAndSettle();
          expect(mobilePanPill, findsOneWidget);
          expect(_badgeText(tester, mobilePanPill), equals('C'));

          controller.dispatchedIntents.clear();
          final sourceBeforeMobilePan = controller.sourceCode;
          final mobilePanGesture = await tester.startGesture(
            tester.getCenter(mobilePanPill),
          );
          for (int i = 0; i < 4; i++) {
            await mobilePanGesture.moveBy(const Offset(10.0, 0.0));
            await tester.pump(const Duration(milliseconds: 16));
          }
          expect(_badgeText(tester, mobilePanPill), endsWith('R'));
          expect(
            controller.dispatchedIntents
                .whereType<StudioIntentSetTrackPan>()
                .length,
            equals(0),
          );
          expect(controller.sourceCode, equals(sourceBeforeMobilePan));

          await mobilePanGesture.up();
          await tester.pumpAndSettle();
          expect(
            controller.dispatchedIntents
                .whereType<StudioIntentSetTrackPan>()
                .length,
            equals(1),
          );
        },
      );

      testWidgets(
        '3. Cycling SamplerChop warp mode updates canonical .tona source (warp: #complex / #complex_pro / #off / #beats) and survives re-reading from source',
        (WidgetTester tester) async {
          _configureViewport(tester, const Size(1440, 900));

          final controller = _RecordingStudioController(
            bridge: _openIsolatedBridge('sampler_warp_ssot'),
          );
          addTearDown(controller.dispose);
          await controller.initialize(
            startTelemetryLoop: false,
            restoreFromDisk: false,
          );
          controller.loadScript(kCompactSixTrackGrooveScript, quantized: false);

          const samplerScript =
              'bpm: 124\n'
              'amen_chop = Sample("drum_break_120bpm.wav").slice(16).lpf(6500hz, res: 0.35)\n'
              'amen_chop > out\n'
              '#intro 4bars {\n'
              '    amen_chop [0 1 2 3 4 5 6 7]\n'
              '}\n'
              'song {\n'
              '    #intro\n'
              '}\n';
          controller.loadScript(samplerScript, quantized: false);

          await tester.pumpWidget(
            TonaLiveStudioApp(
              controller: controller,
              initialShowCodeEditor: false,
            ),
          );
          await tester.pumpAndSettle();

          // Open Audio (Sampler Chop) via bottom tray overflow menu
          final audioTab = find.byKey(BottomDetailTrayKeys.tabAudio);
          if (audioTab.evaluate().isEmpty) {
            await tester.tap(find.byKey(const Key('bottom_detail_more_menu')));
            await tester.pumpAndSettle();
            await tester.tap(find.text('Audio'));
            await tester.pumpAndSettle();
          } else {
            await tester.tap(audioTab);
            await tester.pumpAndSettle();
          }

          expect(
            controller.sampleWarpModeForTrack('amen_chop'),
            equals('Beats'),
          );

          final warpBtn = find.byKey(const Key('sampler_warp_mode_btn'));
          expect(warpBtn, findsOneWidget);

          // Cycle 1: Beats -> Tones (#complex)
          await tester.tap(warpBtn);
          await tester.pumpAndSettle();
          expect(
            controller.sampleWarpModeForTrack('amen_chop'),
            equals('Tones'),
          );
          expect(controller.sourceCode, contains('warp: #complex'));

          // Persist and re-read into a brand-new TonaStudioController -> hydrates 'Tones' from .tona source!
          final savedTonesSource = controller.sourceCode;
          final reloadedController = _RecordingStudioController(
            bridge: _openIsolatedBridge('sampler_warp_reload'),
          );
          addTearDown(reloadedController.dispose);
          await reloadedController.initialize(
            startTelemetryLoop: false,
            restoreFromDisk: false,
          );
          reloadedController.loadScript(savedTonesSource, quantized: false);
          expect(
            reloadedController.sampleWarpModeForTrack('amen_chop'),
            equals('Tones'),
          );

          // Cycle 2: Tones -> Texture (#complex_pro)
          await tester.tap(warpBtn);
          await tester.pumpAndSettle();
          expect(
            controller.sampleWarpModeForTrack('amen_chop'),
            equals('Texture'),
          );
          expect(controller.sourceCode, contains('warp: #complex_pro'));

          // Cycle 3: Texture -> Re-Pitch (#off)
          await tester.tap(warpBtn);
          await tester.pumpAndSettle();
          expect(
            controller.sampleWarpModeForTrack('amen_chop'),
            equals('Re-Pitch'),
          );
          expect(controller.sourceCode, contains('warp: #off'));

          // Cycle 4: Re-Pitch -> Beats (#beats)
          await tester.tap(warpBtn);
          await tester.pumpAndSettle();
          expect(
            controller.sampleWarpModeForTrack('amen_chop'),
            equals('Beats'),
          );
          expect(controller.sourceCode, contains('warp: #beats'));

          // Also verify named-arg Sampler(sample: "...") warp persistence & reload
          const braceSamplerScript =
              'bpm: 124\n'
              'amen_brace = Sampler(sample: "drum_break_120bpm.wav")\n'
              '#intro 4bars {\n'
              '    amen_brace [0 1 2 3 4 5 6 7]\n'
              '}\n'
              'song {\n'
              '    #intro\n'
              '}\n';
          controller.loadScript(braceSamplerScript, quantized: false);
          await tester.pumpAndSettle();

          expect(
            controller.sampleWarpModeForTrack('amen_brace'),
            equals('Beats'),
          );

          // Brace Cycle 1: Beats -> Tones (#complex)
          await tester.tap(warpBtn);
          await tester.pumpAndSettle();
          expect(
            controller.sampleWarpModeForTrack('amen_brace'),
            equals('Tones'),
          );
          expect(
            controller.sourceCode,
            contains('Sample(sample: "drum_break_120bpm.wav", warp: #complex)'),
          );

          final braceReloadController = _RecordingStudioController(
            bridge: _openIsolatedBridge('sampler_brace_warp_reload'),
          );
          addTearDown(braceReloadController.dispose);
          await braceReloadController.initialize(
            startTelemetryLoop: false,
            restoreFromDisk: false,
          );
          braceReloadController.loadScript(
            controller.sourceCode,
            quantized: false,
          );
          expect(
            braceReloadController.sampleWarpModeForTrack('amen_brace'),
            equals('Tones'),
          );

          // Brace Cycle 2..4: Tones -> Texture -> Re-Pitch -> Beats
          await tester.tap(warpBtn);
          await tester.pumpAndSettle();
          expect(
            controller.sampleWarpModeForTrack('amen_brace'),
            equals('Texture'),
          );
          expect(controller.sourceCode, contains('warp: #complex_pro'));

          await tester.tap(warpBtn);
          await tester.pumpAndSettle();
          expect(
            controller.sampleWarpModeForTrack('amen_brace'),
            equals('Re-Pitch'),
          );
          expect(controller.sourceCode, contains('warp: #off'));

          await tester.tap(warpBtn);
          await tester.pumpAndSettle();
          expect(
            controller.sampleWarpModeForTrack('amen_brace'),
            equals('Beats'),
          );
          expect(controller.sourceCode, contains('warp: #beats'));
        },
      );

      testWidgets(
        '4. Clicking device_open_plugin_gui_<id> on a Vst3/Clap track opens RemoteVstPluginViewport modal cleanly in mounted TonaLiveStudioApp while starter Drum(#clap) omits it',
        (WidgetTester tester) async {
          _configureViewport(tester, const Size(1440, 900));

          final controller = _RecordingStudioController(
            bridge: _openIsolatedBridge('remote_vst_mount'),
          );
          addTearDown(controller.dispose);
          await controller.initialize(
            startTelemetryLoop: false,
            restoreFromDisk: false,
          );
          controller.loadScript(kCompactSixTrackGrooveScript, quantized: false);

          const vstAndDrumScript =
              'bpm: 120\n'
              'vst = Vst3("TonaRack.vst3", cutoff: 1800hz, res: 0.4)\n'
              'clap = Drum(#clap, punch: 0.85)\n'
              'vst > out\n'
              'clap > out\n'
              '#intro 4bars {\n'
              '    vst [C3 E3 G3 B3]\n'
              '    clap [_ x _ x]\n'
              '}\n'
              'song {\n'
              '    #intro\n'
              '}\n';
          controller.loadScript(vstAndDrumScript, quantized: false);

          await tester.pumpWidget(
            TonaLiveStudioApp(
              controller: controller,
              initialShowCodeEditor: false,
            ),
          );
          await tester.pumpAndSettle();

          // Open the Devices tab in the Bottom Detail Tray (Device Rack is no longer crammed inside Piano Roll)
          await tester.tap(find.byKey(BottomDetailTrayKeys.tabDevices));
          await tester.pumpAndSettle();

          // Selecting starter Drum(#clap) track must NOT render a plugin GUI button
          controller.selectInstrument('clap');
          await tester.pumpAndSettle();
          expect(
            find.byWidgetPredicate(
              (Widget w) =>
                  w.key is ValueKey<String> &&
                  (w.key! as ValueKey<String>).value.startsWith(
                    'device_open_plugin_gui_',
                  ),
            ),
            findsNothing,
          );

          // Select hosted Vst3 track 'vst' -> GUI pill button is mounted on its DeviceCard
          controller.selectInstrument('vst');
          await tester.pumpAndSettle();

          final vstTrackNumId = controller.resolveTrackIdForDevice('vst');
          final vstDeviceEntry =
              controller.store.devicesSlice!.trackDevices
                  .firstWhere(
                    (TrackDevicesEntry t) => t.trackId == vstTrackNumId,
                  )
                  .devices
                  .first;
          final guiBtnFinder = find.byKey(
            Key('device_open_plugin_gui_${vstDeviceEntry.id.value}'),
          );
          expect(guiBtnFinder, findsOneWidget);

          // Verify monochrome-at-rest styling on GUI badge
          final studioTheme = controller.themeManager.theme;
          final guiBadge = tester.widget<Container>(
            find.byKey(
              Key('device_open_plugin_gui_badge_${vstDeviceEntry.id.value}'),
            ),
          );
          final guiDeco = guiBadge.decoration! as BoxDecoration;
          expect(guiDeco.color, equals(studioTheme.interactiveSurface));

          // Click GUI button -> opens modal Dialog mounting RemoteVstPluginViewport
          await tester.tap(guiBtnFinder);
          await tester.pumpAndSettle();

          expect(
            find.byKey(
              Key('remote_vst_plugin_dialog_${vstDeviceEntry.id.value}'),
            ),
            findsOneWidget,
          );
          expect(find.byType(RemoteVstPluginViewport), findsOneWidget);
          expect(
            find.byKey(const Key('remote_vst_plugin_viewport')),
            findsOneWidget,
          );

          // Drag remote_vst_knob_cutoff across multiple pointer-move steps -> 0 mid-drag StudioIntentSetDeviceParam commits, 1 on release
          final cutoffKnob = find.byKey(const Key('remote_vst_knob_cutoff'));
          expect(cutoffKnob, findsOneWidget);
          final cutoffDial = find.descendant(
            of: cutoffKnob,
            matching: find.byKey(const Key('knob_Cutoff')),
          );
          expect(cutoffDial, findsOneWidget);

          controller.dispatchedIntents.clear();
          final sourceBeforeKnob = controller.sourceCode;
          final knobGesture = await tester.startGesture(
            tester.getCenter(cutoffDial),
          );
          for (int i = 0; i < 4; i++) {
            await knobGesture.moveBy(const Offset(0.0, -12.0));
            await tester.pump(const Duration(milliseconds: 16));
          }
          expect(
            controller.dispatchedIntents
                .whereType<StudioIntentSetDeviceParam>()
                .length,
            equals(0),
            reason:
                'Mid-drag RemoteVstPluginViewport knob moves must emit 0 StudioIntentSetDeviceParam commits',
          );
          expect(controller.sourceCode, equals(sourceBeforeKnob));

          await knobGesture.up();
          await tester.pumpAndSettle();
          final vstParamIntents =
              controller.dispatchedIntents
                  .whereType<StudioIntentSetDeviceParam>()
                  .toList();
          expect(vstParamIntents.length, equals(1));
          expect(vstParamIntents.single.deviceId, equals(vstDeviceEntry.id));
          expect(vstParamIntents.single.value, greaterThan(1800.0));

          // Close dialog cleanly via header close pill
          await tester.tap(
            find.byKey(const Key('remote_vst_plugin_close_btn')),
          );
          await tester.pumpAndSettle();
          expect(find.byType(RemoteVstPluginViewport), findsNothing);
        },
      );
    },
  );
}
