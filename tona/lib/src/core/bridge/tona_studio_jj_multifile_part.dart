part of 'tona_studio_deeplink_jj_part.dart';

bool _isInternalProjectMetaFile(String path) =>
    path == '.tona_project_meta.json' ||
    path == '.vibe_project_meta.json' ||
    path == 'project_meta.json';

/// Immutable multi-file `jj` tree snapshot capturing `main.tona` and all `tracks/*.tona` files (`M41.10`).
@immutable
class JjMultiFileTreeSnapshot {
  const JjMultiFileTreeSnapshot({
    required this.changeId,
    required this.commitId,
    required this.label,
    required this.timestampUnixMs,
    required this.activeFile,
    required this.joinedSource,
    required this.files,
  });

  final String changeId;
  final String commitId;
  final String label;
  final int timestampUnixMs;
  final String activeFile;
  final String joinedSource;
  final Map<String, String> files;
}

/// Serializable Isolate payload for multi-file `jj` unified diff computation off the UI thread (`M41.10`).
@immutable
class JjMultiFileDiffInput {
  const JjMultiFileDiffInput({required this.oldFiles, required this.newFiles});

  final Map<String, String> oldFiles;
  final Map<String, String> newFiles;
}

/// Serializable Isolate payload for multi-file `jj` snapshot restoration off the UI thread (`M41.10`).
@immutable
class JjMultiFileRestoreInput {
  const JjMultiFileRestoreInput({
    required this.snapshotFiles,
    required this.fallbackJoinedSource,
    required this.preferredActiveFile,
  });

  final Map<String, String> snapshotFiles;
  final String fallbackJoinedSource;
  final String preferredActiveFile;
}

/// Prepared multi-file restoration bundle returned from background Isolate recomposition (`M41.10`).
@immutable
class JjMultiFileRestorePrepared {
  const JjMultiFileRestorePrepared({
    required this.recomposedMainSource,
    required this.restoredFiles,
    required this.activeFile,
  });

  final String recomposedMainSource;
  final Map<String, String> restoredFiles;
  final String activeFile;
}

const String kCleanWorkingCopyDiffSummary =
    'Working copy clean · no uncommitted changes';

bool _isFakeAsyncTimerZone() {
  if (identical(Zone.current, Zone.root)) return false;
  final probe = Zone.current.createTimer(const Duration(days: 1), () {});
  final isFake = probe.runtimeType.toString().contains('FakeTimer');
  probe.cancel();
  return isFake;
}

/// Returns `true` when executing inside a synthetic `FakeAsync` test zone.
bool isRunningInFakeAsyncZone() => _isFakeAsyncTimerZone();

/// Per-controller in-memory Jujutsu (`jj`) multi-file snapshot & diff cache (`M41.10`).
class JjHistoryRuntimeStore {
  String? projectDir;
  String? selectedChangeId;
  String? cachedDiffSignature;
  String? pendingBridgeDiffSignature;
  final Map<String, JjMultiFileTreeSnapshot> treeSnapshots =
      <String, JjMultiFileTreeSnapshot>{};
  final Map<String, String> snapshotSources = <String, String>{};
  final Map<String, String> snapshotFiles = <String, String>{};
  final Map<String, String> bookmarks = <String, String>{};
  String activeBranch = 'main';
  String cachedDiffText = kCleanWorkingCopyDiffSummary;
  int lastTrackCount = -1;
  int lastAgentTurnCount = 0;
  int diffSeq = 0;
}

final Expando<JjHistoryRuntimeStore> _jjHistoryRuntimeExpando =
    Expando<JjHistoryRuntimeStore>('jjHistoryStore');

/// Shared multi-file `jj` tree capture, Isolate diffing, and restoration helpers on [TonaStudioController].
extension TonaStudioJjMultiFileCoreExt on TonaStudioController {
  JjHistoryRuntimeStore get jjHistoryStore =>
      _jjHistoryRuntimeExpando[this] ??= JjHistoryRuntimeStore();

