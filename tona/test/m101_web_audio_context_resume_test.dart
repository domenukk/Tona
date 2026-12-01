import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:tona/src/core/bridge/tona_rust_bridge.dart';
import 'package:tona/src/core/bridge/web_audio/web_audio_driver.dart';
import 'package:tona/src/features/studio/live_studio_app_shell.dart';

class _MockWebAudioDriver extends WebAudioDriver {
  bool _isSuspended = true;
  int resumeCallCount = 0;

  @override
  bool get isContextSuspended => _isSuspended;

  @override
  void resumeContext() {
    resumeCallCount++;
    _isSuspended = false; // Simulate context resuming
  }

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
  testWidgets('WebAudioContext resumes on pointer and keyboard interaction', (
    WidgetTester tester,
  ) async {
    final _MockWebAudioDriver mockAudio = _MockWebAudioDriver();
    final controller = TonaStudioController(
      bridge: TonaRustBridge.open(),
      webAudioDriver: mockAudio,
    );
    await controller.initialize(
      startTelemetryLoop: false,
      restoreFromDisk: false,
    );

    await tester.pumpWidget(
      MaterialApp(
        home: Scaffold(body: TonaLiveStudioApp(controller: controller)),
      ),
    );
    await tester.pumpAndSettle();

    expect(mockAudio.resumeCallCount, 0);

    // 1. Simulate Pointer interaction
    await tester.tapAt(const Offset(100, 100));
    await tester.pump();

    expect(mockAudio.resumeCallCount, 1);
    expect(mockAudio.isContextSuspended, false);

    // Reset suspension state for next test
    mockAudio._isSuspended = true;

    // 2. Simulate Keyboard interaction
    await tester.sendKeyEvent(LogicalKeyboardKey.space);
    await tester.pump();

    expect(mockAudio.resumeCallCount, 2);
    expect(mockAudio.isContextSuspended, false);
  });
}
