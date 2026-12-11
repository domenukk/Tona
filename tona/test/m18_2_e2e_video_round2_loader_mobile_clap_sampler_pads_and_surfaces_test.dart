import 'dart:io';

import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:tona/main.dart';
import 'package:tona/src/core/bridge/web_audio/web_audio_driver.dart';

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
    'M18.2 E2E Video & Screenshot Round-2 Remediation (390x844 Mobile All 6 Starter Tracks + Short Tray Sampler Chop Priority)',
    () {
      testWidgets(
        '1. 390x844 Mobile mobile_thumb_mixer_strip renders all 6 starter tracks (sub, lead, kick, snare, hat, clap) + Mst without dropping clap',
        (WidgetTester tester) async {
          _configureViewport(tester, const Size(390, 844));
          final tempDir = Directory.systemTemp.createTempSync(
            'tona_m18_2_mobile_6_tracks_',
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

          for (final trackName in const <String>[
            'sub',
            'lead',
            'kick',
            'snare',
            'hat',
            'clap',
          ]) {
            expect(
              find.byKey(Key('mobile_thumb_label_$trackName')),
              findsOneWidget,
              reason:
                  '390x844 mobile thumb mixer strip must display $trackName without dropping the 6th starter track',
            );
          }
          expect(find.text('Mst'), findsOneWidget);
        },
      );

      testWidgets(
        '2. SamplerChopStudioPanel in short (< 250px) bottom detail tray renders Waveform, Trim/Filter Sliders, and 16 Slice Pads above Disk Catalog',
        (WidgetTester tester) async {
          _configureViewport(tester, const Size(1920, 1080));
          final tempDir = Directory.systemTemp.createTempSync(
            'tona_m18_2_sampler_short_tray_',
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

          await tester.tap(find.byKey(BottomDetailTrayKeys.tabAudio));
          await tester.pumpAndSettle();

          final samplerPanelRect = tester.getRect(
            find.byType(SamplerChopStudioPanel),
          );
          final waveformFinder = find.byKey(const Key('sampler_waveform_card'));
          final trimFinder = find.byKey(const Key('sampler_trim_filter_card'));
          final slicePadsFinder = find.byKey(
            const Key('sampler_slice_pads_card'),
          );

          expect(waveformFinder, findsOneWidget);
          expect(trimFinder, findsOneWidget);
          expect(slicePadsFinder, findsOneWidget);

          final waveformRect = tester.getRect(waveformFinder);
          final slicePadsRect = tester.getRect(slicePadsFinder);

          expect(waveformRect.top, lessThanOrEqualTo(slicePadsRect.top + 1.0));
          expect(
            slicePadsRect.bottom,
            lessThanOrEqualTo(samplerPanelRect.bottom + 0.5),
            reason:
                'All 16 slice pads must fit completely unclipped inside the short (< 250px) bottom detail tray at scrollOffset 0',
          );

          // Toggle Disk Catalog on and verify Slice Pads still render above Disk Catalog in short tray
          await tester.tap(
            find.byKey(const Key('sampler_toggle_disk_browser_btn')),
          );
          await tester.pumpAndSettle();

          final diskCatalogFinder = find.byKey(
            const Key('sampler_disk_catalog_card'),
          );
          expect(diskCatalogFinder, findsOneWidget);
          expect(
            tester.getRect(slicePadsFinder).top,
            lessThan(tester.getRect(diskCatalogFinder).top),
            reason:
                'When SamplerChopStudioPanel height < 250px, Slice Pads card must render above Disk Catalog card even when Disk Catalog is toggled on',
          );
        },
      );
    },
  );
}
