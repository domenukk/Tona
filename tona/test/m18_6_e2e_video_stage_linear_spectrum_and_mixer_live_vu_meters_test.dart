import 'dart:io';

import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:tona/main.dart';
import 'package:tona/src/core/bridge/web_audio/web_audio_driver.dart';
import 'package:tona/src/features/studio/video_stage_panel.dart'
    show normalizeVideoStageSpectrumBucket;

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
    'M18.6 Authentic Per-Track Stereo Peak Telemetry (trackPeaks) & Pure Spectrum Bucket Normalization',
    () {
      test(
        '1. normalizeVideoStageSpectrumBucket aggregates linear [0.0, 1.0] and dB [-90.0, 0.0] spectrumBins purely from bucket slice maxima without synthetic sine waves',
        () {
          const linearBins = <double>[0.88, 0.52, 0.20, 0.04];
          final b0 = normalizeVideoStageSpectrumBucket(linearBins, 0, 16);
          final b4 = normalizeVideoStageSpectrumBucket(linearBins, 4, 16);
          final b8 = normalizeVideoStageSpectrumBucket(linearBins, 8, 16);
          final b12 = normalizeVideoStageSpectrumBucket(linearBins, 12, 16);

          expect(b0, closeTo(0.88, 0.001));
          expect(b4, closeTo(0.52, 0.001));
          expect(b8, closeTo(0.20, 0.001));
          expect(b12, closeTo(0.05, 0.001));
          expect(b0, greaterThan(b4));
          expect(b4, greaterThan(b8));
          expect(b8, greaterThan(b12));

          // Also verify dB-scale bins [-90.0, 0.0] normalize properly
          const dbBins = <double>[-9.0, -45.0, -72.0, -90.0];
          expect(
            normalizeVideoStageSpectrumBucket(dbBins, 0, 4),
            closeTo(0.90, 0.001),
          );
          expect(
            normalizeVideoStageSpectrumBucket(dbBins, 1, 4),
            closeTo(0.50, 0.001),
          );
          expect(
            normalizeVideoStageSpectrumBucket(dbBins, 2, 4),
            closeTo(0.20, 0.001),
          );
        },
      );

      testWidgets(
        '2. CenterPrimaryWorkspace Mix Console channel & master TactileLogFaders display authentic per-track telemetry.trackPeaks while silent tracks remain at 0.0 even when master peakL is high',
        (WidgetTester tester) async {
          _configureViewport(tester, const Size(1920, 1080));
          final tempDir = Directory.systemTemp.createTempSync(
            'tona_m18_6_mixer_live_vu_',
          );
          addTearDown(() {
            if (tempDir.existsSync()) {
              tempDir.deleteSync(recursive: true);
            }
          });

          final bridge = TonaRustBridge.open(storageDirPath: tempDir.path);
          final controller = TonaStudioController(
            bridge: bridge,
            webAudioDriver: _SilentWebAudioDriver(),
            initialIsPlaying: false,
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

          // Switch to Mix Console view
          await tester.tap(find.byKey(AppConstants.inPlaceMixerToggleKey));
          await tester.pumpAndSettle();

          // Initially stopped (peakL=0, peakR=0) -> fader peak levels are 0.0
          final subFaderBefore = tester.widget<TactileLogFader>(
            find.byKey(const Key('mixer_tactile_log_fader_sub')),
          );
          expect(subFaderBefore.peakLevelL, equals(0.0));
          expect(subFaderBefore.peakLevelR, equals(0.0));

          // Push live 60 FPS telemetry frame with authentic per-track peaks on `sub` and `lead`,
          // while `snare` is silent (absent from `trackPeaks`) despite high master `peakL: 0.85`
          const liveFrame = RuntimeTelemetryFrame(
            currentBeat: 2.5,
            bpm: 128.0,
            isRunning: true,
            loopLengthBeats: 16.0,
            activeSection: 'intro',
            peakL: 0.85,
            peakR: 0.82,
            rmsL: 0.45,
            rmsR: 0.43,
            phaseCorrelation: 0.92,
            scopeSamples: <double>[],
            spectrumBins: <double>[0.85, 0.62, 0.44, 0.31, 0.25, 0.18],
            trackPeaks: <String, (double, double)>{
              'sub': (0.82, 0.80),
              'lead': (0.54, 0.50),
            },
          );
          controller.telemetryNotifier.value = liveFrame;
          await tester.pump();

          final subFaderLive = tester.widget<TactileLogFader>(
            find.byKey(const Key('mixer_tactile_log_fader_sub')),
          );
          final leadFaderLive = tester.widget<TactileLogFader>(
            find.byKey(const Key('mixer_tactile_log_fader_lead')),
          );
          final snareFaderLive = tester.widget<TactileLogFader>(
            find.byKey(const Key('mixer_tactile_log_fader_snare')),
          );
          final masterFaderLive = tester.widget<TactileLogFader>(
            find.byKey(const Key('mixer_tactile_log_fader_master')),
          );

          expect(subFaderLive.peakLevelL, closeTo(0.82, 0.001));
          expect(subFaderLive.peakLevelR, closeTo(0.80, 0.001));
          expect(leadFaderLive.peakLevelL, closeTo(0.54, 0.001));
          expect(leadFaderLive.peakLevelR, closeTo(0.50, 0.001));
          expect(
            snareFaderLive.peakLevelL,
            equals(0.0),
            reason:
                'Silent track snare (absent from trackPeaks) must remain at 0.0 instead of faking levels from master peakL',
          );
          expect(snareFaderLive.peakLevelR, equals(0.0));
          expect(masterFaderLive.peakLevelL, closeTo(0.85, 0.001));
          expect(masterFaderLive.peakLevelR, closeTo(0.82, 0.001));

          // Verify muting `sub` zeroes its live VU meter peak levels, while a non-0dB
          // fader position (-6.0 dB) does not double-attenuate post-fader `trackPeaks`
          final subStrip = controller.arrangementTrackStrips.firstWhere(
            (s) => s.trackId == 'sub',
          );
          final attenuatedStripPeaks = resolveLiveMixerStripPeakLevels(
            strip: subStrip.copyWith(volumeDb: -6.0, pan: -0.5),
            anySoloed: false,
            telemetry: liveFrame,
          );
          expect(attenuatedStripPeaks.$1, closeTo(0.82, 0.001));
          expect(attenuatedStripPeaks.$2, closeTo(0.80, 0.001));

          final mutedSubPeaks = resolveLiveMixerStripPeakLevels(
            strip: subStrip.copyWith(isMuted: true),
            anySoloed: false,
            telemetry: liveFrame,
          );
          expect(mutedSubPeaks.$1, equals(0.0));
          expect(mutedSubPeaks.$2, equals(0.0));
        },
      );
    },
  );
}
