part of 'command_palette_modal.dart';

extension _CommandPaletteModalItemsExt on CommandPaletteModalState {
  double _resolvePaletteBeatsPerBar(TonaStudioController ctrl) {
    var rawSig =
        ctrl.transport.timeSignature.trim().isNotEmpty
            ? ctrl.transport.timeSignature.trim()
            : '4/4';
    if (rawSig == '4/4' && ctrl.sourceCode.isNotEmpty) {
      for (final rawLine in ctrl.sourceCode.split('\n')) {
        final line = rawLine.trim();
        if (line.startsWith('meter:') || line.startsWith('time_signature:')) {
          final colonIdx = line.indexOf(':');
          final candidate = line.substring(colonIdx + 1).trim();
          if (candidate.contains('/')) {
            rawSig = candidate;
            break;
          }
        }
      }
    }
    final parts = rawSig.split('/');
    final numVal =
        parts.isNotEmpty ? (double.tryParse(parts[0].trim()) ?? 4.0) : 4.0;
    final denVal =
        parts.length > 1 ? (double.tryParse(parts[1].trim()) ?? 4.0) : 4.0;
    if (numVal <= 0.0 || denVal <= 0.0) return 4.0;
    return numVal * (4.0 / denVal);
  }

  void _executeShortcutActionOnController(
    TonaStudioController ctrl,
    StudioShortcutAction action,
  ) {
    String resolveInstId() =>
        ctrl.selectedInstrumentId ??
        ctrl.selectedArrangementTrackId ??
        (ctrl.arrangementTrackStrips.isNotEmpty
            ? ctrl.arrangementTrackStrips.first.trackId
            : (ctrl.lens.instruments.isNotEmpty
                ? ctrl.lens.instruments.first.instrumentId
                : ''));

    switch (action) {
      case StudioShortcutAction.playStop:
        ctrl.triggerSynchronizedTransport(
          state:
              ctrl.isPlaying
                  ? CollabTransportSyncState.paused
                  : CollabTransportSyncState.playing,
          anchorBeat: math.max(
            ctrl.transport.playheadBeat,
            math.max(
              ctrl.telemetryNotifier.value.currentBeat,
              ctrl.telemetry.currentBeat,
            ),
          ),
        );
      case StudioShortcutAction.stopAndReturn:
        ctrl.stop();
      case StudioShortcutAction.record:
        final next = !ctrl.xyMorphRecordArmed;
        final recInst = resolveInstId();
        ctrl.setXyMorphRecordArmed(next);
        ctrl.dispatchStudioEvent(<String, dynamic>{
          'event_kind': next ? 'start_take_recording' : 'stop_take_recording',
          if (recInst.isNotEmpty) 'track_id': recInst,
          'timestamp_ms': DateTime.now().millisecondsSinceEpoch,
        });
      case StudioShortcutAction.toggleLoop:
        ctrl.toggleLoop();
      case StudioShortcutAction.toggleMetronome:
        ctrl.toggleMetronome();
      case StudioShortcutAction.undo:
        ctrl.undoLastOperation();
      case StudioShortcutAction.redo:
        ctrl.redoLastOperation();
      case StudioShortcutAction.save:
        unawaited(ctrl.saveProject());
      case StudioShortcutAction.formatScript:
        ctrl.formatScript();
      case StudioShortcutAction.splitAtPlayhead:
        ctrl.splitSelectedClipsAtPlayhead();
      case StudioShortcutAction.duplicate:
        final selClipId = ctrl.selectedArrangementClipId;
        if (ctrl.selectedClipIds.length > 1) {
          ctrl.duplicateMultiSelectedClips();
        } else if (ctrl.selectedClipIds.length == 1) {
          ctrl.duplicateArrangementClip(ctrl.selectedClipIds.first);
        } else if (selClipId != null) {
          ctrl.duplicateArrangementClip(selClipId);
        } else if (ctrl.lens.sections.isNotEmpty) {
          final notifySec =
              (ctrl.telemetryNotifier.value.activeSection ?? '').trim();
          final rawActiveSec =
              (notifySec.isNotEmpty
                      ? notifySec
                      : (ctrl.telemetry.activeSection ?? '').trim())
                  .replaceFirst('#', '')
                  .toLowerCase();
          var targetIdx = ctrl.lens.sections.indexWhere(
            (SectionLens s) =>
                s.name.replaceFirst('#', '').toLowerCase() == rawActiveSec,
          );
          if (targetIdx < 0) targetIdx = 0;
          final existingNames =
              ctrl.lens.sections
                  .map(
                    (SectionLens s) =>
                        s.name.replaceFirst('#', '').toLowerCase(),
                  )
                  .toSet();
          final baseStem =
              ctrl.lens.sections[targetIdx].name
                  .replaceFirst('#', '')
                  .trim()
                  .replaceAll(' ', '_')
                  .toLowerCase();
          final rootStem =
              baseStem.endsWith('_var') ? baseStem : '${baseStem}_var';
          var nextName = rootStem;
          var suffix = 2;
          while (existingNames.contains(nextName)) {
            nextName = '${rootStem}_$suffix';
            suffix++;
          }
          ctrl.duplicateSection(sectionIdx: targetIdx, newName: nextName);
        }
      case StudioShortcutAction.copy:
        ctrl.copySelectedClips();
        ctrl.dispatchStudioEvent(const <String, dynamic>{
          'event_kind': 'copy_selection',
        });
      case StudioShortcutAction.cut:
        ctrl.copySelectedClips();
        ctrl.deleteSelectedClips();
      case StudioShortcutAction.paste:
        ctrl.pasteClipsAtBeat(ctrl.currentBeat);
      case StudioShortcutAction.deleteSelection:
        ctrl.deleteSelectedClips();
      case StudioShortcutAction.selectAll:
        ctrl.selectAllClips();
        ctrl.dispatchStudioEvent(const <String, dynamic>{
          'event_kind': 'select_all',
        });
      case StudioShortcutAction.quantize:
        ctrl.quantizeActiveTrackNotes();
      case StudioShortcutAction.consolidate:
        ctrl.consolidateSelectedArrangementClips();
      case StudioShortcutAction.muteSelection:
        final selClipId = ctrl.selectedArrangementClipId;
        if (ctrl.selectedClipIds.isNotEmpty) {
          ctrl.toggleMuteMultiSelectedClips();
        } else if (selClipId != null) {
          ctrl.toggleArrangementClipMute(selClipId);
        } else {
          final targetInst = resolveInstId();
          if (targetInst.isNotEmpty) {
            ctrl.toggleTrackMute(targetInst);
          }
        }
      case StudioShortcutAction.soloTrack:
        final soloInst = resolveInstId();
        if (soloInst.isNotEmpty) {
          ctrl.toggleTrackSolo(soloInst);
        }
      case StudioShortcutAction.muteTrack:
        final muteInst = resolveInstId();
        if (muteInst.isNotEmpty) {
          ctrl.toggleTrackMute(muteInst);
        }
      case StudioShortcutAction.armTrack:
        final armInst = resolveInstId();
        if (armInst.isNotEmpty) {
          ctrl.toggleTrackArm(armInst);
        }
      case StudioShortcutAction.groupTracks:
        ctrl.groupSelectedTracksIntoFolderBus();
      case StudioShortcutAction.ungroupTracks:
        ctrl.ungroupFolderBus();
      case StudioShortcutAction.duplicateTrack:
        ctrl.duplicateActiveOrSelectedTrack();
      case StudioShortcutAction.clearAllSolos:
        ctrl.clearAllSolos();
      case StudioShortcutAction.unmuteAllTracks:
        ctrl.unmuteAllTracks();
      case StudioShortcutAction.switchViewArrange:
        ctrl.setCodeDrawerVisible(false);
        if (ctrl.sessionMatrixMode) ctrl.toggleArrangementSessionMode();
        if (ctrl.horizontalMixerDockMode) {
          ctrl.setHorizontalMixerDockMode(false);
        }
        if (ctrl.inPlaceMixerVisible) ctrl.toggleInPlaceMixer();
      case StudioShortcutAction.switchViewPerform:
        ctrl.setCodeDrawerVisible(false);
        if (ctrl.horizontalMixerDockMode) {
          ctrl.setHorizontalMixerDockMode(false);
        }
        if (ctrl.inPlaceMixerVisible) ctrl.toggleInPlaceMixer();
        if (!ctrl.sessionMatrixMode) ctrl.toggleArrangementSessionMode();
      case StudioShortcutAction.switchViewMix:
        ctrl.setCodeDrawerVisible(false);
        if (ctrl.sessionMatrixMode) ctrl.toggleArrangementSessionMode();
        ctrl.toggleInPlaceMixer();
      case StudioShortcutAction.toggleBrowser:
        ctrl.dockingEngine.toggleLeftCollapsed();
      case StudioShortcutAction.toggleDetailTray:
        ctrl.dockingEngine.toggleBottomCollapsed();
        ctrl.notifyStudioChanged();
      case StudioShortcutAction.toggleCodeEditor:
        ctrl.toggleCodeDrawer();
      case StudioShortcutAction.toggleInspector:
        if (ctrl.coProducerDrawerOpen) {
          ctrl.toggleCoProducerDrawer();
          ctrl.dockingEngine.openRightDock(RightDockTab.inspector);
        } else {
          ctrl.dockingEngine.toggleRightDockTab(RightDockTab.inspector);
        }
      case StudioShortcutAction.toggleAiDrawer:
        final aiAlreadyOpen =
            (!ctrl.dockingEngine.isRightCollapsed &&
                ctrl.dockingEngine.activeRightDockTab == RightDockTab.ai) ||
            ctrl.coProducerDrawerOpen;
        if (aiAlreadyOpen) {
          if (ctrl.coProducerDrawerOpen) ctrl.toggleCoProducerDrawer();
          ctrl.dockingEngine.closeRightDock();
        } else {
          if (!ctrl.coProducerDrawerOpen) ctrl.toggleCoProducerDrawer();
          ctrl.dockingEngine.openRightDock(RightDockTab.ai);
        }
      case StudioShortcutAction.openCommandPalette:
        break;
      case StudioShortcutAction.openPreferences:
        final navCtx =
            _lastNavigatorContext ??
            (mounted ? Navigator.maybeOf(context)?.context ?? context : null);
        if (navCtx != null && navCtx.mounted) {
          unawaited(
            PreferencesModal.show(
              navCtx,
              currentPreferences: ctrl.preferences,
              onSavePreferences: ctrl.updatePreferences,
              controller: ctrl,
            ),
          );
        }
      case StudioShortcutAction.midiLearn:
        ctrl.toggleMidiLearn();
      case StudioShortcutAction.zoomIn:
        ctrl.zoomController.zoomHorizontalAtCursor(
          cursorPixelX: 0.0,
          scaleFactor: 1.25,
        );
      case StudioShortcutAction.zoomOut:
        ctrl.zoomController.zoomHorizontalAtCursor(
          cursorPixelX: 0.0,
          scaleFactor: 0.80,
        );
      case StudioShortcutAction.zoomToFit:
        var dynamicEndBeat = 16.0 * _resolvePaletteBeatsPerBar(ctrl);
        for (final sec in ctrl.lens.sections) {
          dynamicEndBeat = math.max(
            dynamicEndBeat,
            sec.startBeat + sec.durationBeats,
          );
        }
        for (final strip in ctrl.arrangementTrackStrips) {
          for (final clip in ctrl.clipsForTrack(strip.trackId)) {
            dynamicEndBeat = math.max(
              dynamicEndBeat,
              clip.startBeat + clip.durationBeats,
            );
          }
        }
        ctrl.zoomController.zoomToFitRange(
          startBeat: 0.0,
          endBeat: dynamicEndBeat,
          viewportWidth: 1200.0,
        );
      case StudioShortcutAction.followPlayhead:
        ctrl.arranger.toggleFollowPlayhead();
      case StudioShortcutAction.workspacePreset1:
      case StudioShortcutAction.workspacePreset2:
      case StudioShortcutAction.workspacePreset3:
      case StudioShortcutAction.workspacePreset4:
      case StudioShortcutAction.workspacePreset5:
        ctrl.zoomController.zoomHorizontalAtCursor(
          cursorPixelX: 0.0,
          scaleFactor:
              action.zoomPixelsPerBeat / ctrl.zoomController.pixelsPerBeat,
        );
    }
  }

