part of 'live_studio_right_inspector.dart';

extension TonaJjHistoryControllerExt on TonaStudioController {
  JjHistoryRuntimeStore get _jjStore => jjHistoryStore;
  Map<String, String> get jjBookmarks =>
      Map<String, String>.unmodifiable(_jjStore.bookmarks);
  List<JjSnapshotEntry> get jjHistorySnapshots => jjSnapshots;
  String get jjActiveBranch => _jjStore.activeBranch;
  String? get selectedHistoryChangeId => _jjStore.selectedChangeId;
  set selectedHistoryChangeId(String? id) {
    _jjStore.selectedChangeId = id;
    _jjStore.cachedDiffSignature = null;
  }

  String get selectedHistoryUnifiedDiff => computeUnifiedDiff();
  void setJjTonaProjectDir(String dirPath) => _jjStore.projectDir = dirPath;
  void setProjectScale(String root, String scale) {
    setActiveTrackRootNote(root);
    setActiveTrackScale(scale);
  }

  void createOrSelectTrackFile(String path, {String? initialCode}) {
    spawnTrackFile(path, initialSource: initialCode);
    selectTrackFile(path);
  }

  void _bumpRevisionCleanly() {
    final nextRev = math.max(revision, store.currentRev?.value ?? 0) + 1;
    handleServerEnvelope(
      ServerEnvelopeStateDelta(
        delta: StateDelta(
          rev: Rev(nextRev),
          changedSlices: const <StudioSlice>[],
        ),
      ),
    );
  }

  Future<void> _writeMultiFileTreeToDisk(
    Map<String, String> files, {
    required bool forceSync,
  }) async {
    if (kIsWeb) return;
    final root = _jjStore.projectDir;
    if (root == null || root.isEmpty) return;
    if (forceSync || isRunningInFakeAsyncZone()) {
      try {
        for (final entry in files.entries) {
          final target = File('$root/${entry.key}')
            ..parent.createSync(recursive: true);
          target.writeAsStringSync(entry.value);
        }
        final tracksDir = Directory('$root/tracks');
        if (tracksDir.existsSync()) {
          for (final item in tracksDir.listSync()) {
            if (item is File &&
                (item.path.endsWith('.tona') || item.path.endsWith('.vs'))) {
              final rel = 'tracks/${item.uri.pathSegments.last}';
              if (!files.containsKey(rel)) item.deleteSync();
            }
          }
        }
      } on FileSystemException catch (err) {
        debugPrint('Failed writing working .tona snapshot files: $err');
      }
      return;
    }
    try {
      for (final entry in files.entries) {
        final target = File('$root/${entry.key}');
        await target.parent.create(recursive: true);
        await target.writeAsString(entry.value);
      }
      final tracksDir = Directory('$root/tracks');
      if (await tracksDir.exists()) {
        await for (final item in tracksDir.list()) {
          if (item is File &&
              (item.path.endsWith('.tona') || item.path.endsWith('.vs'))) {
            final rel = 'tracks/${item.uri.pathSegments.last}';
            if (!files.containsKey(rel)) await item.delete();
          }
        }
      }
    } on FileSystemException catch (err) {
      debugPrint('Failed writing working .tona snapshot files async: $err');
    }
  }

  Future<void> _persistCommitTreeToDisk(
    JjSnapshotEntry entry,
    String activeFile,
    Map<String, String> files, {
    required bool forceSync,
  }) async {
    if (kIsWeb) return;
    final root = _jjStore.projectDir;
    if (root == null || root.isEmpty) return;
    final activeCode = files[activeFile] ?? files['main.tona'] ?? sourceCode;
    final commitJson = jsonEncode(<String, Object?>{
      'commit_id': entry.commitId,
      'change_id': entry.changeId,
      'author': entry.author,
      'timestamp_ms': entry.timestampUnixMs,
      'description': entry.description,
      'file': activeFile,
      'source': activeCode,
      'files': files,
    });
    final bookmarksJson = jsonEncode(<String, Object?>{
      'active_branch': _jjStore.activeBranch,
      'bookmarks': _jjStore.bookmarks,
    });
    if (forceSync || isRunningInFakeAsyncZone()) {
      try {
        final commitsDir = Directory('$root/.tona/commits')
          ..createSync(recursive: true);
        File(
          '${commitsDir.path}/${entry.commitId}.json',
        ).writeAsStringSync(commitJson);
        File('$root/.tona/bookmarks.json').writeAsStringSync(bookmarksJson);
      } on FileSystemException catch (err) {
        debugPrint('Failed persisting .tona commit metadata: $err');
      }
      await _writeMultiFileTreeToDisk(files, forceSync: true);
      return;
    }
    try {
      final commitsDir = Directory('$root/.tona/commits');
      await commitsDir.create(recursive: true);
      await File(
        '${commitsDir.path}/${entry.commitId}.json',
      ).writeAsString(commitJson);
      await File('$root/.tona/bookmarks.json').writeAsString(bookmarksJson);
    } on FileSystemException catch (err) {
      debugPrint('Failed persisting .tona commit metadata async: $err');
    }
    await _writeMultiFileTreeToDisk(files, forceSync: false);
  }

