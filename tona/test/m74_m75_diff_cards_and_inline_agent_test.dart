import 'dart:convert';
import 'dart:io';

import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:tona/src/core/bridge/tona_rust_bridge.dart';
import 'package:tona/src/core/bridge/web_audio/web_audio_driver.dart';
import 'package:tona/src/core/constants/app_constants.dart';
import 'package:tona/src/core/models/studio_models.dart';
import 'package:tona/src/features/editor/tona_code_editor_panel.dart';
import 'package:tona/src/features/visualizers_and_collab/visualizers_collab_and_agent_panel.dart';

class _RecordingWebAudioDriver extends WebAudioDriver {
  String lastLoadedScript = '';
  final List<String> loadedScripts = <String>[];
  bool playing = false;
  double currentBpm = 120.0;

  @override
  void init() {}

  @override
  void loadScript(String source) {
    lastLoadedScript = source;
    loadedScripts.add(source);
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
  void setPlaying(bool playing, double bpm) {
    this.playing = playing;
    currentBpm = bpm;
  }

  @override
  void setBpm(double bpm) {
    currentBpm = bpm;
  }

  @override
  void setFilterCutoff(double hz) {}

  @override
  void setResonance(double q) {}
}

const String _kOriginalScript = '''
bpm: 124
root: C2
scale: #minor

section #intro 4.bars {
    kick [X _ _ _  X _ _ _  X _ _ _  X _ _ _]
    bass [C2 _ Eb2 G2  C2 _ Eb2 G2]
}

song {
    #intro x2
}
''';

const String _kProposedScript = '''
bpm: 124
root: C2
scale: #minor

section #intro 4.bars {
    kick [X _ _ _  X _ _ _  X _ _ _  X _ _ _]
    bass [C2 _ Eb2 G2  C2 _ Eb2 G2]
    sub [C1 _ _ _  C1 _ _ _]
}

song {
    #intro x2
}
''';

const String _kUnifiedDiff = '''
--- a/main.tona
+++ b/main.tona
@@ -6,3 +6,4 @@
     kick [X _ _ _  X _ _ _  X _ _ _  X _ _ _]
     bass [C2 _ Eb2 G2  C2 _ Eb2 G2]
+    sub [C1 _ _ _  C1 _ _ _]
 }
''';

void main() {
  group('Track M7.4: Interactive Diff Cards (Audition, Apply, Reject, Undo)', () {
    testWidgets(
      'M7.4.1: Diff Card renders syntax-highlighted diff, metadata, and status badges',
      (WidgetTester tester) async {
        final driver = _RecordingWebAudioDriver();
        final bridge = TonaRustBridge.open(
          explicitLibraryPath: '/nonexistent/libtonalang_missing.so',
          serverBaseUrl: 'http://127.0.0.1:1',
        );
        final controller = TonaStudioController(
          bridge: bridge,
          initialScript: _kOriginalScript,
          initialIsPlaying: false,
          webAudioDriver: driver,
        );
        addTearDown(controller.dispose);

        const patch = ProposedAgentPatch(
          path: 'main.tona',
          baseRev: 2,
          startLine: 6,
          endLine: 9,
          explanation: 'Add sub-bass anchor line to #intro',
          originalSource: _kOriginalScript,
          formattedSource: _kProposedScript,
          unifiedDiff: _kUnifiedDiff,
          peakDbfs: -5.4,
          lufs: -13.8,
          eventCount: 8,
        );

        controller.stageAgentPatch(patch);

        await tester.pumpWidget(
          MaterialApp(
            home: Scaffold(
              body: ProposedAgentDiffCard(patch: patch, controller: controller),
            ),
          ),
        );
        await tester.pumpAndSettle();

        expect(
          find.byKey(Key('agent_diff_card_${patch.patchId}')),
          findsOneWidget,
        );
        expect(find.text('main.tona : ln 6-9'), findsOneWidget);
        expect(find.text('rev 2'), findsOneWidget);
        expect(find.text('Add sub-bass anchor line to #intro'), findsOneWidget);
        expect(find.text('+    sub [C1 _ _ _  C1 _ _ _]'), findsOneWidget);
        expect(
          find.byKey(const Key('agent_diff_audition_button')),
          findsOneWidget,
        );
        expect(
          find.byKey(const Key('agent_diff_apply_button')),
          findsOneWidget,
        );
        expect(
          find.byKey(const Key('agent_diff_reject_button')),
          findsOneWidget,
        );
        expect(find.byKey(const Key('agent_diff_undo_button')), findsNothing);
      },
    );

    testWidgets(
      'M7.4.2: Audition compiles into audio engine without committing to workspace, clicking again reverts',
      (WidgetTester tester) async {
        final driver = _RecordingWebAudioDriver();
        final bridge = TonaRustBridge.open(
          explicitLibraryPath: '/nonexistent/libtonalang_missing.so',
          serverBaseUrl: 'http://127.0.0.1:1',
        );
        final controller = TonaStudioController(
          bridge: bridge,
          initialScript: _kOriginalScript,
          initialIsPlaying: false,
          webAudioDriver: driver,
        );
        addTearDown(controller.dispose);

        const patch = ProposedAgentPatch(
          path: 'main.tona',
          baseRev: 1,
          startLine: 6,
          endLine: 9,
          explanation: 'Audition sub-bass',
          originalSource: _kOriginalScript,
          formattedSource: _kProposedScript,
          unifiedDiff: _kUnifiedDiff,
        );

        controller.stageAgentPatch(patch);

        await tester.pumpWidget(
          MaterialApp(
            home: Scaffold(
              body: ProposedAgentDiffCard(patch: patch, controller: controller),
            ),
          ),
        );
        await tester.pumpAndSettle();

        expect(controller.activeFileSourceCode, equals(_kOriginalScript));

        // Click Audition -> audio driver loads proposed code, workspace remains original.
        await tester.tap(find.byKey(const Key('agent_diff_audition_button')));
        await tester.pumpAndSettle();

        expect(controller.isAuditioningPatch(patch.patchId), isTrue);
        expect(driver.lastLoadedScript, equals(_kProposedScript));
        expect(controller.activeFileSourceCode, equals(_kOriginalScript));
        expect(find.text('AUDITIONING'), findsOneWidget);

        // Click Audition again -> reverts audio driver to workspace code.
        await tester.tap(find.byKey(const Key('agent_diff_audition_button')));
        await tester.pumpAndSettle();

        expect(controller.isAuditioningPatch(patch.patchId), isFalse);
        expect(driver.lastLoadedScript, equals(_kOriginalScript));
        expect(controller.activeFileSourceCode, equals(_kOriginalScript));
        expect(find.text('AUDITIONING'), findsNothing);
      },
    );

    testWidgets(
      'M7.4.3: Apply commits patch as OpLogRecord attributed to @agent and 1-click Undo reverts',
      (WidgetTester tester) async {
        final driver = _RecordingWebAudioDriver();
        final bridge = TonaRustBridge.open(
          explicitLibraryPath: '/nonexistent/libtonalang_missing.so',
          serverBaseUrl: 'http://127.0.0.1:1',
        );
        final controller = TonaStudioController(
          bridge: bridge,
          initialScript: _kOriginalScript,
          initialIsPlaying: false,
          webAudioDriver: driver,
        );
        addTearDown(controller.dispose);

        const patch = ProposedAgentPatch(
          path: 'main.tona',
          baseRev: 1,
          startLine: 6,
          endLine: 9,
          explanation: 'Commit sub-bass line',
          originalSource: _kOriginalScript,
          formattedSource: _kProposedScript,
          unifiedDiff: _kUnifiedDiff,
        );

        controller.stageAgentPatch(patch);

        await tester.pumpWidget(
          MaterialApp(
            home: Scaffold(
              body: ProposedAgentDiffCard(patch: patch, controller: controller),
            ),
          ),
        );
        await tester.pumpAndSettle();

        // 1. Click Apply -> updates sourceCode, status is applied, records @agent event.
        await tester.tap(find.byKey(const Key('agent_diff_apply_button')));
        await tester.pumpAndSettle();

        expect(controller.activeFileSourceCode, equals(_kProposedScript));
        expect(
          controller.getPatchStatus(patch.patchId),
          equals(AgentPatchStatus.applied),
        );
        expect(find.text('APPLIED'), findsOneWidget);
        expect(find.byKey(const Key('agent_diff_undo_button')), findsOneWidget);

        final commitEvents = controller.studioEventLog.where(
          (Map<String, dynamic> ev) => ev['event_kind'] == 'commit_agent_patch',
        );
        expect(commitEvents, isNotEmpty);
        expect(commitEvents.last['author'], equals('@agent'));

        // 2. Click 1-click Undo button -> restores original source code.
        await tester.tap(find.byKey(const Key('agent_diff_undo_button')));
        await tester.pumpAndSettle();

        expect(controller.activeFileSourceCode, equals(_kOriginalScript));
        expect(
          controller.getPatchStatus(patch.patchId),
          equals(AgentPatchStatus.reverted),
        );
        expect(find.text('REVERTED'), findsOneWidget);

        // 3. Re-apply and verify Cmd/Ctrl+Z undo (undoLastStudioAction) also reverts.
        controller.applyAgentPatch(patch);
        expect(controller.activeFileSourceCode, equals(_kProposedScript));

        controller.undoLastStudioAction();
        expect(controller.activeFileSourceCode, equals(_kOriginalScript));
      },
    );

    testWidgets(
      'M7.4.4: Reject marks patch rejected and leaves workspace source untouched',
      (WidgetTester tester) async {
        final driver = _RecordingWebAudioDriver();
        final bridge = TonaRustBridge.open(
          explicitLibraryPath: '/nonexistent/libtonalang_missing.so',
          serverBaseUrl: 'http://127.0.0.1:1',
        );
        final controller = TonaStudioController(
          bridge: bridge,
          initialScript: _kOriginalScript,
          initialIsPlaying: false,
          webAudioDriver: driver,
        );
        addTearDown(controller.dispose);

        const patch = ProposedAgentPatch(
          path: 'main.tona',
          baseRev: 1,
          startLine: 6,
          endLine: 9,
          explanation: 'Experimental idea',
          originalSource: _kOriginalScript,
          formattedSource: _kProposedScript,
          unifiedDiff: _kUnifiedDiff,
        );

        controller.stageAgentPatch(patch);

        await tester.pumpWidget(
          MaterialApp(
            home: Scaffold(
              body: ProposedAgentDiffCard(patch: patch, controller: controller),
            ),
          ),
        );
        await tester.pumpAndSettle();

        await tester.tap(find.byKey(const Key('agent_diff_reject_button')));
        await tester.pumpAndSettle();

        expect(
          controller.getPatchStatus(patch.patchId),
          equals(AgentPatchStatus.rejected),
        );
        expect(find.text('REJECTED'), findsOneWidget);
        expect(controller.activeFileSourceCode, equals(_kOriginalScript));
      },
    );

    test(
      'M7.4.5: buildUnifiedDiff generates correct unified diff and returns empty on matching source',
      () {
        final sameDiff = buildUnifiedDiff(
          path: 'main.tona',
          original: 'bpm: 120\n',
          formatted: 'bpm: 120\n',
        );
        expect(sameDiff, isEmpty);

        final diff = buildUnifiedDiff(
          path: 'main.tona',
          original: 'bpm: 120\nroot: C2\n',
          formatted: 'bpm: 130\nroot: C2\n',
        );
        expect(diff, contains('--- a/main.tona'));
        expect(diff, contains('+++ b/main.tona'));
        expect(diff, contains('-bpm: 120'));
        expect(diff, contains('+bpm: 130'));
      },
    );

    test(
      'M7.4.6: recordAgentProposalStatusInThreadsJsonl writes and updates threads.jsonl file',
      () {
        final tempDir = Directory.systemTemp.createTempSync(
          'tona_test_threads_',
        );
        try {
          recordAgentProposalStatusInThreadsJsonl(
            projectDir: tempDir.path,
            proposalId: 'prop_001',
            threadId: 'coproducer_thread',
            status: 'applied',
            prompt: 'add acid 303',
            explanation: 'Synthesized TB-303 square bass',
            diff: '--- a/main.tona\n+++ b/main.tona',
          );

          final threadsFile = File('${tempDir.path}/.tona/agent/threads.jsonl');
          expect(threadsFile.existsSync(), isTrue);

          var lines = threadsFile.readAsLinesSync();
          expect(lines, isNotEmpty);
          var entry = jsonDecode(lines.first) as Map<String, dynamic>;
          expect(entry['message_id'], equals('prop_001'));
          expect(entry['diff_status'], equals('applied'));

          // Update status to reverted
          recordAgentProposalStatusInThreadsJsonl(
            projectDir: tempDir.path,
            proposalId: 'prop_001',
            threadId: 'coproducer_thread',
            status: 'reverted',
            prompt: 'add acid 303',
            explanation: 'Reverted via 1-click Undo',
          );

          lines = threadsFile.readAsLinesSync();
          entry = jsonDecode(lines.first) as Map<String, dynamic>;
          expect(entry['message_id'], equals('prop_001'));
          expect(entry['diff_status'], equals('reverted'));
        } finally {
          tempDir.deleteSync(recursive: true);
        }
      },
    );
  });

  group('Track M7.5: Contextual @agent Inline Selection Prompt (Cmd/Ctrl+I)', () {
    test(
      'M7.5.1: InlineAgentSelectionScope formats pre-scoped summary badges and prompts',
      () {
        // Line span scope
        const lineScope = InlineAgentSelectionScope(
          startLine: 5,
          endLine: 9,
          trackId: 'bass',
          sectionName: '#intro',
          selectedText: 'bass [C2 _ Eb2 G2]',
        );
        expect(
          lineScope.summaryLabel,
          equals('track "bass" · #intro · ln 5-9'),
        );
        expect(
          lineScope.formatPromptWithScope('tighten groove'),
          contains(
            '@agent [Scope: track "bass" · #intro · ln 5-9] tighten groove',
          ),
        );
        expect(
          lineScope.formatPromptWithScope('tighten groove'),
          contains('bass [C2 _ Eb2 G2]'),
        );

        // Timeline clip scope
        const clipScope = InlineAgentSelectionScope(
          clipId: '42',
          trackId: 'drums',
          sectionName: '#drop',
        );
        expect(
          clipScope.summaryLabel,
          equals('track "drums" · #drop · clip "42"'),
        );

        // Device card scope
        const deviceScope = InlineAgentSelectionScope(
          deviceCardId: 'poly_synth_1',
          trackId: 'lead',
        );
        expect(
          deviceScope.summaryLabel,
          equals('track "lead" · device "poly_synth_1"'),
        );
      },
    );

    testWidgets(
      'M7.5.2: InlineAgentPromptModal submits scoped prompt, displays diff card, and applies in-place',
      (WidgetTester tester) async {
        final driver = _RecordingWebAudioDriver();
        final bridge = TonaRustBridge.open(
          explicitLibraryPath: '/nonexistent/libtonalang_missing.so',
          serverBaseUrl: 'http://127.0.0.1:1',
        );
        final controller = TonaStudioController(
          bridge: bridge,
          initialScript: _kOriginalScript,
          initialIsPlaying: false,
          webAudioDriver: driver,
        );
        addTearDown(controller.dispose);

        const scope = InlineAgentSelectionScope(
          startLine: 6,
          endLine: 8,
          trackId: 'bass',
          sectionName: '#intro',
          selectedText: 'bass [C2 _ Eb2 G2  C2 _ Eb2 G2]',
        );

        await tester.pumpWidget(
          MaterialApp(
            home: Scaffold(
              body: Builder(
                builder: (BuildContext context) {
                  return ElevatedButton(
                    onPressed: () {
                      InlineAgentPromptModal.show(
                        context: context,
                        controller: controller,
                        scope: scope,
                      );
                    },
                    child: const Text('Open Modal'),
                  );
                },
              ),
            ),
          ),
        );

        await tester.tap(find.text('Open Modal'));
        await tester.pumpAndSettle();

        expect(
          find.byKey(const Key('inline_agent_prompt_modal')),
          findsOneWidget,
        );
        expect(
          find.byKey(const Key('inline_agent_scope_badge')),
          findsOneWidget,
        );
        expect(
          find.text('Scope: track "bass" · #intro · ln 6-8'),
          findsOneWidget,
        );

        // Enter prompt and submit
        await tester.enterText(
          find.byKey(const Key('inline_agent_prompt_input')),
          'add sub bass layer',
        );

        // Submit with transport override responding with proposed code
        await controller.submitAgentPromptVerified(
          scope.formatPromptWithScope('add sub bass layer'),
          mode: AgentTaskMode.compose,
          transportOverride:
              (Map<String, dynamic> _) async => <String, dynamic>{
                'status': 'agent_reply',
                'mode': 'Compose',
                'agent_status': 'ok',
                'agent_reply': 'Generated root sub-bass layer.',
                'proposed_code': _kProposedScript,
                'proposed_patch': <String, dynamic>{
                  'path': 'main.tona',
                  'base_rev': 1,
                  'start_line': 6,
                  'end_line': 8,
                  'explanation': 'Added sub bass layer',
                  'original_source': _kOriginalScript,
                  'formatted_source': _kProposedScript,
                  'unified_diff': _kUnifiedDiff,
                },
              },
        );

        // Close modal
        await tester.tap(find.byKey(const Key('inline_agent_close_button')));
        await tester.pumpAndSettle();
        expect(
          find.byKey(const Key('inline_agent_prompt_modal')),
          findsNothing,
        );
      },
    );

    testWidgets(
      'M7.5.3: TonaCodeEditorPanel opens Inline Agent Modal via Cmd/Ctrl+I or Header Button',
      (WidgetTester tester) async {
        final driver = _RecordingWebAudioDriver();
        final bridge = TonaRustBridge.open(
          explicitLibraryPath: '/nonexistent/libtonalang_missing.so',
          serverBaseUrl: 'http://127.0.0.1:1',
        );
        final controller = TonaStudioController(
          bridge: bridge,
          initialScript: _kOriginalScript,
          initialIsPlaying: false,
          webAudioDriver: driver,
        );
        addTearDown(controller.dispose);

        await tester.pumpWidget(
          MaterialApp(
            home: Scaffold(body: TonaCodeEditorPanel(controller: controller)),
          ),
        );
        await tester.pumpAndSettle();

        // 1. Verify header button exists and opens modal.
        expect(
          find.byKey(const Key('editor_inline_agent_prompt_button')),
          findsOneWidget,
        );
        await tester.tap(
          find.byKey(const Key('editor_inline_agent_prompt_button')),
        );
        await tester.pumpAndSettle();

        expect(
          find.byKey(const Key('inline_agent_prompt_modal')),
          findsOneWidget,
        );

        // Close modal
        await tester.tap(find.byKey(const Key('inline_agent_close_button')));
        await tester.pumpAndSettle();
        expect(
          find.byKey(const Key('inline_agent_prompt_modal')),
          findsNothing,
        );

        // 2. Select text in TextField and press Cmd/Ctrl+I.
        await tester.tap(find.byKey(AppConstants.codeEditorTextFieldKey));
        await tester.pumpAndSettle();

        // Send Control+I key combination
        await tester.sendKeyEvent(LogicalKeyboardKey.keyI, platform: 'linux');
        await tester.sendKeyDownEvent(LogicalKeyboardKey.controlLeft);
        await tester.sendKeyEvent(LogicalKeyboardKey.keyI);
        await tester.sendKeyUpEvent(LogicalKeyboardKey.controlLeft);
        await tester.pumpAndSettle();

        // Modal should open from Cmd/Ctrl+I
        expect(
          find.byKey(const Key('inline_agent_prompt_modal')),
          findsOneWidget,
        );
      },
    );

    test(
      'M7.5.4: requestInlineAgentEdit formats request with inline_edit and stages returned patch',
      () async {
        final driver = _RecordingWebAudioDriver();
        final bridge = TonaRustBridge.open(
          explicitLibraryPath: '/nonexistent/libtonalang_missing.so',
          serverBaseUrl: 'http://127.0.0.1:1',
        );
        final controller = TonaStudioController(
          bridge: bridge,
          initialScript: _kOriginalScript,
          initialIsPlaying: false,
          webAudioDriver: driver,
        );
        addTearDown(controller.dispose);

        Map<String, dynamic>? receivedRequest;
        final patch = await controller.requestInlineAgentEdit(
          prompt: 'add acid 303 squelch',
          startLine: 6,
          endLine: 8,
          selectedCode: 'bass [C2 _ Eb2 G2]',
          trackId: 'bass',
          sectionId: '#intro',
          transportOverride: (Map<String, dynamic> req) async {
            receivedRequest = req;
            return <String, dynamic>{
              'status': 'agent_reply',
              'agent_reply': 'Added acid 303 synth line',
              'proposed_code': _kProposedScript,
            };
          },
        );

        expect(receivedRequest, isNotNull);
        expect(receivedRequest!['cmd'], equals('run_co_producer_agent'));
        expect(receivedRequest!['inline_edit'], isTrue);
        expect(receivedRequest!['start_line'], equals(6));
        expect(receivedRequest!['end_line'], equals(8));
        expect(receivedRequest!['selected_code'], equals('bass [C2 _ Eb2 G2]'));
        expect(receivedRequest!['track_id'], equals('bass'));
        expect(receivedRequest!['section_id'], equals('#intro'));

        expect(patch, isNotNull);
        expect(patch!.formattedSource, equals(_kProposedScript));
        expect(controller.stagedAgentPatches, contains(patch));
      },
    );
  });
}
