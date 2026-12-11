import 'dart:io';

import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:tona/main.dart';
import 'package:tona/src/core/bridge/web_audio/web_audio_driver.dart';
import 'package:tona/src/core/protocol/studio_protocol.g.dart';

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

void main() {
  setUpAll(() async {
    await loadRealTestFonts();
  });

  test(
    'ServerEnvelopeStateDelta retains rich ArrangementClipBlock notes/labels and Sample("breaks/think.wav") renders with zero discontinuities',
    () async {
      final tempDir = Directory.systemTemp.createTempSync(
        'tona_clip_and_sampler_reg_',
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
        initialScript: kCompactSixTrackGrooveScript,
        initialIsPlaying: false,
      );
      addTearDown(controller.dispose);
      await controller.initialize(
        startTelemetryLoop: false,
        restoreFromDisk: false,
      );
      controller.loadScript(kCompactSixTrackGrooveScript, quantized: false);

      // 1. Starter script has rich previewSteps and pattern labels on `sub`
      final initialSubClips = controller.clipsForTrack('sub');
      expect(initialSubClips, isNotEmpty);
      expect(initialSubClips.first.previewSteps, isNotEmpty);
      expect(initialSubClips.first.label, contains('['));

      // 2a. Simulate a stale pre-loadScript ServerEnvelopeStateDelta (lastAppliedClientSeq <= _lastLoadScriptClientSeq)
      controller.handleServerEnvelope(
        const ServerEnvelopeStateDelta(
          delta: StateDelta(
            rev: Rev(1),
            lastAppliedClientSeq: ClientSeq(1),
            changedSlices: <StudioSlice>[
              WorkspaceSlice(
                sliceVersion: SliceVersion(1),
                codeText: 'bpm: 90\n// stale pre-loadScript delta\n',
                activeFile: 'main.tona',
              ),
            ],
          ),
        ),
      );
      expect(controller.sourceCode, isNot(contains('stale pre-loadScript')));
      expect(
        controller.store.workspaceSlice?.codeText,
        isNot(contains('stale pre-loadScript')),
      );

      // 2b. Simulate a valid post-loadScript ServerEnvelopeStateDelta with WorkspaceSlice
      final mutatedCode = controller.sourceCode.replaceFirst(
        'bpm: 128',
        'bpm: 130',
      );
      controller.handleServerEnvelope(
        ServerEnvelopeStateDelta(
          delta: StateDelta(
            rev: const Rev(99),
            lastAppliedClientSeq: const ClientSeq(999),
            changedSlices: <StudioSlice>[
              WorkspaceSlice(
                sliceVersion: const SliceVersion(2),
                codeText: mutatedCode,
                activeFile: 'main.tona',
              ),
            ],
          ),
        ),
      );

      final postDeltaSubClips = controller.clipsForTrack('sub');
      expect(postDeltaSubClips, isNotEmpty);
      expect(postDeltaSubClips.first.previewSteps, isNotEmpty);
      expect(postDeltaSubClips.first.label, contains('['));

      // 3. Builtin virtual sample synthesis Sample("breaks/think.wav").slice(8) is click-free
      controller.loadScript('''
bpm: 132
amen_brk = Sample("breaks/think.wav").slice(8, choke: true).lpf(7200hz, q: 0.28)
#groove 4bars {
    amen_brk [0 1 2 3  4 5 6 7  0 1 2 3  4 6 5 7]
}
song {
    #groove
}
''', quantized: false);
      expect(controller.lens.diagnostics, isEmpty);
      final breakRender = await controller.bridge.renderAudioOffline(
        durationSeconds: 1.5,
      );
      expect(breakRender.wavBytes.length, greaterThan(44100));
      final wavBytes = breakRender.wavBytes;
      double maxStepJump = 0.0;
      double maxAbs = 0.0;
      double prevL = 0.0;
      for (int off = 44; off + 3 < wavBytes.length; off += 4) {
        int s16 = wavBytes[off] | (wavBytes[off + 1] << 8);
        if (s16 >= 0x8000) s16 -= 0x10000;
        final sampleL = s16 / 32768.0;
        if (sampleL.abs() > maxAbs) maxAbs = sampleL.abs();
        if (off > 44) {
          final jump = (sampleL - prevL).abs();
          if (jump > maxStepJump) maxStepJump = jump;
        }
        prevL = sampleL;
      }
      expect(maxAbs, greaterThan(0.15));
      expect(maxStepJump, lessThan(0.40));

      // 4. TransportViewModel.syncPlayingStateFromTelemetry updates transport & store slice
      expect(controller.isPlaying, isFalse);
      controller.transport.syncPlayingStateFromTelemetry(true);
      expect(controller.isPlaying, isTrue);
      expect(controller.store.transportSlice?.isPlaying, isTrue);
    },
  );

  testWidgets(
    'Short-tray SamplerChopStudioPanel fits Slice to Drum Pattern unclipped and Code Editor Param Scrubbers cap waveform tags to 4',
    (WidgetTester tester) async {
      final tempDir = Directory.systemTemp.createTempSync(
        'tona_short_tray_and_scrubber_',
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
        initialScript: kCompactSixTrackGrooveScript,
        initialIsPlaying: false,
      );
      addTearDown(controller.dispose);
      await controller.initialize(
        startTelemetryLoop: false,
        restoreFromDisk: false,
      );
      controller.loadScript(kCompactSixTrackGrooveScript, quantized: false);

      tester.view.devicePixelRatio = 1.0;
      tester.view.physicalSize = const Size(1920, 1080);
      addTearDown(() {
        tester.view.resetPhysicalSize();
        tester.view.resetDevicePixelRatio();
      });

      await tester.pumpWidget(
        TonaLiveStudioApp(controller: controller, initialShowCodeEditor: false),
      );
      await tester.pumpAndSettle();

      // Switch bottom detail tray to Audio (Sampler Chop) where tray height < 250px
      if (find.byKey(BottomDetailTrayKeys.tabAudio).evaluate().isEmpty) {
        await tester.tap(find.byKey(const Key('bottom_detail_more_menu')));
        await tester.pumpAndSettle();
      }
      await tester.tap(find.byKey(BottomDetailTrayKeys.tabAudio));
      await tester.pumpAndSettle();

      final sliceBtn = find.byKey(
        const Key('sampler_slice_to_drum_pattern_btn'),
      );
      expect(sliceBtn, findsOneWidget);
      final sliceRect = tester.getRect(sliceBtn);
      final wfCardRect = tester.getRect(
        find.byKey(const Key('sampler_waveform_card')),
      );
      expect(sliceRect.right, lessThanOrEqualTo(wfCardRect.right + 1.0));
      expect(find.text('16 sl'), findsOneWidget);

      // Ensure <> Code view is visible on desktop and verify PolySynth.waveform SSOT tag pills cap to 4 (#saw, #pulse, #triangle, #sine) without #pluck overflow or right-edge clipping
      controller.selectInstrument('sub');
      controller.selectTrackFile('tracks/sub.tona');
      if (!controller.codeDrawerVisible) {
        controller.setCodeDrawerVisible(true);
      }
      await tester.pumpAndSettle();

      final sinePill = find.byKey(const Key('tag_pill_waveform_sine'));
      expect(sinePill, findsWidgets);
      expect(find.byKey(const Key('tag_pill_waveform_saw')), findsWidgets);
      expect(find.byKey(const Key('tag_pill_waveform_pulse')), findsWidgets);
      final trianglePill = find.byKey(const Key('tag_pill_waveform_triangle'));
      expect(trianglePill, findsWidgets);
      expect(find.byKey(const Key('tag_pill_waveform_pluck')), findsNothing);
      final waveformCard = find.byWidgetPredicate((Widget w) {
        final key = w.key;
        return key is ValueKey<String> &&
            key.value.startsWith('in_code_value_card_sub_waveform_');
      });
      expect(waveformCard, findsWidgets);
      final rightmostRect = tester.getRect(sinePill.first);
      final cardRect = tester.getRect(waveformCard.first);
      expect(rightmostRect.right, lessThanOrEqualTo(cardRect.right));
    },
  );
}
