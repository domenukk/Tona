import 'dart:convert';
import 'dart:io';

import 'package:flutter/foundation.dart';
import 'package:flutter/gestures.dart';
import 'package:flutter/material.dart';
import 'package:flutter/scheduler.dart';

import '../../core/bridge/tona_rust_bridge.dart';
import '../../core/constants/app_constants.dart';
import '../../core/icons/tona_icons.dart';
import '../../core/protocol/studio_protocol.g.dart';
import '../preferences/theme_manager.dart';
import 'package:tona/src/core/widgets/tona_zero_latency_tap.dart';

export '../../core/bridge/tona_studio_collab_tracks_part.dart'
    show AgentPatchStatus, ProposedAgentPatch;

part 'ai_diff_card_widget_part.dart';

/// Generates a unified diff formatted string between [original] and [formatted] source (`M7.4`).
String buildUnifiedDiff({
  required String path,
  required String original,
  required String formatted,
  int? startLineHint,
  int? endLineHint,
}) {
  if (original == formatted) return '';
  final origLines = original.split('\n');
  final fmtLines = formatted.split('\n');
  int prefix = 0;
  while (prefix < origLines.length &&
      prefix < fmtLines.length &&
      origLines[prefix] == fmtLines[prefix]) {
    prefix++;
  }
  int origSuffix = origLines.length - 1;
  int fmtSuffix = fmtLines.length - 1;
  while (origSuffix >= prefix &&
      fmtSuffix >= prefix &&
      origLines[origSuffix] == fmtLines[fmtSuffix]) {
    origSuffix--;
    fmtSuffix--;
  }
  final startLine = startLineHint ?? (prefix + 1);
  final origCount = (origSuffix - prefix + 1).clamp(0, origLines.length);
  final fmtCount = (fmtSuffix - prefix + 1).clamp(0, fmtLines.length);
  final sb =
      StringBuffer()
        ..writeln('--- a/$path')
        ..writeln('+++ b/$path')
        ..writeln('@@ -$startLine,$origCount +$startLine,$fmtCount @@');
  for (int i = prefix; i <= origSuffix; i++) {
    sb.writeln('-${origLines[i]}');
  }
  for (int i = prefix; i <= fmtSuffix; i++) {
    sb.writeln('+${fmtLines[i]}');
  }
  return sb.toString().trimRight();
}

/// Writes or updates an agent proposal status in `.tona/agent/threads.jsonl` (`M7.4`).
void recordAgentProposalStatusInThreadsJsonl({
  required String projectDir,
  required String proposalId,
  required String threadId,
  required String status,
  required String prompt,
  required String explanation,
  String? diff,
}) {
  if (kIsWeb) return;
  try {
    final cleanDir = projectDir.trim();
    if (cleanDir.isEmpty) return;
    final filePath =
        cleanDir.endsWith('.tona')
            ? '$cleanDir/agent/threads.jsonl'
            : '$cleanDir/.tona/agent/threads.jsonl';
    final file = File(filePath)..parent.createSync(recursive: true);
    if (file.existsSync()) {
      final lines = file.readAsLinesSync();
      bool found = false;
      final updated = <String>[];
      for (final line in lines) {
        final trimmed = line.trim();
        if (trimmed.isEmpty) continue;
        try {
          final decoded = jsonDecode(trimmed) as Map<String, dynamic>;
          if (decoded['message_id'] == proposalId ||
              decoded['thread_id'] == threadId) {
            decoded['diff_status'] = status;
            updated.add(jsonEncode(decoded));
            found = true;
          } else {
            updated.add(line);
          }
        } catch (e) {
          debugPrint(
            '[recordAgentProposalStatusInThreadsJsonl] Malformed JSONL line preserved: $e',
          );
          updated.add(line);
        }
      }
      if (found) {
        file.writeAsStringSync('${updated.join('\n')}\n');
        return;
      }
    }
    final entry = <String, dynamic>{
      'message_id': proposalId,
      'thread_id': threadId,
      'role': 'assistant',
      'content': explanation.isNotEmpty ? explanation : prompt,
      'tool_calls': <dynamic>[
        if (diff != null)
          <String, dynamic>{
            'id': 'call_$proposalId',
            'name': 'propose_workspace_edit',
            'input_json': jsonEncode(<String, dynamic>{'diff': diff}),
            'output_summary': status,
            'status': status == 'rejected' ? 'error' : 'success',
            'duration_ms': 15,
          },
      ],
      'diff_status': status,
      'timestamp': DateTime.now().millisecondsSinceEpoch,
    };
    file.writeAsStringSync('${jsonEncode(entry)}\n', mode: FileMode.append);
  } catch (err) {
    debugPrint('[threads.jsonl] error recording status: $err');
  }
}

