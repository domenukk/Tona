import 'dart:io';

import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:tona/main.dart';
import 'package:tona/src/core/bridge/web_audio/web_audio_driver.dart';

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

TonaRustBridge _openIsolatedBridge(String prefix) {
  final dir = Directory.systemTemp.createTempSync('tona_${prefix}_');
  addTearDown(() {
    if (dir.existsSync()) {
      dir.deleteSync(recursive: true);
    }
  });
  return TonaRustBridge.open(storageDirPath: dir.path);
}

void _expectZeroShift(Rect before, Rect after, String label) {
  expect(
    (after.left - before.left).abs(),
    lessThanOrEqualTo(0.001),
    reason: '$label left shifted from ${before.left} to ${after.left}',
  );
  expect(
    (after.width - before.width).abs(),
    lessThanOrEqualTo(0.001),
    reason: '$label width shifted from ${before.width} to ${after.width}',
  );
}

void main() {
  setUpAll(() async {
    TestWidgetsFlutterBinding.ensureInitialized();
    await loadRealTestFonts();
  });

  group('M33.4 Zero-Jitter Width-Locked Readouts & Mix Strip Polish', () {
    testWidgets(
      '1. Desktop 1440x900 top bar, track header sounding dot / dB / volume bar, CPU, and Mix pan / sends / top labels shift by 0.0 px across value sweeps',
      (WidgetTester tester) async {
        _configureViewport(tester, const Size(1440, 900));

        final controller = TonaStudioController(
          bridge: _openIsolatedBridge('m33_4_readout_stability'),
          webAudioDriver: _SilentWebAudioDriver(),
          initialIsPlaying: false,
        );
        addTearDown(controller.dispose);
        await controller.initialize(
          startTelemetryLoop: false,
          restoreFromDisk: false,
        );

        await tester.pumpWidget(
          TonaLiveStudioApp(
            controller: controller,
            initialShowCodeEditor: false,
          ),
        );
        await tester.pumpAndSettle();

        final switcherFinder = find.byKey(const Key('top_bar_view_switcher'));
        final transportFinder = find.byKey(
          const Key('top_bar_transport_cluster'),
        );
        final bpmFinder = find.byKey(const Key('top_bar_bpm_field'));
        final posFinder = find.byKey(const Key('top_bar_position_readout'));
        final masterMeterFinder = find.byKey(AppConstants.topBarMasterMeterKey);
        final browserBtnFinder = find.byKey(
          const Key('top_bar_toggle_browser_button'),
        );
        final exportBtnFinder = find.byKey(const Key('top_bar_export_button'));
        final moreBtnFinder = find.byKey(const Key('top_bar_more_menu'));

        // Removed top-bar clutter must stay absent
        expect(find.byKey(const Key('top_bar_meter_badge')), findsNothing);
        expect(find.byKey(const Key('top_bar_root_scale_badge')), findsNothing);
        expect(
          find.byKey(const Key('top_bar_now_playing_section_badge')),
          findsNothing,
        );
        expect(find.byKey(const Key('top_bar_cpu_badge')), findsNothing);

        // Baseline snapshot at 1.1.1 (Bars), 80.0 BPM, C minor, 4/4, stopped
        controller.setBpm(80.0);
        controller.setTimeSignature('4/4');
        controller.setProjectRootNote('C3');
        controller.selectMusicalScale('#minor');
        controller.seekToBeat(0.0);
        controller.telemetryNotifier.value = RuntimeTelemetryFrame.idle
            .copyWith(
              currentBeat: 0.0,
              bpm: 80.0,
              isRunning: false,
              activeSection: 'intro',
              cpuLoadPercent: 3.0,
              trackPeaks: const <String, (double, double)>{},
            );
        await tester.pump();

        final switcherRect0 = tester.getRect(switcherFinder);
        final transportRect0 = tester.getRect(transportFinder);
        final bpmRect0 = tester.getRect(bpmFinder);
        final posRect0 = tester.getRect(posFinder);
        final masterMeterRect0 = tester.getRect(masterMeterFinder);
        final browserRect0 = tester.getRect(browserBtnFinder);
        final exportRect0 = tester.getRect(exportBtnFinder);
        final moreRect0 = tester.getRect(moreBtnFinder);

        final firstTrackId = controller.arrangementTrackStrips.first.trackId;
        final trackTitleTextFinder = find.descendant(
          of: find.byKey(Key('track_header_title_badge_$firstTrackId')),
          matching: find.byType(Text),
        );
        final trackDbFinder = find.byKey(
          Key('track_header_db_badge_$firstTrackId'),
        );
        final trackVolBarFinder = find.byKey(
          Key('track_header_volume_bar_$firstTrackId'),
        );

        expect(trackDbFinder, findsOneWidget);
        final trackTitleLeft0 = tester.getRect(trackTitleTextFinder).left;
        final trackDbRect0 = tester.getRect(trackDbFinder);
        final trackVolBarRect0 = tester.getRect(trackVolBarFinder);
        expect(trackDbRect0.width, closeTo(48.0, 0.01));

        // Sweep playhead (1.1.1 -> 12.4.4), BPM (80 -> 174.5), scale (C minor -> Eb harmonic_minor),
        // playing section, track peak (0.0 -> 0.95), and track dB (-1.5 -> -24.5)
        controller.setBpm(174.5);
        controller.setProjectRootNote('Eb3');
        controller.selectMusicalScale('#harmonic_minor');
        controller.seekToBeat(47.75); // 12.4.4 in 4/4
        controller.triggerSynchronizedTransport(
          state: CollabTransportSyncState.playing,
          anchorBeat: 47.75,
        );
        controller.updateTrackVolumeLive(firstTrackId, -24.5);
        controller.updateTrackVolume(firstTrackId, -24.5);
        controller.telemetryNotifier.value = RuntimeTelemetryFrame(
          currentBeat: 47.75,
          bpm: 174.5,
          isRunning: true,
          loopLengthBeats: 16.0,
          activeSection: 'breakdown',
          peakL: 0.91,
          peakR: 0.89,
          rmsL: 0.45,
          rmsR: 0.44,
          phaseCorrelation: 1.0,
          scopeSamples: const <double>[],
          spectrumBins: const <double>[],
          cpuLoadPercent: 100.0,
          integratedLufs: -9.4,
          trackPeaks: <String, (double, double)>{firstTrackId: (0.95, 0.92)},
        );
        await tester.pump();

        _expectZeroShift(
          switcherRect0,
          tester.getRect(switcherFinder),
          'switcher',
        );
        _expectZeroShift(
          transportRect0,
          tester.getRect(transportFinder),
          'transport',
        );
        _expectZeroShift(bpmRect0, tester.getRect(bpmFinder), 'bpm');
        _expectZeroShift(posRect0, tester.getRect(posFinder), 'position_bars');
        _expectZeroShift(
          masterMeterRect0,
          tester.getRect(masterMeterFinder),
          'master_meter',
        );
        _expectZeroShift(
          browserRect0,
          tester.getRect(browserBtnFinder),
          'browser_btn',
        );
        _expectZeroShift(
          exportRect0,
          tester.getRect(exportBtnFinder),
          'export_btn',
        );
        _expectZeroShift(moreRect0, tester.getRect(moreBtnFinder), 'more_btn');

        // Toggle position readout Bars <-> Time and verify 0.0 px shift
        await tester.tap(posFinder);
        await tester.pump();
        _expectZeroShift(posRect0, tester.getRect(posFinder), 'position_time');

        // Verify track header title left, dB badge width, and volume bar rect shifted by 0.0 px!
        expect(
          (tester.getRect(trackTitleTextFinder).left - trackTitleLeft0).abs(),
          lessThanOrEqualTo(0.001),
          reason:
              'Track title shifted across playback peak sweep (0.0 -> 0.95)',
        );
        _expectZeroShift(
          trackDbRect0,
          tester.getRect(trackDbFinder),
          'track_db_badge',
        );
        _expectZeroShift(
          trackVolBarRect0,
          tester.getRect(trackVolBarFinder),
          'track_volume_bar',
        );

        // Verify CPU badge stays absent on main top bar and width-locked at 58.0 px inside More menu across 3% -> 100%
        expect(find.byKey(const Key('top_bar_cpu_badge')), findsNothing);
        await tester.tap(moreBtnFinder);
        await tester.pumpAndSettle();
        final cpuFinder = find.byKey(const Key('top_bar_cpu_badge'));
        expect(cpuFinder, findsOneWidget);
        controller.telemetryNotifier.value = controller.telemetryNotifier.value
            .copyWith(cpuLoadPercent: 3.0);
        await tester.pump();
        final cpuRect3 = tester.getRect(cpuFinder);
        expect(cpuRect3.width, closeTo(58.0, 0.01));

        controller.telemetryNotifier.value = controller.telemetryNotifier.value
            .copyWith(cpuLoadPercent: 100.0);
        await tester.pump();
        _expectZeroShift(
          cpuRect3,
          tester.getRect(cpuFinder),
          'top_bar_cpu_badge',
        );

        // Dismiss More popup
        await tester.tapAt(const Offset(4.0, 4.0));
        await tester.pumpAndSettle();

        // Switch to Mix Console and verify:
        // - Top track labels sit ABOVE faders
        // - Return A & B strips sit to the left of Master
        // - Pan rotary width stays 60.0 px across Center -> 50L -> 50R
        await tester.tap(find.byKey(const Key('view_switcher_mix')));
        await tester.pumpAndSettle();

        final stripTitleRect = tester.getRect(
          find.byKey(Key('mixer_strip_title_badge_$firstTrackId')),
        );
        final stripFaderRect = tester.getRect(
          find.byKey(Key('mixer_tactile_log_fader_$firstTrackId')),
        );
        expect(
          stripTitleRect.bottom,
          lessThan(stripFaderRect.top),
          reason: 'Mix strip track title must sit at the top above the fader',
        );

        if (find.byKey(const Key('mixer_return_strip_a')).evaluate().isEmpty) {
          await tester.tap(
            find.byKey(const Key('mixer_toggle_advanced_io_btn')),
          );
          await tester.pumpAndSettle();
        }

        await tester.ensureVisible(
          find.byKey(const Key('mixer_return_strip_b')),
        );
        await tester.pumpAndSettle();
        final returnARect = tester.getRect(
          find.byKey(const Key('mixer_return_strip_a')),
        );
        final returnBRect = tester.getRect(
          find.byKey(const Key('mixer_return_strip_b')),
        );
        final masterStripRect = tester.getRect(
          find.byKey(const Key('mixer_master_strip')),
        );
        expect(returnARect.right, lessThanOrEqualTo(returnBRect.left + 1.0));
        expect(
          returnBRect.right,
          lessThanOrEqualTo(masterStripRect.left + 2.0),
        );

        final panFinder = find.byKey(Key('pan_rotary_$firstTrackId'));
        await tester.ensureVisible(panFinder);
        await tester.pumpAndSettle();
        controller.updateTrackPan(firstTrackId, 0.0);
        await tester.pump();
        final panRectCenter = tester.getRect(panFinder);
        expect(panRectCenter.width, closeTo(60.0, 0.01));

        controller.updateTrackPan(firstTrackId, -0.5);
        await tester.pump();
        _expectZeroShift(panRectCenter, tester.getRect(panFinder), 'pan_50L');

        controller.updateTrackPan(firstTrackId, 0.5);
        await tester.pump();
        _expectZeroShift(panRectCenter, tester.getRect(panFinder), 'pan_50R');
      },
    );

    testWidgets(
      '2. Tablet 820x1180 view switcher tab switches (Arrange | Live | Mix | Code) shift adjacent header widgets by 0.0 px',
      (WidgetTester tester) async {
        _configureViewport(tester, const Size(820, 1180));

        final controller = TonaStudioController(
          bridge: _openIsolatedBridge('m33_4_tablet_switcher'),
          webAudioDriver: _SilentWebAudioDriver(),
          initialIsPlaying: false,
        );
        addTearDown(controller.dispose);
        await controller.initialize(
          startTelemetryLoop: false,
          restoreFromDisk: false,
        );

        await tester.pumpWidget(
          TonaLiveStudioApp(
            controller: controller,
            initialShowCodeEditor: false,
          ),
        );
        await tester.pumpAndSettle();

        final switcherFinder = find.byKey(const Key('top_bar_view_switcher'));
        final transportFinder = find.byKey(
          const Key('top_bar_transport_cluster'),
        );
        final bpmFinder = find.byKey(const Key('top_bar_bpm_field'));
        final moreFinder = find.byKey(const Key('top_bar_more_menu'));

        final switcherBase = tester.getRect(switcherFinder);
        final transportBase = tester.getRect(transportFinder);
        final bpmBase = tester.getRect(bpmFinder);
        final moreBase = tester.getRect(moreFinder);

        for (final Key tabKey in const <Key>[
          Key('view_switcher_live'),
          Key('view_switcher_mix'),
          Key('view_switcher_code'),
          Key('view_switcher_arrange'),
        ]) {
          await tester.tap(find.byKey(tabKey));
          await tester.pumpAndSettle();
          _expectZeroShift(
            switcherBase,
            tester.getRect(switcherFinder),
            'tablet_switcher_on_$tabKey',
          );
          _expectZeroShift(
            transportBase,
            tester.getRect(transportFinder),
            'tablet_transport_on_$tabKey',
          );
          _expectZeroShift(
            bpmBase,
            tester.getRect(bpmFinder),
            'tablet_bpm_on_$tabKey',
          );
          _expectZeroShift(
            moreBase,
            tester.getRect(moreFinder),
            'tablet_more_on_$tabKey',
          );
        }
      },
    );
  });
}