  JjSnapshotEntry saveJjSnapshot(String label) {
    final fileName = activeTrackFile.isNotEmpty ? activeTrackFile : 'main.tona';
    final entry = createJjSnapshot(label);
    final files = captureJjWorkspaceFiles();
    recordJjTreeSnapshotInMemory(entry, label, fileName, files);
    ++_jjStore.diffSeq;
    _jjStore.bookmarks[label] = entry.commitId;
    _jjStore.selectedChangeId = entry.changeId;
    _jjStore.cachedDiffText = kCleanWorkingCopyDiffSummary;
    _jjStore.cachedDiffSignature = computeWorkingCopyDiffSignature(
      entry.changeId,
      files,
    );
    unawaited(
      _persistCommitTreeToDisk(entry, fileName, files, forceSync: true),
    );
    _bumpRevisionCleanly();
    return entry;
  }

  /// Captures a multi-file `jj` snapshot and persists metadata off the Flutter UI thread (`M41.10`).
  Future<JjSnapshotEntry> saveJjSnapshotAsync(String label) async {
    final fileName = activeTrackFile.isNotEmpty ? activeTrackFile : 'main.tona';
    final entry = createJjSnapshot(label);
    final files = captureJjWorkspaceFiles();
    recordJjTreeSnapshotInMemory(entry, label, fileName, files);
    ++_jjStore.diffSeq;
    _jjStore.bookmarks[label] = entry.commitId;
    _jjStore.selectedChangeId = entry.changeId;
    _jjStore.cachedDiffText = kCleanWorkingCopyDiffSummary;
    _jjStore.cachedDiffSignature = computeWorkingCopyDiffSignature(
      entry.changeId,
      files,
    );
    await dispatchJjEventOffUiThread(<String, Object?>{
      'event_kind':
          webBridge != null && !bridge.isNativeFfiBound
              ? 'create_jj_snapshot'
              : 'jj_create_named_snapshot',
      'label': label,
      'bookmark_name': label,
      'description': label,
      'workspace_files': files,
    });
    await _persistCommitTreeToDisk(entry, fileName, files, forceSync: false);
    _bumpRevisionCleanly();
    return entry;
  }

  void _applyPreparedMultiFileRestore(
    JjMultiFileRestorePrepared prepared, {
    required String displayLabel,
  }) {
    final nonMainFiles = <String, String>{
      for (final entry in prepared.restoredFiles.entries)
        if (entry.key != 'main.tona') entry.key: entry.value,
    };
    final hadExistingMultiFiles =
        workspaceTrackFiles.any((p) => p != 'main.tona') ||
        trackFileSources.keys.any((p) => p != 'main.tona');
    if (nonMainFiles.isNotEmpty || hadExistingMultiFiles) {
      loadScript(
        prepared.recomposedMainSource,
        quantized: false,
        isProjectSwitch: true,
      );
      for (final entry in nonMainFiles.entries) {
        spawnTrackFile(entry.key, initialSource: entry.value);
        if (!entry.key.startsWith('tracks/')) {
          updateActiveFileSourceCode(
            entry.value,
            quantized: false,
            filePath: entry.key,
          );
        }
      }
      selectTrackFile(prepared.activeFile);
    } else {
      loadScript(prepared.recomposedMainSource, quantized: false);
    }
    setStatusBanner('Restored snapshot "$displayLabel"');
    _jjStore.lastTrackCount = arrangementTrackStrips.length;
    _jjStore.cachedDiffSignature = null;
    _bumpRevisionCleanly();
  }

  bool restoreJjSnapshot(String idOrLabel) {
    final (match, tree, keys) = lookupJjRestoreTarget(idOrLabel);
    if (match != null) {
      checkoutJjRevision(match.changeId);
      _jjStore.selectedChangeId = match.changeId;
    }
    if (tree != null) {
      final prepared = prepareMultiFileRestoreInIsolate(
        JjMultiFileRestoreInput(
          snapshotFiles: tree.files,
          fallbackJoinedSource: tree.joinedSource,
          preferredActiveFile: tree.activeFile,
        ),
      );
      _applyPreparedMultiFileRestore(
        prepared,
        displayLabel: match?.label ?? idOrLabel,
      );
      unawaited(
        _writeMultiFileTreeToDisk(prepared.restoredFiles, forceSync: true),
      );
      return true;
    }
    final savedCode =
        keys.map((k) => _jjStore.snapshotSources[k]).nonNulls.firstOrNull;
    final targetFile =
        keys.map((k) => _jjStore.snapshotFiles[k]).nonNulls.firstOrNull ??
        activeTrackFile;
    if (savedCode != null) {
      if (targetFile.isNotEmpty && targetFile != 'main.tona') {
        createOrSelectTrackFile(targetFile, initialCode: savedCode);
        updateActiveFileSourceCode(savedCode, quantized: false);
      } else {
        loadScript(savedCode, quantized: false);
      }
      unawaited(
        _writeMultiFileTreeToDisk(<String, String>{
          'main.tona': sourceCode,
          if (targetFile.isNotEmpty && targetFile != 'main.tona')
            targetFile: savedCode,
        }, forceSync: true),
      );
      setStatusBanner('Restored snapshot "${match?.label ?? idOrLabel}"');
    }
    _jjStore.lastTrackCount = arrangementTrackStrips.length;
    _jjStore.cachedDiffSignature = null;
    _bumpRevisionCleanly();
    return true;
  }

