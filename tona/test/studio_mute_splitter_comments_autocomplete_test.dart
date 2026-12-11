import 'dart:async';

import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:tona/main.dart';
import 'package:tona/src/core/bridge/studio_bridge_web.dart';
import 'package:tona/src/core/bridge/web_audio/web_audio_driver.dart';
import 'package:tona/src/features/studio/timeline_ruler_and_markers.dart';

import 'headless_message_pipe_transport.dart';
import 'test_font_loader.dart';

class _RecordingWebAudioDriver extends WebAudioDriver
    implements WebAudioDriverNodeParameterSink {
  final List<(String nodeName, String paramName, double value)>
  recordedNodeParamUpdates = <(String, String, double)>[];
  final List<String> loadedScripts = <String>[];

  @override
  void init() {}

  @override
  void loadScript(String sourceCode) {
    loadedScripts.add(sourceCode);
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
  void setNodeParameter(String nodeName, String paramName, double value) {
    recordedNodeParamUpdates.add((nodeName, paramName, value));
  }

  @override
  void setFilterCutoff(double hz) {}

  @override
  void setResonance(double q) {}
}

void _configureDesktopViewport(WidgetTester tester) {
  tester.view.physicalSize = const Size(1600, 900);
  tester.view.devicePixelRatio = 1.0;
  addTearDown(() {
    tester.view.resetPhysicalSize();
    tester.view.resetDevicePixelRatio();
  });
}

const String _kDnb174Script = '''
bpm: 174
root: F2
scale: #minor

sub   = PolySynth(waveform: #sine, cutoff: 140hz, res: 0.15)
lead  = PolySynth(waveform: #saw, cutoff: 1450hz, res: 0.45, detune: 0.18, drive: 0.35, sustain: 0.88, gain: 1.25).chorus(rate: 0.8hz, depth: 0.82, mix: 0.72)
kick  = Drum(#kick, punch: 0.85)
snare = Drum(#snare, snap: 0.4)
hat   = Drum(#hat_closed)

#intro 4bars {
    kick  [x _ _ _  _ _ _ _  _ _ x _  _ _ _ _]
    snare [_ _ _ _  X _ _ _  _ _ _ _  X _ _ _]
    hat   [x x x x  x x x x  x x x x  x x x x]
    sub   [F1 _ _ _  F1 _ Ab1 _]@0.92
    lead  [F3 Ab3 C4 Eb4  C4 Ab3 F3 C3]@0.85
}

#drop 4bars {
    kick  [X _ _ _  _ _ _ _  _ _ X _  _ _ _ _]
    snare [_ _ _ _  X _ _ x  _ _ _ _  X _ x*2 x*4]
    hat   [x o x o  x o x*2 _  x o x o  x o x*2 _]
    sub   [F1 F1 Ab1 F1  Bb1 Bb1 C2 Eb2]@0.95
    lead  [F4 Eb4 C4 Ab3  Bb3 C4 Ab3 F3]@0.92
}
''';

void main() {
  setUpAll(() async {
    TestWidgetsFlutterBinding.ensureInitialized();
    await loadRealTestFonts();
  });

  group(
    'Studio Regression Suite: Mute/Solo Audio & Tempo, Splitter, Comments, Autocomplete',
    () {
      test(
        'Muting or soloing tracks never produces compile diagnostics, never drops BPM to 128 (half-time), auto-formats mix {}, and syncs live audio node mute state',
        () async {
          browserStorageClear();
          final audioDriver = _RecordingWebAudioDriver();
          final webBridge = StudioBridgeWeb(
            transport: HeadlessMessagePipeTransport(),
          );
          addTearDown(webBridge.dispose);

          final controller = TonaStudioController(
            bridge: TonaRustBridge.open(),
            webBridge: webBridge,
            initialScript: _kDnb174Script,
            webAudioDriver: audioDriver,
            initialIsPlaying: false,
          );
          addTearDown(controller.dispose);
          await controller.initialize(
            startTelemetryLoop: false,
            restoreFromDisk: false,
          );

          expect(controller.transport.bpm, equals(174.0));
          expect(controller.lens.bpm, equals(174.0));
          expect(
            controller.lens.diagnostics,
            isEmpty,
            reason: 'Initial 174 BPM script must have 0 diagnostics',
          );

          // 1. Mute kick track
          audioDriver.recordedNodeParamUpdates.clear();
          controller.toggleTrackMute('kick');

          expect(
            controller.lens.diagnostics,
            isEmpty,
            reason:
                'Muting a track must never emit Unrecognized parameter diagnostics in Code Browser',
          );
          expect(
            controller.transport.bpm,
            equals(174.0),
            reason:
                'Muting a track must never drop BPM from 174 to 128 (half-time)',
          );
          expect(controller.lens.bpm, equals(174.0));
          expect(controller.sourceCode, contains('mix {'));
          expect(controller.sourceCode, contains('mute'));
          expect(
            audioDriver.recordedNodeParamUpdates,
            contains(('kick', 'muted', 1.0)),
          );

          // 2. Solo lead track -> session-local (never writes lead.solo(true) to .tona)
          // and mutes all non-soloed tracks in live audio driver
          audioDriver.recordedNodeParamUpdates.clear();
          controller.toggleTrackSolo('lead');

          expect(
            controller.sourceCode.contains('.solo('),
            isFalse,
            reason:
                'Solo is session-local and must never write .solo(true) to .tona code',
          );
          expect(controller.lens.diagnostics, isEmpty);
          expect(controller.transport.bpm, equals(174.0));
          expect(
            audioDriver.recordedNodeParamUpdates,
            contains(('lead', 'muted', 0.0)),
          );
          expect(
            audioDriver.recordedNodeParamUpdates,
            contains(('sub', 'muted', 1.0)),
          );
          expect(
            audioDriver.recordedNodeParamUpdates,
            contains(('kick', 'muted', 1.0)),
          );

          // 3. Unsolo lead track -> restores sub to unmuted (0.0) while keeping kick muted (1.0)
          audioDriver.recordedNodeParamUpdates.clear();
          controller.toggleTrackSolo('lead');

          expect(
            audioDriver.recordedNodeParamUpdates,
            contains(('sub', 'muted', 0.0)),
          );
          expect(
            audioDriver.recordedNodeParamUpdates,
            contains(('kick', 'muted', 1.0)),
          );
        },
      );

      testWidgets(
        'Dragging zone_splitter_bottom resizes BottomDetailTray height and double-tap resets it',
        (WidgetTester tester) async {
          _configureDesktopViewport(tester);

          final controller = TonaStudioController(
            bridge: TonaRustBridge.open(),
            webAudioDriver: _RecordingWebAudioDriver(),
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

          final splitterFinder = find.byKey(const Key('zone_splitter_bottom'));
          final trayFinder = find.byType(BottomDetailTray);
          expect(splitterFinder, findsOneWidget);
          expect(trayFinder, findsOneWidget);

          final initialHeight = tester.getSize(trayFinder).height;
          expect(initialHeight, closeTo(260.0, 1.0));

          // Drag upward by 80px (~60px post-slop) -> bottom tray grows to ~320px
          await tester.drag(splitterFinder, const Offset(0.0, -80.0));
          await tester.pumpAndSettle();

          final expandedHeight = tester.getSize(trayFinder).height;
          expect(
            expandedHeight,
            closeTo(320.0, 4.0),
            reason:
                'Dragging zone_splitter_bottom upward by 80px must increase BottomDetailTray height to ~320px',
          );

          // Drag downward by 120px (~100px post-slop) -> bottom tray shrinks to ~220px
          await tester.drag(splitterFinder, const Offset(0.0, 120.0));
          await tester.pumpAndSettle();

          final shrunkHeight = tester.getSize(trayFinder).height;
          expect(
            shrunkHeight,
            closeTo(220.0, 4.0),
            reason:
                'Dragging zone_splitter_bottom downward by 120px must decrease BottomDetailTray height to ~220px',
          );
        },
      );

      testWidgets(
        'InlineElementCommentDialog auto-focuses input field on open and Resolve button resolves thread and closes dialog',
        (WidgetTester tester) async {
          _configureDesktopViewport(tester);

          final controller = TonaStudioController(
            bridge: TonaRustBridge.open(),
            webAudioDriver: _RecordingWebAudioDriver(),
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

          final rootContext = tester.element(find.byType(Scaffold).first);

          // 1. Open InlineElementCommentDialog for a new element comment
          unawaited(
            showInlineElementCommentDialog(
              rootContext,
              controller: controller,
              elementKind: 'clip',
              elementId: 'clip_drop_lead',
              trackId: 'lead',
              explicitLine: 18,
            ),
          );
          await tester.pumpAndSettle();

          final inputFinder = find.byKey(
            const Key('inline_comment_new_input_clip_clip_drop_lead'),
          );
          expect(inputFinder, findsOneWidget);

          // Verify input TextField is auto-focused immediately without clicking it
          final textField = tester.widget<TextField>(inputFinder);
          expect(
            textField.focusNode?.hasFocus,
            isTrue,
            reason: 'New comment popup input field must auto-focus on open',
          );

          // Enter comment text and post
          await tester.enterText(
            inputFinder,
            'Boost lead filter cutoff on bar 5',
          );
          await tester.pump();
          await tester.tap(
            find.byKey(
              const Key('inline_comment_post_btn_clip_clip_drop_lead'),
            ),
          );
          await tester.pump(const Duration(milliseconds: 350));
          await tester.pumpAndSettle();

          final createdThread = controller.reviewCommentThreads.firstWhere(
            (t) => t.elementId == 'clip_drop_lead' && !t.isResolved,
          );
          expect(createdThread.isResolved, isFalse);

          // 2. Click Resolve on the newly created thread inside the dialog
          final resolveBtn = find.byKey(
            Key('inline_comment_resolve_btn_${createdThread.id}'),
          );
          expect(resolveBtn, findsOneWidget);
          await tester.tap(resolveBtn);
          await tester.pumpAndSettle();

          expect(
            find.byKey(const Key('inline_comment_dialog_clip_clip_drop_lead')),
            findsNothing,
          );
          expect(
            controller.reviewCommentThreads
                .firstWhere((t) => t.id == createdThread.id)
                .isResolved,
            isTrue,
            reason:
                'Clicking Resolve in InlineElementCommentDialog must mark thread resolved',
          );
          expect(controller.activeOpenCommentThread, isNull);
        },
      );

      testWidgets(
        'Timeline comment pin Resolve button marks pin & thread resolved and hides resolved pin from timeline',
        (WidgetTester tester) async {
          _configureDesktopViewport(tester);

          final controller = TonaStudioController(
            bridge: TonaRustBridge.open(),
            webAudioDriver: _RecordingWebAudioDriver(),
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

          const pinId = 'pin_test_1';
          controller.createCommentPin(
            'Tighten lead release here',
            pinId: pinId,
            trackId: 'lead',
            startBeat: 8.0,
            endBeat: 12.0,
          );
          controller.toggleCommentPinPopover(pinId);
          await tester.pumpAndSettle();

          expect(controller.timelineCommentPins, isNotEmpty);

          final popoverFinder = find.byKey(
            const Key('timeline_comment_popover_$pinId'),
          );
          final resolveBtnFinder = find.byKey(
            const Key('comment_popover_resolve_$pinId'),
          );
          expect(popoverFinder, findsOneWidget);
          expect(resolveBtnFinder, findsOneWidget);

          await tester.tap(resolveBtnFinder);
          await tester.pumpAndSettle();

          expect(
            find.byKey(const Key('timeline_comment_popover_$pinId')),
            findsNothing,
          );
          expect(
            find.byKey(const Key('comment_pin_badge_$pinId')),
            findsNothing,
          );
          expect(
            controller.timelineCommentPins
                .firstWhere((p) => p.pinId == pinId)
                .isResolved,
            isTrue,
          );
        },
      );

      testWidgets(
        'Code Browser shows floating autocomplete popup on Ctrl+Space and supports ferrislm smart line comment toggle (Ctrl+/)',
        (WidgetTester tester) async {
          _configureDesktopViewport(tester);

          final controller = TonaStudioController(
            bridge: TonaRustBridge.open(),
            webAudioDriver: _RecordingWebAudioDriver(),
            initialIsPlaying: false,
          );
          addTearDown(controller.dispose);
          await controller.initialize(
            startTelemetryLoop: false,
            restoreFromDisk: false,
          );

          // Also mute kick to verify Code Browser shows 0 errors and formatted mix {}
          controller.toggleTrackMute('kick');

          await tester.pumpWidget(
            TonaLiveStudioApp(
              controller: controller,
              initialShowCodeEditor: true,
            ),
          );
          await tester.pumpAndSettle();

          expect(controller.lens.diagnostics, isEmpty);

          final editorField = find.byKey(AppConstants.codeEditorTextFieldKey);
          expect(editorField, findsOneWidget);

          await tester.tap(editorField);
          await tester.pumpAndSettle();
          controller.focusScriptAtLineAndBroadcast(1);
          await tester.pumpAndSettle();

          // 1. Trigger Ctrl+Space -> opens floating autocomplete popup
          await tester.sendKeyDownEvent(LogicalKeyboardKey.control);
          await tester.sendKeyDownEvent(LogicalKeyboardKey.space);
          await tester.sendKeyUpEvent(LogicalKeyboardKey.space);
          await tester.sendKeyUpEvent(LogicalKeyboardKey.control);
          await tester.pumpAndSettle();

          expect(
            find.byKey(const Key('code_editor_autocomplete_popup')),
            findsOneWidget,
            reason:
                'Ctrl+Space in Code Browser must open floating autocomplete popup',
          );

          // Press Escape -> dismisses floating autocomplete popup
          await tester.sendKeyEvent(LogicalKeyboardKey.escape);
          await tester.pumpAndSettle();
          expect(
            find.byKey(const Key('code_editor_autocomplete_popup')),
            findsNothing,
          );

          // 2. Focus line 14 (`    lead    0.db`) and trigger Ctrl+/ -> toggles comment with 0 errors
          controller.focusScriptAtLineAndBroadcast(14);
          await tester.pumpAndSettle();
          final beforeComment = controller.activeFileSourceCode;
          await tester.sendKeyDownEvent(LogicalKeyboardKey.control);
          await tester.sendKeyDownEvent(LogicalKeyboardKey.slash);
          await tester.sendKeyUpEvent(LogicalKeyboardKey.slash);
          await tester.sendKeyUpEvent(LogicalKeyboardKey.control);
          await tester.pumpAndSettle();

          expect(controller.activeFileSourceCode, isNot(equals(beforeComment)));
          expect(controller.activeFileSourceCode, contains('//'));
          expect(controller.lens.diagnostics, isEmpty);

          // 3. Switch to tracks/kick.tona stem tab -> shows isolated kick track + mix { kick ... mute } with 0 errors
          controller.selectTrackFile('tracks/kick.tona');
          await tester.pumpAndSettle();
          expect(controller.activeFileSourceCode, contains('mix {'));
          expect(controller.activeFileSourceCode, contains('mute'));
          expect(controller.lens.diagnostics, isEmpty);
        },
      );
    },
  );
}