  /// Captures the complete multi-file `.tona` working-copy map (`main.tona` + all real `tracks/*.tona`).
  Map<String, String> captureJjWorkspaceFiles() {
    final files = <String, String>{};
    final allowedWorkspaceFiles = workspaceTrackFiles.toSet();
    final activeInstrumentIds =
        lens.instruments.map((inst) => inst.instrumentId).toSet();
    for (final entry in trackFileSources.entries) {
      final key = entry.key;
      if (_isInternalProjectMetaFile(key) || key == 'main.vs' || key.isEmpty) {
        continue;
      }
      final isProjectedActiveLane =
          key.startsWith(TonaStudioController.laneFileDirPrefix) &&
          key.endsWith(TonaStudioController.tonaScriptFileExtension) &&
          activeInstrumentIds.contains(
            key.substring(
              TonaStudioController.laneFileDirPrefix.length,
              key.length - TonaStudioController.tonaScriptFileExtension.length,
            ),
          );
      if (allowedWorkspaceFiles.contains(key) || isProjectedActiveLane) {
        files[key] = entry.value;
      }
    }
    files['main.tona'] =
        trackFileSources['main.tona'] ??
        trackFileSources['main.vs'] ??
        sourceCode;
    final active = activeTrackFile.trim();
    if (active.isNotEmpty && active != 'main.tona' && active != 'main.vs') {
      files[active] = activeFileSourceCode;
    }
    return files;
  }

  String computeWorkingCopyDiffSignature(
    String? targetId,
    Map<String, String> wcFiles,
  ) {
    var hash = 0x811c9dc5 ^ (targetId ?? '').hashCode;
    final keys = wcFiles.keys.toList()..sort();
    for (final k in keys) {
      final v = wcFiles[k] ?? '';
      hash = ((hash ^ k.hashCode) * 0x01000193) & 0x7fffffff;
      hash = ((hash ^ v.length ^ v.hashCode) * 0x01000193) & 0x7fffffff;
    }
    return '${targetId ?? "_"}:$hash:${keys.length}';
  }

  Map<String, String>? resolveJjSnapshotFileTree(String? targetId) {
    if (targetId == null || targetId.isEmpty) return null;
    final store = jjHistoryStore;
    final tree = store.treeSnapshots[targetId];
    if (tree != null) return tree.files;
    final match =
        jjSnapshots
            .where(
              (s) =>
                  s.changeId == targetId ||
                  s.commitId == targetId ||
                  s.label == targetId,
            )
            .lastOrNull;
    if (match != null) {
      final matchedTree =
          store.treeSnapshots[match.changeId] ??
          store.treeSnapshots[match.commitId] ??
          store.treeSnapshots[match.label];
      if (matchedTree != null) return matchedTree.files;
    }
    final legacySource =
        store.snapshotSources[targetId] ?? collab.peekJjSnapshotCode(targetId);
    if (legacySource == null) return null;
    final rawLegacyFile = store.snapshotFiles[targetId] ?? 'main.tona';
    final legacyFile = rawLegacyFile == 'main.vs' ? 'main.tona' : rawLegacyFile;
    final currentMain =
        trackFileSources['main.tona'] ??
        trackFileSources['main.vs'] ??
        sourceCode;
    if (legacyFile == 'main.tona' && legacySource == currentMain) {
      return captureJjWorkspaceFiles();
    }
    return <String, String>{
      for (final entry in trackFileSources.entries)
        if (!_isInternalProjectMetaFile(entry.key) &&
            entry.key != 'main.vs' &&
            entry.key != 'main.tona' &&
            entry.key.isNotEmpty)
          entry.key: entry.value,
      if (legacyFile != 'main.tona') 'main.tona': sourceCode,
      legacyFile: legacySource,
    };
  }

  void recordJjTreeSnapshotInMemory(
    JjSnapshotEntry entry,
    String aliasKey,
    String activeFile,
    Map<String, String> files,
  ) {
    final normalizedActive = activeFile == 'main.vs' ? 'main.tona' : activeFile;
    final snap = JjMultiFileTreeSnapshot(
      changeId: entry.changeId,
      commitId: entry.commitId,
      label: entry.label,
      timestampUnixMs: entry.timestampUnixMs,
      activeFile: normalizedActive,
      joinedSource: sourceCode,
      files: Map<String, String>.unmodifiable(files),
    );
    final activeCode =
        files[normalizedActive] ??
        files['main.tona'] ??
        files['main.vs'] ??
        sourceCode;
    final store = jjHistoryStore;
    for (final k in <String>[entry.changeId, entry.commitId, aliasKey]) {
      store.treeSnapshots[k] = snap;
      store.snapshotSources[k] = activeCode;
      store.snapshotFiles[k] = normalizedActive;
    }
  }