/// Recorded undo step for an applied agent patch (`M7.4`).
class AgentUndoStep {
  const AgentUndoStep({
    required this.patch,
    required this.previousSourceCode,
    required this.previousTrackFile,
    required this.appliedSourceCode,
    required this.timestamp,
  });

  final ProposedAgentPatch patch;
  final String previousSourceCode;
  final String previousTrackFile;
  final String appliedSourceCode;
  final int timestamp;
}

class _AgentPatchStore {
  String? projectDir;
  String? auditioningPatchId;
  String? lastStoppedAuditionPatchId;
  Duration? lastAuditionStopTimeStamp;
  String? preAuditionSourceCode;
  String? preAuditionTrackFile;
  final List<ProposedAgentPatch> stagedPatches = <ProposedAgentPatch>[];
  final Map<String, AgentPatchStatus> patchStatuses =
      <String, AgentPatchStatus>{};
  bool wasPlayingBeforeAudition = false;
  final List<AgentUndoStep> undoStack = <AgentUndoStep>[];
  int lastStudioEventCount = 0;
  int lastJjUndoCount = 0;
  bool isUndoingPatch = false;
}

int _countJjUndoEvents(List<Map<String, dynamic>> log) {
  int count = 0;
  for (final ev in log) {
    if (ev['event_kind'] == 'jj_undo') {
      count++;
    }
  }
  return count;
}

final Expando<_AgentPatchStore> _agentStoreExpando = Expando<_AgentPatchStore>(
  'agentPatchStore',
);

/// Extension on [TonaStudioController] providing M7.4 interactive patch audition,
/// application, rejection, and undo.
extension TonaAgentPatchControllerExt on TonaStudioController {
  _AgentPatchStore get _agentStore {
    final existing = _agentStoreExpando[this];
    if (existing != null) return existing;
    final store =
        _AgentPatchStore()
          ..lastStudioEventCount = studioEventLog.length
          ..lastJjUndoCount = _countJjUndoEvents(studioEventLog);
    _agentStoreExpando[this] = store;
    addListener(() {
      final currentEventCount = studioEventLog.length;
      final currentJjUndoCount = _countJjUndoEvents(studioEventLog);
      final prevJjUndoCount = store.lastJjUndoCount;
      store.lastStudioEventCount = currentEventCount;
      store.lastJjUndoCount = currentJjUndoCount;
      if (!store.isUndoingPatch &&
          store.undoStack.isNotEmpty &&
          currentJjUndoCount > prevJjUndoCount) {
        final top = store.undoStack.last;
        if (top.appliedSourceCode.isNotEmpty &&
            activeFileSourceCode != top.appliedSourceCode) {
          // Real Rust/WASM undo already reverted the code: reconcile patch
          // metadata without triggering a second undo (`H10`).
          final step = store.undoStack.removeLast();
          store.patchStatuses[step.patch.patchId] = AgentPatchStatus.reverted;
          recordAgentProposalStatusInThreadsJsonl(
            projectDir: agentProjectDir,
            proposalId: step.patch.patchId,
            threadId: 'coproducer_thread',
            status: 'reverted',
            prompt: step.patch.explanation,
            explanation: 'Reverted via Cmd+Z Undo',
            diff: step.patch.unifiedDiff,
          );
        } else {
          undoLastAgentPatch();
        }
      }
    });
    return store;
  }

  void setAgentThreadsProjectDir(String dirPath) =>
      _agentStore.projectDir = dirPath;

  String get agentProjectDir =>
      _agentStore.projectDir ??
      (bridge.storageDirPath.isNotEmpty
          ? bridge.storageDirPath
          : resolveDefaultPersistentStorageDir());

