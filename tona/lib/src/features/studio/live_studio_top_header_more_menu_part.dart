part of 'live_studio_app_shell.dart';

double _resolveShellBeatsPerBar(TonaStudioController ctrl) {
  final String ts = ctrl.transport.timeSignature;
  final int slash = ts.indexOf('/');
  final int numVal =
      slash > 0 ? (int.tryParse(ts.substring(0, slash).trim()) ?? 4) : 4;
  final int denVal =
      slash > 0 ? (int.tryParse(ts.substring(slash + 1).trim()) ?? 4) : 4;
  return (numVal > 0 && denVal > 0) ? numVal * (4.0 / denVal) : 4.0;
}

/// Returns `null` when [activePresetName] matches or duplicates [sessionTitle] (`Title · Title`),
/// otherwise returns the trimmed secondary subtitle (`M40.5`).
String? resolveDistinctTopBarPresetSubtitle(
  String sessionTitle,
  String activePresetName,
) {
  final cleanTitle = sessionTitle.trim();
  final cleanPreset = activePresetName.trim();
  if (cleanPreset.isEmpty) return null;
  String norm(String s) =>
      s.replaceFirst('#', '').trim().toLowerCase().replaceAll('  ', ' ');
  final nTitle = norm(cleanTitle);
  final nPreset = norm(cleanPreset);
  if (nPreset.isEmpty || nPreset == nTitle) return null;
  for (final seg in cleanTitle.split('·')) {
    if (norm(seg) == nPreset) return null;
  }
  return cleanPreset;
}

bool _isAsciiHexCodeUnit(int cu) =>
    (cu >= 0x30 && cu <= 0x39) ||
    (cu >= 0x41 && cu <= 0x46) ||
    (cu >= 0x61 && cu <= 0x66);

bool _isLikelyMachineSlugToken(String token) {
  if (token.length < 7) return false;
  int digits = 0;
  int letters = 0;
  int vowels = 0;
  for (int i = 0; i < token.length; i++) {
    final cu = token.codeUnitAt(i);
    final isDigit = cu >= 0x30 && cu <= 0x39;
    final isLower = cu >= 0x61 && cu <= 0x7A;
    if (!isDigit && !isLower) return false;
    if (isDigit) {
      digits++;
    } else {
      letters++;
      if (cu == 0x61 || cu == 0x65 || cu == 0x69 || cu == 0x6F || cu == 0x75) {
        vowels++;
      }
    }
  }
  if (digits >= 1 && letters >= 2) return true;
  // Pure-numeric epoch millisecond/second timestamps (e.g. `1796030141874`) have >= 8 digits.
  if (token.length >= 8 && digits == token.length) return true;
  // Base36 millisecond timestamps (e.g. `mwzvzcev`) are 8-char consonant-dense lowercase tokens.
  if (token.length >= 8 && token.startsWith('m') && vowels <= 2) return true;
  return false;
}

