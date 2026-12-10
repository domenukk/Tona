import 'dart:async' show unawaited;
import 'dart:convert';
import 'dart:io';

import 'package:flutter/material.dart';
import 'package:flutter/rendering.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:http/http.dart' as http;
import 'package:http/testing.dart';
import 'package:tona/main.dart';
import 'package:tona/src/core/bridge/web_audio/web_audio_driver.dart';
import 'package:tona/src/features/midi/midi.dart';

import 'test_font_loader.dart';

final class _SilentWebAudioDriver extends WebAudioDriver {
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
  void noteOff(String noteName) {}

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

const String _kM4113StudioScript = '''
bpm: 128
root: C3
scale: #minor

kick = Drum(#kick, gain: 0.72)
snare = Drum(#snare, gain: 0.65)
hat = Drum(#hat, gain: 0.55)
clap = Drum(#clap, gain: 0.60)
sub = Sub(cutoff: 420hz, res: 0.25)
  .compress(thresh: -18db, ratio: 4.0)
lead = PolySynth(waveform: #saw, cutoff: 12500hz, res: 0.30, gain: -6.0db)
  .compress(thresh: -18db, ratio: 5.0)

#intro 4bars {
    kick  [X _ _ _  X _ _ _  X _ _ _  X _ _ _]
    snare [_ _ _ _  X _ _ _  _ _ _ _  X _ _ _]
    hat   [_ x _ x  _ x _ x  _ x _ x  _ x _ x]
    clap  [_ _ _ _  _ _ _ _  _ _ _ _  X _ _ x]
    sub   [C2 _ _ C2  Eb2 _ F2 _  C2 _ _ C2  G1 _ Bb1 _]
    lead  [C4:2@0.90 _ Eb4:1@0.80 _  G4:1@0.85 _ _ _  _ _ _ _  _ _ _ _]
}

#chorus 4bars {
    kick  [X _ _ _  X _ _ _  X _ _ _  X _ _ _]
    snare [_ _ _ _  X _ _ _  _ _ _ _  X _ _ _]
    hat   [x x x x  x x x x  x x x x  x x x x]
    sub   [C2 C2 _ Eb2  F2 _ G2 _  C2 C2 _ Bb1  Ab1 _ G1 _]
    lead  [G4 _ Bb4 _  C5 _ Bb4 _  G4 _ F4 _  Eb4 _ C4 _]
}

song {
    #intro
    #chorus
}
''';

const String _kM4113SamplerScript = '''
bpm: 124
root: C3
scale: #minor

chop = Sample("samples/amen_break.wav", slices: 16, gain: 0.85)

#loop 4bars {
    chop [0 1 2 3  4 5 6 7  8 9 10 11  12 13 14 15]
}

song {
    #loop
}
''';

Future<void> _configureViewport(WidgetTester tester, Size size) async {
  await tester.binding.setSurfaceSize(size);
  tester.view.physicalSize = size;
  tester.view.devicePixelRatio = 1.0;
  addTearDown(() async {
    await tester.binding.setSurfaceSize(null);
    tester.view.resetPhysicalSize();
    tester.view.resetDevicePixelRatio();
  });
}

Future<void> _settleUi(WidgetTester tester) async {
  await tester.pump();
  await tester.pump(const Duration(milliseconds: 280));
  await tester.pump(const Duration(milliseconds: 80));
}

Future<TonaStudioController> _createController(
  String tag, {
  String script = _kM4113StudioScript,
}) async {
  final dir = Directory.systemTemp.createTempSync('tona_m41_13_${tag}_');
  addTearDown(() {
    if (dir.existsSync()) {
      dir.deleteSync(recursive: true);
    }
  });
  final controller = TonaStudioController(
    bridge: TonaRustBridge.open(storageDirPath: dir.path),
    webAudioDriver: _SilentWebAudioDriver(),
    initialScript: script,
    initialIsPlaying: false,
  );
  addTearDown(controller.dispose);
  await controller.initialize(
    startTelemetryLoop: false,
    restoreFromDisk: false,
  );
  controller.loadScript(script, quantized: false);
  return controller;
}

Rect _semanticsGlobalRect(SemanticsNode node) {
  Rect rect = node.rect;
  SemanticsNode? current = node;
  while (current != null) {
    final Matrix4? transform = current.transform;
    if (transform != null) {
      rect = MatrixUtils.transformRect(transform, rect);
    }
    current = current.parent;
  }
  return rect;
}

List<(String, Rect)> _collectTopBarSemantics(WidgetTester tester) {
  SemanticsNode root = tester.getSemantics(find.byType(TonaLiveStudioApp));
  while (root.parent != null) {
    root = root.parent!;
  }
  final out = <(String, Rect)>[];
  void visit(SemanticsNode node) {
    final rect = _semanticsGlobalRect(node);
    final label = node.label;
    if (label.isNotEmpty && rect.top < 52.0) {
      out.add((label, rect));
    }
    node.visitChildren((SemanticsNode child) {
      visit(child);
      return true;
    });
  }

  visit(root);
  return out;
}

bool _isBorderlessBox(BoxDecoration? deco) {
  if (deco == null || deco.border == null) return true;
  final b = deco.border;
  if (b is Border) {
    return b.top.color.a == 0.0 &&
        b.bottom.color.a == 0.0 &&
        b.left.color.a == 0.0 &&
        b.right.color.a == 0.0;
  }
  return false;
}

void main() {
  setUpAll(() async {
    TestWidgetsFlutterBinding.ensureInitialized();
    await loadRealTestFonts();
  });

  setUp(KeyboardMidiInputRouter.resetInstance);

  group('M41.13 — Live :3001 Round-2 Audit & Merge Convergence Closure', () {
    testWidgets(
      '1. (A) Simplified Top Bar omits CPU/LUFS semantics in y < 52, renders calm idle meter, and hosts secondary items in More menu',
      (WidgetTester tester) async {
        await _configureViewport(tester, const Size(1440, 900));
        final semanticsHandle = tester.ensureSemantics();
        try {
          final controller = await _createController('a_top_bar_semantics');
          await tester.pumpWidget(
            TonaLiveStudioApp(
              controller: controller,
              initialShowCodeEditor: false,
            ),
          );
          await _settleUi(tester);
          expect(tester.takeException(), isNull);

          // Idle top bar: no CPU/LUFS widgets or y < 52 semantics labels
          expect(find.byKey(const Key('top_bar_cpu_meter_pill')), findsNothing);
          expect(find.byKey(const Key('top_bar_lufs_readout')), findsNothing);
          expect(find.byKey(const Key('top_bar_master_meter_L')), findsNothing);
          expect(find.byKey(AppConstants.topBarMasterMeterKey), findsOneWidget);

          final idleTopNodes = _collectTopBarSemantics(tester);
          expect(
            idleTopNodes.any((n) => n.$1.contains('CPU')),
            isFalse,
            reason: 'Top bar y < 52 must omit CPU semantics: $idleTopNodes',
          );
          expect(
            idleTopNodes.any((n) => n.$1.contains('LUFS')),
            isFalse,
            reason: 'Top bar y < 52 must omit LUFS semantics: $idleTopNodes',
          );

          // Active playback telemetry lights stereo L/R bars while keeping CPU/LUFS absent from y < 52
          controller.play();
          controller.telemetryNotifier.value = const RuntimeTelemetryFrame(
            currentBeat: 4.0,
            bpm: 128.0,
            isRunning: true,
            loopLengthBeats: 32.0,
            activeSection: 'intro',
            peakL: 0.62,
            peakR: 0.58,
            rmsL: 0.42,
            rmsR: 0.40,
            phaseCorrelation: 0.91,
            cpuLoadPercent: 27.0,
            momentaryLufs: -13.8,
            shortTermLufs: -14.1,
            integratedLufs: -14.2,
            scopeSamples: <double>[],
            spectrumBins: <double>[],
          );
          await tester.pump();

          expect(
            find.byKey(const Key('top_bar_master_meter_L')),
            findsOneWidget,
          );
          expect(
            find.byKey(const Key('top_bar_master_meter_R')),
            findsOneWidget,
          );
          final playingTopNodes = _collectTopBarSemantics(tester);
          expect(playingTopNodes.any((n) => n.$1.contains('CPU')), isFalse);
          expect(playingTopNodes.any((n) => n.$1.contains('LUFS')), isFalse);

          // Stop returns top bar meter to calm idle placeholder
          await tester.tap(find.byKey(AppConstants.stopButtonKey));
          await tester.pump();
          expect(find.byKey(const Key('top_bar_master_meter_L')), findsNothing);

          // Stopped live audition still lights stereo bars
          controller.telemetryNotifier.value = RuntimeTelemetryFrame.idle
              .copyWith(isRunning: false, peakL: 0.45, peakR: 0.42);
          await tester.pump();
          expect(
            find.byKey(const Key('top_bar_master_meter_L')),
            findsOneWidget,
          );
        } finally {
          semanticsHandle.dispose();
        }
      },
    );

    testWidgets(
      '2. (B) Share Session seeds active default starter + multi-file lanes without wiping to 0 tracks, while Join loads remote state',
      (WidgetTester tester) async {
        final controller = await _createController(
          'b_share_session_seed',
          script: AppConstants.defaultStarterScript,
        );
        controller.spawnTrackFile(
          'tracks/arp.tona',
          initialSource: 'arp = PolySynth(waveform: #saw)\n',
        );
        controller.selectTrackFile('main.tona');
        final initialTrackCount = controller.arrangementTrackStrips.length;
        expect(initialTrackCount, greaterThanOrEqualTo(5));
        expect(controller.transport.bpm, closeTo(76.0, 0.01));

        final postedBodies = <Map<String, Object?>>[];
        controller.setSessionCreateHttpClientFactory(
          () => MockClient((http.Request req) async {
            if (req.url.path == '/api/sessions' && req.method == 'POST') {
              postedBodies.add(jsonDecode(req.body) as Map<String, Object?>);
              return http.Response(
                jsonEncode(<String, Object?>{'status': 'ok'}),
                200,
              );
            }
            return http.Response('Not Found', 404);
          }),
        );

        controller.collab.clearSentWsMessages();
        final shareUrl = controller.createOrCopyShareSessionLink(
          sessionId: 'sharem4113a',
        );
        await tester.pump();

        expect(shareUrl, contains('#s=sharem4113a'));
        expect(postedBodies, hasLength(1));
        expect(
          (postedBodies.single['source'] as String?) ?? '',
          contains('lead = PolySynth'),
        );
        final postedFiles =
            postedBodies.single['files'] as Map<String, Object?>?;
        expect(postedFiles, isNotNull);
        expect(postedFiles!['tracks/arp.tona'], contains('arp = PolySynth'));

        // Simulate unseeded empty 0-track 120 BPM server SessionState arriving on WS join
        controller.handleIncomingCollabBridgeEvent(
          SessionStateBridgeEvent(
            CollabSessionView.fromJson(const <String, Object?>{
              'session_hash': 'sharem4113a',
              'title': 'Untitled Session',
              'source': 'bpm: 120\n',
              'revision': 1,
              'sha256_hex': 'deadbeef',
            }),
          ),
        );
        await tester.pump();

        // Local default starter at 76 BPM stays 100% intact and pushes submit_edit + lane surgical_edit!
        expect(
          controller.arrangementTrackStrips.length,
          equals(initialTrackCount),
        );
        expect(controller.transport.bpm, closeTo(76.0, 0.01));
        expect(controller.sourceCode, contains('lead = PolySynth'));
        expect(
          controller.collab.sentWsMessages.any(
            (Map<String, Object?> m) =>
                m['type'] == 'submit_edit' &&
                ((m['new_source'] as String?) ?? '').contains(
                  'lead = PolySynth',
                ),
          ),
          isTrue,
        );
        expect(
          controller.collab.sentWsMessages.any((Map<String, Object?> m) {
            if (m['type'] != 'surgical_edit') return false;
            final op = m['op'];
            return op is Map<String, Object?> &&
                op['relative_path'] == 'tracks/arp.tona';
          }),
          isTrue,
        );

        // Collaborator joining an existing #s=<hash> loads the remote session's tracks normally
        final peerCtrl = await _createController('b_join_existing');
        await peerCtrl.joinSessionFromUrlOrFragment(
          'http://127.0.0.1:3001/#s=existingroom9',
        );
        const remoteTwoTrackSource = '''
bpm: 136
bass = Sub(cutoff: 320hz)
drums = Drum(#kick)
#main 4bars {
    drums [X _ _ _  X _ _ _  X _ _ _  X _ _ _]
    bass  [C2 _ Eb2 _  F2 _ G2 _  C2 _ Bb1 _  Ab1 _ G1 _]
}
song {
    #main
}
''';
        final donorCtrl = await _createController(
          'b_remote_lens_donor',
          script: remoteTwoTrackSource,
        );
        peerCtrl.handleIncomingCollabBridgeEvent(
          SessionStateBridgeEvent(
            CollabSessionView(
              sessionHash: 'existingroom9',
              shareUrlFragment: '#s=existingroom9',
              title: 'Peer Groove',
              source: remoteTwoTrackSource,
              revision: 3,
              sha256Hex: 'cafebabe',
              lens: donorCtrl.lens,
              peers: const <PeerPresence>[],
              history: const <SessionRevisionEntry>[],
              telemetry: RuntimeTelemetryFrame.idle,
            ),
          ),
        );
        await tester.pump();
        expect(peerCtrl.sourceCode, contains('bpm: 136'));
        expect(peerCtrl.arrangementTrackStrips.length, equals(2));
      },
    );

    testWidgets(
      '3. (C) 1440x900 Piano Roll split rack keeps 2 Compressor [<] [-] [>] [x] header buttons 100% unclipped',
      (WidgetTester tester) async {
        await _configureViewport(tester, const Size(1440, 900));
        final controller = await _createController('c_split_rack_comp_header');
        controller.selectInstrument('lead');
        controller.setCodeDrawerVisible(true);
        controller.dockingEngine.setLeftCollapsed(true);
        controller.dockingEngine.closeRightDock();
        controller.dockingEngine.setBottomCollapsed(false);

        await tester.pumpWidget(
          TonaLiveStudioApp(
            controller: controller,
            initialShowCodeEditor: true,
          ),
        );
        await _settleUi(tester);
        await tester.tap(
          find.byKey(BottomDetailTrayKeys.patternSubModePianoRoll),
        );
        await _settleUi(tester);
        if (find.byType(HardwareDeviceRackStrip).evaluate().isEmpty) {
          await tester.tap(
            find.byKey(const Key('bottom_detail_split_rack_toggle')),
          );
          await _settleUi(tester);
        }
        expect(tester.takeException(), isNull);

        final dividerRect = tester.getRect(
          find.byKey(const Key('bottom_detail_split_rack_toggle')),
        );
        final compCard = find.byWidgetPredicate(
          (Widget w) => (w.key?.toString() ?? '').toLowerCase().contains(
            'device_card_compress',
          ),
        );
        expect(compCard, findsOneWidget);
        final compRect = tester.getRect(compCard);
        expect(compRect.right, lessThanOrEqualTo(dividerRect.left + 0.5));

        for (final prefix in const <String>[
          'btn_move_device_left_',
          'btn_move_device_drag_',
          'btn_move_device_right_',
          'btn_remove_device_',
        ]) {
          final actionBtn = find.descendant(
            of: compCard,
            matching: find.byWidgetPredicate(
              (Widget w) => (w.key?.toString() ?? '').contains(prefix),
            ),
          );
          expect(
            actionBtn,
            findsOneWidget,
            reason: 'Missing $prefix inside 2 Compressor card',
          );
          final btnRect = tester.getRect(actionBtn);
          expect(btnRect.left, greaterThanOrEqualTo(compRect.left - 0.5));
          expect(
            btnRect.right,
            lessThanOrEqualTo(compRect.right + 0.5),
            reason:
                '$prefix clipped past 2 Compressor card ($btnRect vs $compRect)',
          );
        }
      },
    );

    testWidgets(
      '4. (D) 1280x720 Mix Console with both docks open leaves 0px partial Return B sliver and keeps Piano Roll Zoom Out unclipped',
      (WidgetTester tester) async {
        await _configureViewport(tester, const Size(1280, 720));
        final controller = await _createController('d_1280_return_b_and_zoom');
        controller.selectInstrument('lead');
        if (!controller.inPlaceMixerVisible) {
          controller.toggleInPlaceMixer();
        }
        controller.dockingEngine.setLeftCollapsed(false);
        controller.dockingEngine.openRightDock(RightDockTab.inspector);
        controller.dockingEngine.setBottomCollapsed(false);

        await tester.pumpWidget(
          TonaLiveStudioApp(
            controller: controller,
            initialShowCodeEditor: false,
          ),
        );
        await _settleUi(tester);
        expect(tester.takeException(), isNull);

        final scrollRect = tester.getRect(
          find.byKey(const Key('mixer_channels_horizontal_scroll')),
        );
        final masterRect = tester.getRect(
          find.byKey(const Key('mixer_master_strip')),
        );
        expect(scrollRect.right, lessThanOrEqualTo(masterRect.left - 5.0));

        final returnBRect = tester.getRect(
          find.byKey(const Key('mixer_return_strip_b')),
        );
        final visibleReturnBW =
            (returnBRect.right.clamp(scrollRect.left, scrollRect.right) -
                returnBRect.left.clamp(scrollRect.left, scrollRect.right));
        expect(
          visibleReturnBW <= 0.5 || visibleReturnBW >= returnBRect.width - 1.0,
          isTrue,
          reason:
              'Return B must be 100% hidden or 100% whole at rest, got ${visibleReturnBW}px sliver ($returnBRect in $scrollRect)',
        );

        // Switch to Arrange + Piano Roll at 1280x720 with docks open -> Zoom Out icon unclipped
        controller.toggleInPlaceMixer();
        await _settleUi(tester);
        await tester.tap(
          find.byKey(BottomDetailTrayKeys.patternSubModePianoRoll),
        );
        await _settleUi(tester);
        expect(tester.takeException(), isNull);

        final pianoRollRect = tester.getRect(find.byType(PianoRollTouchStudio));
        final zoomOutRect = tester.getRect(
          find.byKey(const Key('piano_roll_zoom_out_btn')),
        );
        final visibleZoomW =
            (zoomOutRect.right.clamp(pianoRollRect.left, pianoRollRect.right) -
                zoomOutRect.left.clamp(
                  pianoRollRect.left,
                  pianoRollRect.right,
                ));
        expect(
          visibleZoomW <= 0.5 || visibleZoomW >= zoomOutRect.width - 1.0,
          isTrue,
          reason:
              'Piano Roll Zoom Out sliced mid-icon (${visibleZoomW}px of ${zoomOutRect.width}px)',
        );
      },
    );

    testWidgets(
      '5. (E) Mobile 390x844 selects track without muting, formats Mix/FX 12.5 kHz borderlessly, aligns Preferences tabs/MIDI subtitles, and keeps Sampler Step Chopper unsliced',
      (WidgetTester tester) async {
        await _configureViewport(tester, const Size(390, 844));
        final controller = await _createController('e_mobile_polish');
        controller.selectInstrument('lead');

        await tester.pumpWidget(
          TonaLiveStudioApp(
            controller: controller,
            initialShowCodeEditor: false,
          ),
        );
        await _settleUi(tester);
        expect(tester.takeException(), isNull);

        // E1: Tapping unselected 'kick' pill selects 'kick' WITHOUT muting it; second tap toggles mute
        expect(
          controller.arrangementTrackStrips
              .firstWhere((s) => s.trackId == 'kick')
              .isMuted,
          isFalse,
        );
        await tester.tap(find.byKey(const Key('mobile_thumb_mute_kick')));
        await tester.pump(const Duration(milliseconds: 320));
        expect(controller.selectedInstrumentId, equals('kick'));
        expect(
          controller.arrangementTrackStrips
              .firstWhere((s) => s.trackId == 'kick')
              .isMuted,
          isFalse,
        );
        await tester.tap(find.byKey(const Key('mobile_thumb_mute_kick')));
        await tester.pump(const Duration(milliseconds: 320));
        expect(
          controller.arrangementTrackStrips
              .firstWhere((s) => s.trackId == 'kick')
              .isMuted,
          isTrue,
        );

        // E2: Mobile Mix/FX shows '12.5 kHz' Cutoff for 'lead' and borderless selected track chip
        controller.selectInstrument('lead');
        await tester.tap(find.byKey(const Key('compact_thumb_tab_mix_fx')));
        await _settleUi(tester);
        expect(find.text('12.5 kHz'), findsWidgets);
        expect(find.text('12500 Hz'), findsNothing);
        final leadMixChipDeco =
            tester
                    .widget<Container>(
                      find.byKey(const Key('mobile_mix_track_badge_lead')),
                    )
                    .decoration
                as BoxDecoration?;
        expect(_isBorderlessBox(leadMixChipDeco), isTrue);

        // E3: Mobile Preferences tabs snap whole-slot (0 partial word slicing) & MIDI subtitles allow 2 lines
        final navCtx = tester.element(find.byType(Scaffold).first);
        unawaited(
          PreferencesModal.show(
            navCtx,
            currentPreferences: controller.preferences,
            onSavePreferences: controller.updatePreferences,
            controller: controller,
          ),
        );
        await tester.pumpAndSettle();

        await tester.tap(find.byKey(const Key('pref_tab_midi')));
        await tester.pumpAndSettle();
        final stripRect = tester.getRect(
          find.byKey(const Key('pref_compact_tab_clip')),
        );
        for (final tabName in const <String>[
          'display',
          'theme',
          'audio',
          'midi',
          'workspace',
          'warp',
        ]) {
          final f = find.byKey(Key('pref_tab_compact_$tabName'));
          if (f.evaluate().isEmpty) continue;
          final r = tester.getRect(f);
          final visW =
              (r.right.clamp(stripRect.left, stripRect.right) -
                  r.left.clamp(stripRect.left, stripRect.right));
          expect(
            visW <= 0.5 || visW >= r.width - 1.0,
            isTrue,
            reason: 'Tab $tabName sliced mid-word (${visW}px of ${r.width}px)',
          );
        }
        for (final subKey in const <Key>[
          Key('pref_switch_subtitle_badge_Send MIDI Clock (24 PPQN)'),
          Key('pref_switch_subtitle_badge_MIDI Polyphonic Expression (MPE)'),
        ]) {
          final txtFinder = find.descendant(
            of: find.byKey(subKey),
            matching: find.byType(Text),
          );
          expect(tester.widget<Text>(txtFinder).maxLines, equals(2));
          expect(
            tester.renderObject<RenderParagraph>(txtFinder).didExceedMaxLines,
            isFalse,
          );
        }
        await tester.tap(find.byKey(const Key('pref_close_btn')));
        await tester.pumpAndSettle();

        // E4: Desktop 1440x900 240px tray Sampler Chop keeps "Step Chopper" unsliced at rest
        await _configureViewport(tester, const Size(1440, 900));
        final samplerCtrl = await _createController(
          'e4_sampler_fold',
          script: _kM4113SamplerScript,
        );
        samplerCtrl.selectInstrument('chop');
        samplerCtrl.selectWorkbenchTab(StudioWorkbenchTab.samplerChops);
        await tester.pumpWidget(
          TonaLiveStudioApp(
            controller: samplerCtrl,
            initialShowCodeEditor: false,
          ),
        );
        await _settleUi(tester);
        expect(tester.takeException(), isNull);

        final panelRect = tester.getRect(
          find.byKey(const Key('sampler_chop_studio_panel')),
        );
        final stepTitleRect = tester.getRect(
          find.byKey(const Key('sampler_step_chopper_title_badge')),
        );
        final visibleH =
            (stepTitleRect.bottom.clamp(panelRect.top, panelRect.bottom) -
                stepTitleRect.top.clamp(panelRect.top, panelRect.bottom));
        expect(
          visibleH <= 0.5 || visibleH >= stepTitleRect.height - 1.0,
          isTrue,
          reason:
              'Step Chopper title sliced horizontally (${visibleH}px of ${stepTitleRect.height}px)',
        );
      },
    );
  });
}