  List<ProposedAgentPatch> get stagedAgentPatches =>
      List<ProposedAgentPatch>.unmodifiable(_agentStore.stagedPatches);

  List<AgentUndoStep> get agentUndoStack =>
      List<AgentUndoStep>.unmodifiable(_agentStore.undoStack);

  bool isAuditioningPatch(String patchId) =>
      _agentStore.auditioningPatchId == patchId;

  String? get activeAuditionPatchId => _agentStore.auditioningPatchId;

  AgentPatchStatus getPatchStatus(String patchId) =>
      _agentStore.patchStatuses[patchId] ?? AgentPatchStatus.proposed;

  void stageAgentPatch(ProposedAgentPatch patch) {
    final idx = _agentStore.stagedPatches.indexWhere(
      (p) => p.patchId == patch.patchId,
    );
    if (idx >= 0) {
      _agentStore.stagedPatches[idx] = patch;
    } else {
      _agentStore.stagedPatches.add(patch);
    }
    notifyStudioChanged();
  }

  /// Resolves or creates a cached [ProposedAgentPatch] for an AI Co-Producer turn (`M14.435`),
  /// preserving its original `originalSource`, `baseRev`, and non-empty `unifiedDiff`
  /// across `Apply`, `Audition`, and `Undo` rebuilds.
  ProposedAgentPatch resolveTurnAgentPatch({
    required String patchId,
    required String formattedSource,
    required String explanation,
    String? filePath,
  }) {
    for (final p in _agentStore.stagedPatches) {
      if (p.patchId == patchId && p.formattedSource == formattedSource) {
        return p;
      }
    }
    for (int i = _agentStore.undoStack.length - 1; i >= 0; i--) {
      final step = _agentStore.undoStack[i];
      if (step.patch.patchId == patchId) {
        return step.patch;
      }
    }
    final resolvedPath =
        (filePath != null && filePath.isNotEmpty)
            ? filePath
            : (activeTrackFile.isNotEmpty ? activeTrackFile : 'main.tona');
    final patch = ProposedAgentPatch(
      id: patchId,
      path: resolvedPath,
      baseRev: revision,
      startLine: 1,
      endLine: formattedSource.split('\n').length,
      explanation: explanation,
      originalSource: activeFileSourceCode,
      formattedSource: formattedSource,
      unifiedDiff: buildUnifiedDiff(
        path: resolvedPath,
        original: activeFileSourceCode,
        formatted: formattedSource,
      ),
    );
    _agentStore.stagedPatches.removeWhere((p) => p.patchId == patchId);
    _agentStore.stagedPatches.add(patch);
    return patch;
  }

  /// Auditions [patch] in the audio engine without modifying workspace source code (`M7.4`).
  ///
  /// Clicking again stops audition and restores the previous workspace sound.
  void auditionAgentPatch(ProposedAgentPatch patch) {
    if (_agentStore.auditioningPatchId == patch.patchId) {
      stopAgentAudition();
      return;
    }
    final stopTs = _agentStore.lastAuditionStopTimeStamp;
    if (_agentStore.lastStoppedAuditionPatchId == patch.patchId &&
        stopTs != null) {
      final elapsed =
          SchedulerBinding.instance.currentSystemFrameTimeStamp - stopTs;
      _agentStore.lastAuditionStopTimeStamp = null;
      if (elapsed > Duration.zero && elapsed <= kDoubleTapTimeout) {
        return;
      }
    }
    if (_agentStore.auditioningPatchId != null) {
      stopAgentAudition();
    }
    _agentStore.preAuditionSourceCode = activeFileSourceCode;
    _agentStore.preAuditionTrackFile = activeTrackFile;
    _agentStore.wasPlayingBeforeAudition = isPlaying;
    _agentStore.auditioningPatchId = patch.patchId;
    if (!isPlaying) {
      if (isWsSessionConnected) {
        // Audition strictly locally so collaborators in a shared room are never
        // hijacked by a transport_keyframe broadcast (`P0-8`).
        webAudio.resumeContext();
        webAudio.setPlaying(true, transport.bpm);
      } else {
        play();
      }
    }
    webAudio.loadScript(patch.formattedSource);
    notifyStudioChanged();
  }