  void _buildItems() {
    final items = <CommandPaletteItem>[];
    final ctrl = widget.controller;

    // Category A: Studio Actions (All StudioShortcutActions with active badges)
    final bindingMap = ctrl.keymapController.actionToBinding;
    const priority = <StudioShortcutAction>[
      StudioShortcutAction.playStop,
      StudioShortcutAction.stopAndReturn,
      StudioShortcutAction.record,
      StudioShortcutAction.toggleLoop,
      StudioShortcutAction.toggleMetronome,
      StudioShortcutAction.splitAtPlayhead,
    ];
    for (final action in <StudioShortcutAction>[
      ...priority,
      ...StudioShortcutAction.values.where((a) => !priority.contains(a)),
    ]) {
      if (action == StudioShortcutAction.openCommandPalette) continue;
      final chord = bindingMap[action];
      items.add(
        CommandPaletteItem(
          id: 'action_${action.name}',
          title: action.label,
          subtitle: action.category.displayName,
          category: CommandPaletteCategory.action,
          shortcutBadge:
              chord != null && chord.isNotEmpty
                  ? formatShortcutBadge(chord)
                  : null,
          icon: _iconForAction(action),
          keywords: <String>[
            action.actionId,
            action.name,
            action.category.displayName,
          ],
          shortcutAction: action,
          onExecute: () => _executeShortcutActionOnController(ctrl, action),
        ),
      );
    }

    for (final ({
          String id,
          String title,
          String subtitle,
          String badge,
          TonaIcon icon,
          List<String> kw,
          VoidCallback run,
        })
        nav
        in <
          ({
            String id,
            String title,
            String subtitle,
            String badge,
            TonaIcon icon,
            List<String> kw,
            VoidCallback run,
          })
        >[
          ..._buildExportAndMidiPaletteNavEntries(ctrl),
          ..._buildTrackGroupAndConveniencePaletteNavEntries(ctrl),
          (
            id: 'action_open_automation',
            title: 'Open Automation Lanes & Envelopes',
            subtitle: 'Bottom Tray',
            badge: 'Automation',
            icon: TonaIcon.timeline,
            kw: const <String>[
              'automation',
              'envelope',
              'curve',
              'smooth',
              'lin',
              'exp',
              'step',
              'bottom tray',
            ],
            run: () {
              ctrl.dockingEngine.setBottomCollapsed(false);
              if (!ctrl.automationLanesExpanded) {
                ctrl.toggleAutomationLanes();
              }
              ctrl.notifyStudioChanged();
            },
          ),
          (
            id: 'action_open_piano_roll',
            title: 'Open Piano Roll & Melodic Notes',
            subtitle: 'Sequencer',
            badge: 'Notes',
            icon: TonaIcon.piano,
            kw: const <String>[
              'piano roll',
              'notes',
              'pattern',
              'melody',
              'sequencer',
            ],
            run: () {
              if (ctrl.dockingEngine.isBottomCollapsed) {
                ctrl.dockingEngine.toggleBottomCollapsed();
              }
              ctrl.selectWorkbenchTab(StudioWorkbenchTab.pianoRoll);
            },
          ),
          (
            id: 'action_open_drum_matrix',
            title: 'Open Drum & Euclidean Matrix',
            subtitle: 'Sequencer',
            badge: 'Drums',
            icon: TonaIcon.grid,
            kw: const <String>[
              'drum matrix',
              'drums',
              'euclidean',
              'steps',
              'percussion',
            ],
            run: () {
              if (ctrl.dockingEngine.isBottomCollapsed) {
                ctrl.dockingEngine.toggleBottomCollapsed();
              }
              ctrl.selectWorkbenchTab(StudioWorkbenchTab.drumMatrix);
            },
          ),
          (
            id: 'action_open_sampler',
            title: 'Open Audio Sampler & Transient Chopper',
            subtitle: 'Audio',
            badge: 'Audio',
            icon: TonaIcon.waveform,
            kw: const <String>[
              'audio',
              'sampler',
              'chop',
              'slice',
              'waveform',
              'transient',
            ],
            run: () {
              if (ctrl.dockingEngine.isBottomCollapsed) {
                ctrl.dockingEngine.toggleBottomCollapsed();
              }
              ctrl.selectWorkbenchTab(StudioWorkbenchTab.samplerChops);
            },
          ),
          (
            id: 'action_open_punch_in',
            title: 'Open Punch-In FX & Routing Matrix',
            subtitle: 'Live FX',
            badge: 'Punch-In',
            icon: TonaIcon.bolt,
            kw: const <String>[
              'punch-in',
              'fx',
              'devices',
              'rack',
              'stutter',
              'routing',
            ],
            run: () {
              if (ctrl.dockingEngine.isBottomCollapsed) {
                ctrl.dockingEngine.toggleBottomCollapsed();
              }
              ctrl.selectWorkbenchTab(StudioWorkbenchTab.fxAndPunchIn);
            },
          ),
          (
            id: 'action_open_sections',
            title: 'Open Sections & Arrangement Launcher',
            subtitle: 'Song',
            badge: 'Sections',
            icon: TonaIcon.flag,
            kw: const <String>['sections', 'arranger', 'song', 'jump', 'stems'],
            run: () {
              if (ctrl.dockingEngine.isBottomCollapsed) {
                ctrl.dockingEngine.toggleBottomCollapsed();
              }
              ctrl.selectWorkbenchTab(StudioWorkbenchTab.arranger);
            },
          ),
          (
            id: 'action_open_module_library',
            title: 'Open DSP Module Library',
            subtitle: 'Catalog',
            badge: 'Library',
            icon: TonaIcon.sliders,
            kw: const <String>['library', 'modules', 'catalog', 'browse'],
            run: () {
              if (ctrl.dockingEngine.isBottomCollapsed) {
                ctrl.dockingEngine.toggleBottomCollapsed();
              }
              ctrl.selectWorkbenchTab(StudioWorkbenchTab.moduleLibrary);
            },
          ),
          (
            id: 'action_toggle_code_first_mode',
            title: 'Toggle Code-First Full-Stage Mode',
            subtitle: 'Code Pad',
            badge: ctrl.isCodeFirstMode ? 'Split' : 'Full Stage',
            icon:
                ctrl.isCodeFirstMode
                    ? TonaIcon.fullscreenExit
                    : TonaIcon.fullscreen,
            kw: const <String>[
              'code',
              'first',
              'fullscreen',
              'live',
              'pad',
              'stage',
            ],
            run: ctrl.toggleCodeFirstMode,
          ),
          (
            id: 'action_toggle_code_play_lock',
            title: 'Toggle Code Pad Play / Tweak Lock',
            subtitle: 'Code Pad',
            badge: ctrl.isCodePadPerformMode ? 'Play' : 'Edit',
            icon: TonaIcon.touchApp,
            kw: const <String>['play', 'lock', 'tweak', 'scrub', 'touch'],
            run: () {
              if (!ctrl.codeDrawerVisible) ctrl.setCodeDrawerVisible(true);
              ctrl.toggleCodePadInteractionMode();
            },
          ),
          (
            id: 'action_toggle_code_inline_playhead',
            title: 'Toggle Inline Code Playhead',
            subtitle: 'Code Pad',
            badge: ctrl.preferencesVm.editorInlinePlayhead ? 'On' : 'Off',
            icon: TonaIcon.followPlayhead,
            kw: const <String>['playhead', 'highlight', 'beat', 'code'],
            run: () => unawaited(ctrl.toggleCodePadInlinePlayhead()),
          ),
          (
            id: 'action_cycle_code_inline_viz',
            title: 'Cycle Inline Code Visualizers',
            subtitle: 'Code Pad',
            badge: ctrl.preferencesVm.editorInlineVizMode.label,
            icon: TonaIcon.oscilloscope,
            kw: const <String>['visualizer', 'scope', 'meter', 'inline'],
            run: () => unawaited(ctrl.cycleCodePadInlineVizMode()),
          ),
          (
            id: 'action_toggle_history_dock',
            title: 'Toggle Version History',
            subtitle: 'Project Snapshots',
            badge: 'History',
            icon: TonaIcon.timeline,
            kw: const <String>[
              'history',
              'version',
              'snapshot',
              'branch',
              'fork',
              'diff',
              'revision',
            ],
            run:
                () =>
                    ctrl.dockingEngine.toggleRightDockTab(RightDockTab.history),
          ),
          for (final StudioThemeMode mode in StudioThemeMode.values)
            (
              id: 'action_set_theme_${mode.name}',
              title: 'Switch Theme: ${mode.displayName}',
              subtitle: mode.description,
              badge: 'Theme',
              icon: TonaIcon.palette,
              kw: <String>[
                'theme',
                'color',
                'appearance',
                'preset',
                if (mode == StudioThemeMode.abletonLight ||
                    mode.themeData.background.computeLuminance() >
                        0.45) ...<String>['light', 'daylight'] else
                  'dark',
                mode.name,
                mode.displayName,
              ],
              run: () {
                if (mounted) {
                  StudioThemeScope.maybeOf(
                    context,
                  )?.themeManager?.setTheme(mode);
                }
                ctrl.themeManager.setTheme(mode);
                ctrl.setTheme(mode);
              },
            ),
        ]) {
      items.add(
        CommandPaletteItem(
          id: nav.id,
          title: nav.title,
          subtitle: nav.subtitle,
          category: CommandPaletteCategory.action,
          shortcutBadge: nav.badge,
          icon: nav.icon,
          keywords: nav.kw,
          onExecute: nav.run,
        ),
      );
    }

    // -------------------------------------------------------------------------
    // Category B: DSP Modules (Registered Instruments and Effects)
    // -------------------------------------------------------------------------
    const standardInstruments = <String>[
      'Synth',
      'PolySynth',
      'Wavetable',
      'FM',
      'Sampler',
      'DrumMachine',
      'KickSynth',
      'SnareSynth',
      'HihatSynth',
      'ClapSynth',
      'VectorSynth',
      'ModalSynth',
      'Additive',
    ];

    const standardEffects = <String>[
      'Delay',
      'Reverb',
      'ZDF Filter',
      'Ladder Filter',
      'Low Pass',
      'High Pass',
      'DJ Filter',
      'EQ',
      'Dynamic EQ',
      'Linear Phase EQ',
      'Compressor',
      'Multiband Compressor',
      'Limiter',
      'Chorus',
      'Flanger',
      'Phaser',
      'Bitcrusher',
      'Distortion',
      'Neural Amp',
      'Overdrive',
      'Saturation',
      'Wavefolder',
      'Tremolo',
      'Auto Pan',
      'Ring Modulator',
      'Frequency Shifter',
      'Pitch Shifter',
      'Tape Effect',
      'Spring Reverb',
      'Shimmer',
      'Stereo Imager',
      'Noise Gate',
      'Transient Shaper',
      'Vocoder',
      'Exciter',
      'Resonator',
      'Comb',
    ];

    final seenDsp = <String>{};

    void addDspItem(String name, bool isInstrument) {
      final key = _sanitizeLowerAlnum(name.toLowerCase());
      if (seenDsp.contains(key)) return;
      seenDsp.add(key);
      final displayName = LeftCollapsibleBrowser.formatModuleDisplayName(name);

      items.add(
        CommandPaletteItem(
          id: 'dsp_$key',
          title: 'Insert $displayName',
          subtitle: isInstrument ? 'Instrument' : 'Audio Effect',
          category: CommandPaletteCategory.dsp,
          shortcutBadge: isInstrument ? 'Synth' : 'FX',
          icon: isInstrument ? TonaIcon.piano : TonaIcon.equalizer,
          keywords: <String>[
            name,
            if (displayName != name) displayName,
            if (isInstrument) 'instrument' else 'effect',
            'dsp',
            'insert',
          ],
          onExecute: () {
            final cleanModule = name.replaceAll(' ', '');
            if (isInstrument) {
              final existingIds = <String>{
                for (final inst in ctrl.lens.instruments)
                  inst.instrumentId.toLowerCase(),
                for (final strip in ctrl.arrangementTrackStrips)
                  strip.trackId.toLowerCase(),
              };
              var spawnName = key;
              if (existingIds.contains(spawnName)) {
                var suffix = 2;
                while (existingIds.contains('${key}_$suffix')) {
                  suffix++;
                }
                spawnName = '${key}_$suffix';
              }
              ctrl.spawnInstrument(varName: spawnName, moduleType: cleanModule);
            } else {
              final targetInst =
                  ctrl.selectedInstrumentId ??
                  ctrl.selectedArrangementTrackId ??
                  (ctrl.arrangementTrackStrips.isNotEmpty
                      ? ctrl.arrangementTrackStrips.first.trackId
                      : (ctrl.lens.instruments.isNotEmpty
                          ? ctrl.lens.instruments.first.instrumentId
                          : ''));
              if (targetInst.isNotEmpty) {
                ctrl.insertEffect(
                  instrumentId: targetInst,
                  effectModule: cleanModule,
                );
              }
            }
          },
        ),
      );
    }

    for (final inst in standardInstruments) {
      addDspItem(inst, true);
    }
    for (final fx in standardEffects) {
      addDspItem(fx, false);
    }

    // Dynamic catalog from Rust bridge if available
    for (final cat in ctrl.moduleCatalog) {
      final lowerCat = cat.category.toLowerCase();
      final lowerName = cat.canonicalName.toLowerCase();
      final sanitizedName = _sanitizeLowerAlnum(lowerName);
      final compactName = lowerName.replaceAll(' ', '').replaceAll('_', '');
      if (lowerCat == 'utility' ||
          lowerCat == 'modulator' ||
          _kNonInsertablePaletteModules.contains(lowerName) ||
          _kNonInsertablePaletteModules.contains(sanitizedName) ||
          _kNonInsertablePaletteModules.contains(compactName)) {
        continue;
      }
      addDspItem(cat.canonicalName, cat.isInstrument);
    }

    // -------------------------------------------------------------------------
    // Category C: Arrangement Markers (Sections & Markers parsed from song)
    // -------------------------------------------------------------------------
    final seenMarkers = <String>{};

    final playheadBeat = ctrl.currentBeat;
    final playheadBpb = _resolvePaletteBeatsPerBar(ctrl);
    final playheadBar = (playheadBeat / playheadBpb).floor() + 1;
    items.add(
      CommandPaletteItem(
        id: 'action_add_marker_at_playhead',
        title: 'Add Marker at Playhead',
        subtitle:
            'Timeline Marker • Bar $playheadBar (Beat ${playheadBeat.toStringAsFixed(1)})',
        category: CommandPaletteCategory.marker,
        shortcutBadge: 'Bar $playheadBar',
        icon: TonaIcon.flag,
        beat: playheadBeat,
        keywords: const <String>['add marker', 'cue', 'locator', 'marker'],
        onExecute: () {
          final liveBeat = ctrl.currentBeat;
          final liveBpb = _resolvePaletteBeatsPerBar(ctrl);
          final liveBar = (liveBeat / liveBpb).floor() + 1;
          final label = 'Marker $liveBar';
          final prevArr = ctrl.store.arrangementSlice;
          final existingMarkers = prevArr?.markers ?? const <MarkerSummary>[];
          final nextId =
              existingMarkers.isEmpty
                  ? 1
                  : (existingMarkers.map((m) => m.id.value).reduce(math.max) +
                      1);
          final updatedMarkers = <MarkerSummary>[
            ...existingMarkers.where(
              (m) => (m.position.value - liveBeat).abs() > 1e-4,
            ),
            MarkerSummary(
              id: MarkerId(nextId),
              position: Beat(liveBeat),
              label: label,
              colorHex: '#F59E0B',
            ),
          ];
          ctrl.store.arrangementSliceNotifier.value = ArrangementSlice(
            sliceVersion: SliceVersion((prevArr?.sliceVersion.value ?? 0) + 1),
            clips: prevArr?.clips ?? const <ClipSummary>[],
            markers: updatedMarkers,
            sections: prevArr?.sections ?? const <SectionSummary>[],
          );
          ctrl.postIntent(
            StudioIntentUpsertMarker(
              markerId: MarkerId(nextId),
              position: Beat(liveBeat),
              label: label,
              colorHex: '#F59E0B',
            ),
          );
        },
      ),
    );

    void addMarkerItem(String name, double beat, String typeLabel) {
      final cleanName = name.startsWith('#') ? name : '#$name';
      final markerKey = cleanName.toLowerCase();
      if (seenMarkers.contains(markerKey)) return;
      seenMarkers.add(markerKey);
      final bpb = _resolvePaletteBeatsPerBar(ctrl);
      final bar = (beat / bpb).floor() + 1;

      items.add(
        CommandPaletteItem(
          id: 'marker_${markerKey}_${beat.toInt()}',
          title: 'Jump to $cleanName',
          subtitle: '$typeLabel • Bar $bar (Beat ${beat.toStringAsFixed(1)})',
          category: CommandPaletteCategory.marker,
          shortcutBadge: 'Bar $bar',
          icon: TonaIcon.flag,
          beat: beat,
          keywords: <String>[cleanName, name, 'jump', 'marker', 'section'],
          onExecute: () => ctrl.seekToBeat(beat),
        ),
      );
    }

    // 1. AST Lens Sections
    for (final sec in ctrl.lens.sections) {
      addMarkerItem(sec.name, sec.startBeat, 'Section');
    }

    // 2. Timeline Slice Markers
    final sliceMarkers = ctrl.store.arrangementSlice?.markers;
    if (sliceMarkers != null) {
      for (final m in sliceMarkers) {
        addMarkerItem(m.label, m.position.value, 'Timeline Marker');
      }
    }

    // 3. Collaborative Comment Pins
    for (final pin in ctrl.timelineCommentPins) {
      if (pin.commentText.isNotEmpty) {
        addMarkerItem(pin.commentText, pin.startBeat, 'Comment Pin');
      }
    }

    // 4. Fallback: Parse top-level section headers only when AST lens sections are empty
    if (ctrl.lens.sections.isEmpty) {
      final source = ctrl.sourceCode;
      final bpb = _resolvePaletteBeatsPerBar(ctrl);
      var approxBeat = 0.0;
      for (final rawLine in source.split('\n')) {
        final raw = _parseTopLevelSectionHeader(rawLine);
        if (raw != null && raw.isNotEmpty) {
          addMarkerItem(raw, approxBeat, 'Arrangement Section');
          approxBeat += 4.0 * bpb;
        }
      }
    }

    // 5. Additional / Custom Items
    final extraItems = widget.additionalItems;
    if (extraItems != null) {
      items.addAll(extraItems);
    }

    _allItems = List<CommandPaletteItem>.unmodifiable(items);
  }

