import 'dart:io';

import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';

import 'package:tona/src/core/bridge/tona_rust_bridge.dart';
import 'package:tona/src/core/bridge/web_audio/web_audio_driver.dart';
import 'package:tona/src/features/arranger/in_place_arrangement_mixer.dart';
import 'package:tona/src/features/studio/live_studio_app_shell.dart';
import 'package:tona/src/features/studio/track_header_column.dart';

import 'test_font_loader.dart';

const String _starterLeadScript = '''
bpm: 120
lead = Saw().lpf(cutoff: 1.8khz)

#verse 4bars {
    lead [C4 _ Eb4 _  G4 _ Bb4 _]
}

song {
    lead 1 #verse
}
''';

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
  TestWidgetsFlutterBinding.ensureInitialized();

  setUpAll(() async {
    await loadRealTestFonts();
  });

  group('M5.4: Live Audio Input & Take Recording UI', () {
    testWidgets(
      'TrackHeaderColumn renders Record Arm (R) button and handles toggle',
      (WidgetTester tester) async {
        String? armedTrack;
        final tracks = <ArrangementTrackStrip>[
          const ArrangementTrackStrip(
            trackId: 'vox',
            name: 'vox',
            color: Color(0xFF3B82F6),
            volumeDb: 0.0,
            pan: 0.0,
            isMuted: false,
            isSoloed: false,
            isArmed: false,
            sendADb: -12.0,
            sendBDb: -12.0,
            peakLevelL: 0.0,
            peakLevelR: 0.0,
            activePeerTouchHalo: null,
          ),
          const ArrangementTrackStrip(
            trackId: 'lead',
            name: 'lead',
            color: Color(0xFF10B981),
            volumeDb: -3.0,
            pan: 0.2,
            isMuted: false,
            isSoloed: false,
            isArmed: true,
            sendADb: -6.0,
            sendBDb: -12.0,
            peakLevelL: 0.0,
            peakLevelR: 0.0,
            activePeerTouchHalo: null,
          ),
        ];

        await tester.pumpWidget(
          MaterialApp(
            theme: ThemeData.dark(),
            home: Scaffold(
              body: TrackHeaderColumn(
                tracks: tracks,
                selectedIndex: 0,
                expandedTrackId: null,
                onToggleMute: (_) {},
                onToggleSolo: (_) {},
                onToggleAutomation: (_) {},
                onToggleArm: (String id) {
                  armedTrack = id;
                },
              ),
            ),
          ),
        );
        await tester.pumpAndSettle();

        // 1. Verify 'R' arm button exists for both tracks
        final voxArmBtn = find.byKey(const Key('track_arm_btn_vox'));
        final leadArmBtn = find.byKey(const Key('track_arm_btn_lead'));

        expect(voxArmBtn, findsOneWidget);
        expect(leadArmBtn, findsOneWidget);

        // 2. Tap vox arm button and verify callback received
        await tester.tap(voxArmBtn);
        await tester.pumpAndSettle();

        expect(armedTrack, equals('vox'));
      },
    );

    testWidgets('TrackHeaderColumn context menu offers Bounce in Place', (
      WidgetTester tester,
    ) async {
      String? bouncedTrack;
      final tracks = <ArrangementTrackStrip>[
        const ArrangementTrackStrip(
          trackId: 'lead',
          name: 'lead',
          color: Color(0xFF10B981),
          volumeDb: 0.0,
          pan: 0.0,
          isMuted: false,
          isSoloed: false,
          isArmed: false,
          sendADb: -12.0,
          sendBDb: -12.0,
          peakLevelL: 0.0,
          peakLevelR: 0.0,
          activePeerTouchHalo: null,
        ),
      ];

      await tester.pumpWidget(
        MaterialApp(
          theme: ThemeData.dark(),
          home: Scaffold(
            body: TrackHeaderColumn(
              tracks: tracks,
              selectedIndex: 0,
              expandedTrackId: null,
              onToggleMute: (_) {},
              onToggleSolo: (_) {},
              onToggleAutomation: (_) {},
              onBounceInPlace: (String id) {
                bouncedTrack = id;
              },
            ),
          ),
        ),
      );
      await tester.pumpAndSettle();

      // Open context menu via secondary tap
      final headerFinder = find.byType(TimelineIntegratedTrackHeader).first;
      await tester.tap(headerFinder, buttons: 2); // Secondary tap (right-click)
      await tester.pumpAndSettle();

      // Verify 'Bounce in Place' menu item appears
      final bounceItem = find.text('Bounce in Place');
      expect(bounceItem, findsOneWidget);

      // Select 'Bounce in Place'
      await tester.tap(bounceItem);
      await tester.pumpAndSettle();

      expect(bouncedTrack, equals('lead'));
    });

    testWidgets('Controller dispatches bounce_in_place and toggles track arm', (
      WidgetTester tester,
    ) async {
      final tempDir = Directory.systemTemp.createTempSync('tona_test_m54_1_');
      addTearDown(() => tempDir.deleteSync(recursive: true));
      final controller = TonaStudioController(
        bridge: TonaRustBridge.open(storageDirPath: tempDir.path),
        webAudioDriver: _SilentWebAudioDriver(),
        initialIsPlaying: false,
        initialScript: _starterLeadScript,
      );
      addTearDown(controller.dispose);
      await controller.initialize(
        startTelemetryLoop: false,
        restoreFromDisk: false,
      );

      expect(controller.arrangementTrackStrips, isNotEmpty);
      final trackId = controller.arrangementTrackStrips.first.trackId;

      // Verify initial armed state is false
      expect(
        controller.arrangementTrackStrips.any(
          (ArrangementTrackStrip s) => s.isArmed,
        ),
        isFalse,
      );

      // Toggle arm on track
      controller.toggleTrackArm(trackId);
      expect(
        controller.arrangementTrackStrips
            .firstWhere((ArrangementTrackStrip s) => s.trackId == trackId)
            .isArmed,
        isTrue,
      );

      // Toggle arm off
      controller.toggleTrackArm(trackId);
      expect(
        controller.arrangementTrackStrips
            .firstWhere((ArrangementTrackStrip s) => s.trackId == trackId)
            .isArmed,
        isFalse,
      );

      // Trigger bounceTrackInPlace and verify sourceCode mutation
      final prevSource = controller.sourceCode;
      controller.bounceTrackInPlace(
        trackId,
        startBeat: 0.0,
        durationBeats: 16.0,
      );
      expect(
        controller.sourceCode.contains('${trackId}_audio') ||
            controller.sourceCode.contains('.wav'),
        isTrue,
      );
      expect(controller.sourceCode, isNot(equals(prevSource)));
    });

    testWidgets(
      'Real events serialize and deserialize cleanly through native bridge',
      (WidgetTester tester) async {
        final tempDir = Directory.systemTemp.createTempSync('tona_test_m54_2_');
        addTearDown(() => tempDir.deleteSync(recursive: true));
        final controller = TonaStudioController(
          bridge: TonaRustBridge.open(storageDirPath: tempDir.path),
          webAudioDriver: _SilentWebAudioDriver(),
          initialIsPlaying: false,
          initialScript: _starterLeadScript,
        );
        addTearDown(controller.dispose);
        await controller.initialize(
          startTelemetryLoop: false,
          restoreFromDisk: false,
        );

        final trackId = controller.arrangementTrackStrips.first.trackId;

        // 1. Dispatch start_take_recording directly through native libtonalang bridge
        final nowMs = DateTime.now().millisecondsSinceEpoch;
        controller.bridge.dispatchStudioEvent(<String, dynamic>{
          'event_kind': 'start_take_recording',
          'timestamp_ms': nowMs,
        });

        // 2. Dispatch set_track_arm
        controller.bridge.dispatchStudioEvent(<String, dynamic>{
          'event_kind': 'set_track_arm',
          'track_id': trackId,
          'armed': true,
        });

        // 3. Dispatch stop_take_recording and verify CAS + alias WAV files & song { } row
        final stopResp = controller.bridge.dispatchStudioEvent(
          <String, dynamic>{
            'event_kind': 'stop_take_recording',
            'timestamp_ms': nowMs + 2000,
          },
        );
        final updatedCode =
            (stopResp['code'] as String?) ?? controller.sourceCode;
        expect(updatedCode.contains('audio/rec/${trackId}_take1.wav'), isTrue);
        expect(
          File('${tempDir.path}/audio/rec/${trackId}_take1.wav').existsSync(),
          isTrue,
        );
        expect(
          Directory('${tempDir.path}/.tona/samples/sha256').existsSync(),
          isTrue,
        );

        // 4. Dispatch bounce_in_place with real AST mutation
        final prevSource = controller.sourceCode;
        controller.dispatchStudioEvent(<String, dynamic>{
          'event_kind': 'bounce_in_place',
          'track_id': trackId,
          'start_beat': 0.0,
          'duration_beats': 16.0,
        });

        expect(
          controller.sourceCode.contains('${trackId}_audio') ||
              controller.sourceCode.contains('.wav'),
          isTrue,
        );
        expect(
          File('${tempDir.path}/audio/bounce/${trackId}_bar1.wav').existsSync(),
          isTrue,
        );
        expect(controller.sourceCode, isNot(equals(prevSource)));
      },
    );

    testWidgets(
      'LiveStudioApp shell exposes take recording, arm, and bounce state',
      (WidgetTester tester) async {
        await tester.binding.setSurfaceSize(const Size(1600, 1000));
        addTearDown(() => tester.binding.setSurfaceSize(null));

        final tempDir = Directory.systemTemp.createTempSync('tona_test_m54_3_');
        addTearDown(() => tempDir.deleteSync(recursive: true));
        final controller = TonaStudioController(
          bridge: TonaRustBridge.open(storageDirPath: tempDir.path),
          webAudioDriver: _SilentWebAudioDriver(),
          initialIsPlaying: false,
          initialScript: _starterLeadScript,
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

        final stateFinder = find.byType(TonaLiveStudioApp);
        expect(stateFinder, findsOneWidget);
        final state = tester.state<TonaLiveStudioAppState>(stateFinder);

        expect(state.isTakeRecording, isFalse);

        // Start take recording
        state.startTakeRecording();
        await tester.pump();
        expect(state.isTakeRecording, isTrue);

        // Stop take recording
        state.stopTakeRecording();
        await tester.pump();
        expect(state.isTakeRecording, isFalse);

        final trackId = controller.arrangementTrackStrips.first.trackId;
        expect(state.isTrackArmed(trackId), isFalse);

        state.handleToggleRecordArm(trackId);
        await tester.pump();
        expect(state.isTrackArmed(trackId), isTrue);

        state.handleToggleRecordArm(trackId);
        await tester.pump();
        expect(state.isTrackArmed(trackId), isFalse);

        expect(
          () => state.handleBounceInPlace(
            trackId,
            startBeat: 0.0,
            durationBeats: 8.0,
          ),
          returnsNormally,
        );
      },
    );
  });
}
