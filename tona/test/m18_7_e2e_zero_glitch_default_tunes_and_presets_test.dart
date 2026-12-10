import 'dart:io';

import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:tona/main.dart';
import 'package:tona/src/core/bridge/web_audio/web_audio_driver.dart';

import 'test_font_loader.dart';

class _RecordingWebAudioDriver extends WebAudioDriver {
  int filterCutoffCalls = 0;
  int resonanceCalls = 0;
  int synthParamsCalls = 0;
  final List<(double, double)> loopCalls = <(double, double)>[];
  final List<String> loadedScripts = <String>[];

  @override
  void init() {}

  @override
  void loadScript(String source) {
    loadedScripts.add(source);
  }

  @override
  void setLoop(double startBeat, double lengthBeats) {
    loopCalls.add((startBeat, lengthBeats));
  }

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
  void setFilterCutoff(double hz) {
    filterCutoffCalls++;
  }

  @override
  void setResonance(double q) {
    resonanceCalls++;
  }

  @override
  void setSynthParams({
    required double attackMs,
    required double decayMs,
    required double sustain,
    required double releaseMs,
    required double drive,
    required double reverbMix,
  }) {
    synthParamsCalls++;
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

void main() {
  setUpAll(() async {
    TestWidgetsFlutterBinding.ensureInitialized();
    await loadRealTestFonts();
  });

  group(
    'M18.7 Zero-Glitch Default Tunes, Presets, & AudioWorklet Parameter Preservation',
    () {
      testWidgets(
        '1. Initializing TonaStudioController with defaultStarterScript and loading multi-section presets preserves authored AudioWorklet filter/synth/reverb parameters and syncs full-song loop length',
        (WidgetTester tester) async {
          _configureViewport(tester, const Size(1920, 1080));
          final tempDir = Directory.systemTemp.createTempSync(
            'tona_m18_7_zero_glitch_',
          );
          addTearDown(() {
            if (tempDir.existsSync()) {
              tempDir.deleteSync(recursive: true);
            }
          });

          final bridge = TonaRustBridge.open(storageDirPath: tempDir.path);
          final driver = _RecordingWebAudioDriver();
          final controller = TonaStudioController(
            bridge: bridge,
            webAudioDriver: driver,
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

          // 1. `_syncAllViewModelsFromLensAndSource` must NOT clobber AudioWorklet filter/synth/reverb params
          expect(
            driver.filterCutoffCalls,
            equals(0),
            reason:
                'Initial load must not overwrite AudioWorklet LadderFilter cutoff with sub track default',
          );
          expect(
            driver.resonanceCalls,
            equals(0),
            reason:
                'Initial load must not overwrite AudioWorklet LadderFilter resonance',
          );
          expect(
            driver.synthParamsCalls,
            equals(0),
            reason:
                'Initial load must not overwrite AudioWorklet PolySynth/Reverb params via setSynthParams',
          );

          // 2. `defaultStarterScript` (Neon Arcade 1994, 34 bars = 136 beats) syncs full-song loop
          expect(controller.transport.loopStartBeat, closeTo(0.0, 0.001));
          expect(controller.transport.loopEndBeat, closeTo(136.0, 0.001));
          expect(driver.loopCalls, isNotEmpty);
          expect(driver.loopCalls.last.$1, closeTo(0.0, 0.001));
          expect(driver.loopCalls.last.$2, closeTo(136.0, 0.001));

          // 3. Loading a 12-bar (48-beat) multi-section preset updates the loop region to 48.0 beats
          // without clobbering filter/synth/reverb parameters
          const preset12Bars = '''
bpm: 134
root: Eb1
scale: #phrygian

kick = Drum(#kick, punch: 0.68, decay: 200ms)
pad  = PolySynth(voices: 6, waveform: #saw, cutoff: 7.8khz, attack: 15ms, decay: 650ms, sustain: 0.88, release: 480ms, gain: 0.52)

#part_a 8bars {
    kick.step([0.8 _ _ _  0.78 _ _ _  0.8 _ _ _  0.78 _ _ _], dur: 1bar, repeat: 8)
    pad.chords([Ebm9 Bbm9 Cbmaj7 Db9], step: 2bars, dur: 8bars, vol: 0.82)
}

#part_b 4bars {
    kick.step([0.8 _ _ _  0.78 _ _ _  0.8 _ _ _  0.78 _ _ _], dur: 1bar, repeat: 4)
    pad.chords([Ebm9 Bbm9 Cbmaj7 Db9], step: 1bar, dur: 4bars, vol: 0.82)
}

song {
    #part_a
    #part_b
}
''';
          controller.loadScript(preset12Bars);
          await tester.pumpAndSettle();

          expect(controller.transport.loopStartBeat, closeTo(0.0, 0.001));
          expect(controller.transport.loopEndBeat, closeTo(48.0, 0.001));
          expect(driver.loopCalls.last.$1, closeTo(0.0, 0.001));
          expect(driver.loopCalls.last.$2, closeTo(48.0, 0.001));
          expect(driver.filterCutoffCalls, equals(0));
          expect(driver.resonanceCalls, equals(0));
          expect(driver.synthParamsCalls, equals(0));
        },
      );
    },
  );
}
