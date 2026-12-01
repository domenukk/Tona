import 'dart:async';
import 'dart:io';

import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:tona/main.dart';
import 'package:tona/src/core/bridge/studio_bridge_web.dart';
import 'package:tona/src/core/bridge/web_audio/web_audio_driver.dart';
import 'package:tona/src/core/protocol/studio_protocol.g.dart';
import 'package:tona/src/core/view_models/collab_view_model.dart';
import 'package:tona/src/features/studio/video_stage_panel.dart';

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
  @override
  void setMasterVolumeDb(double db) {}
  @override
  void setNodeParameter(String nodeName, String paramName, double value) {}
}

TonaStudioController _makeController({
  required String script,
  bool isPlaying = false,
}) {
  final bridge = TonaRustBridge.open(
    explicitLibraryPath: '/nonexistent/libtonalang_missing.so',
    serverBaseUrl: 'http://127.0.0.1:1',
  );
  return TonaStudioController(
    bridge: bridge,
    initialScript: script,
    initialIsPlaying: isPlaying,
    webAudioDriver: _SilentWebAudioDriver(),
  );
}

void main() {
  TestWidgetsFlutterBinding.ensureInitialized();

  group('M39.10 Pillar 1 — WebGPU/WebGL2 Video Stage Shader Canvas', () {
    test(
      'extractTonaShaderSource, WGSL/GLSL transpiler, and syntax validator handle valid and broken shaders',
      () {
        const validScript = '''
bpm: 128
video = VideoOut {
  shader: "vec3<f32>(abs(sin(u_time + bass)), mid, high + bloom)"
}
''';
        final extracted = extractTonaShaderSource(validScript);
        expect(extracted.isCustom, isTrue);
        expect(extracted.kind, equals(TonaShaderSourceKind.wgsl));

        final status = compileAndValidateTonaShader(
          extracted,
          targetBackend: VideoShaderBackend.webGl2,
        );
        expect(status.isCompiled, isTrue);
        expect(status.hasError, isFalse);
        expect(status.compiledGlslEs300, contains('#version 300 es'));
        expect(status.compiledGlslEs300, contains('uniform float u_time'));
        expect(status.compiledGlslEs300, contains('uniform float u_bass'));
        expect(status.compiledGlslEs300, contains('uniform float u_bloom'));
        expect(status.compiledGlslEs300, contains('vec3('));
        expect(status.compiledWgsl, contains('u_strobe: f32'));
        expect(status.compiledWgsl, contains('abs(sin(u_time + bass))'));
        expect(status.compiledWgsl, isNot(contains('sin(r * 14.0')));

        // Tona expression dialect (`tonaScriptExpr`) embeds user expression into WGSL (NOT preset rings!)
        const exprScript = '''
bpm: 128
video = VideoOut {
  shader: (uv, t) => vec3(abs(sin(t + bass)), mid, high + bloom)
}
''';
        final exprExtracted = extractTonaShaderSource(exprScript);
        expect(exprExtracted.kind, equals(TonaShaderSourceKind.tonaScriptExpr));
        final exprWgsl = buildWebGpuWgslShader(exprExtracted);
        expect(
          exprWgsl,
          contains('vec3<f32>(abs(sin(t + bass)), mid, high + bloom)'),
        );
        expect(exprWgsl, isNot(contains('sin(r * 14.0')));

        // Scalar Tona expression (`sin(u_time)`) splats into valid WGSL vec4 return
        const scalarScript = 'bpm: 128\nshader pulse { sin(u_time) }\n';
        final scalarWgsl = buildWebGpuWgslShader(
          extractTonaShaderSource(scalarScript),
        );
        expect(scalarWgsl, contains('vec3<f32>(sin(u_time))'));
        expect(scalarWgsl, isNot(contains('sin(r * 14.0')));

        // GLSL shader body transpiles cleanly to WGSL without falling back to preset rings
        const glslScript = '''
bpm: 128
shader glsl_wave {
  void main() {
    float wave = abs(sin(u_time + u_bass));
    fragColor = vec4(wave, u_mid, u_high, 1.0);
  }
}
''';
        final glslExtracted = extractTonaShaderSource(glslScript);
        expect(glslExtracted.kind, equals(TonaShaderSourceKind.glsl));
        final glslWgsl = buildWebGpuWgslShader(glslExtracted);
        expect(glslWgsl, contains('abs(sin(u_time + u_bass))'));
        expect(glslWgsl, isNot(contains('sin(r * 14.0')));

        // Default preset (non-custom) renders built-in multi-scene procedural shaders
        final defaultWgsl = buildWebGpuWgslShader(
          ExtractedTonaShaderSource.presetDefault,
        );
        expect(defaultWgsl, contains('render_cyberpunk_scene'));

        // Broken shader syntax must surface explicit diagnostic, never silent success
        const brokenScript = '''
bpm: 128
shader broken {
  vec3(sin(u_time + ???
}
''';
        final brokenExtracted = extractTonaShaderSource(brokenScript);
        final brokenStatus = compileAndValidateTonaShader(brokenExtracted);
        expect(brokenStatus.isCompiled, isFalse);
        expect(brokenStatus.hasError, isTrue);
        expect(brokenStatus.errorMessage, isNotNull);
        expect(brokenStatus.errorMessage!, contains('syntax error'));
      },
    );

    testWidgets(
      'VideoStagePanel mounts WebGpuShaderCanvas, shows backend badge, and surfaces shader compile errors',
      (WidgetTester tester) async {
        tester.view.physicalSize = const Size(1280, 720);
        tester.view.devicePixelRatio = 1.0;
        addTearDown(() {
          tester.view.resetPhysicalSize();
          tester.view.resetDevicePixelRatio();
        });

        const brokenShaderScript = '''
bpm: 128
shader custom_fx {
  vec3(sin(u_time
}
''';
        final controller = _makeController(script: brokenShaderScript);
        addTearDown(controller.dispose);

        await tester.pumpWidget(
          MaterialApp(
            home: Scaffold(
              body: SizedBox(
                width: 960.0,
                height: 360.0,
                child: VideoStagePanel(controller: controller),
              ),
            ),
          ),
        );
        await tester.pumpAndSettle();

        expect(
          find.byKey(const Key('video_stage_web_gpu_canvas')),
          findsOneWidget,
        );
        expect(
          find.byKey(const Key('video_stage_gpu_backend_badge')),
          findsOneWidget,
        );
        expect(
          find.byKey(const Key('video_stage_shader_error_banner')),
          findsOneWidget,
        );
        expect(find.textContaining('Shader syntax error'), findsOneWidget);
        expect(tester.takeException(), isNull);
      },
    );
  });

  group('M39.10 Pillar 2 — Client-Side Collab OT Rebasing & CapabilityToken RBAC', () {
    test(
      'Unacked local edits rebase cleanly against concurrent remote edits without dropping keystrokes and attach CapabilityToken',
      () {
        const base = 'bpm: 120\nlead = Saw()\n';
        final controller = _makeController(script: base);
        addTearDown(controller.dispose);

        const capToken = CapabilityTokenPayload(
          sessionHash: 'room_ot_01',
          role: 'producer',
          expiresUnixS: 2000000000,
          signatureHex: 'abc123def456',
        );
        controller.collab.setCapabilityToken(capToken);

        // Local peer replaces "Saw" -> "PolySynth" while server has not acked yet
        const localEdited = 'bpm: 120\nlead = PolySynth()\n';
        final pending = controller.submitLocalCollabEditWithOt(
          oldSource: base,
          newSource: localEdited,
          relativePath: 'main.tona',
          baseRevision: 1,
          opId: 'local_op_1',
        );
        expect(pending, isNotNull);
        expect(controller.unackedLocalCollabEdits, hasLength(1));

        // Verify CapabilityToken was attached to outbound WS surgical_edit
        expect(controller.collab.sentWsMessages, isNotEmpty);
        final sent = controller.collab.sentWsMessages.last;
        expect(sent['type'], equals('surgical_edit'));
        expect(sent['capability_token'], isA<Map<String, dynamic>>());
        expect(
          (sent['capability_token'] as Map<String, dynamic>)['signature_hex'],
          equals('abc123def456'),
        );

        // Concurrent remote peer prepends "// intro\n" (9 bytes) at byte 0
        const remotePrefix = '// intro\n';
        const remoteSource = '$remotePrefix$base';
        final reconciled = controller.reconcileIncomingRemoteCollabEdit(
          remoteSource: remoteSource,
          relativePath: 'main.tona',
          remoteRevision: 2,
          remoteAuthorPeerId: 'peer_remote',
          remoteStartByte: 0,
          remoteEndByte: 0,
          remoteReplacementByteLen: remotePrefix.length,
          localCursorByte: base.indexOf('Saw') + 9,
        );
        expect(reconciled.ackedOpIds, isEmpty);
        expect(reconciled.remainingEdits, hasLength(1));
        expect(
          reconciled.remainingEdits.single.startByte,
          equals(base.indexOf('Saw') + remotePrefix.length),
        );
        expect(
          reconciled.composedSource,
          equals('// intro\nbpm: 120\nlead = PolySynth()\n'),
        );

        // Server rejects read-only Viewer edit -> clean role rejection banner surfaced!
        controller.handleIncomingCollabWsJson(<String, dynamic>{
          'type': 'permission_denied',
          'role': 'read_only_viewer',
          'reason':
              'Role ReadOnlyViewer is not permitted to mutate session AST',
        });
        expect(
          controller.collab.lastPermissionRejection,
          contains('ReadOnlyViewer'),
        );
        expect(controller.lastStatusBanner, contains('ReadOnlyViewer'));
      },
    );

    test(
      'Delayed local self-echo edit_applied after local Ctrl+Z undo preserves undone local source and forwards convergence diff',
      () {
        const base = 'bpm: 120\nlead = Saw()\n';
        const addedTrack = 'bpm: 120\nlead = Saw()\nsynth_2 = PolySynth()\n';
        final controller = _makeController(script: base);
        addTearDown(controller.dispose);

        controller.submitLocalCollabEditWithOt(
          oldSource: base,
          newSource: addedTrack,
          relativePath: 'main.tona',
          baseRevision: 1,
          opId: 'op_add_track',
        );
        controller.clearUnackedLocalCollabEdits();
        expect(controller.sourceCode, equals(base));
        final sentBeforeEcho = controller.collab.sentWsMessages.length;

        controller.handleIncomingCollabWsJson(<String, Object?>{
          'type': 'edit_applied',
          'relative_path': 'main.tona',
          'revision': 2,
          'sha256_hex': 'deadbeef',
          'author_peer_id': controller.localPeerId,
          'description': 'op_add_track',
          'rebased_start_byte': base.length,
          'rebased_end_byte': base.length,
          'replacement_text': 'synth_2 = PolySynth()\n',
          'source': addedTrack,
        });

        expect(controller.sourceCode, equals(base));
        expect(
          controller.collab.sentWsMessages.length,
          greaterThan(sentBeforeEcho),
        );
        final convergenceEdit = controller.collab.sentWsMessages.last;
        expect(convergenceEdit['type'], equals('surgical_edit'));
        final op = convergenceEdit['op'] as Map<Object?, Object?>;
        expect(op['base_revision'], equals(2));
        expect(op['replacement_text'], equals(''));
      },
    );
  });

  group(
    'M39.10 Pillar 3 — Code Editor IDE (Find/Replace, Problems, Squiggles, Hover, Go-to-Def, Debounce, activeSourceSpans)',
    () {
      testWidgets(
        'Cmd+F Find & Replace, Multi-Error Problems jump, column squiggles, hover tooltip, Go-to-Definition, 180ms debounce, and activeSourceSpans all work',
        (WidgetTester tester) async {
          tester.view.physicalSize = const Size(1280, 860);
          tester.view.devicePixelRatio = 1.0;
          addTearDown(() {
            tester.view.resetPhysicalSize();
            tester.view.resetDevicePixelRatio();
          });

          const script = '''
bpm: 128
lead = PolySynth(cutoff: 1200hz)
bass = Saw(cutoff: 400hz)

#drop 4bars {
  lead [C4 Eb4 G4 Bb4]
  bass [C2 ~ G1 ~]
}

song {
  #drop x2
}
''';
          final controller = _makeController(
            script: 'bpm: 120\n',
            isPlaying: true,
          );
          addTearDown(controller.dispose);

          // Seed 2 diagnostics at distinct lines & columns via real EditAppliedBridgeEvent
          final lensWithMultiErrors = TonaDocumentLens(
            bpm: 128.0,
            root: 'C',
            scale: 'minor',
            chromaticPitches: const <PianoRollPitch>[],
            scalePitches: const <PianoRollPitch>[],
            instruments: const <InstrumentRoutingLens>[],
            sections: const <SectionLens>[],
            melodicSequences: const <MelodicSequenceLens>[],
            drumPatterns: const <DrumPatternLens>[],
            inCodeValues: const <InCodeValueLens>[
              InCodeValueLens(
                span: SourceByteSpan(
                  startByte: 25,
                  endByte: 31,
                  line: 2,
                  column: 26,
                ),
                kind: InCodeTokenKind.numberUnit,
                rawText: '1200hz',
                numericValue: 1200.0,
                unit: 'hz',
                ownerId: 'lead',
                paramName: 'cutoff',
                minVal: 20.0,
                maxVal: 20000.0,
                stepVal: 10.0,
                defaultVal: 1200.0,
                allowedTags: <String>[],
              ),
            ],
            semanticTokens: TonaSyntaxTextController.tokenizeSource(script),
            diagnostics: const <TonaDiagnostic>[
              TonaDiagnostic(
                message: 'Cutoff value out of range',
                line: 2,
                column: 18,
                severity: 'error',
                suggestion: 'Use 20hz..20khz',
              ),
              TonaDiagnostic(
                message: 'Unused bass filter resonance',
                line: 3,
                column: 8,
                severity: 'warning',
                suggestion: null,
              ),
            ],
          );
          controller.handleIncomingCollabBridgeEvent(
            EditAppliedBridgeEvent(
              revision: 2,
              sha256Hex: 'abc123',
              authorPeerId: 'peer_test',
              description: 'seed diagnostics',
              rebasedStartByte: 0,
              rebasedEndByte: 9,
              replacementText: script,
              source: script,
              lens: lensWithMultiErrors,
            ),
          );

          await tester.pumpWidget(
            MaterialApp(
              home: Scaffold(
                body: SizedBox(
                  width: 920.0,
                  height: 700.0,
                  child: TonaCodeEditorPanel(controller: controller),
                ),
              ),
            ),
          );
          await tester.pumpAndSettle();

          // 1. Multi-Error Problems List renders ALL diagnostics & clicking Problem #2 jumps to line 3 col 8!
          expect(find.byKey(const Key('editor_problems_list')), findsOneWidget);
          expect(find.byKey(const Key('editor_problem_row_0')), findsOneWidget);
          expect(find.byKey(const Key('editor_problem_row_1')), findsOneWidget);
          expect(find.textContaining('1E · 1W'), findsOneWidget);

          await tester.tap(find.byKey(const Key('editor_problem_row_1')));
          await tester.pump();
          expect(controller.activeLineNumber, equals(3));

          // 2. Column-accurate squiggles underline offending token `cutoff` on line 2 WITHOUT underlining `lead`!
          final editorFieldFinder = find.byKey(
            AppConstants.codeEditorTextFieldKey,
          );
          final textField = tester.widget<TextField>(editorFieldFinder);
          final syntaxCtrl = textField.controller as TonaSyntaxTextController;
          final builtSpan = syntaxCtrl.buildTextSpan(
            context: tester.element(editorFieldFinder),
            style: textField.style,
            withComposing: false,
          );
          final squiggledTexts = <String>[];
          builtSpan.visitChildren((InlineSpan span) {
            if (span is TextSpan &&
                span.style?.decoration == TextDecoration.underline &&
                span.style?.decorationStyle == TextDecorationStyle.wavy) {
              squiggledTexts.add(span.text ?? '');
            }
            return true;
          });
          expect(squiggledTexts, contains('cutoff'));
          expect(squiggledTexts, isNot(contains('lead')));

          // 3. Find & Replace bar (`editor_find_toggle_button`) searches, counts matches, and Replaces All!
          await tester.tap(find.byKey(const Key('editor_find_toggle_button')));
          await tester.pumpAndSettle();
          expect(
            find.byKey(const Key('editor_find_replace_bar')),
            findsOneWidget,
          );

          await tester.enterText(
            find.byKey(const Key('editor_find_input')),
            'lead',
          );
          await tester.pump();
          // Cursor was on line 3 (after line 2's `lead`), so nearest match at/after cursor is 2/2; Next wraps to 1/2
          expect(find.text('2/2'), findsOneWidget);

          await tester.tap(find.byKey(const Key('editor_find_next_btn')));
          await tester.pump();
          expect(find.text('1/2'), findsOneWidget);

          await tester.tap(find.byKey(const Key('editor_replace_toggle_btn')));
          await tester.pump();
          await tester.enterText(
            find.byKey(const Key('editor_replace_input')),
            'synth_lead',
          );
          await tester.tap(find.byKey(const Key('editor_replace_all_btn')));
          await tester.pump();
          expect(controller.sourceCode, contains('synth_lead = PolySynth'));
          expect(controller.sourceCode, contains('synth_lead [C4'));

          // Close Find bar
          await tester.tap(find.byKey(const Key('editor_find_close_btn')));
          await tester.pump();
          expect(
            find.byKey(const Key('editor_find_replace_bar')),
            findsNothing,
          );

          // 4. Go-to-Definition on `#drop` in `song { #drop x2 }` jumps to `#drop 4bars {` (line 5)
          final editorCtx = tester.element(editorFieldFinder);
          final dropUseOffset = controller.sourceCode.lastIndexOf('#drop');
          final bool jumped = TonaCodeEditorPanel.triggerGoToDefinitionAtOffset(
            editorCtx,
            dropUseOffset + 2,
          );
          expect(jumped, isTrue);
          expect(controller.activeLineNumber, equals(5));

          // 5. Hover Tooltip on `cutoff` shows floating tooltip card with range/units
          final cutoffOffset = controller.sourceCode.indexOf('cutoff');
          await TonaCodeEditorPanel.triggerHoverAtOffset(
            editorCtx,
            cutoffOffset + 1,
          );
          await tester.pump();
          expect(
            find.byKey(const Key('editor_hover_tooltip_card')),
            findsOneWidget,
          );
          expect(find.textContaining('cutoff'), findsWidgets);

          // 6. Calm playback UX: code text stays calm with zero 64th-note per-step token strobing during playback!
          final c4Offset = controller.sourceCode.indexOf('C4');
          controller.telemetryNotifier.value = RuntimeTelemetryFrame.idle
              .copyWith(
                currentBeat: 0.25,
                activeSection: 'drop',
                isRunning: true,
                activeSourceSpans: <(int, int, double)>[
                  (c4Offset, c4Offset + 2, 1.0),
                ],
              );
          await tester.pump();
          final liveSpan = syntaxCtrl.buildTextSpan(
            context: tester.element(editorFieldFinder),
            style: textField.style,
            withComposing: false,
          );
          final glowing = <String>[];
          liveSpan.visitChildren((InlineSpan span) {
            if (span is TextSpan && span.style?.fontWeight == FontWeight.w800) {
              glowing.add(span.text ?? '');
            }
            return true;
          });
          expect(
            glowing,
            isEmpty,
            reason:
                'Code editor must remain calm during playback with zero rapid per-step token strobing',
          );

          // 7. Debounced Typing Compiles (180 ms): rapid single-char edits coalesce and do NOT compile before 180 ms!
          final beforeBurst = controller.sourceCode;
          final edited1 = '$beforeBurst ';
          await tester.enterText(editorFieldFinder, edited1);
          await tester.pump(const Duration(milliseconds: 50));
          expect(
            controller.sourceCode,
            equals(beforeBurst),
            reason:
                'Incremental keystroke must wait for 180 ms debounce before compiling',
          );
          final edited2 = '$edited1/';
          await tester.enterText(editorFieldFinder, edited2);
          await tester.pump(const Duration(milliseconds: 100));
          expect(controller.sourceCode, equals(beforeBurst));
          await tester.pump(const Duration(milliseconds: 100));
          expect(controller.sourceCode, equals(edited2));
        },
      );
    },
  );

  group('M39.10 Pillar 4 — Streaming Cancellable AI Co-Producer & AgentTaskMode', () {
    testWidgets(
      'AiCoProducerDrawer selects AgentTaskMode, renders live streaming tokens/tool pills, and dispatches /api/agent/cancel on Stop',
      (WidgetTester tester) async {
        tester.view.physicalSize = const Size(1280, 900);
        tester.view.devicePixelRatio = 1.0;
        addTearDown(() {
          tester.view.resetPhysicalSize();
          tester.view.resetDevicePixelRatio();
        });

        const script = 'bpm: 124\nlead = PolySynth()\n';
        final controller = _makeController(script: script);
        addTearDown(controller.dispose);

        final streamController = StreamController<ServerEnvelopeAgentStream>();
        addTearDown(() => streamController.close());

        Map<String, dynamic>? capturedChatReq;
        Map<String, dynamic>? capturedCancelReq;

        controller.setAgentStreamingTransports(
          streamTransport: (Map<String, dynamic> req) {
            capturedChatReq = req;
            return streamController.stream;
          },
          cancelTransport: (Map<String, dynamic> cancelReq) async {
            capturedCancelReq = cancelReq;
            return true;
          },
        );

        await tester.pumpWidget(
          MaterialApp(
            home: Scaffold(body: AiCoProducerDrawer(controller: controller)),
          ),
        );
        await tester.pumpAndSettle();

        // 1. Select AgentTaskMode (`Mix & Master`) via selector pills
        expect(
          find.byKey(const Key('agent_task_mode_selector')),
          findsOneWidget,
        );
        await tester.tap(
          find.byKey(const Key('agent_task_mode_pill_MixMaster')),
        );
        await tester.pump();
        expect(controller.agentTaskMode, equals(AgentTaskMode.mixMaster));

        // 2. Submit a prompt and stream live token + tool-call deltas
        await tester.enterText(
          find.byKey(AppConstants.coProducerPromptFieldKey),
          'Tighten low end and widen lead',
        );
        await tester.tap(find.byKey(AppConstants.coProducerSendButtonKey));
        await tester.pump();

        expect(capturedChatReq, isNotNull);
        expect(capturedChatReq!['mode'], equals('MixMaster'));
        expect(capturedChatReq!['request_id'], isA<String>());
        final activeReqId = capturedChatReq!['request_id'] as String;

        streamController.add(
          ServerEnvelopeAgentStream(
            requestId: activeReqId,
            chunk:
                '{"kind":"tool_call","tool_name":"get_arrangement_and_mix_summary","arguments_json":"{}","output_summary":"running"}',
            isDone: false,
          ),
        );
        streamController.add(
          ServerEnvelopeAgentStream(
            requestId: activeReqId,
            chunk: 'Applying high-pass at 30Hz ',
            isDone: false,
          ),
        );
        streamController.add(
          ServerEnvelopeAgentStream(
            requestId: activeReqId,
            chunk: 'and widening stereo bus.',
            isDone: false,
          ),
        );
        await tester.pump();

        expect(
          find.byKey(const Key('agent_streaming_turn_card')),
          findsOneWidget,
        );
        expect(
          find.byKey(
            const Key(
              'agent_streaming_tool_pill_get_arrangement_and_mix_summary',
            ),
          ),
          findsOneWidget,
        );
        expect(
          find.textContaining(
            'Applying high-pass at 30Hz and widening stereo bus.',
          ),
          findsOneWidget,
        );

        // 3. Tap Stop button -> immediately cancels stream AND dispatches /api/agent/cancel!
        final stopBtn = find.byKey(const Key('agent_stop_turn_button'));
        expect(stopBtn, findsOneWidget);
        await tester.tap(stopBtn);
        await tester.pumpAndSettle();

        expect(controller.agentBusy, isFalse);
        expect(controller.aiChat.isStreamingTurn, isFalse);
        expect(capturedCancelReq, isNotNull);
        expect(capturedCancelReq!['request_id'], equals(activeReqId));
        expect(controller.dispatchedAgentCancelRequests, isNotEmpty);
        // Cancelled turn must never mutate main.tona
        expect(controller.sourceCode, equals(script));
      },
    );
  });

  group(
    'M39.10 Remediation — Live Editor OT Queue & Rust SSOT Hover / Go-to-Def / OT Parity',
    () {
      testWidgets(
        'live editor edits in an active WS collab session flow through submitLocalCollabEditWithOt and rebase cleanly, and Web WASM queries Rust SSOT for hover/def/OT',
        (WidgetTester tester) async {
          tester.view.physicalSize = const Size(1280, 860);
          tester.view.devicePixelRatio = 1.0;
          addTearDown(() {
            tester.view.resetPhysicalSize();
            tester.view.resetDevicePixelRatio();
          });

          final sentEvents = <String>[];
          final streamCtrl = StreamController<Object?>.broadcast();
          addTearDown(() => streamCtrl.close());
          final transport = _M3910StubWebTransport(streamCtrl, sentEvents);
          final webBridge = StudioBridgeWeb(
            transport: transport,
            projectId: 'm39_10_ssot',
          );
          const script =
              'bpm: 120\nlead = PolySynth(cutoff: 1200hz)\n#drop 2bars {\n  lead [C4 E4 G4]\n}\nsong {\n  #drop x2\n}\n';
          final bridge = TonaRustBridge.open(
            explicitLibraryPath: '/nonexistent/libtonalang_missing.so',
            serverBaseUrl: 'http://127.0.0.1:1',
          );
          final controller = TonaStudioController(
            bridge: bridge,
            webBridge: webBridge,
            initialScript: script,
            initialIsPlaying: false,
            webAudioDriver: _SilentWebAudioDriver(),
          );
          addTearDown(controller.dispose);

          await tester.pumpWidget(
            MaterialApp(
              home: Scaffold(
                body: SizedBox(
                  width: 920.0,
                  height: 700.0,
                  child: TonaCodeEditorPanel(controller: controller),
                ),
              ),
            ),
          );
          await tester.pumpAndSettle();

          // 1. Connect collab WS session and edit inside the mounted editor -> populates unackedLocalCollabEdits via submitLocalCollabEditWithOt!
          controller.connectSessionWebSocket('room_live_ot');
          expect(controller.isWsSessionConnected, isTrue);
          controller.updateActiveFileSourceCode(
            script.replaceFirst('1200hz', '2400hz'),
            quantized: false,
          );
          expect(controller.unackedLocalCollabEdits, hasLength(1));
          expect(
            controller.unackedLocalCollabEdits.single.replacementText,
            contains('24'),
          );

          // 2. Web WASM Rust SSOT hover + Go-to-Definition + OT rebase all dispatch to webBridge!
          final editorFieldFinder = find.byKey(
            AppConstants.codeEditorTextFieldKey,
          );
          final editorCtx = tester.element(editorFieldFinder);
          final cutoffOffset = controller.sourceCode.indexOf('cutoff');
          await TonaCodeEditorPanel.triggerHoverAtOffset(
            editorCtx,
            cutoffOffset + 1,
          );
          await tester.pump();
          expect(sentEvents, contains('get_hover_info'));
          expect(find.textContaining('WASM SSOT Range'), findsOneWidget);

          final dropOffset = controller.sourceCode.lastIndexOf('#drop');
          final jumped =
              await TonaCodeEditorPanel.triggerGoToDefinitionAtOffsetAsync(
                editorCtx,
                dropOffset + 2,
              );
          await tester.pump();
          expect(jumped, isTrue);
          expect(sentEvents, contains('get_definition_span'));
          expect(controller.activeLineNumber, equals(3));

          final rebased = await controller
              .reconcileIncomingRemoteCollabEditAsync(
                remoteSource: '// remote\n$script',
                relativePath: 'main.tona',
                remoteRevision: 2,
                remoteAuthorPeerId: 'peer_remote',
                remoteStartByte: 0,
                remoteEndByte: 0,
                remoteReplacementByteLen: 10,
                localCursorByte: 12,
              );
          expect(sentEvents, contains('rebase_client_pending_edits'));
          expect(rebased.composedSource, contains('// remote'));
        },
      );

      testWidgets(
        'Native FFI routes hover, Go-to-Definition, and client OT rebasing directly through Rust SSOT',
        (WidgetTester tester) async {
          tester.view.physicalSize = const Size(1280, 860);
          tester.view.devicePixelRatio = 1.0;
          addTearDown(() {
            tester.view.resetPhysicalSize();
            tester.view.resetDevicePixelRatio();
          });

          final tempDir = Directory(
            '${Directory.systemTemp.path}/tona_m39_10_ffi_${DateTime.now().microsecondsSinceEpoch}',
          )..createSync(recursive: true);
          addTearDown(() {
            if (tempDir.existsSync()) tempDir.deleteSync(recursive: true);
          });

          const script =
              'bpm: 128\nlead = PolySynth(cutoff: 1200hz)\n\n#drop 2bars {\n  lead [C4 E4 G4]\n}\n\nsong {\n  #drop x2\n}\n';
          final nativeBridge = TonaRustBridge.open(
            storageDirPath: tempDir.path,
          );
          final controller = TonaStudioController(
            bridge: nativeBridge,
            initialScript: script,
            initialIsPlaying: false,
            webAudioDriver: _SilentWebAudioDriver(),
          );
          addTearDown(controller.dispose);
          expect(nativeBridge.isNativeFfiBound, isTrue);

          await tester.pumpWidget(
            MaterialApp(
              home: Scaffold(
                body: SizedBox(
                  width: 920.0,
                  height: 700.0,
                  child: TonaCodeEditorPanel(controller: controller),
                ),
              ),
            ),
          );
          await tester.pumpAndSettle();

          final editorFieldFinder = find.byKey(
            AppConstants.codeEditorTextFieldKey,
          );
          final editorCtx = tester.element(editorFieldFinder);

          // 1. Native FFI Rust SSOT Go-to-Definition on `#drop` jumps to line 4
          final dropOffset = controller.sourceCode.lastIndexOf('#drop');
          final jumped = TonaCodeEditorPanel.triggerGoToDefinitionAtOffset(
            editorCtx,
            dropOffset + 2,
          );
          expect(jumped, isTrue);
          expect(controller.activeLineNumber, equals(4));

          // 2. Native FFI Rust SSOT Hover on `cutoff` returns Rust Range docs
          final cutoffOffset = controller.sourceCode.indexOf('cutoff');
          await TonaCodeEditorPanel.triggerHoverAtOffset(
            editorCtx,
            cutoffOffset + 1,
          );
          await tester.pump();
          expect(
            find.byKey(const Key('editor_hover_tooltip_card')),
            findsOneWidget,
          );
          expect(find.textContaining('20..20000'), findsOneWidget);

          // 3. Native FFI Rust SSOT OT rebase preserves unacked local edit against remote prepend
          const base = 'bpm: 120\nlead = Saw()\n';
          controller.loadScript(base);
          controller.submitLocalCollabEditWithOt(
            oldSource: base,
            newSource: 'bpm: 120\nlead = PolySynth()\n',
            relativePath: 'main.tona',
            baseRevision: 1,
            opId: 'ffi_op_1',
          );
          final rebased = controller.reconcileIncomingRemoteCollabEdit(
            remoteSource: '// sync\n$base',
            relativePath: 'main.tona',
            remoteRevision: 2,
            remoteAuthorPeerId: 'peer_remote',
            remoteStartByte: 0,
            remoteEndByte: 0,
            remoteReplacementByteLen: 8,
            localCursorByte: base.indexOf('Saw') + 9,
          );
          expect(
            rebased.composedSource,
            equals('// sync\nbpm: 120\nlead = PolySynth()\n'),
          );
        },
      );
    },
  );
}

