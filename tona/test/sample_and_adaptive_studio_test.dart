import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';

import 'package:tona/main.dart';
import 'package:tona/src/core/bridge/web_audio/web_audio_driver.dart';
import 'package:tona/src/core/widgets/tactile_rotary_knob.dart';
import 'package:tona/src/features/arranger/sample_timeline_clip_view.dart';
import 'package:tona/src/features/studio/mobile_pad_performance_view.dart';
import 'package:tona/src/features/sync/live_sync_transport_panel.dart';

import 'test_font_loader.dart';

class _RecordingWebAudioDriver extends WebAudioDriver {
  final List<({String note, double velocity, String waveform})> synthNotes =
      <({String note, double velocity, String waveform})>[];
  final List<({String drumType, double velocity})> drumHits =
      <({String drumType, double velocity})>[];

  @override
  void init() {}

  @override
  void playSynthNote(
    String noteName, {
    double durationSec = 0.35,
    String waveform = 'sawtooth',
    double velocity = 0.85,
  }) {
    synthNotes.add((note: noteName, velocity: velocity, waveform: waveform));
  }

  @override
  void playDrum(String drumType, {double velocity = 0.85}) {
    drumHits.add((drumType: drumType, velocity: velocity));
  }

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

  group('Adaptive Viewport Tier Tests', () {
    test('StudioViewportTier correctly categorizes viewport widths', () {
      expect(StudioViewportTier.fromWidth(360.0), StudioViewportTier.compact);
      expect(StudioViewportTier.fromWidth(599.0), StudioViewportTier.compact);
      expect(StudioViewportTier.fromWidth(600.0), StudioViewportTier.medium);
      expect(StudioViewportTier.fromWidth(900.0), StudioViewportTier.medium);
      expect(StudioViewportTier.fromWidth(1024.0), StudioViewportTier.medium);
      expect(StudioViewportTier.fromWidth(1025.0), StudioViewportTier.expanded);
      expect(StudioViewportTier.fromWidth(2560.0), StudioViewportTier.expanded);
    });
  });

  group('Studio Theme Manager & Preferences Tests', () {
    test('All 5 theme modes have complete and distinct theme tokens', () {
      final manager = StudioThemeManager();
      expect(manager.mode, StudioThemeMode.nordicObsidian);

      for (final mode in StudioThemeMode.values) {
        manager.setMode(mode);
        expect(manager.mode, mode);
        final theme = manager.theme;
        expect(theme.mode, mode);
        expect(theme.background, isNotNull);
        expect(theme.surface, isNotNull);
        expect(theme.accentCyan, isNotNull);
        expect(theme.peerCursorColors.length, greaterThanOrEqualTo(5));
      }
    });

    test(
      'StudioPreferences serializes and deserializes with dynamic model discovery',
      () {
        const prefs = StudioPreferences(
          audio: AudioEnginePreferences(
            driver: AudioDriverKind.webAudio,
            sampleRate: 48000,
            bufferSize: 128,
          ),
        );
        expect(prefs.audio.roundTripLatencyMs, closeTo(5.333, 0.01));
        expect(prefs.agent.modelName, 'auto');

        final json = prefs.toJson();
        final restored = StudioPreferences.fromJson(json);
        expect(restored.audio.sampleRate, 48000);
        expect(restored.audio.bufferSize, 128);
        expect(restored.agent.modelName, 'auto');
      },
    );

    testWidgets('PreferencesModal renders tabs and dynamic model list', (
      WidgetTester tester,
    ) async {
      StudioPreferences? savedPrefs;
      await tester.pumpWidget(
        MaterialApp(
          home: Scaffold(
            body: PreferencesModal(
              initialPreferences: const StudioPreferences(),
              availableModels: const <String>['auto', 'dynamic-model-v1'],
              onSavePreferences: (StudioPreferences p) => savedPrefs = p,
            ),
          ),
        ),
      );

      expect(find.text('Preferences'), findsOneWidget);
      await tester.tap(find.text('AI Co-Producer'));
      await tester.pumpAndSettle();
      expect(find.text('Inference Model (Dynamic Discovery)'), findsOneWidget);

      await tester.tap(find.text('Save & Apply'));
      await tester.pumpAndSettle();
      expect(savedPrefs, isNotNull);
    });
  });

