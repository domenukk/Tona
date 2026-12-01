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

void main() {
  setUpAll(() async {
    TestWidgetsFlutterBinding.ensureInitialized();
    await loadRealTestFonts();
  });

  testWidgets(
    'TonaLiveStudioApp verifies multi-file track tabs, InPlaceArrangementMixer, and PreferencesModal',
    (WidgetTester tester) async {
      tester.view.physicalSize = const Size(1600, 1000);
      tester.view.devicePixelRatio = 1.0;
      addTearDown(() {
        tester.view.resetPhysicalSize();
        tester.view.resetDevicePixelRatio();
      });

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

      await tester.pumpWidget(
        TonaLiveStudioApp(controller: controller, initialShowCodeEditor: true),
      );
      await tester.pumpAndSettle();

      // 1. Toggle InPlaceArrangementMixer in TonaLiveStudioApp
      expect(controller.inPlaceMixerVisible, isFalse);
      await tester.tap(find.byKey(AppConstants.inPlaceMixerToggleKey));
      await tester.pumpAndSettle();
      expect(controller.inPlaceMixerVisible, isTrue);
      expect(find.byType(InPlaceArrangementMixer), findsOneWidget);

      await tester.tap(find.byKey(AppConstants.inPlaceMixerToggleKey));
      await tester.pumpAndSettle();
      expect(controller.inPlaceMixerVisible, isFalse);

      // 2. Switch multi-file workspace track tabs ('sub.tona' -> 'main.tona')
      controller.spawnTrackFile('tracks/sub.tona');
      controller.selectTrackFile('main.tona');
      await tester.pumpAndSettle();
      expect(controller.activeTrackFile, equals('main.tona'));
      await tester.tap(find.byKey(const Key('track_file_tab_sub.tona')));
      await tester.pumpAndSettle();
      expect(controller.activeTrackFile, equals('tracks/sub.tona'));
      expect(find.byKey(AppConstants.infoViewHudKey), findsOneWidget);

      await tester.tap(find.byKey(const Key('track_file_tab_main.tona')));
      await tester.pumpAndSettle();
      expect(controller.activeTrackFile, equals('main.tona'));

      // 3. Open PreferencesModal from TonaLiveStudioApp header and apply
      await tester.tap(find.byKey(AppConstants.preferencesButtonKey));
      await tester.pumpAndSettle();
      expect(find.text('Preferences'), findsOneWidget);
      await tester.tap(find.text('Save & Apply'));
      await tester.pumpAndSettle();
      expect(find.text('Preferences'), findsNothing);
    },
  );
}