  /// Restores a multi-file `jj` snapshot (`main.tona` + `tracks/*.tona`) asynchronously off the UI thread (`M41.10`).
  Future<bool> restoreJjSnapshotAsync(String idOrLabel) async {
    final (match, tree, keys) = lookupJjRestoreTarget(idOrLabel);
    if (match != null) {
      checkoutJjRevision(match.changeId);
      _jjStore.selectedChangeId = match.changeId;
    }
    await dispatchJjEventOffUiThread(<String, Object?>{
      'event_kind':
          webBridge != null && !bridge.isNativeFfiBound
              ? 'restore_jj_snapshot'
              : 'jj_checkout_revision',
      'target_rev': match?.changeId ?? idOrLabel,
    });
    if (tree != null) {
      final prepared = await runJjComputeOffUiThread(
        prepareMultiFileRestoreInIsolate,
        JjMultiFileRestoreInput(
          snapshotFiles: tree.files,
          fallbackJoinedSource: tree.joinedSource,
          preferredActiveFile: tree.activeFile,
        ),
      );
      _applyPreparedMultiFileRestore(
        prepared,
        displayLabel: match?.label ?? idOrLabel,
      );
      await _writeMultiFileTreeToDisk(prepared.restoredFiles, forceSync: false);
      return true;
    }
    final savedCode =
        keys.map((k) => _jjStore.snapshotSources[k]).nonNulls.firstOrNull;
    if (savedCode != null) return restoreJjSnapshot(idOrLabel);
    _jjStore.lastTrackCount = arrangementTrackStrips.length;
    _jjStore.cachedDiffSignature = null;
    _bumpRevisionCleanly();
    return true;
  }

  JjSnapshotEntry createJjBranchOrFork(
    String branchName, {
    String? fromChangeId,
  }) {
    final cleanBranch =
        branchName.trim().isEmpty ? 'fork-main' : branchName.trim();
    final baseId = fromChangeId ?? _jjStore.selectedChangeId;
    final baseTree = baseId != null ? _jjStore.treeSnapshots[baseId] : null;
    final files = baseTree?.files ?? captureJjWorkspaceFiles();
    final fileName =
        baseTree?.activeFile ??
        (baseId != null ? _jjStore.snapshotFiles[baseId] : null) ??
        (activeTrackFile.isNotEmpty ? activeTrackFile : 'main.tona');
    forkProjectCopyOnWrite();
    final entry = createJjSnapshot('branch/fork: $cleanBranch');
    recordJjTreeSnapshotInMemory(entry, cleanBranch, fileName, files);
    _jjStore.activeBranch = cleanBranch;
    _jjStore.bookmarks[cleanBranch] = entry.commitId;
    _jjStore.selectedChangeId = entry.changeId;
    _jjStore.cachedDiffSignature = null;
    unawaited(
      _persistCommitTreeToDisk(entry, fileName, files, forceSync: true),
    );
    _bumpRevisionCleanly();
    return entry;
  }

  void deleteTrackWithAutoSnapshot(String trackId) {
    final trimmed = trackId.trim();
    final clean =
        trimmed.endsWith('.tona')
            ? trimmed.substring(0, trimmed.length - '.tona'.length)
            : (trimmed.endsWith('.vs')
                ? trimmed.substring(0, trimmed.length - '.vs'.length)
                : trimmed);
    if (clean.isEmpty) return;
    saveJjSnapshot('Auto-snapshot before delete track $trackId');
    dispatchStudioEvent(<String, dynamic>{
      'event_kind': 'delete_track',
      'track_id': trackId,
    });
    _jjStore.lastTrackCount = arrangementTrackStrips.length;
  }
}