  String _sanitizeLowerAlnum(String s) {
    return String.fromCharCodes(
      s.codeUnits.where(
        (int c) => (c >= 0x30 && c <= 0x39) || (c >= 0x61 && c <= 0x7A),
      ),
    );
  }

  bool _isSectionIdentChar(int c) {
    return (c >= 0x30 && c <= 0x39) ||
        (c >= 0x41 && c <= 0x5A) ||
        (c >= 0x61 && c <= 0x7A) ||
        c == 0x5F ||
        c == 0x2D;
  }

  String? _parseTopLevelSectionHeader(String rawLine) {
    final braceIdx = rawLine.indexOf('{');
    final head =
        (braceIdx >= 0 ? rawLine.substring(0, braceIdx) : rawLine).trim();
    if (head.isEmpty) return null;

    String candidate;
    if (head.startsWith('section') &&
        head.length > 7 &&
        (head.codeUnitAt(7) == 0x20 || head.codeUnitAt(7) == 0x09)) {
      candidate = head.substring(7).trimLeft();
      if (candidate.startsWith('#')) {
        candidate = candidate.substring(1);
      }
    } else if (head.startsWith('#')) {
      candidate = head.substring(1).trimLeft();
    } else {
      return null;
    }

    if (candidate.isEmpty) return null;
    for (final c in candidate.codeUnits) {
      if (!_isSectionIdentChar(c)) return null;
    }
    return candidate;
  }