/// Returns `true` when [rawTitle] looks like an unhydrated `/#s=<id>` URL hash,
/// UUID, hex digest, or machine session slug (`e2e-...`, `sess-...`, `room-...`,
/// or space-split lowercase `<prefix ...> <slug_or_timestamp>`) without using `RegExp` (`M40.8h`).
bool isRawSessionHashOrSlugTitle(String rawTitle) {
  final s = rawTitle.trim();
  if (s.isEmpty) return false;
  if (s.contains(' ')) {
    final tokens = s
        .split(' ')
        .where((String t) => t.isNotEmpty)
        .toList(growable: false);
    if (tokens.length >= 2 &&
        tokens.every((String t) => t == t.toLowerCase()) &&
        _isLikelyMachineSlugToken(tokens.last)) {
      return true;
    }
    return false;
  }
  final lower = s.toLowerCase();
  if (lower.startsWith('/#s=') ||
      lower.startsWith('#s=') ||
      lower.startsWith('?s=') ||
      lower.startsWith('s=')) {
    return true;
  }
  const machinePrefixes = <String>[
    'e2e-',
    'e2e_',
    'sess-',
    'sess_',
    'session-',
    'session_',
    'room-',
    'room_',
    'collab-',
    'collab_',
    'tona-sess-',
    'vibe-sess-',
    'tmp-',
    'tmp_',
  ];
  for (final p in machinePrefixes) {
    if (lower.startsWith(p) && lower.length > p.length) return true;
  }
  if (lower.length == 36 &&
      lower.codeUnitAt(8) == 0x2D &&
      lower.codeUnitAt(13) == 0x2D &&
      lower.codeUnitAt(18) == 0x2D &&
      lower.codeUnitAt(23) == 0x2D) {
    bool uuidValid = true;
    for (int i = 0; i < 36; i++) {
      if (i == 8 || i == 13 || i == 18 || i == 23) continue;
      if (!_isAsciiHexCodeUnit(lower.codeUnitAt(i))) {
        uuidValid = false;
        break;
      }
    }
    if (uuidValid) return true;
  }
  if (lower.length >= 8) {
    bool allHex = true;
    bool allAlnum = true;
    int digitCount = 0;
    int letterCount = 0;
    for (int i = 0; i < lower.length; i++) {
      final cu = lower.codeUnitAt(i);
      final isDigit = cu >= 0x30 && cu <= 0x39;
      final isLowerLetter = cu >= 0x61 && cu <= 0x7A;
      if (isDigit) digitCount++;
      if (isLowerLetter) letterCount++;
      if (!_isAsciiHexCodeUnit(cu)) {
        allHex = false;
      }
      if (!isDigit && !isLowerLetter) {
        allAlnum = false;
      }
    }
    if (allHex && digitCount >= 1) return true;
    if (allAlnum && lower.length >= 10 && letterCount >= 2 && digitCount >= 2) {
      return true;
    }
    if (lower.contains('-') || lower.contains('_')) {
      if (digitCount >= 4) return true;
      final sepIdx = math.max(lower.lastIndexOf('-'), lower.lastIndexOf('_'));
      if (sepIdx >= 0 &&
          _isLikelyMachineSlugToken(lower.substring(sepIdx + 1))) {
        return true;
      }
    }
  }
  return false;
}

/// Resolves the primary bold top-bar project title, hiding raw `/#s=<id>` hashes
/// or machine slugs behind the active preset name or `'Untitled Session'` (`M40.8h`).
String resolveCleanTopBarProjectTitle(
  String rawTitle, {
  String activePresetName = '',
}) {
  final deduped = deduplicateTopBarProjectTitle(rawTitle);
  final presetClean = activePresetName.trim();
  final lower = deduped.toLowerCase();
  final isGenericPlaceholder = kPlaceholderSessionTitles.any(
    (String p) => p.toLowerCase() == lower,
  );
  if (!isGenericPlaceholder && !isRawSessionHashOrSlugTitle(deduped)) {
    return deduped;
  }
  if (presetClean.isNotEmpty && !isRawSessionHashOrSlugTitle(presetClean)) {
    return presetClean;
  }
  return isGenericPlaceholder ? deduped : 'Untitled Session';
}

/// Normalizes a project title string against duplicated `'Title · Title'` fragments (`M40.5`).
String deduplicateTopBarProjectTitle(String rawTitle) {
  final trimmed = rawTitle.trim();
  if (trimmed.isEmpty) return 'Untitled Session';
  final parts = trimmed
      .split('·')
      .map((String s) => s.trim())
      .where((String s) => s.isNotEmpty)
      .toList(growable: false);
  if (parts.length == 2 && parts[0].toLowerCase() == parts[1].toLowerCase()) {
    return parts[0];
  }
  return trimmed;
}

/// Formats the honest audio-engine render CPU readout (`M40.5`, `M41.12`).
String formatHonestCpuPercentLabel(double? cpuLoadPercent, {bool? isRunning}) {
  if (cpuLoadPercent == null ||
      !cpuLoadPercent.isFinite ||
      cpuLoadPercent < 0.0 ||
      isRunning == false) {
    return 'CPU --';
  }
  if (isRunning != true && cpuLoadPercent < 0.05) return 'CPU --';
  final clamped = cpuLoadPercent.clamp(0.0, 100.0);
  return 'CPU ${clamped.round()}%';
}

