import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:tona/main.dart';
import 'package:tona/src/core/bridge/web_audio/web_audio_driver.dart';
import 'package:tona/src/core/protocol/studio_protocol.g.dart';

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

const String _kCanonicalStarterScript = '''
bpm: 126
root: C2
scale: #minor

section #intro 2.bars {
    kick [X _ _ _  X _ _ _  X _ _ _  X _ _ _]
    bass [C2 _ Eb2 G2  C2 _ Eb2 G2]
}

song {
    #intro x2
}
''';

void main() {
  group('M7.1 — No Fake Regex or String-Template AI Generators (Gate R)', () {
    test(
      'Submitting agent prompts when LLM endpoint is unreachable or unconfigured surfaces diagnostic error and leaves main.tona 100% untouched',
      () async {
        final bridge = TonaRustBridge.open(
          explicitLibraryPath: '/nonexistent/libtonalang_missing.so',
          serverBaseUrl: 'http://127.0.0.1:1',
        );
        final controller = TonaStudioController(
          bridge: bridge,
          initialScript: _kCanonicalStarterScript,
          initialIsPlaying: false,
          webAudioDriver: _SilentWebAudioDriver(),
        );
        addTearDown(controller.dispose);

        expect(controller.sourceCode, equals(_kCanonicalStarterScript));

        // Test prompts that historically triggered fake regex/keyword templates ("acid", "reverb", EQ).
        final prompts = <String>[
          'add acid 303 squelch to bass',
          'add lush reverb tail on synth',
          'cut 250Hz mud with peaking EQ',
        ];

        for (final prompt in prompts) {
          final result = await controller.submitAgentPromptVerified(
            prompt,
            mode: AgentTaskMode.soundDesign,
            transportOverride: (Map<String, dynamic> req) async {
              expect(req['cmd'], equals('run_co_producer_agent'));
              expect(req['prompt'], equals(prompt));
              return <String, dynamic>{
                'status': 'agent_reply',
                'mode': 'SoundDesign',
                'agent_status': 'error',
                'reply':
                    'No AI proxy models discovered from env or http://127.0.0.1:8658/v1/models',
                'proposed_code': _kCanonicalStarterScript,
                'tool_trace': const <Map<String, dynamic>>[],
                'model': 'agy-bridge (ERROR)',
              };
            },
          );

          expect(result.isError, isTrue);
          expect(result.diagnosticError, isNotNull);
          expect(
            result.diagnosticError,
            contains('No AI proxy models discovered'),
          );
          expect(result.hasVerifiedPatch, isFalse);
          expect(result.turn.proposedCode, isNull);
          expect(result.proposedPatches, isEmpty);
          expect(controller.saveState, isA<SaveStateError>());

          // Gate R: main.tona (_sourceCode) must remain 100% byte-for-byte identical.
          expect(controller.sourceCode, equals(_kCanonicalStarterScript));
          expect(controller.sourceCode.contains('// @agent'), isFalse);
          expect(
            controller.sourceCode.contains('Applied Co-Producer suggestion'),
            isFalse,
          );
          expect(controller.sourceCode.contains('Filter {'), isFalse);
          expect(controller.sourceCode.contains('peaking_eq'), isFalse);
          expect(controller.sourceCode.contains('clap.euclid'), isFalse);
        }

        // Also verify transport-level HTTP failure when offline.
        final offlineResult = await controller.submitAgentPromptVerified(
          'add sub bass in #drop',
          transportOverride:
              (Map<String, dynamic> _) async => <String, dynamic>{
                'status': 'error',
                'message':
                    'HTTP bridge transport error: Connection refused (127.0.0.1:1)',
              },
        );
        expect(offlineResult.isError, isTrue);
        expect(
          offlineResult.diagnosticError,
          contains('HTTP bridge transport error'),
        );
        expect(offlineResult.turn.proposedCode, isNull);
        expect(controller.sourceCode, equals(_kCanonicalStarterScript));
      },
    );

    test(
      'Valid agent_reply and ProposedAgentPatch responses from Rust bridge are parsed without triggering any fallback mutator',
      () async {
        final bridge = TonaRustBridge.open(
          explicitLibraryPath: '/nonexistent/libtonalang_missing.so',
          serverBaseUrl: 'http://127.0.0.1:1',
        );
        final controller = TonaStudioController(
          bridge: bridge,
          initialScript: _kCanonicalStarterScript,
          initialIsPlaying: false,
          webAudioDriver: _SilentWebAudioDriver(),
        );
        addTearDown(controller.dispose);

        const proposedFormatted = '''
bpm: 126
root: C2
scale: #minor

section #intro 2.bars {
    kick [X _ _ _  X _ _ _  X _ _ _  X _ _ _]
    bass [C2 _ Eb2 G2  C2 _ Eb2 G2]
    sub [C1 _ _ _  C1 _ _ _]
}

song {
    #intro x2
}
''';

        const unifiedDiff = '''
--- a/main.tona
+++ b/main.tona
@@ -7,2 +7,3 @@
     kick [X _ _ _  X _ _ _  X _ _ _  X _ _ _]
     bass [C2 _ Eb2 G2  C2 _ Eb2 G2]
+    sub [C1 _ _ _  C1 _ _ _]
 }
''';

        final result = await controller.submitAgentPromptVerified(
          'Add warm sub bass playing root notes in #intro',
          mode: AgentTaskMode.compose,
          transportOverride:
              (Map<String, dynamic> _) async => <String, dynamic>{
                'status': 'agent_reply',
                'mode': 'Compose',
                'agent_status': 'ok',
                'agent_reply':
                    'Added a root-locked C1 sub bass line in #intro and verified headroom.',
                'model': 'tona-studio-model-v1',
                'tool_trace': <Map<String, dynamic>>[
                  <String, dynamic>{
                    'tool_name': 'get_arrangement_and_mix_summary',
                    'arguments_json': '{}',
                    'output_summary': '2 tracks, 1 section',
                  },
                  <String, dynamic>{
                    'tool_name': 'propose_workspace_edit',
                    'arguments_json': '{"path":"main.tona","base_rev":1}',
                    'output_summary':
                        'main.tona rev=1 peak=-6.2dBFS lufs=-14.1',
                  },
                ],
                'proposed_patches': <Map<String, dynamic>>[
                  <String, dynamic>{
                    'path': 'main.tona',
                    'base_rev': 1,
                    'start_line': 5,
                    'end_line': 9,
                    'explanation': 'Add C1 sub bass pattern in #intro',
                    'original_source': _kCanonicalStarterScript,
                    'formatted_source': proposedFormatted,
                    'unified_diff': unifiedDiff,
                    'peak_dbfs': -6.2,
                    'lufs': -14.1,
                    'event_count': 12,
                    'diagnostics': const <Map<String, dynamic>>[],
                  },
                ],
              },
        );

        expect(result.isError, isFalse);
        expect(result.diagnosticError, isNull);
        expect(result.hasVerifiedPatch, isTrue);
        expect(
          result.turn.reply,
          equals(
            'Added a root-locked C1 sub bass line in #intro and verified headroom.',
          ),
        );
        expect(result.turn.model, equals('tona-studio-model-v1'));
        expect(result.turn.toolTrace, hasLength(2));
        expect(
          result.turn.toolTrace.first.toolName,
          equals('get_arrangement_and_mix_summary'),
        );
        expect(result.proposedPatches, hasLength(1));

        final patch = result.proposedPatches.single;
        expect(patch.path, equals('main.tona'));
        expect(patch.baseRev, equals(1));
        expect(patch.peakDbfs, closeTo(-6.2, 1e-6));
        expect(patch.lufs, closeTo(-14.1, 1e-6));
        expect(patch.eventCount, equals(12));
        expect(patch.unifiedDiff, contains('+    sub [C1 _ _ _  C1 _ _ _]'));
        expect(result.turn.proposedCode, equals(proposedFormatted));

        // Staged patch must NOT overwrite main.tona until explicitly applied by user.
        expect(controller.sourceCode, equals(_kCanonicalStarterScript));
      },
    );

    testWidgets(
      'AiCoProducerDrawer dispatches prompts over Rust AST bridge and surfaces error without regex string replacements',
      (WidgetTester tester) async {
        tester.view.physicalSize = const Size(1280, 1000);
        tester.view.devicePixelRatio = 1.0;
        addTearDown(() {
          tester.view.resetPhysicalSize();
          tester.view.resetDevicePixelRatio();
        });

        final bridge = TonaRustBridge.open(
          explicitLibraryPath: '/nonexistent/libtonalang_missing.so',
          serverBaseUrl: 'http://127.0.0.1:1',
        );
        final controller = TonaStudioController(
          bridge: bridge,
          initialScript: _kCanonicalStarterScript,
          initialIsPlaying: false,
          webAudioDriver: _SilentWebAudioDriver(),
        );
        addTearDown(controller.dispose);

        // 1. Mount AiCoProducerDrawer
        await tester.pumpWidget(
          MaterialApp(
            theme: ThemeData(splashFactory: InkRipple.splashFactory),
            home: Scaffold(body: AiCoProducerDrawer(controller: controller)),
          ),
        );
        await tester.pumpAndSettle();

        expect(find.byType(AiCoProducerDrawer), findsOneWidget);
        expect(find.byKey(const Key('co_producer_ready_card')), findsOneWidget);
        expect(
          find.byKey(AppConstants.coProducerPromptFieldKey),
          findsOneWidget,
        );
        expect(
          find.byKey(AppConstants.coProducerSendButtonKey),
          findsOneWidget,
        );

        // 2. Verify fake regex slider names ('Complexity', 'Darkness') do not exist.
        expect(find.text('Complexity'), findsNothing);
        expect(find.text('Darkness'), findsNothing);

        // 3. Enter custom prompt in AiCoProducerDrawer and submit when bridge is offline
        const promptText = 'tighten offbeat syncopation on bass';
        await tester.enterText(
          find.byKey(AppConstants.coProducerPromptFieldKey),
          promptText,
        );
        await tester.tap(find.byKey(AppConstants.coProducerSendButtonKey));
        await tester.pumpAndSettle();

        expect(controller.agentHistory, isNotEmpty);
        expect(controller.agentHistory.first.isError, isTrue);
        expect(controller.saveState.isError, isTrue);
        expect(controller.sourceCode, equals(_kCanonicalStarterScript));
        expect(controller.sourceCode.contains('clap.euclid'), isFalse);
      },
    );

    test(
      'Agent prompt submission uses authentic streaming / tool execution envelopes and rejects synthetic mock replies',
      () async {
        final bridge = TonaRustBridge.open(
          explicitLibraryPath: '/nonexistent/libtonalang_missing.so',
          serverBaseUrl: 'http://127.0.0.1:1',
        );
        final controller = TonaStudioController(
          bridge: bridge,
          initialScript: _kCanonicalStarterScript,
          initialIsPlaying: false,
          webAudioDriver: _SilentWebAudioDriver(),
        );
        addTearDown(controller.dispose);

        // 1. Verify authentic streaming ServerEnvelopeAgentStream contract
        final streamJson = <String, Object?>{
          'agent_stream': <String, Object?>{
            'request_id': 'req_stream_authenticity_check',
            'chunk': 'Analyzing arrangement: found kick and bass tracks.',
            'is_done': false,
            'error': null,
          },
        };
        final envelope = ServerEnvelope.fromJson(streamJson);
        expect(envelope, isA<ServerEnvelopeAgentStream>());
        final agentStream = envelope as ServerEnvelopeAgentStream;
        expect(agentStream.requestId, equals('req_stream_authenticity_check'));
        expect(agentStream.chunk, contains('Analyzing arrangement'));
        expect(agentStream.isDone, isFalse);
        expect(agentStream.error, isNull);

        // 2. Reject synthetic mock replies with canned regex strings
        const syntheticMockPayload = <String, dynamic>{
          'status': 'error',
          'error':
              'Synthetic mock generator rejected: authentic agy-bridge required',
          'reply': 'Applied Co-Producer suggestion: acid filter sweep',
          'proposed_code': '// @agent fake mock\nbass [C1 _ _ _]',
        };

        final rejected = await controller.submitAgentPromptVerified(
          'add acid 303 squelch to bass',
          transportOverride:
              (Map<String, dynamic> _) async => syntheticMockPayload,
        );

        expect(rejected.isError, isTrue);
        expect(
          rejected.diagnosticError,
          contains('Synthetic mock generator rejected'),
        );
        expect(rejected.turn.proposedCode, isNull);
        expect(rejected.proposedPatches, isEmpty);
        expect(controller.sourceCode, equals(_kCanonicalStarterScript));
        expect(controller.sourceCode.contains('acid filter sweep'), isFalse);
        expect(controller.sourceCode.contains('fake mock'), isFalse);

        // 3. Authentic tool execution trace parsing
        const authenticToolTracePayload = <String, dynamic>{
          'status': 'agent_reply',
          'mode': 'Compose',
          'agent_status': 'ok',
          'agent_reply':
              'Evaluated track context using agy-bridge tool registry.',
          'model': 'tona-studio-model-v1',
          'tool_trace': <Map<String, dynamic>>[
            <String, dynamic>{
              'tool_name': 'list_workspace_files',
              'arguments_json': '{}',
              'output_summary': 'main.tona (92 lines)',
            },
            <String, dynamic>{
              'tool_name': 'query_module_registry',
              'arguments_json': '{"category":"filter"}',
              'output_summary': 'lpf, hpf, bpf',
            },
          ],
        };

        final authentic = await controller.submitAgentPromptVerified(
          'show available filters',
          transportOverride:
              (Map<String, dynamic> _) async => authenticToolTracePayload,
        );

        expect(authentic.isError, isFalse);
        expect(authentic.diagnosticError, isNull);
        expect(authentic.turn.toolTrace, hasLength(2));
        expect(
          authentic.turn.toolTrace[0].toolName,
          equals('list_workspace_files'),
        );
        expect(
          authentic.turn.toolTrace[1].toolName,
          equals('query_module_registry'),
        );
        expect(
          authentic.turn.reply,
          contains('Evaluated track context using agy-bridge'),
        );
        expect(controller.sourceCode, equals(_kCanonicalStarterScript));
      },
    );
  });
}