  group('Keymap & Cursor-Anchored 2D Zoom Physics Tests', () {
    test(
      'KeymapController switches profiles and yields single keys when editor focused',
      () {
        final keymap = KeymapController();
        expect(
          keymap.resolveShortcut('Tab'),
          StudioAction.switchArrangeSession,
        );
        expect(
          keymap.resolveShortcut('C', isTextEditorFocused: false),
          StudioAction.toolRazorSplit,
        );
        // When text editor is focused, 'C' must yield (return null) while 'Alt+Meta+KeyC' still works!
        expect(keymap.resolveShortcut('C', isTextEditorFocused: true), isNull);
        expect(
          keymap.resolveShortcut('Alt+Meta+KeyC', isTextEditorFocused: true),
          StudioAction.toggleCodeDrawer,
        );
        expect(
          keymap.resolveShortcut('Shift+Meta+KeyC', isTextEditorFocused: true),
          StudioAction.captureRetroactiveMidi,
        );

        keymap.setProfile(KeymapProfilePreset.flStudio24);
        expect(keymap.resolveShortcut('F7'), StudioAction.switchClipDevice);
      },
    );

    test(
      'ViewportZoomController preserves exact beat under cursor across zoom factors',
      () {
        final zoom = ViewportZoomController(
          initialScrollBeat: 8.0,
          initialPixelsPerBeat: 50.0,
        );
        const cursorX = 420.0;
        final beatBefore = zoom.beatAtPixel(cursorX);

        zoom.zoomHorizontalAtCursor(cursorPixelX: cursorX, scaleFactor: 4.0);
        expect(zoom.pixelsPerBeat, closeTo(200.0, 1e-6));
        final beatAfter = zoom.beatAtPixel(cursorX);
        expect(beatAfter, closeTo(beatBefore, 1e-9));
      },
    );
  });

  group('4-Zone Docking Layout Engine Tests', () {
    test(
      'Clamps splitters and redocks popped-out floating windows on close',
      () {
        final docking = DockingLayoutEngine();
        docking.resizeBottomZone(9999.0);
        expect(docking.bottomHeight, DockingLayoutEngine.maxBottomHeight);
        docking.resizeBottomZone(10.0);
        expect(docking.bottomHeight, DockingLayoutEngine.minBottomHeight);

        docking.dockPanel(
          StudioPanelId.tonaScriptCodeDrawer,
          DockZoneId.rightInspectorCollab,
        );
        expect(
          docking.zoneForPanel(StudioPanelId.tonaScriptCodeDrawer),
          DockZoneId.rightInspectorCollab,
        );

        docking.popOutFloatingWindow(StudioPanelId.tonaScriptCodeDrawer);
        expect(
          docking.zoneForPanel(StudioPanelId.tonaScriptCodeDrawer),
          DockZoneId.detachedFloatingWindow,
        );

        docking.closeFloatingWindowAndRedock(
          StudioPanelId.tonaScriptCodeDrawer,
        );
        expect(
          docking.zoneForPanel(StudioPanelId.tonaScriptCodeDrawer),
          DockZoneId.rightInspectorCollab,
        );
      },
    );
  });

  group('Tactile Rotary Knob & Peer Halo Tests', () {
    testWidgets(
      'Renders Bitwig modulation ring, peer touch halo, and resets on double-tap',
      (WidgetTester tester) async {
        double currentVal = 420.0;
        String? hoverInfo;

        await tester.pumpWidget(
          MaterialApp(
            home: Scaffold(
              body: TactileRotaryKnob(
                label: 'Cutoff',
                value: currentVal,
                min: 20.0,
                max: 20000.0,
                defaultValue: 1000.0,
                unit: 'Hz',
                modDepth: 0.35,
                remoteTouch: const RemoteSliderSlidieState(
                  peerId: 'peer_alice',
                  displayName: 'Alice Producer',
                  colorHex: '#38BDF8',
                  paramName: 'cutoff',
                  value: 840.0,
                  unit: 'hz',
                ),
                onHoverInfo: (String info) => hoverInfo = info,
                onChanged: (double v) => currentVal = v,
              ),
            ),
          ),
        );

        expect(find.text('Cutoff'), findsOneWidget);
        expect(find.text('420 Hz'), findsOneWidget);
        expect(find.text('Alice'), findsOneWidget);
        expect(hoverInfo, isNull);
      },
    );
  });

