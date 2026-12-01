import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:tona/main.dart';
import 'package:tona/src/core/bridge/web_audio/web_audio_driver.dart';
import 'package:tona/src/features/sequencer/sampler_chop_widgets.dart';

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
    'TonaLiveStudioApp mounts unified shell, toggles transport & code drawer, and omits dead legacy chrome',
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

      await tester.pumpWidget(TonaLiveStudioApp(controller: controller));
      await tester.pumpAndSettle();

      // 1. Boots in Invisible Studio Mode by default
      expect(controller.codeDrawerVisible, isFalse);
      expect(find.byType(CenterArrangementTimeline), findsOneWidget);
      expect(find.byKey(AppConstants.codeEditorTextFieldKey), findsNothing);

      // 2. Removed dead chrome (workspace preset chips, fake '2 Link Peers', floating window overlay) is absent
      expect(find.text('2 Link Peers'), findsNothing);
      for (final preset in WorkspaceLayoutPreset.values) {
        expect(
          find.byKey(Key('workspace_preset_${preset.name}')),
          findsNothing,
        );
      }
      expect(
        find.byKey(const Key('floating_secondary_window_stage')),
        findsNothing,
      );

      // 3. Transport Play / Pause / Stop buttons mutate controller transport state
      expect(controller.isPlaying, isFalse);
      await tester.tap(find.byKey(AppConstants.playPauseButtonKey));
      await tester.pump();
      expect(controller.isPlaying, isTrue);

      await tester.tap(find.byKey(AppConstants.stopButtonKey));
      await tester.pump();
      expect(controller.isPlaying, isFalse);

      // 4. Toggle Code Drawer via header button
      await tester.tap(
        find.byKey(const Key('studio_toggle_code_drawer_button')),
      );
      await tester.pumpAndSettle();
      expect(controller.codeDrawerVisible, isTrue);
      expect(find.byKey(AppConstants.codeEditorTextFieldKey), findsOneWidget);

      // 5. Close Code Drawer, switch to Session Clip Matrix via Tab (Ableton standard, M41.3), and return to Arrange via Tab
      await tester.tap(
        find.byKey(const Key('studio_toggle_code_drawer_button')),
      );
      await tester.pumpAndSettle();
      expect(controller.sessionMatrixMode, isFalse);

      await tester.sendKeyEvent(LogicalKeyboardKey.tab);
      await tester.pumpAndSettle();
      expect(controller.sessionMatrixMode, isTrue);
      expect(find.byType(SessionClipMatrixView), findsOneWidget);

      await tester.sendKeyEvent(LogicalKeyboardKey.tab);
      await tester.pumpAndSettle();
      expect(controller.sessionMatrixMode, isFalse);
    },
  );

  testWidgets(
    'getWaveformPeaksForSample caches canonical peaks and serves 48/64/256 bucket counts without cache eviction or SamplerChopStudioPanel flicker',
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

      final canonical256 = List<double>.generate(
        256,
        (int i) => ((i * 7) % 19) / 18.0,
        growable: false,
      );
      controller.detailEditor.cacheSampleWaveformPeaks(
        'drum_break_120bpm.wav',
        canonical256,
      );

      int notificationCount = 0;
      void listener() => notificationCount++;
      controller.detailEditor.addListener(listener);
      addTearDown(() => controller.detailEditor.removeListener(listener));

      final peaks64First = controller.getWaveformPeaksForSample(
        'drum_break_120bpm.wav',
        bucketCount: 64,
      );
      final peaks256First = controller.getWaveformPeaksForSample(
        'drum_break_120bpm.wav',
        bucketCount: 256,
      );
      final peaks48First = controller.getWaveformPeaksForSample(
        'drum_break_120bpm.wav',
        bucketCount: 48,
      );
      final peaks64Second = controller.getWaveformPeaksForSample(
        'drum_break_120bpm.wav',
        bucketCount: 64,
      );
      final peaks256Second = controller.getWaveformPeaksForSample(
        'drum_break_120bpm.wav',
        bucketCount: 256,
      );

      expect(peaks64First.length, 64);
      expect(peaks256First.length, 256);
      expect(peaks48First.length, 48);
      expect(identical(peaks64First, peaks64Second), isTrue);
      expect(identical(peaks256First, peaks256Second), isTrue);

      // Re-caching identical peaks must not notify listeners.
      controller.detailEditor.cacheSampleWaveformPeaks(
        'drum_break_120bpm.wav',
        canonical256,
      );
      expect(notificationCount, 0);

      // Mount SamplerChopStudioPanel and verify painter delegate does not request repaint across idle frames.
      await tester.pumpWidget(
        MaterialApp(
          home: Scaffold(
            body: SizedBox(
              width: 1200,
              height: 700,
              child: SamplerChopStudioPanel(controller: controller),
            ),
          ),
        ),
      );
      await tester.pump();

      final customPaintsFirst =
          tester
              .widgetList<CustomPaint>(find.byType(CustomPaint))
              .where(
                (CustomPaint cp) => cp.painter is SamplerWaveformSlicePainter,
              )
              .toList();
      expect(customPaintsFirst, isNotEmpty);
      final firstPainter =
          customPaintsFirst.first.painter! as SamplerWaveformSlicePainter;
      expect(firstPainter.peaks, isNotEmpty);
      expect(firstPainter.sliceMarkers.length, 16);

      // Trigger a rebuild and verify shouldRepaint is false when state is unchanged.
      await tester.pumpWidget(
        MaterialApp(
          home: Scaffold(
            body: SizedBox(
              width: 1200,
              height: 700,
              child: SamplerChopStudioPanel(controller: controller),
            ),
          ),
        ),
      );
      final secondPainter =
          tester
                  .widgetList<CustomPaint>(find.byType(CustomPaint))
                  .where(
                    (CustomPaint cp) =>
                        cp.painter is SamplerWaveformSlicePainter,
                  )
                  .first
                  .painter!
              as SamplerWaveformSlicePainter;
      expect(secondPainter.shouldRepaint(firstPainter), isFalse);
      expect(notificationCount, 0);

      // Verify preset buttons and parameter updates do not auto-inject a phantom
      // 'amen_chop' track when activeSampleChop is null, and work cleanly once
      // the user explicitly spawns a sampler instrument (+ NEW SAMPLER).
      expect(controller.activeSampleChop, isNull);
      await tester.tap(find.byKey(const Key('sampler_preset_jungle_amen')));
      await tester.pumpAndSettle();
      expect(controller.activeSampleChop, isNull);
      expect(controller.sourceCode, isNot(contains('amen_chop')));

      await tester.tap(find.byKey(const Key('sampler_spawn_default_btn')));
      await tester.pumpAndSettle();
      expect(controller.activeSampleChop, isNotNull);
      expect(controller.activeSampleChop!.instrumentId, 'chop_1');
      expect(
        controller.sourceCode,
        contains('chop_1 = Sample("drum_break_120bpm.wav")'),
      );

      await tester.tap(find.byKey(const Key('sampler_preset_jungle_amen')));
      await tester.pumpAndSettle();

      await tester.tap(find.byKey(const Key('sampler_slice_count_btn_8')));
      await tester.pumpAndSettle();
      expect(controller.activeSampleChop!.sliceCount, 8);
      expect(controller.sourceCode, contains('.slice(8'));

      // Verify 32 slices renders all 32 slice pads and trim/fade round-trips cleanly
      await tester.tap(find.byKey(const Key('sampler_slice_count_btn_32')));
      await tester.pumpAndSettle();
      expect(controller.activeSampleChop!.sliceCount, 32);
      expect(find.byKey(const Key('sampler_slice_pad_31')), findsOneWidget);

      controller.updateActiveSampleParameters(
        startRatio: 0.15,
        endRatio: 0.85,
        fadeInRatio: 0.08,
        fadeOutRatio: 0.12,
      );
      await tester.pumpAndSettle();
      expect(controller.activeSampleChop!.startRatio, closeTo(0.15, 0.01));
      expect(controller.activeSampleChop!.endRatio, closeTo(0.85, 0.01));
      expect(controller.activeSampleChop!.fadeInRatio, closeTo(0.08, 0.01));
      expect(controller.activeSampleChop!.fadeOutRatio, closeTo(0.12, 0.01));
      final updatedPainter =
          tester
                  .widgetList<CustomPaint>(find.byType(CustomPaint))
                  .where(
                    (CustomPaint cp) =>
                        cp.painter is SamplerWaveformSlicePainter,
                  )
                  .first
                  .painter!
              as SamplerWaveformSlicePainter;
      expect(updatedPainter.loopStartRatio, closeTo(0.15, 0.01));
      expect(updatedPainter.loopEndRatio, closeTo(0.85, 0.01));
      expect(updatedPainter.fadeInRatio, closeTo(0.08, 0.01));
      expect(updatedPainter.fadeOutRatio, closeTo(0.12, 0.01));
    },
  );
}