extension _LiveStudioRightInspectorHistoryPart
    on LiveStudioRightInspectorState {
  Widget _buildAiPanel() => Container(
    key: RightDockKeys.panelAi,
    child: AiCoProducerDrawer(
      controller: widget.controller,
      showHeaderRow: false,
    ),
  );

  Widget _buildHistoryPanel(StudioThemeData studioTheme) => Container(
    key: RightDockKeys.panelHistory,
    color: studioTheme.surface,
    child: ListView(
      padding: const EdgeInsets.all(10.0),
      children: <Widget>[
        _buildSnapshotCreatorRow(studioTheme),
        const SizedBox(height: 10.0),
        _buildBranchForkRow(studioTheme),
        const SizedBox(height: 10.0),
        _buildActivePeersBox(widget.controller.remotePeers, studioTheme),
        const SizedBox(height: 10.0),
        _buildTimelineListBox(widget.controller.jjSnapshots, studioTheme),
        const SizedBox(height: 10.0),
        _buildUnifiedDiffPreviewBox(studioTheme),
      ],
    ),
  );

  InputDecoration _historyInputDeco(String hint, StudioThemeData studioTheme) {
    final activeCyan =
        (studioTheme.mode == StudioThemeMode.abletonLight ||
                studioTheme.background.computeLuminance() > 0.45)
            ? const Color(0xFF0369A1)
            : studioTheme.accentCyan;
    return InputDecoration(
      hintText: hint,
      hintStyle: TextStyle(
        fontFamily: AppConstants.monoFontFamily,
        fontSize: 10.0,
        fontFeatures: const <FontFeature>[FontFeature.tabularFigures()],
        color: studioTheme.mutedText,
      ),
      filled: true,
      fillColor: studioTheme.card,
      contentPadding: const EdgeInsets.symmetric(horizontal: 8.0),
      border: OutlineInputBorder(
        borderRadius: BorderRadius.circular(5.0),
        borderSide: BorderSide.none,
      ),
      enabledBorder: OutlineInputBorder(
        borderRadius: BorderRadius.circular(5.0),
        borderSide: BorderSide.none,
      ),
      focusedBorder: OutlineInputBorder(
        borderRadius: BorderRadius.circular(5.0),
        borderSide: BorderSide(color: activeCyan, width: 0.8),
      ),
    );
  }

  Widget _buildHistorySectionBadge(
    Key key,
    String text,
    StudioThemeData studioTheme,
  ) => Container(
    key: key,
    height: 20.0,
    padding: const EdgeInsets.symmetric(horizontal: 6.0),
    decoration: BoxDecoration(
      color: Colors.transparent,
      borderRadius: BorderRadius.circular(5.0),
      border: Border.all(color: Colors.transparent, width: 0.8),
    ),
    child: Center(
      widthFactor: 1.0,
      child: Text(
        text,
        style: TextStyle(
          fontFamily: AppConstants.monoFontFamily,
          fontSize: 10.5,
          height: 1.0,
          fontWeight: FontWeight.w700,
          fontFeatures: const <FontFeature>[FontFeature.tabularFigures()],
          color: studioTheme.primaryText,
        ),
      ),
    ),
  );

  Widget _buildSnapshotCreatorRow(StudioThemeData studioTheme) {
    final isLight =
        studioTheme.mode == StudioThemeMode.abletonLight ||
        studioTheme.background.computeLuminance() > 0.45;
    final activeCyan =
        isLight ? const Color(0xFF0369A1) : studioTheme.accentCyan;
    final hasSnapshotText = _snapshotLabelController.text.trim().isNotEmpty;
    final saveBtnBg =
        hasSnapshotText ? activeCyan : studioTheme.interactiveSurface;
    final saveBtnSide =
        hasSnapshotText
            ? BorderSide(color: activeCyan, width: 0.8)
            : BorderSide.none;
    final saveBtnFg =
        hasSnapshotText
            ? (isLight ? Colors.white : Colors.black)
            : studioTheme.secondaryText;
    return Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: <Widget>[
        GestureDetector(
          behavior: HitTestBehavior.opaque,
          onDoubleTap:
              () => _refreshInspectorState(
                () => _snapshotLabelController.clear(),
              ),
          child: _buildHistorySectionBadge(
            const Key('inspector_history_section_badge_snapshot'),
            'Create Snapshot',
            studioTheme,
          ),
        ),
        const SizedBox(height: 6.0),
        Row(
          children: <Widget>[
            Expanded(
              child: SizedBox(
                height: 28.0,
                child: StudioTextInputRegion(
                  child: TextField(
                    key: RightDockKeys.historySnapshotLabelField,
                    controller: _snapshotLabelController,
                    onChanged: (_) => _refreshInspectorState(() {}),
                    selectionControls: EmptyTextSelectionControls(),
                    decoration: _historyInputDeco(
                      'Bookmark label...',
                      studioTheme,
                    ),
                    style: TextStyle(
                      fontFamily: AppConstants.monoFontFamily,
                      fontSize: 10.5,
                      fontFeatures: const <FontFeature>[
                        FontFeature.tabularFigures(),
                      ],
                      color: studioTheme.primaryText,
                    ),
                  ),
                ),
              ),
            ),
            const SizedBox(width: 6.0),
            ElevatedButton(
              key: RightDockKeys.historySaveSnapshotButton,
              onPressed: () {
                widget.controller.saveJjSnapshot(
                  _snapshotLabelController.text.isNotEmpty
                      ? _snapshotLabelController.text
                      : 'Snapshot',
                );
                _snapshotLabelController.clear();
                _refreshInspectorState(() {});
              },
              style: ElevatedButton.styleFrom(
                backgroundColor: saveBtnBg,
                foregroundColor: saveBtnFg,
                elevation: 0.0,
                shadowColor: Colors.transparent,
                surfaceTintColor: Colors.transparent,
                padding: const EdgeInsets.symmetric(horizontal: 10.0),
                minimumSize: const Size(0, 28.0),
                fixedSize: const Size.fromHeight(28.0),
                tapTargetSize: MaterialTapTargetSize.shrinkWrap,
                visualDensity: VisualDensity.compact,
                shape: RoundedRectangleBorder(
                  borderRadius: BorderRadius.circular(5.0),
                  side: saveBtnSide,
                ),
              ),
              child: Text(
                'Save',
                style: TextStyle(
                  fontSize: 10.0,
                  height: 1.0,
                  fontWeight:
                      hasSnapshotText ? FontWeight.w700 : FontWeight.w600,
                  fontFeatures: const <FontFeature>[
                    FontFeature.tabularFigures(),
                  ],
                  color: saveBtnFg,
                ),
              ),
            ),
          ],
        ),
      ],
    );
  }

  Widget _buildBranchForkRow(StudioThemeData studioTheme) {
    final bookmarks = widget.controller.jjBookmarks;
    final isLight =
        studioTheme.mode == StudioThemeMode.abletonLight ||
        studioTheme.background.computeLuminance() > 0.45;
    final activeTeal =
        isLight ? const Color(0xFF0F766E) : studioTheme.accentTeal;
    return Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: <Widget>[
        GestureDetector(
          behavior: HitTestBehavior.opaque,
          onDoubleTap:
              () => _refreshInspectorState(() => _branchNameController.clear()),
          child: _buildHistorySectionBadge(
            const Key('inspector_history_section_badge_branch'),
            'Create Branch / Fork',
            studioTheme,
          ),
        ),
        const SizedBox(height: 6.0),
        Row(
          children: <Widget>[
            Expanded(
              child: SizedBox(
                height: 28.0,
                child: StudioTextInputRegion(
                  child: TextField(
                    key: RightDockKeys.historyBranchNameField,
                    controller: _branchNameController,
                    selectionControls: EmptyTextSelectionControls(),
                    decoration: _historyInputDeco(
                      'Branch / bookmark name...',
                      studioTheme,
                    ),
                    style: TextStyle(
                      fontFamily: AppConstants.monoFontFamily,
                      fontSize: 10.5,
                      fontFeatures: const <FontFeature>[
                        FontFeature.tabularFigures(),
                      ],
                      color: studioTheme.primaryText,
                    ),
                  ),
                ),
              ),
            ),
            const SizedBox(width: 6.0),
            ElevatedButton(
              key: RightDockKeys.historyCreateBranchForkButton,
              onPressed: () {
                widget.controller.createJjBranchOrFork(
                  _branchNameController.text.isNotEmpty
                      ? _branchNameController.text
                      : 'fork-branch',
                );
                _branchNameController.clear();
                _refreshInspectorState(() {});
              },
              style: ElevatedButton.styleFrom(
                backgroundColor: studioTheme.interactiveSurface,
                foregroundColor: studioTheme.primaryText,
                elevation: 0.0,
                shadowColor: Colors.transparent,
                surfaceTintColor: Colors.transparent,
                padding: const EdgeInsets.symmetric(horizontal: 10.0),
                minimumSize: const Size(0, 28.0),
                fixedSize: const Size.fromHeight(28.0),
                tapTargetSize: MaterialTapTargetSize.shrinkWrap,
                visualDensity: VisualDensity.compact,
                shape: RoundedRectangleBorder(
                  borderRadius: BorderRadius.circular(5.0),
                  side: BorderSide(color: studioTheme.divider, width: 0.8),
                ),
              ),
              child: Text(
                'Branch / Fork',
                style: TextStyle(
                  fontSize: 10.0,
                  height: 1.0,
                  fontWeight: FontWeight.w600,
                  fontFeatures: const <FontFeature>[
                    FontFeature.tabularFigures(),
                  ],
                  color: studioTheme.primaryText,
                ),
              ),
            ),
          ],
        ),
        if (bookmarks.isNotEmpty) ...<Widget>[
          const SizedBox(height: 6.0),
          Container(
            key: RightDockKeys.historyBookmarkList,
            child: Wrap(
              spacing: 4.0,
              runSpacing: 4.0,
              children:
                  bookmarks.entries.map((e) {
                    final shortRev =
                        e.value.startsWith('commit_')
                            ? e.value.substring(7)
                            : (e.value.startsWith('snap_')
                                ? e.value.substring(5)
                                : e.value);
                    return InkWell(
                      key: Key('history_bookmark_chip_${e.key}'),
                      onTap: () {
                        unawaited(
                          widget.controller.restoreJjSnapshotAsync(e.key).then((
                            _,
                          ) {
                            if (mounted) _refreshInspectorState(() {});
                          }),
                        );
                      },
                      child: Container(
                        key: Key('history_bookmark_badge_${e.key}'),
                        height: 20.0,
                        padding: const EdgeInsets.symmetric(horizontal: 6.0),
                        decoration: BoxDecoration(
                          color: activeTeal.withValues(alpha: 0.16),
                          borderRadius: BorderRadius.circular(5.0),
                          border: Border.all(color: activeTeal, width: 0.8),
                        ),
                        child: Center(
                          widthFactor: 1.0,
                          child: Text(
                            '${e.key} -> ${shortRev.substring(0, math.min(8, shortRev.length))}',
                            style: TextStyle(
                              fontFamily: AppConstants.monoFontFamily,
                              fontSize: 10.0,
                              height: 1.0,
                              fontFeatures: const <FontFeature>[
                                FontFeature.tabularFigures(),
                              ],
                              color: activeTeal,
                            ),
                          ),
                        ),
                      ),
                    );
                  }).toList(),
            ),
          ),
        ],
      ],
    );
  }

  Widget _buildActivePeersBox(
    List<PeerPresence> peers,
    StudioThemeData studioTheme,
  ) => Column(
    crossAxisAlignment: CrossAxisAlignment.start,
    children: <Widget>[
      GestureDetector(
        behavior: HitTestBehavior.opaque,
        onDoubleTap:
            () => showSessionCommunityDialog(context, widget.controller),
        child: _buildHistorySectionBadge(
          const Key('inspector_history_section_badge_peers'),
          'Active Session Peers & Chat (${peers.length + 1})',
          studioTheme,
        ),
      ),
      const SizedBox(height: 6.0),
      Container(
        key: RightDockKeys.historyPeersList,
        child: SessionPeerChatPanel(
          controller: widget.controller,
          maxChatHeight:
              widget.controller.sessionChatMessages.isEmpty ? 84.0 : 140.0,
        ),
      ),
    ],
  );

  Widget _buildTimelineListBox(
    List<JjSnapshotEntry> snapshots,
    StudioThemeData studioTheme,
  ) => Column(
    crossAxisAlignment: CrossAxisAlignment.start,
    children: <Widget>[
      GestureDetector(
        behavior: HitTestBehavior.opaque,
        onDoubleTap:
            () => _refreshInspectorState(
              () => widget.controller.selectedHistoryChangeId = null,
            ),
        child: _buildHistorySectionBadge(
          const Key('inspector_history_section_badge_timeline'),
          'Version History',
          studioTheme,
        ),
      ),
      const SizedBox(height: 6.0),
      Container(
        key: RightDockKeys.historySnapshotList,
        child:
            snapshots.isEmpty
                ? GestureDetector(
                  behavior: HitTestBehavior.opaque,
                  onDoubleTap: () {
                    widget.controller.saveJjSnapshot('Snapshot');
                    _refreshInspectorState(() {});
                  },
                  child: Container(
                    key: const Key('history_timeline_empty_badge'),
                    height: 24.0,
                    padding: const EdgeInsets.symmetric(horizontal: 6.0),
                    decoration: BoxDecoration(
                      color: Colors.transparent,
                      borderRadius: BorderRadius.circular(5.0),
                      border: Border.all(color: Colors.transparent, width: 0.8),
                    ),
                    child: Center(
                      widthFactor: 1.0,
                      child: Text(
                        'No snapshots saved yet',
                        style: TextStyle(
                          fontFamily: AppConstants.monoFontFamily,
                          fontSize: 10.0,
                          height: 1.0,
                          fontFeatures: const <FontFeature>[
                            FontFeature.tabularFigures(),
                          ],
                          color: studioTheme.secondaryText,
                        ),
                      ),
                    ),
                  ),
                )
                : Column(
                  children: <Widget>[
                    for (final snap in snapshots)
                      _buildSnapshotCommitRow(snap, studioTheme),
                  ],
                ),
      ),
    ],
  );

  Widget _buildSnapshotCommitRow(
    JjSnapshotEntry snap,
    StudioThemeData studioTheme,
  ) {
    final isSelected =
        widget.controller.selectedHistoryChangeId == snap.changeId;
    final isLight =
        studioTheme.mode == StudioThemeMode.abletonLight ||
        studioTheme.background.computeLuminance() > 0.45;
    final activeCyan =
        isLight ? const Color(0xFF0369A1) : studioTheme.accentCyan;
    final activeTeal =
        isLight ? const Color(0xFF0F766E) : studioTheme.accentTeal;
    final dt = DateTime.fromMillisecondsSinceEpoch(
      snap.timestampUnixMs,
      isUtc: true,
    );
    final tsStr =
        '${dt.hour.toString().padLeft(2, '0')}:${dt.minute.toString().padLeft(2, '0')}:${dt.second.toString().padLeft(2, '0')}';
    final initials =
        snap.author.trim().isNotEmpty
            ? snap.author
                .trim()
                .substring(0, math.min(2, snap.author.trim().length))
                .toUpperCase()
            : 'TN';
    final shortAuthor =
        snap.author.contains(' ') ? snap.author.split(' ').first : snap.author;
    return TonaZeroLatencyTap.ink(
      gestureKey: Key('history_commit_row_${snap.changeId}'),
      onTap: () {
        _refreshInspectorState(
          () => widget.controller.selectedHistoryChangeId = snap.changeId,
        );
        unawaited(
          widget.controller
              .computeUnifiedDiffAsync(changeId: snap.changeId)
              .then((_) {
                if (mounted) _refreshInspectorState(() {});
              }),
        );
      },
      onDoubleTap: () {
        unawaited(
          widget.controller.restoreJjSnapshotAsync(snap.changeId).then((_) {
            if (mounted) _refreshInspectorState(() {});
          }),
        );
      },
      child: Container(
        key: Key('history_commit_row_card_${snap.changeId}'),
        margin: const EdgeInsets.only(bottom: 6.0),
        padding: const EdgeInsets.symmetric(horizontal: 5.0, vertical: 6.0),
        decoration: BoxDecoration(
          color:
              isSelected
                  ? activeCyan.withValues(alpha: isLight ? 0.08 : 0.12)
                  : Colors.transparent,
          borderRadius: BorderRadius.circular(5.0),
          border: Border.all(
            color: isSelected ? activeCyan : Colors.transparent,
            width: 0.8,
          ),
        ),
        child: Row(
          children: <Widget>[
            Container(
              key: Key('history_commit_avatar_${snap.changeId}'),
              width: 18.0,
              height: 18.0,
              alignment: Alignment.center,
              decoration: BoxDecoration(
                color: Colors.transparent,
                borderRadius: BorderRadius.circular(5.0),
                border: Border.all(color: Colors.transparent, width: 0.8),
              ),
              child: Text(
                initials,
                style: TextStyle(
                  fontFamily: AppConstants.monoFontFamily,
                  fontSize: 10.0,
                  height: 1.0,
                  fontWeight: FontWeight.w700,
                  fontFeatures: const <FontFeature>[
                    FontFeature.tabularFigures(),
                  ],
                  color: isSelected ? activeCyan : studioTheme.secondaryText,
                ),
              ),
            ),
            const SizedBox(width: 5.0),
            Expanded(
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.start,
                children: <Widget>[
                  Container(
                    key: Key('history_commit_label_badge_${snap.changeId}'),
                    height: 18.0,
                    padding: const EdgeInsets.symmetric(horizontal: 2.0),
                    decoration: BoxDecoration(
                      color: Colors.transparent,
                      borderRadius: BorderRadius.circular(5.0),
                      border: Border.all(color: Colors.transparent, width: 0.8),
                    ),
                    child: Center(
                      widthFactor: 1.0,
                      child: Text(
                        snap.label,
                        maxLines: 1,
                        overflow: TextOverflow.ellipsis,
                        style: TextStyle(
                          fontFamily: AppConstants.monoFontFamily,
                          fontSize: 10.0,
                          letterSpacing: snap.label.length >= 18 ? -0.55 : 0.0,
                          height: 1.0,
                          fontWeight: FontWeight.w600,
                          fontFeatures: const <FontFeature>[
                            FontFeature.tabularFigures(),
                          ],
                          color:
                              isSelected ? activeCyan : studioTheme.primaryText,
                        ),
                      ),
                    ),
                  ),
                  const SizedBox(height: 1.5),
                  Container(
                    key: Key('history_commit_timestamp_${snap.changeId}'),
                    height: 15.0,
                    padding: const EdgeInsets.symmetric(horizontal: 2.0),
                    decoration: BoxDecoration(
                      color: Colors.transparent,
                      borderRadius: BorderRadius.circular(5.0),
                      border: Border.all(color: Colors.transparent, width: 0.8),
                    ),
                    child: Center(
                      widthFactor: 1.0,
                      child: Text(
                        '${snap.changeId.substring(0, math.min(8, snap.changeId.length))} · $shortAuthor · $tsStr',
                        maxLines: 1,
                        overflow: TextOverflow.ellipsis,
                        style: TextStyle(
                          fontFamily: AppConstants.monoFontFamily,
                          fontSize: 10.0,
                          letterSpacing: -0.75,
                          height: 1.0,
                          fontFeatures: const <FontFeature>[
                            FontFeature.tabularFigures(),
                          ],
                          color: studioTheme.mutedText,
                        ),
                      ),
                    ),
                  ),
                ],
              ),
            ),
            InkWell(
              key: Key('history_fork_${snap.changeId}'),
              borderRadius: BorderRadius.circular(5.0),
              onTap: () {
                final baseLabel =
                    snap.label.startsWith('branch/fork: ')
                        ? snap.label.substring(13)
                        : ((snap.label == 'Initial Working Copy' ||
                                snap.label == 'Initial session state')
                            ? 'init'
                            : snap.label);
                widget.controller.createJjBranchOrFork(
                  'fork-$baseLabel',
                  fromChangeId: snap.changeId,
                );
                _refreshInspectorState(() {});
              },
              child: Container(
                height: 22.0,
                padding: const EdgeInsets.symmetric(horizontal: 5.0),
                decoration: BoxDecoration(
                  color:
                      isSelected
                          ? activeTeal.withValues(alpha: 0.14)
                          : studioTheme.interactiveSurface,
                  borderRadius: BorderRadius.circular(5.0),
                  border: Border.all(
                    color: isSelected ? activeTeal : studioTheme.divider,
                    width: 0.8,
                  ),
                ),
                child: Center(
                  widthFactor: 1.0,
                  child: Text(
                    'Fork',
                    style: TextStyle(
                      fontFamily: AppConstants.monoFontFamily,
                      fontSize: 10.0,
                      height: 1.0,
                      fontWeight: FontWeight.w600,
                      fontFeatures: const <FontFeature>[
                        FontFeature.tabularFigures(),
                      ],
                      color:
                          isSelected ? activeTeal : studioTheme.secondaryText,
                    ),
                  ),
                ),
              ),
            ),
            const SizedBox(width: 4.0),
            InkWell(
              key: Key('history_restore_${snap.changeId}'),
              borderRadius: BorderRadius.circular(5.0),
              onTap: () {
                unawaited(
                  widget.controller.restoreJjSnapshotAsync(snap.changeId).then((
                    _,
                  ) {
                    if (mounted) _refreshInspectorState(() {});
                  }),
                );
              },
              child: Container(
                key: Key('history_restore_label_${snap.label}'),
                height: 22.0,
                padding: const EdgeInsets.symmetric(horizontal: 5.0),
                decoration: BoxDecoration(
                  color:
                      isSelected
                          ? activeCyan.withValues(alpha: isLight ? 0.14 : 0.2)
                          : studioTheme.interactiveSurface,
                  borderRadius: BorderRadius.circular(5.0),
                  border: Border.all(
                    color: isSelected ? activeCyan : studioTheme.divider,
                    width: 0.8,
                  ),
                ),
                child: Center(
                  widthFactor: 1.0,
                  child: Text(
                    'Restore',
                    style: TextStyle(
                      fontFamily: AppConstants.monoFontFamily,
                      fontSize: 10.0,
                      height: 1.0,
                      fontWeight: FontWeight.w600,
                      fontFeatures: const <FontFeature>[
                        FontFeature.tabularFigures(),
                      ],
                      color:
                          isSelected ? activeCyan : studioTheme.secondaryText,
                    ),
                  ),
                ),
              ),
            ),
          ],
        ),
      ),
    );
  }

  Widget _buildUnifiedDiffPreviewBox(StudioThemeData studioTheme) {
    final rawDiff = widget.controller.peekOrScheduleUnifiedDiffForUiBuild(
      onReady: () {
        if (mounted) _refreshInspectorState(() {});
      },
    );
    final isCleanDiff =
        rawDiff == kCleanWorkingCopyDiffSummary ||
        rawDiff.contains('No differences relative to working copy') ||
        rawDiff.trim().isEmpty;
    final diffLines =
        isCleanDiff
            ? const <String>[]
            : selectMultiFilePreviewDiffLines(rawDiff, maxLines: 24);
    final showCleanSummary = isCleanDiff || diffLines.isEmpty;
    final isLight =
        studioTheme.mode == StudioThemeMode.abletonLight ||
        studioTheme.background.computeLuminance() > 0.45;
    final activeCyan =
        isLight ? const Color(0xFF0369A1) : studioTheme.accentCyan;
    final addColor =
        isLight ? const Color(0xFF047857) : const Color(0xFF34D399);
    final remColor =
        isLight ? const Color(0xFFBE123C) : const Color(0xFFFB7185);
    return Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: <Widget>[
        GestureDetector(
          behavior: HitTestBehavior.opaque,
          onDoubleTap:
              () => _refreshInspectorState(
                () => widget.controller.selectedHistoryChangeId = null,
              ),
          child: _buildHistorySectionBadge(
            const Key('inspector_history_section_badge_diff'),
            'Unified Diff Preview',
            studioTheme,
          ),
        ),
        const SizedBox(height: 6.0),
        KeyedSubtree(
          key: const Key('inspector_history_unified_diff_preview'),
          child: Container(
            key: RightDockKeys.historyUnifiedDiffPreview,
            width: double.infinity,
            padding: const EdgeInsets.symmetric(horizontal: 8.0, vertical: 7.0),
            decoration: BoxDecoration(
              color: studioTheme.card,
              borderRadius: BorderRadius.circular(5.0),
              border: Border.all(color: studioTheme.divider, width: 0.8),
            ),
            child:
                showCleanSummary
                    ? Text(
                      'Working copy clean · no uncommitted changes',
                      maxLines: 1,
                      overflow: TextOverflow.ellipsis,
                      style: TextStyle(
                        fontFamily: AppConstants.monoFontFamily,
                        fontSize: 10.0,
                        height: 1.0,
                        fontWeight: FontWeight.w500,
                        fontFeatures: const <FontFeature>[
                          FontFeature.tabularFigures(),
                        ],
                        color: studioTheme.secondaryText,
                      ),
                    )
                    : Text.rich(
                      TextSpan(
                        style: TextStyle(
                          fontFamily: AppConstants.monoFontFamily,
                          fontSize: 10.0,
                          height: 1.25,
                          fontFeatures: const <FontFeature>[
                            FontFeature.tabularFigures(),
                          ],
                          color: studioTheme.primaryText,
                        ),
                        children: <InlineSpan>[
                          for (int i = 0; i < diffLines.length; i++)
                            TextSpan(
                              text:
                                  i == diffLines.length - 1
                                      ? diffLines[i]
                                      : '${diffLines[i]}\n',
                              style: TextStyle(
                                fontFamily: AppConstants.monoFontFamily,
                                fontSize: 10.0,
                                height: 1.25,
                                fontWeight:
                                    (diffLines[i].startsWith('+') ||
                                            diffLines[i].startsWith('-'))
                                        ? FontWeight.w600
                                        : FontWeight.w500,
                                fontFeatures: const <FontFeature>[
                                  FontFeature.tabularFigures(),
                                ],
                                color:
                                    diffLines[i].startsWith('@@') ||
                                            diffLines[i].startsWith('---') ||
                                            diffLines[i].startsWith('+++')
                                        ? activeCyan
                                        : (diffLines[i].startsWith('+')
                                            ? addColor
                                            : (diffLines[i].startsWith('-')
                                                ? remColor
                                                : studioTheme.primaryText)),
                              ),
                            ),
                        ],
                      ),
                    ),
          ),
        ),
      ],
    );
  }
}