  /// Stops current audition and reverts audio engine back to current workspace code.
  void stopAgentAudition() {
    if (_agentStore.auditioningPatchId == null) return;
    _agentStore.lastStoppedAuditionPatchId = _agentStore.auditioningPatchId;
    _agentStore.lastAuditionStopTimeStamp =
        SchedulerBinding.instance.currentSystemFrameTimeStamp;
    if (_agentStore.preAuditionTrackFile != null &&
        _agentStore.preAuditionTrackFile!.isNotEmpty &&
        _agentStore.preAuditionTrackFile != activeTrackFile &&
        workspaceTrackFiles.contains(_agentStore.preAuditionTrackFile)) {
      selectTrackFile(_agentStore.preAuditionTrackFile!);
    }
    // Always restore live `activeFileSourceCode` so remote edits received during
    // audition are preserved instead of replaying stale pre-audition audio (`P0-8`).
    final returnCode =
        activeFileSourceCode.isNotEmpty
            ? activeFileSourceCode
            : (_agentStore.preAuditionSourceCode ?? '');
    if (!_agentStore.wasPlayingBeforeAudition) {
      if (isWsSessionConnected) {
        webAudio.setPlaying(false, transport.bpm);
      } else if (isPlaying) {
        stop();
      }
    }
    webAudio.loadScript(returnCode);
    _agentStore.auditioningPatchId = null;
    _agentStore.preAuditionSourceCode = null;
    _agentStore.preAuditionTrackFile = null;
    notifyStudioChanged();
  }

  /// Commits [patch] through StudioCore as a single OpLogRecord attributed to `@agent` (`M7.4`).
  ///
  /// Undoable with one Cmd/Ctrl+Z or the 1-click Undo button.
  void applyAgentPatch(ProposedAgentPatch patch) {
    _agentStore.lastStudioEventCount = studioEventLog.length;
    _agentStore.lastJjUndoCount = _countJjUndoEvents(studioEventLog);
    if (_agentStore.auditioningPatchId == patch.patchId) {
      _agentStore.auditioningPatchId = null;
      _agentStore.preAuditionSourceCode = null;
    }
    final cleanPatchPath = patch.path.trim();
    if (cleanPatchPath.isNotEmpty && cleanPatchPath != activeTrackFile) {
      if (workspaceTrackFiles.contains(cleanPatchPath)) {
        selectTrackFile(cleanPatchPath);
      } else if (cleanPatchPath.startsWith('tracks/') &&
          cleanPatchPath.endsWith('.tona')) {
        spawnTrackFile(cleanPatchPath, initialSource: patch.formattedSource);
      }
    }
    final stagedIdx = _agentStore.stagedPatches.indexWhere(
      (p) => p.patchId == patch.patchId,
    );
    if (stagedIdx < 0) {
      _agentStore.stagedPatches.add(patch);
    } else if (patch.unifiedDiff.isNotEmpty) {
      _agentStore.stagedPatches[stagedIdx] = patch;
    }
    _agentStore.undoStack.add(
      AgentUndoStep(
        patch: patch,
        previousSourceCode: activeFileSourceCode,
        previousTrackFile: activeTrackFile,
        appliedSourceCode: patch.formattedSource,
        timestamp: DateTime.now().millisecondsSinceEpoch,
      ),
    );
    _agentStore.patchStatuses[patch.patchId] = AgentPatchStatus.applied;
    final opId = 'op_agent_${DateTime.now().millisecondsSinceEpoch}';
    if (activeTrackFile == 'main.tona') {
      postIntent(StudioIntentEditCodeText(newText: patch.formattedSource));
    }
    dispatchStudioEvent(<String, dynamic>{
      'event_kind': 'commit_agent_patch',
      'author': '@agent',
      'op_id': opId,
      'patch_id': patch.patchId,
      'path': patch.path,
      'diff': patch.unifiedDiff,
    });
    updateActiveFileSourceCode(
      patch.formattedSource,
      quantized: false,
      filePath: activeTrackFile,
    );
    _agentStore.lastStudioEventCount = studioEventLog.length;
    _agentStore.lastJjUndoCount = _countJjUndoEvents(studioEventLog);
    recordAgentProposalStatusInThreadsJsonl(
      projectDir: agentProjectDir,
      proposalId: patch.patchId,
      threadId: 'coproducer_thread',
      status: 'applied',
      prompt: patch.explanation,
      explanation: patch.explanation,
      diff: patch.unifiedDiff,
    );
    notifyStudioChanged();
  }

