part of 'live_studio_app_shell.dart';

final class _SelectionZoomToggleState {
  bool isZoomedToSelection = false;
  double selectionStartBeat = 0.0;
  double selectionEndBeat = 0.0;
  double? prevScrollBeat;
  double? prevPxPerBeat;
}

final Expando<_SelectionZoomToggleState> _selectionZoomState =
    Expando<_SelectionZoomToggleState>('selectionZoomState');

/// Global keyboard shortcut routing, action dispatch, and pointer focus management
/// extension on [_TonaLiveStudioAppState].
extension _TonaStudioShellShortcutsExt on _TonaLiveStudioAppState {
  _SelectionZoomToggleState get _zoomToggleState =>
      _selectionZoomState[this] ??= _SelectionZoomToggleState();

  BuildContext _resolveModalNavigatorContext([BuildContext? candidate]) {
    for (final BuildContext? ctx in <BuildContext?>[
      candidate,
      _desktopStageKey.currentContext,
      _tabletStageKey.currentContext,
      _shellFocusNode.context,
      context,
    ]) {
      if (ctx != null && Navigator.maybeOf(ctx) != null) return ctx;
    }
    return candidate ?? _shellFocusNode.context ?? context;
  }

  void _restoreShellFocusAfterDialog() {
    if (!mounted) return;
    if (!TextFocusPolicy.isTextInputFocused()) {
      _shellFocusNode.requestFocus();
    }
    WidgetsBinding.instance.addPostFrameCallback((_) {
      if (mounted && !TextFocusPolicy.isTextInputFocused()) {
        _shellFocusNode.requestFocus();
      }
    });
  }

  Future<void> _openCommandPaletteAndRestoreFocus() async {
    final BuildContext ctx = _resolveModalNavigatorContext();
    if (Navigator.maybeOf(ctx) == null) return;
    await CommandPaletteModal.show<void>(
      ctx,
      controller: controller,
      onActionExecuted: _handlePaletteAction,
    );
    _restoreShellFocusAfterDialog();
  }

  Future<void> _openPreferencesAndRestoreFocus([
    BuildContext? preferred,
  ]) async {
    if (!mounted) return;
    final BuildContext ctx = _resolveModalNavigatorContext(preferred);
    if (!ctx.mounted || Navigator.maybeOf(ctx) == null) return;
    await PreferencesModal.show(
      ctx,
      currentPreferences: controller.preferences,
      onSavePreferences: controller.updatePreferences,
      controller: controller,
    );
    _restoreShellFocusAfterDialog();
  }

  void _handlePaletteAction(CommandPaletteItem item) {
    switch (item.id) {
      case 'action_open_automation':
        selectBottomDetailTab(BottomDetailTab.automation);
      case 'action_open_piano_roll':
        selectBottomDetailTab(
          BottomDetailTab.pattern,
          subMode: PatternSubMode.pianoRoll,
        );
      case 'action_open_drum_matrix':
        selectBottomDetailTab(
          BottomDetailTab.pattern,
          subMode: PatternSubMode.drumMatrix,
        );
      case 'action_open_sampler':
        selectBottomDetailTab(BottomDetailTab.audio);
      case 'action_open_punch_in':
        selectBottomDetailTab(BottomDetailTab.devices);
    }
    final sa = item.shortcutAction;
    if (sa != null) {
      _executeStudioShortcutAction(sa);
    }
  }

  void toggleRightDockTabUnified(RightDockTab tab) {
    final de = controller.dockingEngine;
    final effectiveOpen =
        !de.isRightCollapsed || controller.coProducerDrawerOpen;
    final effectiveTab =
        (controller.coProducerDrawerOpen && de.isRightCollapsed)
            ? RightDockTab.ai
            : de.activeRightDockTab;
    if (effectiveOpen && effectiveTab == tab) {
      if (controller.coProducerDrawerOpen) {
        controller.toggleCoProducerDrawer();
      }
      de.closeRightDock();
    } else {
      if (tab == RightDockTab.ai && !controller.coProducerDrawerOpen) {
        controller.toggleCoProducerDrawer();
      } else if (tab != RightDockTab.ai && controller.coProducerDrawerOpen) {
        controller.toggleCoProducerDrawer();
      }
      de.openRightDock(tab);
    }
  }

  void _toggleComputerMidiKeyboard() {
    _keyboardMidiInputRouter.toggleArmed();
    if (!TextFocusPolicy.isTextInputFocused()) {
      _shellFocusNode.requestFocus();
    }
    _updateShellState(() {});
  }

  void _toggleTabArrangeSession() {
    controller.setCodeDrawerVisible(false);
    if (controller.videoStageMode) {
      controller.setVideoStageMode(false);
    }
    if (controller.horizontalMixerDockMode) {
      controller.setHorizontalMixerDockMode(false);
    }
    if (controller.inPlaceMixerVisible) {
      controller.toggleInPlaceMixer();
    }
    controller.toggleArrangementSessionMode();
  }