  static bool _isAsciiAlphaNum(int cu) =>
      (cu >= 0x30 && cu <= 0x39) ||
      (cu >= 0x41 && cu <= 0x5A) ||
      (cu >= 0x61 && cu <= 0x7A);

  int _scoreItem(CommandPaletteItem item, String q) {
    final titleLower = item.title.toLowerCase();
    final subtitleLower = item.subtitle?.toLowerCase() ?? '';
    final categoryLower = item.category.displayName.toLowerCase();

    // 1. Exact match on title
    if (titleLower == q) return 1000;

    // 2. Prefix match on title
    if (titleLower.startsWith(q)) {
      return 900 - math.min(80, titleLower.length);
    }

    // 3. Word-boundary or substring match on title (always outranks subtitle/category/keyword)
    final titleIdx = titleLower.indexOf(q);
    if (titleIdx != -1) {
      final isWordStart =
          titleIdx == 0 ||
          !_isAsciiAlphaNum(titleLower.codeUnitAt(titleIdx - 1));
      if (isWordStart) {
        return 800 - math.min(60, titleIdx);
      }
      return 700 - math.min(90, titleIdx);
    }

    // 4. Subtitle match
    if (subtitleLower == q) return 520;
    if (subtitleLower.startsWith(q)) return 490;
    if (subtitleLower.contains(q)) return 450;

    // 5. Category match
    if (categoryLower == q) return 420;
    if (categoryLower.contains(q)) return 390;

    // 6. Keyword match
    for (final kw in item.keywords) {
      final kwLower = kw.toLowerCase();
      if (kwLower == q) return 360;
      if (kwLower.startsWith(q)) return 330;
      if (kwLower.contains(q)) return 300;
    }

    // 7. Fuzzy subsequence match on title
    if (_fuzzyMatch(q, titleLower)) return 100;

    return 0;
  }