/// Smoothly decays momentary/short-term LUFS toward `-70.0 LUFS` silence floor when stopped/paused (`M40.5`).
double resolveDecayingTopBarLufs({
  required double momentaryLufs,
  required double shortTermLufs,
  required double integratedLufs,
  required double previousDisplayed,
  required bool isPlaying,
  required double peakLinear,
  double decayStepDb = 3.5,
}) {
  const double floorDb = -70.0;
  final liveReading =
      momentaryLufs > floorDb + 0.5
          ? momentaryLufs
          : (shortTermLufs > floorDb + 0.5 ? shortTermLufs : integratedLufs);
  if ((isPlaying || peakLinear >= 1e-3) && liveReading > floorDb + 0.5) {
    return liveReading.clamp(floorDb, 6.0);
  }
  if (previousDisplayed <= floorDb + 0.5) return floorDb;
  return (previousDisplayed - decayStepDb).clamp(floorDb, 6.0);
}

extension _TonaStudioTopHeaderMoreMenuExt on _TonaLiveStudioAppState {
  Widget _buildTopBarMoreMenuButton(
    BuildContext context,
    StudioThemeData studioTheme, {
    bool isCompact = false,
  }) {
    final metroOn =
        controller.metronomeEnabled ||
        (_metronomeEnabled && controller.metronomeEnabled);
    return PopupMenuButton<String>(
      key: const Key('top_bar_more_menu'),
      tooltip: 'More Controls',
      padding: EdgeInsets.zero,
      constraints: const BoxConstraints(minWidth: 248.0, maxWidth: 356.0),
      color: studioTheme.card,
      shape: RoundedRectangleBorder(
        borderRadius: BorderRadius.circular(5.0),
        side: BorderSide(color: studioTheme.divider, width: 0.8),
      ),
      onSelected: (String value) {
        switch (value) {
          case 'new_empty_song':
            unawaited(
              controller.createNewProject(
                title: 'Untitled Song',
                initialScript: AppConstants.emptySongScript,
              ),
            );
          case 'projects_manager':
            final dialogCtx = _resolveModalNavigatorContext(context);
            ProjectManagerDialog.show(
              dialogCtx,
              controller,
            ).whenComplete(_restoreShellFocusAfterDialog);
          case 'import_vs_file':
            unawaited(controller.importTonaFile(openAsNewProject: true));
          case 'import_midi_append':
            unawaited(
              controller.pickAndImportMidiSmf(
                mode: StudioMidiImportMode.appendTracks,
              ),
            );
          case 'export_project':
            unawaited(
              ExportStudioModal.show(
                _resolveModalNavigatorContext(context),
                controller,
              ).whenComplete(_restoreShellFocusAfterDialog),
            );
          case 'tap_tempo':
            controller.transport.tapTempo();
          case 'undo':
            controller.undoLastOperation();
          case 'redo':
            controller.redoLastOperation();
          case 'metronome':
            final nextMetro = !controller.metronomeEnabled;
            controller.toggleMetronome(nextMetro);
            _updateShellState(
              () => _metronomeEnabled = controller.metronomeEnabled,
            );
          case 'quantize':
            const steps = <String>['1/16', '1 bar', '1/4'];
            final next =
                steps[(steps.indexOf(_activeQuantization) + 1) % steps.length];
            controller.setLiveQuantizeDivision(
              next,
              next == '1 bar'
                  ? _resolveShellBeatsPerBar(controller)
                  : (next == '1/4' ? 1.0 : 0.25),
            );
            _updateShellState(() => _activeQuantization = next);
          case 'snap':
            _updateShellState(controller.toggleMagneticSnapMode);
          case 'rec_monitor':
            _updateShellState(controller.toggleInputMonitoring);
          case 'rec_count_in':
            _updateShellState(controller.cycleRecordCountInBars);
          case 'rec_auto_punch':
            _updateShellState(controller.toggleRecordAutoPunch);
          case 'rec_latency_comp':
            _updateShellState(controller.stepRecordLatencyCompOffsetMs);
          case 'cycle_meter':
            const meters = <String>['4/4', '3/4', '5/4', '6/8', '7/8'];
            final cur = controller.transport.timeSignature;
            final next = meters[(meters.indexOf(cur) + 1) % meters.length];
            controller.setTimeSignature(next);
          case 'cycle_scale':
            controller.cycleProjectScale();
          case 'audition':
            controller.toggleIndependentAudition();
          case 'share':
            final preservedTitle = controller.sessionTitle.trim();
            controller.createOrCopyShareSessionLink();
            if (preservedTitle.isNotEmpty &&
                preservedTitle != 'Live Studio Session' &&
                controller.sessionTitle.trim() != preservedTitle) {
              controller.collab.setSessionTitle(preservedTitle);
            }
            final dialogCtx = _resolveModalNavigatorContext(context);
            if (Navigator.maybeOf(dialogCtx) == null) return;
            final scopedTm =
                StudioThemeScope.maybeOf(context)?.themeManager ??
                controller.themeManager;
            showDialog<void>(
              context: dialogCtx,
              builder:
                  (BuildContext ctx) => StudioThemeScope(
                    theme: studioTheme,
                    themeManager: scopedTm,
                    child: Theme(
                      data: Theme.of(ctx).copyWith(
                        dialogTheme: Theme.of(ctx).dialogTheme.copyWith(
                          constraints: const BoxConstraints(maxWidth: 720.0),
                        ),
                      ),
                      child: CollabSessionDialog(controller: controller),
                    ),
                  ),
            ).whenComplete(_restoreShellFocusAfterDialog);
          case 'copy_song_link':
            unawaited(
              controller
                  .buildSelfContainedSongShareUrl()
                  .then((String url) async {
                    try {
                      await Clipboard.setData(ClipboardData(text: url));
                    } on Object catch (err) {
                      debugPrint(
                        '[TonaStudio] Clipboard copy unavailable on HTTP origin: $err',
                      );
                    }
                    controller.setStatusBanner(
                      'Copied self-contained song link (${url.length} chars)',
                    );
                  })
                  .catchError((Object err) {
                    debugPrint(
                      '[TonaStudio] Failed to build self-contained song link: $err',
                    );
                    controller.setStatusBanner(
                      'Failed to build self-contained song link',
                    );
                  }),
            );
          case 'community':
            showSessionCommunityDialog(
              _resolveModalNavigatorContext(context),
              controller,
            );
          case 'co_producer':
            toggleRightDockTabUnified(RightDockTab.ai);
          case 'history':
            toggleRightDockTabUnified(RightDockTab.history);
          case 'command_palette':
            openCommandPalette();
        }
      },
      itemBuilder: (BuildContext context) {
        final scaleClean = controller.lens.scale.replaceAll('#', '');
        final scaleLabel = scaleClean.isNotEmpty ? scaleClean : 'minor';
        final rawRoot = controller.lens.root.trim();
        final rootLabel =
            (rawRoot.isEmpty || (rawRoot == 'C3' && scaleLabel == 'minor'))
                ? 'C'
                : rawRoot;
        return <PopupMenuEntry<String>>[
          PopupMenuItem<String>(
            key: const Key('top_bar_more_new_song'),
            value: 'new_empty_song',
            height: 32.0,
            child: _buildTopMoreMenuRow(
              studioTheme,
              TonaIcon.add,
              'New Song (Blank)',
              false,
            ),
          ),
          PopupMenuItem<String>(
            key: const Key('top_bar_more_projects_manager'),
            value: 'projects_manager',
            height: 32.0,
            child: _buildTopMoreMenuRow(
              studioTheme,
              TonaIcon.folderPresets,
              'Songs...',
              false,
            ),
          ),
          PopupMenuItem<String>(
            key: const Key('top_bar_more_export'),
            value: 'export_project',
            height: 32.0,
            child: _buildTopMoreMenuRow(
              studioTheme,
              TonaIcon.download,
              'Export Studio...',
              false,
            ),
          ),
          PopupMenuItem<String>(
            key: const Key('top_bar_more_import_midi'),
            value: 'import_midi_append',
            height: 32.0,
            child: _buildTopMoreMenuRow(
              studioTheme,
              TonaIcon.piano,
              'Import MIDI Tracks (.mid)...',
              false,
            ),
          ),
          PopupMenuItem<String>(
            key: const Key('top_bar_more_tap_tempo'),
            value: 'tap_tempo',
            height: 32.0,
            child: _buildTopMoreMenuRow(
              studioTheme,
              TonaIcon.metronome,
              'Tap Tempo',
              false,
            ),
          ),
          PopupMenuItem<String>(
            key: const Key('top_bar_more_import_vs'),
            value: 'import_vs_file',
            height: 32.0,
            child: _buildTopMoreMenuRow(
              studioTheme,
              TonaIcon.code,
              'Import .tona Script...',
              false,
            ),
          ),
          const PopupMenuDivider(height: 8.0),
          PopupMenuItem<String>(
            key: const Key('top_bar_undo_button'),
            value: 'undo',
            height: 32.0,
            child: _buildTopMoreMenuRow(
              studioTheme,
              TonaIcon.undo,
              'Undo (${KeymapController.formatDisplayChord('Meta+Z')})',
              false,
            ),
          ),
          PopupMenuItem<String>(
            key: const Key('top_bar_redo_button'),
            value: 'redo',
            height: 32.0,
            child: _buildTopMoreMenuRow(
              studioTheme,
              TonaIcon.redo,
              'Redo (${KeymapController.formatDisplayChord('Shift+Meta+Z')})',
              false,
            ),
          ),
          const PopupMenuDivider(height: 8.0),
          PopupMenuItem<String>(
            key: const Key('top_bar_click_button'),
            value: 'metronome',
            height: 32.0,
            child: _buildTopMoreMenuRow(
              studioTheme,
              TonaIcon.metronome,
              'Metronome Click',
              metroOn,
            ),
          ),
          PopupMenuItem<String>(
            key: const Key('top_bar_quantize_selector'),
            value: 'quantize',
            height: 32.0,
            child: _buildTopMoreMenuRow(
              studioTheme,
              TonaIcon.grid,
              'Quantize: $_activeQuantization',
              false,
            ),
          ),
          PopupMenuItem<String>(
            key: const Key('top_bar_snap_button'),
            value: 'snap',
            height: 32.0,
            child: _buildTopMoreMenuRow(
              studioTheme,
              TonaIcon.magnet,
              'Magnetic Snap',
              controller.magneticSnapEnabled,
            ),
          ),
          PopupMenuItem<String>(
            key: const Key('top_bar_meter_field'),
            value: 'cycle_meter',
            height: 32.0,
            child: _buildTopMoreMenuRow(
              studioTheme,
              TonaIcon.timeline,
              'Time Signature: ${controller.transport.timeSignature}',
              false,
            ),
          ),
          PopupMenuItem<String>(
            key: const Key('top_bar_root_scale_field'),
            value: 'cycle_scale',
            height: 32.0,
            child: _buildTopMoreMenuRow(
              studioTheme,
              TonaIcon.piano,
              'Key & Scale: $rootLabel $scaleLabel',
              false,
            ),
          ),
          PopupMenuItem<String>(
            key: const Key('top_bar_more_monitor_toggle'),
            value: 'rec_monitor',
            height: 32.0,
            child: _buildTopMoreMenuRow(
              studioTheme,
              TonaIcon.headphones,
              'Input Monitor: ${controller.inputMonitoringEnabled ? 'On' : 'Off'}',
              controller.inputMonitoringEnabled,
            ),
          ),
          PopupMenuItem<String>(
            key: const Key('top_bar_more_count_in_toggle'),
            value: 'rec_count_in',
            height: 32.0,
            child: _buildTopMoreMenuRow(
              studioTheme,
              TonaIcon.metronome,
              controller.recordCountInBars == 0
                  ? 'Count-In: Off'
                  : 'Count-In: ${controller.recordCountInBars} Bar${controller.recordCountInBars == 1 ? '' : 's'}',
              controller.recordCountInBars > 0,
            ),
          ),
          PopupMenuItem<String>(
            key: const Key('top_bar_more_auto_punch_toggle'),
            value: 'rec_auto_punch',
            height: 32.0,
            child: _buildTopMoreMenuRow(
              studioTheme,
              TonaIcon.repeatLoop,
              'Auto-Punch: ${controller.recordAutoPunchEnabled ? 'Loop Brace' : 'Off'}',
              controller.recordAutoPunchEnabled,
            ),
          ),
          if (isCompact)
            PopupMenuItem<String>(
              key: const Key('top_bar_more_latency_comp_toggle'),
              value: 'rec_latency_comp',
              height: 32.0,
              child: _buildTopMoreMenuRow(
                studioTheme,
                TonaIcon.sliders,
                'Latency Comp: ${controller.recordLatencyCompOffsetMs >= 0 ? '+' : ''}${controller.recordLatencyCompOffsetMs.toStringAsFixed(0)}ms',
                controller.recordLatencyCompOffsetMs.abs() >= 0.5,
              ),
            ),
          const PopupMenuDivider(height: 8.0),
          PopupMenuItem<String>(
            key: const Key('top_bar_independent_audition_toggle'),
            value: 'audition',
            height: 32.0,
            child: _buildTopMoreMenuRow(
              studioTheme,
              controller.isIndependentAudition
                  ? TonaIcon.headphones
                  : TonaIcon.link,
              'Independent Audition',
              controller.isIndependentAudition,
            ),
          ),
          PopupMenuItem<String>(
            key: AppConstants.sessionHashPillKey,
            value: 'share',
            height: 32.0,
            child: _buildTopMoreMenuRow(
              studioTheme,
              TonaIcon.shareNodes,
              'Share Session',
              false,
            ),
          ),
          PopupMenuItem<String>(
            key: const Key('top_bar_copy_song_link_button'),
            value: 'copy_song_link',
            height: 32.0,
            child: _buildTopMoreMenuRow(
              studioTheme,
              TonaIcon.link,
              'Copy Song Link',
              false,
            ),
          ),
          PopupMenuItem<String>(
            key: const Key('top_bar_community_chat_button'),
            value: 'community',
            height: 32.0,
            child: _buildTopMoreMenuRow(
              studioTheme,
              TonaIcon.chatBubble,
              'Community Chat (${controller.sessionChatMessages.length})',
              controller.sessionChatMessages.isNotEmpty,
            ),
          ),
          PopupMenuItem<String>(
            key: AppConstants.toggleCoProducerButtonKey,
            value: 'co_producer',
            height: 32.0,
            child: _buildTopMoreMenuRow(
              studioTheme,
              TonaIcon.sparkles,
              'AI Co-Producer',
              controller.coProducerDrawerOpen,
            ),
          ),
          PopupMenuItem<String>(
            key: const Key('top_bar_history_button'),
            value: 'history',
            height: 32.0,
            child: _buildTopMoreMenuRow(
              studioTheme,
              TonaIcon.timeline,
              'History & Snapshots',
              !controller.dockingEngine.isRightCollapsed &&
                  !controller.coProducerDrawerOpen &&
                  controller.dockingEngine.activeRightDockTab ==
                      RightDockTab.history,
            ),
          ),
          PopupMenuItem<String>(
            key: const Key('top_bar_command_palette_button'),
            value: 'command_palette',
            height: 32.0,
            child: _buildTopMoreMenuRow(
              studioTheme,
              TonaIcon.search,
              'Command Palette (${KeymapController.formatDisplayChord('Meta+KeyK')})',
              false,
            ),
          ),
          const PopupMenuDivider(height: 8.0),
          PopupMenuItem<String>(
            key: const Key('top_bar_sync_and_cpu_menu_item'),
            enabled: false,
            height: 32.0,
            child: _buildTopMoreSyncAndCpuRow(studioTheme),
          ),
          PopupMenuItem<String>(
            key: const Key('top_bar_peers_menu_item'),
            enabled: false,
            height: 32.0,
            child: _buildTopMorePeersRow(studioTheme),
          ),
        ];
      },
      child: Container(
        height: 28.0,
        padding: const EdgeInsets.symmetric(horizontal: 6.0),
        child: Center(
          widthFactor: 1.0,
          child: ExcludeSemantics(
            child: Row(
              mainAxisSize: MainAxisSize.min,
              children: <Widget>[
                Text(
                  'More',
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
                ),
                const SizedBox(width: 2.0),
                TonaSvgIcon(
                  TonaIcon.chevronDown,
                  size: 10.0,
                  color: studioTheme.secondaryText,
                ),
              ],
            ),
          ),
        ),
      ),
    );
  }