  void _toggleShiftTabClipDeviceView() {
    if (controller.dockingEngine.isBottomCollapsed) {
      controller.dockingEngine.setBottomCollapsed(false);
    }
    final activeTrackId =
        controller.selectedInstrumentId ??
        controller.selectedArrangementTrackId ??
        (controller.arrangementTrackStrips.isNotEmpty
            ? controller.arrangementTrackStrips.first.trackId
            : '');
    final instModule =
        controller.lens.instruments
            .where((i) => i.instrumentId == activeTrackId)
            .firstOrNull
            ?.moduleType
            .toLowerCase() ??
        '';
    final isAudioOrSamplerTrack =
        activeTrackId.isNotEmpty &&
        (controller.sampleChops.any(
              (SampleChopLens c) => c.instrumentId == activeTrackId,
            ) ||
            controller
                .clipsForTrack(activeTrackId)
                .any(
                  (ArrangementClipBlock c) =>
                      (c.samplePath?.isNotEmpty ?? false) || c.isAudioClip,
                ) ||
            instModule.contains('sampler') ||
            instModule.contains('audio'));
    final isDrumTrack =
        !isAudioOrSamplerTrack &&
        activeTrackId.isNotEmpty &&
        (controller.lens.drumPatterns.any(
              (DrumPatternLens d) => d.instrumentId == activeTrackId,
            ) ||
            instModule.contains('drum'));
    final currentTab = _bottomTrayController.activeTab;
    if (currentTab == BottomDetailTab.devices) {
      if (isAudioOrSamplerTrack) {
        controller.selectWorkbenchTab(StudioWorkbenchTab.samplerChops);
        selectBottomDetailTab(BottomDetailTab.audio);
      } else if (isDrumTrack) {
        controller.selectWorkbenchTab(StudioWorkbenchTab.drumMatrix);
        selectBottomDetailTab(
          BottomDetailTab.pattern,
          subMode: PatternSubMode.drumMatrix,
        );
      } else {
        controller.selectWorkbenchTab(StudioWorkbenchTab.pianoRoll);
        selectBottomDetailTab(
          BottomDetailTab.pattern,
          subMode: PatternSubMode.pianoRoll,
        );
      }
    } else {
      controller.selectWorkbenchTab(StudioWorkbenchTab.fxAndPunchIn);
      selectBottomDetailTab(BottomDetailTab.devices);
    }
  }

  void _handleSplitAtPlayhead() {
    ArrangementClipBlock? fallbackClip;
    if (controller.selectedClipIds.isEmpty &&
        controller.selectedArrangementClipId == null) {
      final beat = controller.currentBeat;
      final preferredTrack =
          controller.selectedInstrumentId ??
          controller.selectedArrangementTrackId;
      if (preferredTrack != null && preferredTrack.isNotEmpty) {
        for (final clip in controller.clipsForTrack(preferredTrack)) {
          if (beat > clip.startBeat + 0.125 &&
              beat < clip.startBeat + clip.lengthBeats - 0.125) {
            fallbackClip = clip;
            break;
          }
        }
      }
      if (fallbackClip == null) {
        for (final strip in controller.arrangementTrackStrips) {
          for (final clip in controller.clipsForTrack(strip.trackId)) {
            if (beat > clip.startBeat + 0.125 &&
                beat < clip.startBeat + clip.lengthBeats - 0.125) {
              fallbackClip = clip;
              break;
            }
          }
          if (fallbackClip != null) break;
        }
      }
    }
    widget.controller.splitSelectedClipsAtPlayhead(fallbackClip: fallbackClip);
    _updateShellState(() {});
  }

  double _resolveTimelineLaneWidth() {
    final screenW = _currentViewportSize().width;
    final de = controller.dockingEngine;
    final leftW =
        screenW > 1024.0 && de.isBrowserOpenForWidth(screenW)
            ? de.leftWidth
            : 0.0;
    final rightW =
        screenW > 1024.0 && !de.isRightCollapsed ? de.rightWidth : 0.0;
    final headerW =
        controller.inPlaceMixerVisible
            ? 168.0
            : CenterArrangementTimeline.trackHeaderWidth;
    return math.max(240.0, screenW - leftW - rightW - headerW - 24.0);
  }

  double _computeFullSongEndBeat() {
    double songEnd = 4.0 * _resolveShellBeatsPerBar(controller);
    for (final SectionLens s in controller.lens.sections) {
      songEnd = math.max(songEnd, s.startBeat + s.durationBeats);
    }
    for (final strip in controller.arrangementTrackStrips) {
      for (final clip in controller.clipsForTrack(strip.trackId)) {
        songEnd = math.max(songEnd, clip.startBeat + clip.lengthBeats);
      }
    }
    return songEnd;
  }

