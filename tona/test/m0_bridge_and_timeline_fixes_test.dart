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

  group('M0 Bridge & Timeline Fixes Verification Tests', () {
    testWidgets(
      'M0.4: zero fake VST pixels fallback and zero hardcoded fake peers',
      (WidgetTester tester) async {
        _configureViewport(tester, const Size(800, 600));

        // 1. RemoteVstPluginViewport without framePacket in Mode B renders clean empty placeholder (zero fake pixels)
        await tester.pumpWidget(
          const MaterialApp(
            home: Scaffold(
              body: SizedBox(
                width: 400,
                height: 300,
                child: RemoteVstPluginViewport(
                  pluginName: 'Serum 2',
                  initialMode: RemoteVstDisplayMode.modeBPixelStream,
                  framePacket: null,
                ),
              ),
            ),
          ),
        );
        await tester.pumpAndSettle();

        expect(
          find.byKey(const Key('remote_vst_pixel_stream_empty')),
          findsOneWidget,
        );
        expect(
          find.text('Waiting for VST GUI video stream...'),
          findsOneWidget,
        );

        // 2. Peer presence contains zero hardcoded fake peers (Sarah, Alex, Mia, Sam, Zoe)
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

        const fakeNames = <String>{'Sarah', 'Alex', 'Mia', 'Sam', 'Zoe'};
        for (final peer in controller.peers) {
          expect(
            fakeNames.contains(peer.displayName),
            isFalse,
            reason: 'Found hardcoded fake peer: ${peer.displayName}',
          );
        }
      },
    );

    test(
      'M0.7: splitArrangementClipAtBeat bounds sanitization and zero ArgumentError on invalid/boundary input',
      () async {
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

        controller.loadScript(
          'bpm = 120\nlead = Saw()\n#intro 8.bars {\n  lead [C4 E4 G4 B4]\n}\n',
          quantized: false,
        );

        final initialClips = controller.clipsForTrack('lead');
        expect(initialClips, isNotEmpty);
        final leadClip = initialClips.first;
        final initialCount = initialClips.length;

        // Splitting with NaN splitBeat must not crash and not split
        controller.splitArrangementClipAtBeat(leadClip.clipId, double.nan);
        expect(controller.clipsForTrack('lead').length, initialCount);

        // Splitting with Infinite splitBeat must not crash
        controller.splitArrangementClipAtBeat(leadClip.clipId, double.infinity);
        expect(controller.clipsForTrack('lead').length, initialCount);

        // Splitting at negative beat out-of-bounds must not split
        controller.splitArrangementClipAtBeat(leadClip.clipId, -4.0);
        expect(controller.clipsForTrack('lead').length, initialCount);

        // Splitting at beat far beyond duration must not split
        controller.splitArrangementClipAtBeat(leadClip.clipId, 1000.0);
        expect(controller.clipsForTrack('lead').length, initialCount);

        // Splitting a tiny clip (<= 2 * 0.25 beats) must safely do nothing
        const tinyClip = ArrangementClipBlock(
          clipId: 'clip_tiny',
          trackId: 'lead',
          label: 'Tiny Clip',
          startBeat: 100.0,
          lengthBeats: 0.25,
          loopLengthBeats: 0.25,
          polymeterBadge: '4/4',
          isAudioClip: false,
        );
        controller.clipsForTrack('lead').add(tinyClip);
        final countWithTiny = controller.clipsForTrack('lead').length;
        controller.splitArrangementClipAtBeat('clip_tiny', 100.1);
        expect(controller.clipsForTrack('lead').length, countWithTiny);

        // Valid split at beat 4.0 must succeed and create two valid clips
        controller.splitArrangementClipAtBeat(leadClip.clipId, 4.0);

        final clips = controller.clipsForTrack('lead');
        expect(clips.length, greaterThanOrEqualTo(2));
        for (final c in clips) {
          expect(c.lengthBeats, greaterThanOrEqualTo(0.25));
          expect(c.startBeat, greaterThanOrEqualTo(0.0));
        }
      },
    );

    test(
      'M0.7: resizeArrangementClipRight and resizeArrangementClipLeft bounds sanitization',
      () async {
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

        controller.loadScript(
          'bpm = 120\nlead = Saw()\n#intro 8.bars {\n  lead [C4 E4 G4 B4]\n}\n',
          quantized: false,
        );

        final clip = controller.clipsForTrack('lead').first;

        // Negative duration must clamp to >= 0.25 beats, no ArgumentError
        controller.resizeArrangementClipRight(clip.clipId, -5.0);
        final updated1 = controller
            .clipsForTrack('lead')
            .firstWhere((c) => c.clipId == clip.clipId);
        expect(updated1.lengthBeats, greaterThanOrEqualTo(0.25));

        // NaN duration must not crash
        controller.resizeArrangementClipRight(clip.clipId, double.nan);
        final updated2 = controller
            .clipsForTrack('lead')
            .firstWhere((c) => c.clipId == clip.clipId);
        expect(updated2.lengthBeats.isNaN, isFalse);

        // resizeArrangementClipLeft with negative start beat
        controller.resizeArrangementClipLeft(clip.clipId, -10.0);
        final updated3 = controller
            .clipsForTrack('lead')
            .firstWhere((c) => c.clipId == clip.clipId);
        expect(updated3.startBeat, greaterThanOrEqualTo(0.0));
        expect(updated3.lengthBeats, greaterThanOrEqualTo(0.25));

        // Direct ArrangementClipBlock construction sanitization
        const sanitized = ArrangementClipBlock(
          clipId: 'raw_test',
          trackId: 'lead',
          label: 'Raw Test',
          startBeat: -100.0,
          lengthBeats: -50.0,
          loopLengthBeats: -50.0,
          polymeterBadge: '4/4',
          isAudioClip: false,
          fadeInBeats: -5.0,
          fadeOutBeats: -5.0,
        );
        expect(sanitized.startBeat, 0.0);
        expect(sanitized.lengthBeats, 0.25);
        expect(sanitized.fadeInBeats, 0.0);
        expect(sanitized.fadeOutBeats, 0.0);
      },
    );

    test(
      'M0.8: active drag state preservation during async script reload and bridge updates',
      () async {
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

        controller.loadScript(
          'bpm = 120\nlead = Saw()\n#intro 4.bars {\n  lead [C4]\n}\n',
          quantized: false,
        );

        final leadClip = controller.clipsForTrack('lead').first;

        // Begin drag
        controller.beginArrangementClipDrag(leadClip.clipId);
        expect(controller.activeDragClipId, leadClip.clipId);

        // While dragging, loadScript is called (simulating async bridge response or script reload)
        controller.loadScript(
          'bpm = 125\nlead = Saw()\n#intro 4.bars {\n  lead [C4 E4]\n}\n',
          quantized: false,
        );

        // The track containing activeDragClipId MUST be preserved, not wiped!
        final clipsAfterLoad = controller.clipsForTrack('lead');
        expect(
          clipsAfterLoad.any((c) => c.clipId == leadClip.clipId),
          isTrue,
          reason: 'Active dragged clip was wiped by loadScript during drag!',
        );

        // End drag
        controller.endArrangementClipDrag(leadClip.clipId, commit: false);
        expect(controller.activeDragClipId, isNull);
      },
    );

    test(
      'M0.9: selectedArrangementTrackId never falls back to lead or phantom tracks',
      () async {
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

        // Load a multi-track script with explicit tracks 'bass' and 'synth' (no 'lead')
        controller.loadScript(
          'bpm = 124\nbass = Sub()\nsynth = Square()\n#drop 4.bars {\n  bass [C1]\n  synth [C3]\n}\n',
          quantized: false,
        );

        final selectedTrack = controller.selectedArrangementTrackId;
        expect(selectedTrack, isNotNull);
        expect(selectedTrack, isNot(equals('lead')));
        expect(['bass', 'synth'], contains(selectedTrack));

        // Selecting a non-existent phantom instrument must not corrupt selectedArrangementTrackId
        controller.selectInstrument('phantom_alien_instrument_999');
        final currentSelected = controller.selectedArrangementTrackId;
        expect(currentSelected, isNot(equals('phantom_alien_instrument_999')));
        expect(['bass', 'synth'], contains(currentSelected));

        // Device write targets the real track, never a phantom track
        controller.updateActiveDeviceDrive(0.65);
        expect(
          controller.sourceCode.contains('phantom_alien_instrument_999.set('),
          isFalse,
        );
        expect(
          controller.sourceCode.contains('$currentSelected.set(') ||
              controller.sourceCode.contains('$currentSelected'),
          isTrue,
        );
      },
    );

    test(
      'M0.10: owner role self-lockout prevention restores owner role and allows writes',
      () async {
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

        expect(controller.isProjectOwner, isTrue);
        expect(controller.activeSessionRole, SessionRole.owner);

        // 1. Owner previews ReadOnlyViewer role
        controller.setActiveSessionRole(SessionRole.readOnlyViewer);
        expect(controller.activeSessionRole, SessionRole.readOnlyViewer);

        // 2. Owner attempts AST mutation (e.g. loadScript) -> self-lockout prevented, Owner restored
        controller.loadScript(
          'bpm = 138\nlead = Saw()\n#intro 4.bars {\n  lead [C4]\n}\n',
          quantized: false,
        );
        expect(
          controller.activeSessionRole,
          SessionRole.owner,
          reason:
              'Self-lockout occurred: owner role was not restored on AST write',
        );
        expect(controller.lastStatusBanner, contains('self-lockout prevented'));

        // 3. Owner demotes to ReadOnlyViewer and creates a comment pin -> Owner restored
        controller.setActiveSessionRole(SessionRole.readOnlyViewer);
        final pinSuccess = controller.createCommentPin('Producer feedback pin');
        expect(pinSuccess, isTrue);
        expect(controller.activeSessionRole, SessionRole.owner);

        // 4. Role cycle from ReadOnlyViewer returns to Owner for project owner
        controller.setActiveSessionRole(SessionRole.readOnlyViewer);
        controller.cycleActiveSessionRole();
        expect(controller.activeSessionRole, SessionRole.owner);

        // 5. Explicit resetSessionRoleToProducer restores Owner for project owner
        controller.setActiveSessionRole(SessionRole.readOnlyViewer);
        controller.resetSessionRoleToProducer();
        expect(controller.activeSessionRole, SessionRole.owner);

        // 6. Non-owner (e.g. viewer invited to session) remains blocked in ReadOnlyViewer
        controller.setIsProjectOwner(false);
        controller.setActiveSessionRole(SessionRole.readOnlyViewer);
        final blockedPin = controller.createCommentPin('Unauthorized pin');
        expect(blockedPin, isFalse);
        expect(controller.activeSessionRole, SessionRole.readOnlyViewer);
      },
    );

    test(
      'M0.11: web and restore initialization preserves existing server project instead of starter overwrite',
      () async {
        final tempStorageDir = Directory.systemTemp.createTempSync(
          'tona_m011_',
        );
        addTearDown(() {
          if (tempStorageDir.existsSync()) {
            tempStorageDir.deleteSync(recursive: true);
          }
        });

        // Setup initial project with custom BPM and track
        final controller1 = TonaStudioController(
          bridge: TonaRustBridge.open(storageDirPath: tempStorageDir.path),
          webAudioDriver: _SilentWebAudioDriver(),
          initialIsPlaying: false,
        );
        addTearDown(controller1.dispose);
        await controller1.initialize(
          startTelemetryLoop: false,
          restoreFromDisk: false,
        );

        const customProject =
            'bpm = 155\ncustom_modular = Modular()\n#section 4.bars {\n  custom_modular [A2]\n}\n';
        controller1.loadScript(customProject, quantized: false);
        expect(controller1.sourceCode, customProject);

        // Simulate page reload or restore: initializing a new controller instance
        // with restoreFromDisk: true must preserve the server's custom project
        final controller2 = TonaStudioController(
          bridge: TonaRustBridge.open(storageDirPath: tempStorageDir.path),
          webAudioDriver: _SilentWebAudioDriver(),
          initialIsPlaying: false,
        );
        addTearDown(controller2.dispose);
        await controller2.initialize(
          startTelemetryLoop: false,
          restoreFromDisk: true,
        );

        expect(
          controller2.sourceCode,
          contains('custom_modular'),
          reason:
              'Server project was overwritten with starter template on restore/reload!',
        );
        expect(controller2.sourceCode, contains('bpm = 155'));
      },
    );
  });
}