  Widget _buildTopMoreMenuRow(
    StudioThemeData studioTheme,
    TonaIcon icon,
    String label,
    bool isActive,
  ) {
    final isLight =
        studioTheme.mode == StudioThemeMode.abletonLight ||
        studioTheme.background.computeLuminance() > 0.45;
    final activeCyan =
        isLight ? const Color(0xFF0369A1) : studioTheme.accentCyan;
    return Row(
      mainAxisSize: MainAxisSize.min,
      children: <Widget>[
        TonaSvgIcon(
          icon,
          size: 12.5,
          color: isActive ? activeCyan : studioTheme.secondaryText,
        ),
        const SizedBox(width: 8.0),
        Flexible(
          child: Text(
            label,
            overflow: TextOverflow.ellipsis,
            style: TextStyle(
              fontFamily: AppConstants.monoFontFamily,
              fontSize: 10.5,
              fontWeight: isActive ? FontWeight.w700 : FontWeight.w500,
              fontFeatures: const <FontFeature>[FontFeature.tabularFigures()],
              color: isActive ? activeCyan : studioTheme.primaryText,
            ),
          ),
        ),
      ],
    );
  }

  Widget _buildTopMoreSyncAndCpuRow(StudioThemeData studioTheme) {
    final isLight =
        studioTheme.mode == StudioThemeMode.abletonLight ||
        studioTheme.background.computeLuminance() > 0.45;
    return ValueListenableBuilder<RuntimeTelemetryFrame>(
      valueListenable: controller.telemetryNotifier,
      builder: (BuildContext context, RuntimeTelemetryFrame tele, _) {
        final activeOrAuditioning =
            controller.isPlaying ||
            tele.isRunning ||
            tele.peakL > 1e-4 ||
            tele.peakR > 1e-4;
        final rawCpu =
            (activeOrAuditioning && tele.cpuLoadPercent.isFinite)
                ? tele.cpuLoadPercent.clamp(0.0, 100.0)
                : 0.0;
        final cpuLabel = formatHonestCpuPercentLabel(
          tele.cpuLoadPercent,
          isRunning: activeOrAuditioning,
        );
        return Row(
          mainAxisSize: MainAxisSize.min,
          children: <Widget>[
            Flexible(
              child: SaveStateIndicator(
                controller: controller,
                compact: true,
                showPeerBadge: false,
              ),
            ),
            const SizedBox(width: 6.0),
            Container(
              key: const Key('top_bar_cpu_badge'),
              width: 58.0,
              padding: const EdgeInsets.symmetric(
                horizontal: 4.0,
                vertical: 2.0,
              ),
              decoration: BoxDecoration(
                color: studioTheme.surface,
                borderRadius: BorderRadius.circular(5.0),
              ),
              alignment: Alignment.center,
              child: Text(
                cpuLabel,
                maxLines: 1,
                softWrap: false,
                overflow: TextOverflow.ellipsis,
                style: TextStyle(
                  fontFamily: AppConstants.monoFontFamily,
                  fontSize: 10.0,
                  fontWeight: FontWeight.w700,
                  fontFeatures: const <FontFeature>[
                    FontFeature.tabularFigures(),
                  ],
                  color:
                      rawCpu > 80.0
                          ? (isLight
                              ? const Color(0xFFB91C1C)
                              : AppConstants.statusError)
                          : (rawCpu > 50.0
                              ? (isLight
                                  ? const Color(0xFFB45309)
                                  : AppConstants.statusWarning)
                              : studioTheme.secondaryText),
                ),
              ),
            ),
          ],
        );
      },
    );
  }