  void _zoomHorizontalAtPlayhead(double scaleFactor) {
    final laneWidth = _resolveTimelineLaneWidth();
    final playheadBeat = controller.currentBeat;
    final rawX = controller.zoomController.pixelAtBeat(playheadBeat);
    final double cursorX;
    if (rawX >= 0.0 && rawX <= laneWidth) {
      cursorX = rawX;
    } else {
      final centeredScroll = math.max(
        0.0,
        playheadBeat -
            (laneWidth * 0.35) / controller.zoomController.pixelsPerBeat,
      );
      controller.zoomController.zoomToFitRange(
        startBeat: centeredScroll,
        endBeat:
            centeredScroll +
            (laneWidth * 0.95) / controller.zoomController.pixelsPerBeat,
        viewportWidth: laneWidth,
      );
      cursorX = controller.zoomController
          .pixelAtBeat(playheadBeat)
          .clamp(0.0, laneWidth);
    }
    controller.zoomController.zoomHorizontalAtCursor(
      cursorPixelX: cursorX,
      scaleFactor: scaleFactor,
    );
    controller.arranger.setPxPerBeat(controller.zoomController.pixelsPerBeat);
    controller.arranger.scrollToBeat(controller.zoomController.scrollBeat);
    _zoomToggleState.isZoomedToSelection = false;
  }

  void _handleZoomToSelectionOrFit() {
    final laneWidth = _resolveTimelineLaneWidth();
    final selectedBlocks = <ArrangementClipBlock>[];
    final ids =
        controller.selectedClipIds.isNotEmpty
            ? controller.selectedClipIds.toList(growable: false)
            : <String>[
              if (controller.selectedArrangementClipId != null &&
                  controller.selectedArrangementClipId!.isNotEmpty)
                controller.selectedArrangementClipId!,
            ];
    for (final cid in ids) {
      final blk = controller.arranger.findClipBlock(cid);
      if (blk != null) selectedBlocks.add(blk);
    }

    final toggle = _zoomToggleState;
    if (selectedBlocks.isNotEmpty) {
      final minStart = selectedBlocks
          .map((ArrangementClipBlock b) => b.startBeat)
          .reduce(math.min);
      final maxEnd = selectedBlocks
          .map((ArrangementClipBlock b) => b.startBeat + b.lengthBeats)
          .reduce(math.max);
      final alreadyZoomedToThisSelection =
          toggle.isZoomedToSelection &&
          (toggle.selectionStartBeat - minStart).abs() < 0.01 &&
          (toggle.selectionEndBeat - maxEnd).abs() < 0.01;
      if (!alreadyZoomedToThisSelection) {
        toggle
          ..prevScrollBeat = controller.arranger.scrollStartBeat
          ..prevPxPerBeat = controller.arranger.pxPerBeat;
        controller.zoomController.zoomToFitRange(
          startBeat: minStart,
          endBeat: maxEnd,
          viewportWidth: laneWidth,
        );
        controller.arranger.scrollToBeat(controller.zoomController.scrollBeat);
        controller.arranger.setPxPerBeat(
          controller.zoomController.pixelsPerBeat,
        );
        toggle
          ..isZoomedToSelection = true
          ..selectionStartBeat = minStart
          ..selectionEndBeat = maxEnd;
        return;
      }
    }

    final songEnd = _computeFullSongEndBeat();
    controller.arranger.scrollToBeat(0.0);
    controller.zoomController.zoomToFitRange(
      startBeat: 0.0,
      endBeat: songEnd,
      viewportWidth: laneWidth,
    );
    controller.arranger.setPxPerBeat(controller.zoomController.pixelsPerBeat);
    toggle.isZoomedToSelection = false;
  }

  void _handleRestorePreviousOrStepZoomOut() {
    final toggle = _zoomToggleState;
    final prevPx = toggle.prevPxPerBeat;
    final prevScroll = toggle.prevScrollBeat;
    if (prevPx != null && prevPx > 0.0 && prevScroll != null) {
      controller.arranger.setPxPerBeat(prevPx);
      controller.arranger.scrollToBeat(prevScroll, userInitiated: true);
      toggle
        ..prevPxPerBeat = null
        ..prevScrollBeat = null
        ..isZoomedToSelection = false;
      return;
    }
    _zoomHorizontalAtPlayhead(0.65);
  }

  void _duplicateActiveClipOrSelection() {
    final multiIds = controller.selectedClipIds.toList(growable: false);
    if (multiIds.length > 1) {
      controller.duplicateMultiSelectedClips();
      return;
    }
    if (multiIds.isNotEmpty) {
      final blocks = <ArrangementClipBlock>[];
      for (final cid in multiIds) {
        final b = controller.arranger.findClipBlock(cid);
        if (b != null) blocks.add(b);
      }
      if (blocks.length == 1) {
        final single = blocks.first;
        final beforeIds =
            controller
                .clipsForTrack(single.trackId)
                .map((ArrangementClipBlock c) => c.clipId)
                .toSet();
        controller.duplicateArrangementClip(single.clipId);
        final created =
            controller
                .clipsForTrack(single.trackId)
                .where(
                  (ArrangementClipBlock c) => !beforeIds.contains(c.clipId),
                )
                .firstOrNull;
        if (created != null) {
          controller.selectArrangementClip(
            created.clipId,
            trackId: single.trackId,
          );
        }
        return;
      }
      for (final clipId in multiIds) {
        controller.duplicateArrangementClip(clipId);
      }
      return;
    }
    final activeId =
        controller.selectedArrangementClipId ?? controller.activeClipId;
    if (activeId != null && activeId.isNotEmpty) {
      final activeBlock = controller.arranger.findClipBlock(activeId);
      if (activeBlock != null) {
        final beforeIds =
            controller
                .clipsForTrack(activeBlock.trackId)
                .map((ArrangementClipBlock c) => c.clipId)
                .toSet();
        controller.duplicateArrangementClip(activeBlock.clipId);
        final created =
            controller
                .clipsForTrack(activeBlock.trackId)
                .where(
                  (ArrangementClipBlock c) => !beforeIds.contains(c.clipId),
                )
                .firstOrNull;
        if (created != null) {
          controller.selectArrangementClip(
            created.clipId,
            trackId: activeBlock.trackId,
          );
        }
        return;
      }
    }
    if (!controller.arranger.duplicateSelectedClips()) {
      if (controller.lens.sections.isNotEmpty) {
        controller.duplicateSection(
          sectionIdx: 0,
          newName: '${controller.lens.sections.first.name} Copy',
        );
      }
    }
  }