  (JjSnapshotEntry?, JjMultiFileTreeSnapshot?, List<String>)
  lookupJjRestoreTarget(String idOrLabel) {
    final match =
        jjSnapshots
            .where(
              (s) =>
                  s.changeId == idOrLabel ||
                  s.commitId == idOrLabel ||
                  s.label == idOrLabel,
            )
            .lastOrNull;
    final keys = <String>[
      idOrLabel,
      if (match != null) ...<String>[
        match.changeId,
        match.commitId,
        match.label,
      ],
    ];
    final tree =
        keys.map((k) => jjHistoryStore.treeSnapshots[k]).nonNulls.firstOrNull;
    return (match, tree, keys);
  }

  /// Dispatches a `jj` event off the Flutter UI thread to the active worker or native FFI isolate.
  Future<void> dispatchJjEventOffUiThread(Map<String, Object?> event) async {
    if (webBridge != null && !bridge.isNativeFfiBound) {
      await webBridge!.executeCommand(<String, dynamic>{
        'cmd': 'dispatch_studio_event',
        'event': event,
      });
    } else if (bridge.isNativeFfiBound && !isRunningInFakeAsyncZone()) {
      await bridge.nativeExecutor.executeCommandAsync(<String, dynamic>{
        'cmd': 'dispatch_studio_event',
        'code': sourceCode,
        'event': event,
      });
    }
  }

  Future<String?> _queryBridgeJjUnifiedDiffAsync(
    String targetId,
    Map<String, String> currentFiles,
  ) async {
    final eventPayload = <String, Object?>{
      'event_kind': 'diff_jj_commits',
      'from_rev': targetId,
      'to_rev': '@',
      'workspace_files': currentFiles,
    };
    final req = <String, dynamic>{
      'cmd': 'diff_jj_commits',
      'code': sourceCode,
      'from_rev': targetId,
      'to_rev': '@',
      'workspace_files': currentFiles,
      'event': eventPayload,
    };
    Map<String, dynamic>? resp;
    try {
      if (webBridge != null && !bridge.isNativeFfiBound) {
        resp = await webBridge!.executeCommand(<String, dynamic>{
          'cmd': 'dispatch_studio_event',
          'event': eventPayload,
        });
      } else if (bridge.isNativeFfiBound) {
        if (!isRunningInFakeAsyncZone()) {
          final isoResp = await bridge.nativeExecutor.executeCommandAsync(req);
          if (isoResp['status'] == 'jj_diff_computed') {
            resp = isoResp;
          }
        }
        resp ??= await bridge.executeCommand(req);
      } else {
        resp = await bridge.executeCommand(req);
      }
    } on Object catch (err) {
      debugPrint('[computeUnifiedDiffAsync] diff_jj_commits bridge note: $err');
      return null;
    }
    if (resp['status'] == 'jj_diff_computed' &&
        resp['unified_diff'] is String) {
      final rendered = (resp['unified_diff'] as String).trimRight();
      return rendered.isEmpty ? kCleanWorkingCopyDiffSummary : rendered;
    }
    return null;
  }

