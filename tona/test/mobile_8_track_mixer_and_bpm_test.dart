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

TonaRustBridge _openIsolatedBridge() {
  final dir = Directory.systemTemp.createTempSync('tona_m33_5_mobile_');
  addTearDown(() {
    if (dir.existsSync()) dir.deleteSync(recursive: true);
  });
  return TonaRustBridge.open(storageDirPath: dir.path);
}

const String _eightTrackMobileScript = '''
bpm: 120
root: C3
scale: #minor

t1_kick = Drum(#kick)
t2_snare = Drum(#snare)
t3_hat = Drum(#hat)
t4_clap = Drum(#clap)
t5_sub = PolySynth(waveform: #sine)
t6_lead = PolySynth(waveform: #saw)
t7_pad = PolySynth(waveform: #triangle)
t8_arp = PolySynth(waveform: #pulse)

#main 4bars {
    t1_kick [X _ _ _  X _ _ _  X _ _ _  X _ _ _]
    t2_snare [_ _ X _  _ _ X _  _ _ X _  _ _ X _]
    t3_hat [x x x x  x x x x  x x x x  x x x x]
    t4_clap [_ _ _ _  X _ _ _  _ _ _ _  X _ _ _]
    t5_sub [C2 _ G2 _  C2 _ G2 _]
    t6_lead [C4 Eb4 G4 Bb4]
    t7_pad [<C3 Eb3 G3> - - -]
    t8_arp [C5 G4 Eb4 C4]
}

song {
    #main
}
''';

void main() {
  setUpAll(() async {
    TestWidgetsFlutterBinding.ensureInitialized();
    await loadRealTestFonts();
  });

  group('M33.5 Mobile 390x844 8-Track Thumb Mixer & Draggable/Editable BPM', () {
    testWidgets(
      '1. Mobile 390x844 Thumb Mixer renders all 8 tracks inside mobile_thumb_mixer_scroll so tracks 7 & 8 are horizontally scrollable and interactive',
      (WidgetTester tester) async {
        tester.view.physicalSize = const Size(390.0, 844.0);
        tester.view.devicePixelRatio = 1.0;
        addTearDown(() {
          tester.view.resetPhysicalSize();
          tester.view.resetDevicePixelRatio();
        });

        final controller = TonaStudioController(
          bridge: _openIsolatedBridge(),
          webAudioDriver: _SilentWebAudioDriver(),
          initialIsPlaying: false,
        );
        addTearDown(controller.dispose);
        await controller.initialize(
          startTelemetryLoop: false,
          restoreFromDisk: false,
        );
        controller.loadScript(_eightTrackMobileScript, quantized: false);

        await tester.pumpWidget(TonaLiveStudioApp(controller: controller));
        await tester.pumpAndSettle();
        expect(tester.takeException(), isNull);

        expect(controller.arrangementTrackStrips.length, equals(8));

        final thumbScroll = find.byKey(const Key('mobile_thumb_mixer_scroll'));
        expect(thumbScroll, findsOneWidget);

        // Locked widths on mobile master readout and macro knobs
        expect(
          tester
              .getSize(
                find.byKey(const Key('mobile_thumb_master_readout_badge')),
              )
              .width,
          closeTo(62.0, 0.01),
        );
        expect(
          tester
              .getSize(find.byKey(const Key('mobile_macro_knob_cutoff')))
              .width,
          closeTo(84.0, 0.01),
        );

        // Both track 7 and track 8 faders are mounted inside the scroll view (never dropped via .take(visibleCols))
        final track7Fader = find.byKey(const Key('mobile_thumb_fader_t7_pad'));
        final track8Fader = find.byKey(const Key('mobile_thumb_fader_t8_arp'));
        expect(track7Fader, findsOneWidget);
        expect(track8Fader, findsOneWidget);

        // Scroll horizontally so tracks 7 & 8 enter the visible 390px viewport
        await tester.drag(thumbScroll, const Offset(-180.0, 0.0));
        await tester.pumpAndSettle();

        final scrollRect = tester.getRect(thumbScroll);
        final track7Rect = tester.getRect(track7Fader);
        final track8Rect = tester.getRect(track8Fader);
        expect(track7Rect.left, greaterThanOrEqualTo(scrollRect.left - 1.0));
        expect(track7Rect.right, lessThanOrEqualTo(scrollRect.right + 1.0));
        expect(track8Rect.left, greaterThanOrEqualTo(scrollRect.left - 1.0));
        expect(track8Rect.right, lessThanOrEqualTo(scrollRect.right + 1.0));

        // Interact with tracks 7 & 8 faders and verify their track volumeDb updates
        final initialDb7 = controller.arrangementTrackStrips[6].volumeDb;
        final initialDb8 = controller.arrangementTrackStrips[7].volumeDb;

        await tester.tapAt(
          Offset(track7Rect.center.dx, track7Rect.bottom - 4.0),
        );
        await tester.pump(const Duration(milliseconds: 350));
        expect(
          controller.arrangementTrackStrips[6].volumeDb,
          lessThan(initialDb7 - 5.0),
        );

        await tester.drag(track8Fader, const Offset(0.0, 26.0));
        await tester.pumpAndSettle();
        expect(
          controller.arrangementTrackStrips[7].volumeDb,
          lessThan(initialDb8 - 5.0),
        );
      },
    );

    testWidgets(
      '2. mobile_app_bar_bpm_badge is width-locked (54px) and supports vertical drag scrubbing and tap numeric edit',
      (WidgetTester tester) async {
        tester.view.physicalSize = const Size(390.0, 844.0);
        tester.view.devicePixelRatio = 1.0;
        addTearDown(() {
          tester.view.resetPhysicalSize();
          tester.view.resetDevicePixelRatio();
        });

        final controller = TonaStudioController(
          bridge: _openIsolatedBridge(),
          webAudioDriver: _SilentWebAudioDriver(),
          initialIsPlaying: false,
        );
        addTearDown(controller.dispose);
        await controller.initialize(
          startTelemetryLoop: false,
          restoreFromDisk: false,
        );
        controller.loadScript(_eightTrackMobileScript, quantized: false);

        await tester.pumpWidget(TonaLiveStudioApp(controller: controller));
        await tester.pumpAndSettle();

        final bpmBadge = find.byKey(const Key('mobile_app_bar_bpm_badge'));
        expect(bpmBadge, findsOneWidget);
        expect(tester.getSize(bpmBadge).width, closeTo(54.0, 0.01));
        expect(controller.transport.bpm, closeTo(120.0, 0.01));

        // Vertical drag upward increases BPM
        await tester.drag(bpmBadge, const Offset(0.0, -40.0));
        await tester.pumpAndSettle();
        expect(controller.transport.bpm, greaterThanOrEqualTo(128.0));

        // Tap opens numeric BPM dialog and commits typed BPM
        await tester.tap(bpmBadge);
        await tester.pump(const Duration(milliseconds: 350));
        await tester.pumpAndSettle();

        final editField = find.byKey(const Key('mobile_bpm_edit_field'));
        expect(editField, findsOneWidget);
        await tester.enterText(editField, '142');
        await tester.tap(find.byKey(const Key('mobile_bpm_edit_apply_btn')));
        await tester.pumpAndSettle();

        expect(controller.transport.bpm, closeTo(142.0, 0.01));
      },
    );
  });
}