  void _executeStudioShortcutAction(StudioShortcutAction action) {
    switch (action) {
      case StudioShortcutAction.duplicate:
        _duplicateActiveClipOrSelection();
      case StudioShortcutAction.stopAndReturn:
        controller.stop();
      case StudioShortcutAction.splitAtPlayhead:
        _handleSplitAtPlayhead();
      case StudioShortcutAction.openCommandPalette:
        openCommandPalette();
      case StudioShortcutAction.openPreferences:
        unawaited(_openPreferencesAndRestoreFocus());
      case StudioShortcutAction(name: 'toggleComputerMidiKeyboard'):
        _toggleComputerMidiKeyboard();
      case StudioShortcutAction.undo:
        widget.controller.undoLastOperation();
      case StudioShortcutAction.redo:
        widget.controller.redoLastOperation();
      case StudioShortcutAction.save:
        unawaited(controller.saveProject());
      case StudioShortcutAction.formatScript:
        controller.formatScript();
      case StudioShortcutAction.record:
        final next = !(_isTakeRecording || controller.xyMorphRecordArmed);
        controller.setXyMorphRecordArmed(next);
        if (next) {
          startTakeRecording();
        } else {
          stopTakeRecording();
        }
      case StudioShortcutAction.switchViewArrange:
        controller.setCodeDrawerVisible(false);
        if (controller.sessionMatrixMode) {
          controller.toggleArrangementSessionMode();
        }
        if (controller.horizontalMixerDockMode) {
          controller.setHorizontalMixerDockMode(false);
        }
        if (controller.inPlaceMixerVisible) {
          controller.toggleInPlaceMixer();
        }
      case StudioShortcutAction.switchViewPerform:
        controller.setCodeDrawerVisible(false);
        if (controller.horizontalMixerDockMode) {
          controller.setHorizontalMixerDockMode(false);
        }
        if (controller.inPlaceMixerVisible) {
          controller.toggleInPlaceMixer();
        }
        if (!controller.sessionMatrixMode) {
          controller.toggleArrangementSessionMode();
        }
      case StudioShortcutAction.toggleBrowser:
        controller.dockingEngine.toggleBrowserForWidth(
          _currentViewportSize().width,
        );
      case StudioShortcutAction.copy:
        widget.controller.copyMultiSelectedClips();
        widget.controller.dispatchStudioEvent(const <String, Object?>{
          'event_kind': 'copy_selection',
        });
      case StudioShortcutAction.cut:
        widget.controller.copyMultiSelectedClips();
        widget.controller.deleteMultiSelectedClips();
      case StudioShortcutAction.paste:
        widget.controller.pasteMultiSelectedClipsAtBeat(
          widget.controller.currentBeat,
        );
      case StudioShortcutAction.deleteSelection:
        widget.controller.deleteMultiSelectedClips();
      case StudioShortcutAction.selectAll:
        widget.controller.selectAllClips();
        widget.controller.syncArrangerSelectionFromController();
        widget.controller.dispatchStudioEvent(const <String, Object?>{
          'event_kind': 'select_all',
        });
      case StudioShortcutAction.muteSelection:
        final selClipId = controller.selectedArrangementClipId;
        if (controller.selectedClipIds.isNotEmpty) {
          controller.toggleMuteMultiSelectedClips();
        } else if (selClipId != null) {
          controller.toggleArrangementClipMute(selClipId);
        } else {
          final instId =
              controller.selectedInstrumentId ??
              controller.selectedArrangementTrackId ??
              (controller.arrangementTrackStrips.isNotEmpty
                  ? controller.arrangementTrackStrips.first.trackId
                  : '');
          if (instId.isNotEmpty) {
            controller.toggleMuteSelectedTracksOrSingle(instId);
          }
        }
      case StudioShortcutAction.muteTrack:
        final instId =
            controller.selectedInstrumentId ??
            controller.selectedArrangementTrackId ??
            (controller.arrangementTrackStrips.isNotEmpty
                ? controller.arrangementTrackStrips.first.trackId
                : '');
        if (instId.isNotEmpty) {
          controller.toggleMuteSelectedTracksOrSingle(instId);
        }
      case StudioShortcutAction.soloTrack:
        final instId =
            controller.selectedInstrumentId ??
            controller.selectedArrangementTrackId ??
            (controller.arrangementTrackStrips.isNotEmpty
                ? controller.arrangementTrackStrips.first.trackId
                : '');
        if (instId.isNotEmpty) {
          controller.toggleSoloSelectedTracksOrSingle(instId);
        }
      case StudioShortcutAction.armTrack:
        final instId =
            controller.selectedInstrumentId ??
            controller.selectedArrangementTrackId ??
            (controller.arrangementTrackStrips.isNotEmpty
                ? controller.arrangementTrackStrips.first.trackId
                : '');
        if (instId.isNotEmpty) {
          handleToggleRecordArm(instId);
        }
      case StudioShortcutAction.groupTracks:
        controller.groupSelectedTracksIntoFolderBus();
      case StudioShortcutAction.ungroupTracks:
        controller.ungroupFolderBus();
      case StudioShortcutAction.duplicateTrack:
        controller.duplicateActiveOrSelectedTrack();
      case StudioShortcutAction.clearAllSolos:
        controller.clearAllSolos();
      case StudioShortcutAction.unmuteAllTracks:
        controller.unmuteAllTracks();
      case StudioShortcutAction.toggleMetronome:
        widget.controller.toggleMetronome();
        _updateShellState(() {
          _metronomeEnabled = widget.controller.metronomeEnabled;
        });
      case StudioShortcutAction.toggleInspector:
        toggleRightDockTabUnified(RightDockTab.inspector);
      case StudioShortcutAction.zoomToFit:
        _handleZoomToSelectionOrFit();
      case StudioShortcutAction.zoomIn:
        _zoomHorizontalAtPlayhead(1.25);
      case StudioShortcutAction.zoomOut:
        _zoomHorizontalAtPlayhead(0.8);
      case StudioShortcutAction.followPlayhead:
        controller.arranger.toggleFollowPlayhead();
      case StudioShortcutAction.workspacePreset1:
      case StudioShortcutAction.workspacePreset2:
      case StudioShortcutAction.workspacePreset3:
      case StudioShortcutAction.workspacePreset4:
      case StudioShortcutAction.workspacePreset5:
        final factor =
            action.zoomPixelsPerBeat / controller.zoomController.pixelsPerBeat;
        _zoomHorizontalAtPlayhead(factor);
      default:
        final mapped = KeymapController.mapShortcutToStudioAction(action);
        if (mapped != null) {
          _executeStudioAction(mapped);
        }
    }
  }