  /// Marks [patch] proposal rejected (`M7.4`).
  void rejectAgentPatch(ProposedAgentPatch patch) {
    if (_agentStore.auditioningPatchId == patch.patchId) {
      stopAgentAudition();
    }
    _agentStore.patchStatuses[patch.patchId] = AgentPatchStatus.rejected;
    recordAgentProposalStatusInThreadsJsonl(
      projectDir: agentProjectDir,
      proposalId: patch.patchId,
      threadId: 'coproducer_thread',
      status: 'rejected',
      prompt: patch.explanation,
      explanation: patch.explanation,
      diff: patch.unifiedDiff,
    );
    notifyStudioChanged();
  }

  /// Resets a rejected [patch] proposal back to [AgentPatchStatus.proposed] (`M14.508`).
  void resetRejectedAgentPatch(ProposedAgentPatch patch) {
    _agentStore.patchStatuses[patch.patchId] = AgentPatchStatus.proposed;
    recordAgentProposalStatusInThreadsJsonl(
      projectDir: agentProjectDir,
      proposalId: patch.patchId,
      threadId: 'coproducer_thread',
      status: 'proposed',
      prompt: patch.explanation,
      explanation: patch.explanation,
      diff: patch.unifiedDiff,
    );
    notifyStudioChanged();
  }

  /// 1-click Undo restoring workspace code to before the patch was applied (`M7.4`, `M14.435`).
  bool undoLastAgentPatch({String? patchId}) {
    if (_agentStore.undoStack.isEmpty) return false;
    late final AgentUndoStep step;
    if (patchId != null && patchId.isNotEmpty) {
      int matchIdx = -1;
      for (int i = _agentStore.undoStack.length - 1; i >= 0; i--) {
        if (_agentStore.undoStack[i].patch.patchId == patchId) {
          matchIdx = i;
          break;
        }
      }
      if (matchIdx < 0) return false;
      step = _agentStore.undoStack.removeAt(matchIdx);
    } else {
      step = _agentStore.undoStack.removeLast();
    }
    _agentStore.isUndoingPatch = true;
    try {
      _agentStore.patchStatuses[step.patch.patchId] = AgentPatchStatus.reverted;
      if (step.previousTrackFile.isNotEmpty &&
          step.previousTrackFile != activeTrackFile &&
          workspaceTrackFiles.contains(step.previousTrackFile)) {
        selectTrackFile(step.previousTrackFile);
      }
      if (isWsSessionConnected &&
          step.appliedSourceCode.isNotEmpty &&
          activeFileSourceCode != step.appliedSourceCode) {
        // Concurrent remote peer edits landed after this AI patch: delegate to
        // per-author selective undo so peer edits are preserved (`H10`, `P0-3`).
        undoLastOperation();
      } else {
        if (activeTrackFile == 'main.tona') {
          postIntent(
            StudioIntentEditCodeText(newText: step.previousSourceCode),
          );
        }
        dispatchStudioEvent(<String, dynamic>{
          'event_kind': 'revert_agent_patch',
          'author': '@agent',
          'patch_id': step.patch.patchId,
          'path': step.patch.path,
          'skip_undo': true,
        });
        updateActiveFileSourceCode(
          step.previousSourceCode,
          quantized: false,
          filePath: activeTrackFile,
        );
      }
      _agentStore.lastStudioEventCount = studioEventLog.length;
      _agentStore.lastJjUndoCount = _countJjUndoEvents(studioEventLog);
      recordAgentProposalStatusInThreadsJsonl(
        projectDir: agentProjectDir,
        proposalId: step.patch.patchId,
        threadId: 'coproducer_thread',
        status: 'reverted',
        prompt: step.patch.explanation,
        explanation: 'Reverted via 1-click Undo',
        diff: step.patch.unifiedDiff,
      );
      notifyStudioChanged();
    } finally {
      _agentStore.isUndoingPatch = false;
      _agentStore.lastStudioEventCount = studioEventLog.length;
      _agentStore.lastJjUndoCount = _countJjUndoEvents(studioEventLog);
    }
    return true;
  }
}
