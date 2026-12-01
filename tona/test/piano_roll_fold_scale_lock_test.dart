import 'dart:io';

import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:tona/main.dart';
import 'package:tona/src/core/bridge/web_audio/web_audio_driver.dart';
import 'package:tona/src/features/studio/automation_lanes_view.dart';
import 'package:tona/src/features/studio/video_stage_panel.dart';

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
  final dir = Directory.systemTemp.createTempSync('tona_m33_5_pianoroll_');
  addTearDown(() {
    if (dir.existsSync()) dir.deleteSync(recursive: true);
  });
  return TonaRustBridge.open(storageDirPath: dir.path);
}

const String _melodicScript = '''
bpm: 128
root: C3
scale: #minor

lead = PolySynth(waveform: #saw, cutoff: 1800.hz)

#intro 4bars {
    lead [C3 Eb3 G3 C4]
}

song {
    #intro
}
''';

int _countPianoRollAuditionKeys(WidgetTester tester) {
  int count = 0;
  for (final widget in tester.allWidgets) {
    final k = widget.key;
    if (k is ValueKey<String> &&
        k.value.startsWith('piano_roll_audition_key_')) {
      count++;
    }
  }
  return count;
}

void main() {
  setUpAll(() async {
    TestWidgetsFlutterBinding.ensureInitialized();
    await loadRealTestFonts();
  });

  group('M33.5 Piano Roll Fold Scale Decoupling & Inline Bottom Detail Tabs', () {
    testWidgets(
      '1. Tapping piano_roll_fold_scale_btn folds pitch rows to scale WITHOUT disabling controller.scaleLockEnabled',
      (WidgetTester tester) async {
        tester.view.physicalSize = const Size(1440.0, 900.0);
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
        controller.loadScript(_melodicScript, quantized: false);

        await tester.pumpWidget(TonaLiveStudioApp(controller: controller));
        await tester.pumpAndSettle();

        await tester.tap(
          find.byKey(BottomDetailTrayKeys.patternSubModePianoRoll),
        );
        await tester.pumpAndSettle();

        // Ensure Scale Lock is enabled via scaleLockToggleKey
        if (!controller.scaleLockEnabled) {
          await tester.tap(find.byKey(AppConstants.scaleLockToggleKey));
          await tester.pumpAndSettle();
        }
        expect(controller.scaleLockEnabled, isTrue);

        // Verify cleaned scale label ('C Minor'), Tools drawer starts collapsed, and Tools toggle expands/collapses Live Keys cleanly
        expect(find.text('C Minor'), findsOneWidget);
        expect(find.byTooltip('Live Keys'), findsNothing);
        await tester.tap(
          find.byKey(const Key('piano_roll_tools_drawer_toggle_btn')),
        );
        await tester.pumpAndSettle();
        expect(find.byTooltip('Live Keys'), findsOneWidget);
        await tester.tap(
          find.byKey(const Key('piano_roll_tools_drawer_toggle_btn')),
        );
        await tester.pumpAndSettle();
        expect(find.byTooltip('Live Keys'), findsNothing);
        await tester.tap(
          find.byKey(const Key('piano_roll_tools_drawer_toggle_btn')),
        );
        await tester.pumpAndSettle();
        expect(find.byTooltip('Live Keys'), findsOneWidget);

        final int unfoldedRows = _countPianoRollAuditionKeys(tester);
        expect(unfoldedRows, greaterThanOrEqualTo(12));

        // Tap Fold Scale button -> rows fold down to in-scale pitches while scaleLockEnabled stays true!
        final foldScaleBtn = find.byKey(const Key('piano_roll_fold_scale_btn'));
        expect(foldScaleBtn, findsOneWidget);
        await tester.tap(foldScaleBtn);
        await tester.pumpAndSettle();

        expect(
          controller.scaleLockEnabled,
          isTrue,
          reason: 'Folding rows to scale must NEVER turn off scaleLockEnabled',
        );
        final int foldedRows = _countPianoRollAuditionKeys(tester);
        expect(
          foldedRows,
          lessThan(unfoldedRows),
          reason:
              'Folding rows to scale must reduce chromatic rows to scale pitches',
        );
      },
    );

    testWidgets(
      '2. BottomDetailTray at 1440x900 renders 4 inline tabs plus More menu containing Video and Automation',
      (WidgetTester tester) async {
        tester.view.physicalSize = const Size(1440.0, 900.0);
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
        controller.loadScript(_melodicScript, quantized: false);

        await tester.pumpWidget(TonaLiveStudioApp(controller: controller));
        await tester.pumpAndSettle();

        // 4 core tabs + More overflow menu are visible inline at 1440x900; Video & Automation sit inside More
        expect(find.byKey(BottomDetailTrayKeys.tabDevices), findsOneWidget);
        expect(
          find.byKey(BottomDetailTrayKeys.patternSubModePianoRoll),
          findsOneWidget,
        );
        expect(
          find.byKey(BottomDetailTrayKeys.patternSubModeDrumMatrix),
          findsOneWidget,
        );
        expect(find.byKey(BottomDetailTrayKeys.tabAudio), findsOneWidget);
        expect(
          find.byKey(const Key('bottom_detail_more_menu')),
          findsOneWidget,
        );
        expect(find.byKey(BottomDetailTrayKeys.tabVideo), findsNothing);
        expect(find.byKey(BottomDetailTrayKeys.tabAutomation), findsNothing);

        // Tap inline Audio tab
        await tester.tap(find.byKey(BottomDetailTrayKeys.tabAudio));
        await tester.pumpAndSettle();
        expect(find.byType(SamplerChopStudioPanel), findsOneWidget);

        // Open More menu and select Video
        await tester.tap(find.byKey(const Key('bottom_detail_more_menu')));
        await tester.pumpAndSettle();
        await tester.tap(find.byKey(BottomDetailTrayKeys.tabVideo));
        await tester.pumpAndSettle();
        expect(find.byType(VideoStagePanel), findsOneWidget);

        // Open More menu and select Automation
        await tester.tap(find.byKey(const Key('bottom_detail_more_menu')));
        await tester.pumpAndSettle();
        await tester.tap(find.byKey(BottomDetailTrayKeys.tabAutomation));
        await tester.pumpAndSettle();
        expect(find.byType(AutomationLanesView), findsOneWidget);
      },
    );
  });
}