  void _executeStudioAction(StudioAction action) {
    switch (action) {
      case StudioAction.togglePlayPause:
      case StudioAction.continueAtCursor:
        controller.triggerSynchronizedTransport(
          state:
              controller.isPlaying
                  ? CollabTransportSyncState.paused
                  : CollabTransportSyncState.playing,
          anchorBeat: controller.telemetry.currentBeat,
        );
      case StudioAction.toggleGlobalRecord:
        final next = !(_isTakeRecording || controller.xyMorphRecordArmed);
        controller.setXyMorphRecordArmed(next);
        if (next) {
          startTakeRecording();
        } else {
          stopTakeRecording();
        }
      case StudioAction.captureRetroactiveMidi:
        controller.captureRetroactiveMidiToScript();
      case StudioAction.toggleLoop:
        _handleToggleLoopOrSelection();
      case StudioAction.switchArrangeSession:
        _toggleTabArrangeSession();
      case StudioAction.switchClipDevice:
        _toggleShiftTabClipDeviceView();
      case StudioAction.toggleDualStackedDetail:
        controller.dockingEngine.toggleBottomCollapsed();
        controller.notifyStudioChanged();
      case StudioAction.toggleInPlaceMixer:
        controller.setCodeDrawerVisible(false);
        if (controller.sessionMatrixMode) {
          controller.toggleArrangementSessionMode();
        }
        controller.toggleInPlaceMixer();
      case StudioAction.toggleBrowser:
        controller.dockingEngine.toggleBrowserForWidth(
          _currentViewportSize().width,
        );
      case StudioAction.popOutFloatingWindow:
        controller.dockingEngine.popOutFloatingWindow(
          StudioPanelId.gpuVisualizerAndPunchInDeck,
        );
      case StudioAction.toggleMidiLearn:
        controller.toggleMidiLearn();
      case StudioAction.toggleComputerMidiKeyboard:
        _toggleComputerMidiKeyboard();
      case StudioAction.toggleCodeDrawer:
        controller.toggleCodeDrawer();
      case StudioAction.toggleInspector:
        toggleRightDockTabUnified(RightDockTab.inspector);
      case StudioAction.toggleCoProducerAi:
        toggleRightDockTabUnified(RightDockTab.ai);
      case StudioAction.toggleAutomationLanes:
        controller.toggleAutomationLanes();
        selectBottomDetailTab(BottomDetailTab.automation);
      case StudioAction.toolPointerSelect:
        controller.selectEditTool('pointer');
      case StudioAction.toolPencilDraw:
        controller.selectEditTool('pencil');
      case StudioAction.toolRazorSplit:
        _handleSplitAtPlayhead();
      case StudioAction.toolSlipContent:
        controller.selectEditTool('slip');
      case StudioAction.toolWarpMarker:
        controller.selectEditTool('warp');
      case StudioAction.duplicateSelection:
        _duplicateActiveClipOrSelection();
      case StudioAction.consolidateToVstem:
        controller.consolidateSelectedArrangementClips();
      case StudioAction.quantizeToGrid:
        controller.quantizeActiveTrackNotes();
      case StudioAction.reverseSampleClip:
        controller.reverseActiveSampleSlice();
      case StudioAction.narrowGrid:
        controller.arranger.stepGridSubdivision(narrower: true);
      case StudioAction.widenGrid:
        controller.arranger.stepGridSubdivision(narrower: false);
      case StudioAction.toggleTripletGrid:
        controller.toggleTripletGridMode();
        controller.arranger.setTripletGridEnabled(
          controller.tripletGridEnabled,
        );
      case StudioAction.toggleMagneticSnap:
        controller.toggleMagneticSnapMode();
    }
  }