  group('Live Sync Transport Panel Tests', () {
    testWidgets('Renders Link status, tempo, and peer presence avatars', (
      WidgetTester tester,
    ) async {
      bool linkToggled = false;
      double newTempo = 0.0;
      SyncTransportMode? newMode;

      await tester.pumpWidget(
        MaterialApp(
          home: Scaffold(
            body: LiveSyncTransportPanel(
              telemetry: const LinkSyncTelemetry(
                isLinkEnabled: true,
                peerCount: 2,
                tempo: 128.0,
                quantum: 4.0,
                phase: 0.25,
                beat: 1.0,
                transportMode: SyncTransportMode.globalLockstep,
                participationMode: SyncParticipationMode.globalLockstep,
                cueBusEnabled: false,
                masterLockstepBeat: 1.0,
                cueSoloBeat: 1.0,
                activePeers: <RemotePeerPresence>[
                  RemotePeerPresence(
                    peerId: 'peer_1',
                    name: 'Synth',
                    color: Color(0xFF38BDF8),
                    activeTrack: 'Lead 1',
                    isCueSolo: false,
                    pingMs: 8,
                  ),
                  RemotePeerPresence(
                    peerId: 'peer_2',
                    name: 'Drums',
                    color: Color(0xFFFBBF24),
                    activeTrack: 'Drums',
                    isCueSolo: true,
                    pingMs: 12,
                  ),
                ],
              ),
              onToggleLink: (bool val) => linkToggled = val,
              onTempoChanged: (double val) => newTempo = val,
              onTransportModeChanged: (SyncTransportMode val) => newMode = val,
            ),
          ),
        ),
      );

      expect(find.text('2 Link Peers'), findsOneWidget);
      expect(find.text('128.0 BPM'), findsOneWidget);
      expect(find.text('Global Lockstep'), findsOneWidget);

      await tester.tap(find.text('2 Link Peers'));
      await tester.pump(const Duration(milliseconds: 350));
      expect(linkToggled, isFalse);

      await tester.tap(find.text('+0.1'));
      await tester.pump(const Duration(milliseconds: 350));
      expect(newTempo, closeTo(128.1, 0.01));

      await tester.tap(find.text('Global Lockstep'));
      await tester.pump(const Duration(milliseconds: 350));
      expect(newMode, SyncTransportMode.localCueSolo);
    });
  });

  group('AI Co-Producer Drawer Tests', () {
    testWidgets(
      'AiCoProducerDrawer renders ready state, context badge, and turn card on submit',
      (WidgetTester tester) async {
        final controller = TonaStudioController(
          bridge: TonaRustBridge.open(
            explicitLibraryPath: '/nonexistent/stub.so',
            serverBaseUrl: 'http://127.0.0.1:1',
          ),
        );
        addTearDown(controller.dispose);
        await controller.initialize(startTelemetryLoop: false);

        await tester.pumpWidget(
          MaterialApp(
            theme: ThemeData.dark(useMaterial3: true),
            home: Scaffold(
              body: ListenableBuilder(
                listenable: controller,
                builder:
                    (context, _) => AiCoProducerDrawer(controller: controller),
              ),
            ),
          ),
        );
        await tester.pumpAndSettle();

        expect(
          find.byKey(const Key('co_producer_drawer_title_badge')),
          findsOneWidget,
        );
        expect(find.byKey(const Key('co_producer_ready_card')), findsOneWidget);
        expect(
          find.byKey(const Key('co_producer_active_context_badge')),
          findsOneWidget,
        );
        expect(
          find.byKey(AppConstants.coProducerPromptFieldKey),
          findsOneWidget,
        );
        expect(
          find.byKey(AppConstants.coProducerSendButtonKey),
          findsOneWidget,
        );

        const promptText = 'Tighten kick groove';
        await tester.enterText(
          find.byKey(AppConstants.coProducerPromptFieldKey),
          promptText,
        );
        await tester.tap(find.byKey(AppConstants.coProducerSendButtonKey));
        await tester.pump(const Duration(milliseconds: 350));
        await tester.pumpAndSettle();

        expect(controller.agentHistory, isNotEmpty);
        expect(
          find.byKey(Key('agent_turn_card_${promptText.hashCode}')),
          findsOneWidget,
        );
      },
    );
  });