  bool _fuzzyMatch(String query, String target) {
    var qIdx = 0;
    var tIdx = 0;
    while (qIdx < query.length && tIdx < target.length) {
      if (query[qIdx] == target[tIdx]) {
        qIdx++;
      }
      tIdx++;
    }
    return qIdx == query.length;
  }

  TonaIcon _iconForAction(StudioShortcutAction action) {
    switch (action) {
      case StudioShortcutAction.playStop:
        return TonaIcon.play;
      case StudioShortcutAction.stopAndReturn:
        return TonaIcon.stop;
      case StudioShortcutAction.record:
      case StudioShortcutAction.armTrack:
        return TonaIcon.recordDot;
      case StudioShortcutAction.toggleLoop:
        return TonaIcon.repeatLoop;
      case StudioShortcutAction.toggleMetronome:
        return TonaIcon.metronome;
      case StudioShortcutAction.formatScript:
        return TonaIcon.formatCode;
      case StudioShortcutAction.redo:
        return TonaIcon.redo;
      case StudioShortcutAction.switchViewArrange:
        return TonaIcon.timeline;
      case StudioShortcutAction.switchViewPerform:
        return TonaIcon.grid;
      case StudioShortcutAction.switchViewMix:
        return TonaIcon.sliders;
      case StudioShortcutAction.toggleBrowser:
        return TonaIcon.sidebarLeft;
      case StudioShortcutAction.toggleDetailTray:
        return TonaIcon.bottomDock;
      case StudioShortcutAction.toggleCodeEditor:
        return TonaIcon.code;
      case StudioShortcutAction.toggleInspector:
        return TonaIcon.sidebarRight;
      case StudioShortcutAction.toggleAiDrawer:
        return TonaIcon.sparkles;
      case StudioShortcutAction.midiLearn:
        return TonaIcon.piano;
      case StudioShortcutAction.openPreferences:
        return TonaIcon.settings;
      case StudioShortcutAction.groupTracks:
      case StudioShortcutAction.ungroupTracks:
        return TonaIcon.layers;
      default:
        break;
    }
    switch (action.category) {
      case ActionCategory.transport:
        return TonaIcon.play;
      case ActionCategory.edit:
        return TonaIcon.scissors;
      case ActionCategory.view:
        return TonaIcon.splitView;
      case ActionCategory.track:
        return TonaIcon.waveform;
      case ActionCategory.zoom:
        return TonaIcon.zoomIn;
      case ActionCategory.system:
        return TonaIcon.settings;
    }
  }
}