  void _handleToggleLoopOrSelection() {
    final ids = controller.selectedClipIds.toList(growable: false);
    final selectedBlocks = <ArrangementClipBlock>[];
    for (final cid in ids) {
      final blk = controller.arranger.findClipBlock(cid);
      if (blk != null) selectedBlocks.add(blk);
    }
    if (selectedBlocks.isEmpty) {
      controller.toggleLoop();
      return;
    }
    final minStart = math.max(
      0.0,
      selectedBlocks
          .map((ArrangementClipBlock b) => b.startBeat)
          .reduce(math.min),
    );
    final maxEnd = selectedBlocks
        .map((ArrangementClipBlock b) => b.startBeat + b.lengthBeats)
        .reduce(math.max);
    final length = math.max(1.0, maxEnd - minStart);
    final matchesSelection =
        (controller.transport.loopStartBeat - minStart).abs() < 1e-3 &&
        (controller.transport.loopEndBeat - (minStart + length)).abs() < 1e-3;
    if (matchesSelection && controller.transport.loopEnabled) {
      controller.toggleLoop();
      return;
    }
    controller.setLoopRegion(minStart, length);
    if (!controller.transport.loopEnabled) {
      controller.toggleLoop();
    }
  }

  void _handleGlobalPointerDown(PointerDownEvent event) {
    if (widget.controller.webAudio.isContextSuspended) {
      widget.controller.webAudio.resumeContext();
    }
    if (!TextFocusPolicy.isTextInputFocused()) return;
    final BuildContext? focusedContext =
        FocusManager.instance.primaryFocus?.context;
    if (focusedContext != null) {
      final RenderObject? renderObject = focusedContext.findRenderObject();
      if (renderObject is RenderBox && renderObject.hasSize) {
        final Offset localOffset = renderObject.globalToLocal(event.position);
        if (renderObject.paintBounds.inflate(8.0).contains(localOffset)) return;
      }
    }
    FocusManager.instance.primaryFocus?.unfocus();
    _shellFocusNode.requestFocus();
  }