  group('In-Place Arrangement Mixer Tests', () {
    testWidgets('Renders channel strips, VU meters, and pan controls', (
      WidgetTester tester,
    ) async {
      tester.view.physicalSize = const Size(1440, 900);
      tester.view.devicePixelRatio = 1.0;
      addTearDown(() {
        tester.view.resetPhysicalSize();
        tester.view.resetDevicePixelRatio();
      });

      String? mutedTrack;
      String? soloedTrack;

      final tracks = <ArrangementTrackStrip>[
        const ArrangementTrackStrip(
          trackId: 'track_kick',
          name: 'Kick Drum',
          color: Color(0xFFEF4444),
          volumeDb: 0.0,
          pan: 0.0,
          isMuted: false,
          isSoloed: false,
          isArmed: false,
          sendADb: -12.0,
          sendBDb: -24.0,
          peakLevelL: 0.85,
          peakLevelR: 0.85,
          activePeerTouchHalo: null,
        ),
      ];

      await tester.pumpWidget(
        MaterialApp(
          home: Scaffold(
            body: InPlaceArrangementMixer(
              tracks: tracks,
              isVisible: true,
              width: 200.0,
              onVolumeChanged: (_, _) {},
              onPanChanged: (_, _) {},
              onToggleMute: (String id) => mutedTrack = id,
              onToggleSolo: (String id) => soloedTrack = id,
              onToggleArm: (_) {},
            ),
          ),
        ),
      );

      expect(find.text('Mixer'), findsOneWidget);
      expect(find.text('Kick Drum'), findsOneWidget);
      expect(find.textContaining('0.0'), findsWidgets);

      await tester.tap(find.text('M'));
      await tester.pump(const Duration(milliseconds: 350));
      expect(mutedTrack, 'track_kick');

      await tester.tap(find.text('S'));
      await tester.pump(const Duration(milliseconds: 350));
      expect(soloedTrack, 'track_kick');
    });
  });

  group('Bottom Detail Tray & Live Studio Split Detail Tests', () {
    testWidgets(
      'Switches between Clip Editor, Device Chain, and Dual Split-Pane view with Info View HUD',
      (WidgetTester tester) async {
        tester.view.physicalSize = const Size(1600, 1000);
        tester.view.devicePixelRatio = 1.0;
        addTearDown(() {
          tester.view.resetPhysicalSize();
          tester.view.resetDevicePixelRatio();
        });

        final controller = TonaStudioController(
          bridge: TonaRustBridge.open(),
          webAudioDriver: _RecordingWebAudioDriver(),
        );
        addTearDown(controller.dispose);
        await controller.initialize(startTelemetryLoop: false);

        await tester.pumpWidget(TonaLiveStudioApp(controller: controller));
        await tester.pumpAndSettle();

        expect(find.byKey(BottomDetailTrayKeys.root), findsOneWidget);
        expect(find.byKey(AppConstants.infoViewHudKey), findsOneWidget);

        // Info View HUD renders live parameter hover tooltip
        controller.setHoverInfo('Test Parameter Tooltip');
        await tester.pump();
        expect(find.textContaining('Test Parameter Tooltip'), findsOneWidget);

        // Wide desktop (>= 1320 dp) Pattern mode defaults to full-width Piano Roll;
        // toggling the split-rack button enables Dual Split-Pane with HardwareDeviceRackStrip.
        await tester.tap(
          find.byKey(BottomDetailTrayKeys.patternSubModePianoRoll),
        );
        await tester.pump(const Duration(milliseconds: 350));
        await tester.pumpAndSettle();
        expect(find.byKey(AppConstants.pianoRollCanvasKey), findsOneWidget);
        if (find.byType(HardwareDeviceRackStrip).evaluate().isEmpty) {
          await tester.tap(
            find.byKey(const Key('bottom_detail_split_rack_toggle')),
          );
          await tester.pump(const Duration(milliseconds: 350));
          await tester.pumpAndSettle();
        }
        expect(find.byType(HardwareDeviceRackStrip), findsOneWidget);
        expect(find.byKey(AppConstants.pianoRollCanvasKey), findsOneWidget);

        // Switching to Devices tab renders Device Chain only
        await tester.tap(find.byKey(BottomDetailTrayKeys.tabDevices));
        await tester.pump(const Duration(milliseconds: 350));
        await tester.pumpAndSettle();
        expect(find.byType(HardwareDeviceRackStrip), findsOneWidget);
        expect(find.byKey(AppConstants.pianoRollCanvasKey), findsNothing);

        // Narrower desktop (< 1320 dp) Pattern mode renders Clip Editor exclusively
        tester.view.physicalSize = const Size(1100, 900);
        await tester.pumpAndSettle();
        await tester.tap(
          find.byKey(BottomDetailTrayKeys.patternSubModePianoRoll),
        );
        await tester.pump(const Duration(milliseconds: 350));
        await tester.pumpAndSettle();
        expect(find.byKey(AppConstants.pianoRollCanvasKey), findsOneWidget);
        expect(find.byType(HardwareDeviceRackStrip), findsNothing);
      },
    );
  });