  Widget _buildTopMorePeersRow(StudioThemeData studioTheme) {
    final isLight =
        studioTheme.mode == StudioThemeMode.abletonLight ||
        studioTheme.background.computeLuminance() > 0.45;
    final peers = controller.remotePeers;
    final peerCount = controller.activeSessionPeerCount;
    return Row(
      mainAxisSize: MainAxisSize.min,
      children: <Widget>[
        GestureDetector(
          behavior: HitTestBehavior.opaque,
          onDoubleTap:
              () => showSessionCommunityDialog(
                _resolveModalNavigatorContext(context),
                controller,
              ),
          child: Container(
            key: const Key('top_bar_peer_count_badge'),
            padding: const EdgeInsets.symmetric(horizontal: 5.0, vertical: 2.0),
            decoration: BoxDecoration(
              color: studioTheme.surface,
              borderRadius: BorderRadius.circular(5.0),
            ),
            child: Text(
              '$peerCount ${peerCount == 1 ? 'peer' : 'peers'}',
              style: TextStyle(
                fontFamily: AppConstants.monoFontFamily,
                fontSize: 10.0,
                fontWeight: FontWeight.w700,
                fontFeatures: const <FontFeature>[FontFeature.tabularFigures()],
                color:
                    peerCount > 1
                        ? (isLight
                            ? const Color(0xFF0F766E)
                            : studioTheme.accentTeal)
                        : studioTheme.secondaryText,
              ),
            ),
          ),
        ),
        if (peers.isNotEmpty) const SizedBox(width: 4.0),
        for (final peer in peers.take(3))
          Builder(
            builder: (BuildContext context) {
              final rawPeerCol = parseTrackColorHex(
                peer.colorHex.isNotEmpty ? peer.colorHex : '#5B9BD5',
              );
              final peerCol =
                  (isLight && rawPeerCol.computeLuminance() > 0.22)
                      ? (Color.lerp(
                            rawPeerCol,
                            const Color(0xFF0F172A),
                            0.58,
                          ) ??
                          rawPeerCol)
                      : rawPeerCol;
              final activeInst = peer.activeInstrument;
              return Padding(
                padding: const EdgeInsets.only(right: 2.0),
                child: GestureDetector(
                  behavior: HitTestBehavior.opaque,
                  onDoubleTap: () {
                    if (activeInst != null && activeInst.isNotEmpty) {
                      controller.selectInstrument(activeInst);
                    }
                  },
                  child: Container(
                    key: Key('top_bar_peer_avatar_${peer.peerId}'),
                    width: 18.0,
                    height: 18.0,
                    alignment: Alignment.center,
                    decoration: BoxDecoration(
                      color: studioTheme.surface,
                      borderRadius: BorderRadius.circular(5.0),
                    ),
                    child: Text(
                      peer.displayName.isNotEmpty
                          ? peer.displayName[0].toUpperCase()
                          : 'P',
                      style: TextStyle(
                        fontFamily: AppConstants.monoFontFamily,
                        fontSize: 10.0,
                        height: 1.0,
                        fontWeight: FontWeight.w700,
                        fontFeatures: const <FontFeature>[
                          FontFeature.tabularFigures(),
                        ],
                        color: peerCol,
                      ),
                    ),
                  ),
                ),
              );
            },
          ),
      ],
    );
  }
}