  KeyEventResult _handleGlobalKeyEvent(FocusNode _, KeyEvent event) {
    if (widget.controller.webAudio.isContextSuspended) {
      widget.controller.webAudio.resumeContext();
    }
    if (event is KeyUpEvent) {
      if (_keyboardMidiInputRouter.handleKeyEvent(event) ==
          KeyEventResult.handled) {
        return KeyEventResult.handled;
      }
      return KeyEventResult.ignored;
    }

    if (event is! KeyDownEvent) return KeyEventResult.ignored;

    final hw = HardwareKeyboard.instance;
    final isMetaOrCtrl = hw.isControlPressed || hw.isMetaPressed;
    final isShift = hw.isShiftPressed;
    final key = event.logicalKey;

    if (TextFocusPolicy.isTextInputFocused()) {
      if (key == LogicalKeyboardKey.escape) {
        FocusManager.instance.primaryFocus?.unfocus();
        _shellFocusNode.requestFocus();
        return KeyEventResult.handled;
      }
      if (isMetaOrCtrl && key == LogicalKeyboardKey.keyK) {
        openCommandPalette();
        return KeyEventResult.handled;
      }
      if (isMetaOrCtrl && key == LogicalKeyboardKey.keyI) {
        toggleRightDockTabUnified(RightDockTab.inspector);
        return KeyEventResult.handled;
      }
      if (isMetaOrCtrl && key == LogicalKeyboardKey.keyS) {
        _executeStudioShortcutAction(StudioShortcutAction.save);
        return KeyEventResult.handled;
      }
      if (isShift &&
          (hw.isAltPressed || isMetaOrCtrl) &&
          key == LogicalKeyboardKey.keyF) {
        _executeStudioShortcutAction(StudioShortcutAction.formatScript);
        return KeyEventResult.handled;
      }
      if (isMetaOrCtrl && key == LogicalKeyboardKey.comma) {
        unawaited(_openPreferencesAndRestoreFocus());
        return KeyEventResult.handled;
      }
      if (!isMetaOrCtrl || !hw.isAltPressed) {
        return KeyEventResult.ignored;
      }
    }

    if (_keyboardMidiInputRouter.isArmed &&
        _keyboardMidiInputRouter.explicitlyArmedByUser &&
        key != LogicalKeyboardKey.capsLock &&
        !isMetaOrCtrl &&
        !hw.isAltPressed) {
      if (_keyboardMidiInputRouter.handleKeyEvent(event) ==
          KeyEventResult.handled) {
        return KeyEventResult.handled;
      }
    }

    if (isMetaOrCtrl && key == LogicalKeyboardKey.keyK) {
      openCommandPalette();
      return KeyEventResult.handled;
    }

    if (key == LogicalKeyboardKey.question ||
        (key == LogicalKeyboardKey.slash && isShift) ||
        event.character == '?') {
      openCommandPalette();
      return KeyEventResult.handled;
    }

    final chord = KeymapController.chordFromKeyEvent(event);
    if (chord == null || chord.isEmpty) {
      return KeyEventResult.ignored;
    }

    if (chord == 'Meta+KeyI') {
      toggleRightDockTabUnified(RightDockTab.inspector);
      return KeyEventResult.handled;
    }
    if (chord == 'Alt+Meta+KeyP') {
      toggleRightDockTabUnified(RightDockTab.ai);
      return KeyEventResult.handled;
    }

    if (!isMetaOrCtrl &&
        !hw.isAltPressed &&
        !isShift &&
        FocusManager.instance.primaryFocus?.debugLabel ==
            'piano_roll_live_qwerty' &&
        chord.startsWith('Key')) {
      return KeyEventResult.ignored;
    }

    final isTextFocused = TextFocusPolicy.isTextInputFocused();
    if (!isTextFocused) {
      final hasCustomTab = controller
          .keymapController
          .customActionBindings
          .values
          .contains('Tab');
      if (chord == 'Tab' && !hasCustomTab) {
        _toggleTabArrangeSession();
        return KeyEventResult.handled;
      }
      final hasCustomShiftTab = controller
          .keymapController
          .customActionBindings
          .values
          .contains('Shift+Tab');
      if (chord == 'Shift+Tab' && !hasCustomShiftTab) {
        _toggleShiftTabClipDeviceView();
        return KeyEventResult.handled;
      }
    }

    final shortcutAction = controller.keymapController.resolveShortcutAction(
      chord,
      isTextEditorFocused: isTextFocused,
    );
    if (shortcutAction == StudioShortcutAction.openCommandPalette) {
      openCommandPalette();
      return KeyEventResult.handled;
    }
    if (shortcutAction != null) {
      _executeStudioShortcutAction(shortcutAction);
      return KeyEventResult.handled;
    }

    final presetAction = controller.keymapController.resolvePresetShortcut(
      chord,
      isTextInputFocused: isTextFocused,
    );
    if (presetAction != null && presetAction.zoomPixelsPerBeat > 0.0) {
      final factor =
          presetAction.zoomPixelsPerBeat /
          controller.zoomController.pixelsPerBeat;
      _zoomHorizontalAtPlayhead(factor);
      return KeyEventResult.handled;
    }

    final action = controller.keymapController.resolveShortcut(
      chord,
      isTextEditorFocused: isTextFocused,
    );
    if (action != null) {
      _executeStudioAction(action);
      return KeyEventResult.handled;
    }

    if (!isTextFocused) {
      switch (chord) {
        case 'F1':
        case 'Alt+Shift+Digit1':
          selectBottomDetailTab(BottomDetailTab.devices);
          return KeyEventResult.handled;
        case 'F2':
        case 'Alt+Shift+Digit2':
          selectBottomDetailTab(
            BottomDetailTab.pattern,
            subMode: PatternSubMode.pianoRoll,
          );
          return KeyEventResult.handled;
        case 'F3':
        case 'Alt+Shift+Digit3':
          selectBottomDetailTab(
            BottomDetailTab.pattern,
            subMode: PatternSubMode.drumMatrix,
          );
          return KeyEventResult.handled;
        case 'F4':
        case 'Alt+Shift+Digit4':
          selectBottomDetailTab(BottomDetailTab.audio);
          return KeyEventResult.handled;
        case 'F6':
        case 'Alt+Shift+Digit5':
          selectBottomDetailTab(BottomDetailTab.video);
          return KeyEventResult.handled;
        case 'F8':
        case 'Alt+Shift+Digit6':
          selectBottomDetailTab(BottomDetailTab.automation);
          return KeyEventResult.handled;
        case 'ArrowUp':
        case 'BracketLeft':
          _selectAdjacentTrack(-1);
          return KeyEventResult.handled;
        case 'ArrowDown':
        case 'BracketRight':
          _selectAdjacentTrack(1);
          return KeyEventResult.handled;
        case 'ArrowLeft':
          final nextBeat = math.max(0.0, controller.currentBeat - 1.0);
          controller.seekToBeat(nextBeat);
          controller.arranger.ensureBeatVisible(
            nextBeat,
            viewportBeats:
                _resolveTimelineLaneWidth() /
                math.max(1.0, controller.arranger.pxPerBeat),
          );
          return KeyEventResult.handled;
        case 'Shift+ArrowLeft':
          final double barBeats = _resolveShellBeatsPerBar(controller);
          final nextBeat = math.max(0.0, controller.currentBeat - barBeats);
          controller.seekToBeat(nextBeat);
          controller.arranger.ensureBeatVisible(
            nextBeat,
            viewportBeats:
                _resolveTimelineLaneWidth() /
                math.max(1.0, controller.arranger.pxPerBeat),
          );
          return KeyEventResult.handled;
        case 'ArrowRight':
          final nextBeat = controller.currentBeat + 1.0;
          controller.seekToBeat(nextBeat);
          controller.arranger.ensureBeatVisible(
            nextBeat,
            viewportBeats:
                _resolveTimelineLaneWidth() /
                math.max(1.0, controller.arranger.pxPerBeat),
          );
          return KeyEventResult.handled;
        case 'Shift+ArrowRight':
          final double barBeats = _resolveShellBeatsPerBar(controller);
          final nextBeat = controller.currentBeat + barBeats;
          controller.seekToBeat(nextBeat);
          controller.arranger.ensureBeatVisible(
            nextBeat,
            viewportBeats:
                _resolveTimelineLaneWidth() /
                math.max(1.0, controller.arranger.pxPerBeat),
          );
          return KeyEventResult.handled;
        case 'Home':
          controller.seekToBeat(0.0);
          controller.arranger.ensureBeatVisible(0.0);
          return KeyEventResult.handled;
        case 'Shift+KeyZ':
          _handleRestorePreviousOrStepZoomOut();
          return KeyEventResult.handled;
        case 'KeyH':
          final viewH = _currentViewportSize().height;
          final baseH =
              viewH < 820.0 ? 48.0 : AppConstants.arrangementTrackRowHeight;
          controller.toggleOptimizeTrackHeights(
            viewportHeightPx: math.max(180.0, viewH - 420.0),
            baseRowHeightPx: baseH,
          );
          return KeyEventResult.handled;
        case 'Alt+KeyU':
          final viewH = _currentViewportSize().height;
          final baseH =
              viewH < 820.0 ? 48.0 : AppConstants.arrangementTrackRowHeight;
          controller.toggleFoldAllTracks(baseRowHeightPx: baseH);
          return KeyEventResult.handled;
        case 'Alt+Equal':
        case 'Alt+Shift+Equal':
          controller.arranger.scaleTrackVerticalZoom(1.2);
          controller.scaleCustomTrackHeights(1.2);
          return KeyEventResult.handled;
        case 'Alt+Minus':
          controller.arranger.scaleTrackVerticalZoom(1.0 / 1.2);
          controller.scaleCustomTrackHeights(1.0 / 1.2);
          return KeyEventResult.handled;
      }
    }

    return KeyEventResult.ignored;
  }