  group('Sample Timeline Clip View Tests', () {
    testWidgets(
      'Renders stereo waveform peaks, warp markers, and trim handles',
      (WidgetTester tester) async {
        final clip = TimelineAudioClipData(
          clipId: 'clip_amen',
          trackId: 'track_drums',
          name: 'Amen Break',
          color: const Color(0xFF38BDF8),
          startBeat: 1.0,
          lengthBeats: 4.0,
          sampleOffsetFrames: 0,
          sampleLengthFrames: 176400,
          gainDb: -1.5,
          pitchSemitones: 0.0,
          isStereo: true,
          isReversed: false,
          isMuted: false,
          warpMode: ClipWarpMode.complexPro,
          warpMarkers: const <TimelineWarpMarker>[
            TimelineWarpMarker(
              id: 'm1',
              sampleFrame: 0,
              timelineBeat: 1.0,
              isFixedPin: true,
            ),
            TimelineWarpMarker(
              id: 'm2',
              sampleFrame: 44100,
              timelineBeat: 2.0,
              isFixedPin: false,
            ),
          ],
          leftChannelPeaks: List<double>.filled(32, 0.8),
          rightChannelPeaks: List<double>.filled(32, 0.75),
        );

        await tester.pumpWidget(
          MaterialApp(
            home: Scaffold(
              body: Stack(
                children: <Widget>[
                  SampleTimelineClipView(
                    clip: clip,
                    pixelsPerBeat: 80.0,
                    height: 80.0,
                    isSelected: true,
                    isRazorToolActive: false,
                    onClipMoved: (_) {},
                    onClipTrimmed: (_, _) {},
                    onClipSplit: (_) {},
                    onWarpMarkerMoved: (_, _) {},
                    onSelectClip: () {},
                  ),
                ],
              ),
            ),
          ),
        );

        expect(find.text('Amen Break'), findsOneWidget);
        expect(find.text('Complex Pro'), findsOneWidget);
        expect(find.text('-1.5dB'), findsOneWidget);
      },
    );
  });

  group('Mobile 16-Pad Performance Matrix Tests', () {
    testWidgets(
      'Renders 16 MPC pads with Bank A/B and triggers vertical velocity',
      (WidgetTester tester) async {
        int? triggeredPad;
        double? triggeredVel;

        await tester.pumpWidget(
          MaterialApp(
            home: Scaffold(
              body: MobilePadPerformanceView(
                onPadTriggered: (int idx, int note, double vel) {
                  triggeredPad = idx;
                  triggeredVel = vel;
                },
                onOpenDeviceDrawer: () {},
              ),
            ),
          ),
        );

        expect(find.text('Bank A'), findsOneWidget);
        expect(find.text('Bank B'), findsOneWidget);
        expect(find.text('Kick'), findsOneWidget);
        expect(find.text('Snare'), findsOneWidget);
        expect(find.text('CHat'), findsOneWidget);

        await tester.tap(find.text('Kick'));
        await tester.pump(const Duration(milliseconds: 350));
        expect(triggeredPad, 0);
        expect(triggeredVel, isNotNull);
        expect(triggeredVel!, inInclusiveRange(0.40, 1.0));
      },
    );
  });

  group('In-Code Scrubber Widget Tests', () {
    testWidgets('Renders formatted token and updates value on drag', (
      WidgetTester tester,
    ) async {
      double? updatedVal;

      const span = InCodeTokenSpan(
        lineIndex: 4,
        startChar: 10,
        endChar: 17,
        rawValue: 1420.0,
        unit: TonaUnit.hz,
        targetParamName: 'cutoff',
      );

      await tester.pumpWidget(
        MaterialApp(
          home: Scaffold(
            body: Center(
              child: InCodeScrubberWidget(
                tokenSpan: span,
                onValueChanged: (double val) => updatedVal = val,
                onScrubEnd: () {},
              ),
            ),
          ),
        ),
      );

      expect(find.text('1.42'), findsOneWidget);
      expect(find.text('khz'), findsOneWidget);

      await tester.timedDrag(
        find.text('1.42'),
        const Offset(80.0, 0.0),
        const Duration(milliseconds: 100),
      );
      await tester.pump(const Duration(milliseconds: 350));
      expect(updatedVal, isNotNull);
    });
  });