  /// Computes a multi-file unified diff (`main.tona` + `tracks/*.tona`) asynchronously off the UI thread (`M41.10`).
  Future<String> computeUnifiedDiffAsync({String? changeId}) async {
    final hStore = jjHistoryStore;
    final targetId =
        changeId ?? hStore.selectedChangeId ?? jjSnapshots.lastOrNull?.changeId;
    final currentFiles = captureJjWorkspaceFiles();
    final sig = computeWorkingCopyDiffSignature(targetId, currentFiles);
    if (hStore.cachedDiffSignature == sig) {
      return hStore.cachedDiffText;
    }
    final oldFiles = resolveJjSnapshotFileTree(targetId);
    final seq = ++hStore.diffSeq;
    if (oldFiles == null) {
      if (targetId != null && targetId.isNotEmpty) {
        final bridgeDiff = await _queryBridgeJjUnifiedDiffAsync(
          targetId,
          currentFiles,
        );
        if (bridgeDiff != null) {
          if (seq == hStore.diffSeq) {
            hStore.cachedDiffSignature = sig;
            hStore.cachedDiffText = bridgeDiff;
            notifyStudioChanged();
          }
          return bridgeDiff;
        }
      }
      if (seq == hStore.diffSeq) {
        hStore.cachedDiffSignature = sig;
        hStore.cachedDiffText = kCleanWorkingCopyDiffSummary;
      }
      return kCleanWorkingCopyDiffSummary;
    }
    final diff = await runJjComputeOffUiThread(
      computeMultiFileUnifiedDiffInIsolate,
      JjMultiFileDiffInput(
        oldFiles: Map<String, String>.unmodifiable(oldFiles),
        newFiles: Map<String, String>.unmodifiable(currentFiles),
      ),
    );
    if (seq == hStore.diffSeq) {
      hStore.cachedDiffSignature = sig;
      hStore.cachedDiffText = diff;
      notifyStudioChanged();
    }
    return diff;
  }

  String computeUnifiedDiff({String? changeId}) {
    final hStore = jjHistoryStore;
    final targetId =
        changeId ?? hStore.selectedChangeId ?? jjSnapshots.lastOrNull?.changeId;
    final currentFiles = captureJjWorkspaceFiles();
    final sig = computeWorkingCopyDiffSignature(targetId, currentFiles);
    if (hStore.cachedDiffSignature == sig) {
      return hStore.cachedDiffText;
    }
    final oldFiles = resolveJjSnapshotFileTree(targetId);
    if (oldFiles == null) {
      if (targetId != null && targetId.isNotEmpty) {
        if (hStore.pendingBridgeDiffSignature != sig) {
          hStore.pendingBridgeDiffSignature = sig;
          final seq = ++hStore.diffSeq;
          unawaited(
            _queryBridgeJjUnifiedDiffAsync(targetId, currentFiles).then((
              String? diff,
            ) {
              if (hStore.pendingBridgeDiffSignature == sig) {
                hStore.pendingBridgeDiffSignature = null;
              }
              if (diff == null || seq != hStore.diffSeq) return;
              hStore.cachedDiffSignature = sig;
              hStore.cachedDiffText = diff;
              notifyStudioChanged();
            }),
          );
        }
        return hStore.cachedDiffText;
      }
      hStore.cachedDiffSignature = sig;
      hStore.cachedDiffText = kCleanWorkingCopyDiffSummary;
      return hStore.cachedDiffText;
    }
    final diff = computeMultiFileUnifiedDiffInIsolate(
      JjMultiFileDiffInput(oldFiles: oldFiles, newFiles: currentFiles),
    );
    hStore.cachedDiffSignature = sig;
    hStore.cachedDiffText = diff;
    return diff;
  }

  String peekOrScheduleUnifiedDiffForUiBuild({VoidCallback? onReady}) {
    final hStore = jjHistoryStore;
    final targetId =
        hStore.selectedChangeId ?? jjSnapshots.lastOrNull?.changeId;
    final currentFiles = captureJjWorkspaceFiles();
    final sig = computeWorkingCopyDiffSignature(targetId, currentFiles);
    if (hStore.cachedDiffSignature == sig) {
      return hStore.cachedDiffText;
    }
    final oldFiles = resolveJjSnapshotFileTree(targetId);
    if (oldFiles == null) {
      if (targetId != null && targetId.isNotEmpty) {
        if (hStore.pendingBridgeDiffSignature != sig) {
          hStore.pendingBridgeDiffSignature = sig;
          final seq = ++hStore.diffSeq;
          unawaited(
            _queryBridgeJjUnifiedDiffAsync(targetId, currentFiles).then((
              String? diff,
            ) {
              if (hStore.pendingBridgeDiffSignature == sig) {
                hStore.pendingBridgeDiffSignature = null;
              }
              if (diff == null || seq != hStore.diffSeq) return;
              hStore.cachedDiffSignature = sig;
              hStore.cachedDiffText = diff;
              onReady?.call();
            }),
          );
        }
        return hStore.cachedDiffText;
      }
      hStore.cachedDiffSignature = sig;
      hStore.cachedDiffText = kCleanWorkingCopyDiffSummary;
      return hStore.cachedDiffText;
    }
    final seq = ++hStore.diffSeq;
    unawaited(
      runJjComputeOffUiThread(
        computeMultiFileUnifiedDiffInIsolate,
        JjMultiFileDiffInput(
          oldFiles: Map<String, String>.unmodifiable(oldFiles),
          newFiles: Map<String, String>.unmodifiable(currentFiles),
        ),
      ).then((String diff) {
        if (seq != hStore.diffSeq) return;
        hStore.cachedDiffSignature = sig;
        hStore.cachedDiffText = diff;
        onReady?.call();
      }),
    );
    return hStore.cachedDiffText;
  }
}