  Route<void> _buildShellRoute(RouteSettings settings) {
    return MaterialPageRoute<void>(
      settings: settings,
      builder: (BuildContext innerContext) {
        return ListenableBuilder(
          listenable: Listenable.merge(<Listenable?>[
            controller,
            controller.themeManager,
            StudioThemeScope.maybeOf(innerContext)?.themeManager,
            controller.dockingEngine,
            controller.zoomController,
            controller.keymapController,
            MidiLearnManager.instance,
            _keyboardMidiInputRouter,
          ]),
          builder: (BuildContext context, _) {
            if (controller.isEmbedMode ||
                (widget.embedMode && !controller.hasExplicitEmbedModeExit)) {
              return WebEmbedPlayerCard(controller: controller);
            }
            return Listener(
              behavior: HitTestBehavior.translucent,
              onPointerDown: (PointerDownEvent event) {
                _lastShellPointerDownTimestamp = event.timeStamp;
                _handleGlobalPointerDown(event);
              },
              child: FocusScope(
                autofocus: true,
                onKeyEvent: _handleGlobalKeyEvent,
                child: Focus(
                  focusNode: _shellFocusNode,
                  autofocus: true,
                  child: WindowStageManager(
                    dockingEngine: controller.dockingEngine,
                    child: AdaptiveStudioViewport(
                      controller: controller,
                      tabletBuilder:
                          (_) => _buildScaledWorkstationShell(
                            innerContext,
                            key: _tabletStageKey,
                            isTablet: true,
                          ),
                      desktopBuilder:
                          (_) => _buildScaledWorkstationShell(
                            innerContext,
                            key: _desktopStageKey,
                            isTablet: false,
                          ),
                    ),
                  ),
                ),
              ),
            );
          },
        );
      },
    );
  }
}