const Set<String> _kNonInsertablePaletteModules = <String>{
  'ambisonicsencode',
  'ambisonics_encode',
  'arranger',
  'arrangerclock',
  'arranger_clock',
  'atmos',
  'audioclip',
  'audio_clip',
  'audioin',
  'audio_in',
  'audiomodmatrix',
  'audio_mod_matrix',
  'audioout',
  'audio_out',
  'audiotomidi',
  'audio_to_midi',
  'bus',
  'trackbus',
  'track_bus',
  'layer',
  'cliplauncher',
  'comping',
  'correlationmeter',
  'correlation_meter',
  'cuemix',
  'cue_mix',
  'cvgate',
  'cvout',
  'djdeck',
  'djeramatch',
  'djmixer',
  'dj_mixer',
  'djremixdeck',
  'dj_remix_deck',
  'djstemmixer',
  'dj_stem_mixer',
  'djstems',
  'djstemsauto',
  'djtimecode',
  'dmxout',
  'expressionmap',
  'externalhardwarefx',
  'external_hardware_fx',
  'filterselection',
  'filter_selection',
  'frozentrack',
  'frozen_track',
  'groove',
  'hardwareping',
  'hardware_ping',
  'livelooper',
  'logicgate',
  'looper',
  'lufsmeter',
  'macrorack',
  'macro_rack',
  'markovsequencer',
  'master',
  'masterbus',
  'master_bus',
  'midicc',
  'midiin',
  'midiout',
  'midioutput',
  'mixer',
  'modmap',
  'mod_map',
  'mult',
  'netdsp',
  'notetofrequency',
  'note_to_frequency',
  'oscin',
  'oscout',
  'osc_out',
  'output',
  'samplingrecorder',
  'sequencer',
  'shmout',
  'spectrumanalyzer',
  'spectrum_analyzer',
  'timeline',
  'truepeakmeter',
  'tuning',
  'turingmachine',
  'videoout',
  'video_out',
  'visualizer',
  'voicecombiner',
  'voice_combiner',
  'vumeter',
  'vu_meter',
};