/// Executes [callback] off the Flutter UI thread via [compute] (`Isolate`), falling back cleanly
/// to a microtask only inside synchronous `FakeAsync` widget-test zones where OS isolate ports pause.
Future<R> runJjComputeOffUiThread<Q, R>(
  ComputeCallback<Q, R> callback,
  Q message,
) {
  if (_isFakeAsyncTimerZone()) {
    return Future<R>.microtask(() => callback(message));
  }
  return compute<Q, R>(callback, message);
}

List<String> _orderedJjTreePaths(
  Map<String, String> oldFiles,
  Map<String, String> newFiles,
) {
  final all =
      SplayTreeSet<String>()
        ..addAll(oldFiles.keys)
        ..addAll(newFiles.keys);
  all.removeWhere(_isInternalProjectMetaFile);
  final ordered = <String>[];
  if (all.remove('main.tona')) {
    ordered.add('main.tona');
  }
  if (all.remove('main.vs')) {
    ordered.add('main.vs');
  }
  ordered.addAll(all);
  return ordered;
}

void _appendSingleFileLcsUnifiedDiff(
  StringBuffer buf,
  String path,
  String? oldText,
  String? newText,
) {
  if (oldText == newText) return;
  final a =
      oldText == null || oldText.isEmpty
          ? const <String>[]
          : oldText.split('\n');
  final b =
      newText == null || newText.isEmpty
          ? const <String>[]
          : newText.split('\n');
  final m = a.length;
  final n = b.length;
  final stride = n + 1;
  final dp = Int32List((m + 1) * stride);
  for (int i = m - 1; i >= 0; i--) {
    final row = i * stride;
    final nextRow = (i + 1) * stride;
    for (int j = n - 1; j >= 0; j--) {
      if (a[i] == b[j]) {
        dp[row + j] = 1 + dp[nextRow + j + 1];
      } else {
        final down = dp[nextRow + j];
        final right = dp[row + j + 1];
        dp[row + j] = down >= right ? down : right;
      }
    }
  }
  if (buf.isNotEmpty) {
    buf.writeln();
  }
  if (oldText != null && newText == null) {
    buf.write('--- a/$path\n+++ /dev/null\n');
  } else if (oldText == null && newText != null) {
    buf.write('--- /dev/null\n+++ b/$path\n');
  } else {
    buf.write('--- a/$path\n+++ b/$path\n');
  }
  buf.writeln('@@ -1,$m +1,$n @@');
  int i = 0;
  int j = 0;
  while (i < m || j < n) {
    if (i < m && j < n && a[i] == b[j]) {
      buf.writeln(' ${a[i]}');
      i++;
      j++;
    } else if (i < m &&
        (j == n || dp[(i + 1) * stride + j] >= dp[i * stride + j + 1])) {
      buf.writeln('-${a[i++]}');
    } else {
      buf.writeln('+${b[j++]}');
    }
  }
}