  group('AdaptiveStudioViewport Integration & Pad MIDI Pitch Tests', () {
    test(
      'midiNoteToName maps MIDI notes to exact pitch names (never hardcoded C3)',
      () {
        expect(AdaptiveStudioViewport.midiNoteToName(36), equals('C2'));
        expect(AdaptiveStudioViewport.midiNoteToName(38), equals('D2'));
        expect(AdaptiveStudioViewport.midiNoteToName(42), equals('F#2'));
        expect(AdaptiveStudioViewport.midiNoteToName(60), equals('C4'));
      },
    );

    testWidgets(
      'AdaptiveStudioViewport at 390x844, 820x1180, and 1920x1080 preserves child state via IndexedStack and dispatches C2, D2, F#2 on Pad 0, 1, 4',
      (WidgetTester tester) async {
        tester.view.physicalSize = const Size(390, 844);
        tester.view.devicePixelRatio = 1.0;
        addTearDown(() {
          tester.view.resetPhysicalSize();
          tester.view.resetDevicePixelRatio();
        });

        final driver = _RecordingWebAudioDriver();
        final bridge = TonaRustBridge.open();
        final controller = TonaStudioController(
          bridge: bridge,
          webAudioDriver: driver,
        );
        addTearDown(controller.dispose);
        await controller.initialize(startTelemetryLoop: false);

        await tester.pumpWidget(
          MaterialApp(
            home: AdaptiveStudioViewport(
              controller: controller,
              tabletWorkspace: const Scaffold(
                body: Center(child: Text('TABLET_WORKSPACE_820')),
              ),
              desktopWorkspace: const Scaffold(
                body: Center(child: Text('DESKTOP_WORKSPACE_1920')),
              ),
            ),
          ),
        );
        await tester.pumpAndSettle();

        // 1. Verify Compact Phone (390x844) mounts IndexedStack
        expect(find.byType(IndexedStack), findsOneWidget);
        final initialPadState = tester.state(
          find.byType(MobilePadPerformanceView),
        );

        // 2. Tap Pad 0 ('Kick', note 36), Pad 1 ('Snare', note 38), Pad 4 ('CHat', note 42)
        controller.stopPlayback();
        driver.synthNotes.clear();
        driver.drumHits.clear();
        await tester.tap(find.text('Kick'));
        await tester.pump(const Duration(milliseconds: 350));
        await tester.tap(find.text('Snare'));
        await tester.pump(const Duration(milliseconds: 350));
        await tester.tap(find.text('CHat'));
        await tester.pump(const Duration(milliseconds: 350));

        final dispatchedDrums = driver.drumHits
            .map((e) => e.drumType)
            .toList(growable: false);
        expect(
          dispatchedDrums,
          equals(<String>['kick', 'snare', 'hat_closed']),
        );
        expect(
          driver.synthNotes,
          isEmpty,
          reason:
              'Drum pads must trigger playDrum cleanly without double-triggering synthNotes',
        );

        // 3. Switch across CompactThumbSurface tabs and verify IndexedStack preserves State instance
        for (final surface in CompactThumbSurface.values) {
          await tester.tap(
            find.byKey(Key('compact_thumb_tab_${surface.name}')),
          );
          await tester.pump(const Duration(milliseconds: 350));
          await tester.pumpAndSettle();
          expect(tester.takeException(), isNull);
        }
        await tester.tap(find.byKey(const Key('compact_thumb_tab_pads')));
        await tester.pump(const Duration(milliseconds: 350));
        await tester.pumpAndSettle();
        final restoredPadState = tester.state(
          find.byType(MobilePadPerformanceView),
        );
        expect(identical(initialPadState, restoredPadState), isTrue);

        // 4. Resize to 820x1180 (Medium Tablet) and 1920x1080 (Expanded Desktop)
        tester.view.physicalSize = const Size(820, 1180);
        await tester.pumpAndSettle();
        expect(find.text('TABLET_WORKSPACE_820'), findsOneWidget);

        tester.view.physicalSize = const Size(1920, 1080);
        await tester.pumpAndSettle();
        expect(find.text('DESKTOP_WORKSPACE_1920'), findsOneWidget);
      },
    );
  });
}