class _M3910StubWebTransport implements WebWorkerTransport {
  _M3910StubWebTransport(this._controller, this.sentEvents);
  final StreamController<Object?> _controller;
  final List<String> sentEvents;

  @override
  Stream<Object?> get onMessage => _controller.stream;

  @override
  void postMessage(Object message) {
    if (message is! Map<Object?, Object?>) return;
    final type = message['type']?.toString();
    if (type == 'init') {
      scheduleMicrotask(() {
        _controller.add(<String, Object?>{
          'type': 'wasm_ready',
          'projectId': message['projectId'] ?? 'default_project',
          'hasWasm': true,
          'hasEnvelopeHandler': true,
        });
      });
      return;
    }
    if (type != 'bridge_command') return;
    final reqId = message['requestId']?.toString() ?? '';
    final reqRaw = message['request'];
    final req =
        reqRaw is Map<Object?, Object?> ? reqRaw : const <Object?, Object?>{};
    final evRaw = req['event'];
    final ev =
        evRaw is Map<Object?, Object?> ? evRaw : const <Object?, Object?>{};
    final kind = ev['event_kind']?.toString() ?? '';
    if (kind.isNotEmpty) sentEvents.add(kind);
    scheduleMicrotask(() {
      if (kind == 'get_hover_info') {
        _controller.add(<String, Object?>{
          'type': 'bridge_response',
          'requestId': reqId,
          'response': <String, Object?>{
            'status': 'hover_info',
            'found': true,
            'line': ev['line'] ?? 2,
            'column': ev['column'] ?? 1,
            'title': 'PolySynth.cutoff',
            'contents': 'WASM SSOT Range: 20..20000 Hz',
            'detail': '20..20000 Hz',
          },
        });
      } else if (kind == 'get_definition_span') {
        final src = ev['source']?.toString() ?? '';
        final idx = src.indexOf('#drop');
        _controller.add(<String, Object?>{
          'type': 'bridge_response',
          'requestId': reqId,
          'response': <String, Object?>{
            'status': 'definition_span',
            'found': true,
            'definition': <String, Object?>{
              'symbol': '#drop',
              'kind': 'section',
              'line': 3,
              'column': 1,
              'start_byte': idx >= 0 ? idx : 0,
              'end_byte': (idx >= 0 ? idx : 0) + 5,
              'preview': '#drop 2bars {',
            },
          },
        });
      } else if (kind == 'rebase_client_pending_edits') {
        _controller.add(<String, Object?>{
          'type': 'bridge_response',
          'requestId': reqId,
          'response': <String, Object?>{
            'status': 'rebased_client_edits',
            'outcome': <String, Object?>{
              'rebased_cursor_byte': 22,
              'rebased_pending_edits': const <Object?>[],
              'acked_op_ids': const <String>[],
              'composed_source': ev['remote_source']?.toString() ?? '',
            },
          },
        });
      } else {
        _controller.add(<String, Object?>{
          'type': 'bridge_response',
          'requestId': reqId,
          'response': <String, Object?>{'status': 'ok'},
        });
      }
    });
  }

  @override
  void terminate() {
    _controller.close();
  }
}