/// Top-level Isolate callback computing a unified diff across `main.tona` and all `tracks/*.tona` (`M41.10`).
String computeMultiFileUnifiedDiffInIsolate(JjMultiFileDiffInput input) {
  final paths = _orderedJjTreePaths(input.oldFiles, input.newFiles);
  final buf = StringBuffer();
  for (final path in paths) {
    final oldVal = input.oldFiles[path];
    final newVal = input.newFiles[path];
    if (oldVal == newVal) continue;
    _appendSingleFileLcsUnifiedDiff(buf, path, oldVal, newVal);
  }
  final rendered = buf.toString().trimRight();
  return rendered.isEmpty ? kCleanWorkingCopyDiffSummary : rendered;
}

bool _isMainImportDirectiveLine(String trimmed) {
  final clean =
      trimmed.endsWith(';')
          ? trimmed.substring(0, trimmed.length - 1).trim()
          : trimmed;
  final afterKw =
      clean.startsWith('use ')
          ? clean.substring(4).trim()
          : (clean.startsWith('import ') ? clean.substring(7).trim() : null);
  return afterKw != null && afterKw.startsWith('"tracks/');
}

String _recomposeMainAndTrackSources(
  String mainSource,
  Map<String, String> trackFiles,
) {
  if (trackFiles.isEmpty) return mainSource;
  final lines = mainSource.split('\n');
  final hasTrackUse = lines.any(
    (String l) => _isMainImportDirectiveLine(l.trim()),
  );
  if (!hasTrackUse) return mainSource;
  final keptMain = <String>[
    for (final String line in lines)
      if (!_isMainImportDirectiveLine(line.trim())) line,
  ];
  final out = StringBuffer(keptMain.join('\n').trimRight());
  final sortedPaths = trackFiles.keys.toList()..sort();
  for (final path in sortedPaths) {
    final body = (trackFiles[path] ?? '').trim();
    if (body.isEmpty) continue;
    if (out.isNotEmpty) out.write('\n\n');
    out.write(body);
  }
  out.write('\n');
  return out.toString();
}

/// Top-level Isolate callback preparing multi-file `jj` restoration payloads off the UI thread (`M41.10`).
JjMultiFileRestorePrepared prepareMultiFileRestoreInIsolate(
  JjMultiFileRestoreInput input,
) {
  final cleanFiles = <String, String>{
    for (final MapEntry<String, String> e in input.snapshotFiles.entries)
      if (!_isInternalProjectMetaFile(e.key))
        (e.key == 'main.vs' ? 'main.tona' : e.key): e.value,
  };
  final rawMain = cleanFiles['main.tona'] ?? input.fallbackJoinedSource;
  final trackOnly = <String, String>{
    for (final MapEntry<String, String> e in cleanFiles.entries)
      if (e.key != 'main.tona') e.key: e.value,
  };
  final recomposed =
      input.fallbackJoinedSource.trim().isNotEmpty &&
              !input.fallbackJoinedSource
                  .split('\n')
                  .any((String l) => _isMainImportDirectiveLine(l.trim()))
          ? input.fallbackJoinedSource
          : _recomposeMainAndTrackSources(rawMain, trackOnly);
  final pref =
      input.preferredActiveFile == 'main.vs'
          ? 'main.tona'
          : input.preferredActiveFile;
  final resolvedActive =
      (pref.isNotEmpty && (pref == 'main.tona' || cleanFiles.containsKey(pref)))
          ? pref
          : 'main.tona';
  return JjMultiFileRestorePrepared(
    recomposedMainSource: recomposed,
    restoredFiles: Map<String, String>.unmodifiable(cleanFiles),
    activeFile: resolvedActive,
  );
}

/// Selects ordered preview lines across all changed files in a multi-file unified diff (`M41.10`).
List<String> selectMultiFilePreviewDiffLines(
  String rawDiff, {
  int maxLines = 24,
}) {
  final out = <String>[];
  for (final String line in rawDiff.split('\n')) {
    if (line.trim().isEmpty) continue;
    if (line.startsWith('---') ||
        line.startsWith('+++') ||
        line.startsWith('@@') ||
        (line.startsWith('-') && line.trim().length > 1) ||
        (line.startsWith('+') && line.trim().length > 1)) {
      out.add(line);
      if (out.length >= maxLines) break;
    }
  }
  if (out.isNotEmpty) return out;
  return <String>[
    for (final String line in rawDiff.split('\n'))
      if (line.trim().isNotEmpty) line,
  ].take(maxLines).toList(growable: false);
}
