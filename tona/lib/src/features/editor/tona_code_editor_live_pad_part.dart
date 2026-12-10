part of 'tona_code_editor_panel.dart';

/// Floating live readout pill displayed while scrubbing a number or transposing/scaling a note.
@immutable
final class _CodePadActiveHudState {
  const _CodePadActiveHudState({
    required this.title,
    required this.valueText,
    required this.normalized,
    required this.anchorContentRect,
    required this.accentColor,
  });

  final String title;
  final String valueText;
  final double? normalized;
  final Rect anchorContentRect;
  final Color accentColor;
}

/// Floating inline `#tag` or root-note picker popover anchored directly to a code token.
@immutable
final class _CodePadTagPopoverState {
  const _CodePadTagPopoverState({
    required this.lens,
    required this.anchorContentRect,
    required this.accentColor,
  });

  final InCodeValueLens lens;
  final Rect anchorContentRect;
  final Color accentColor;
}

enum _NoteDragAxis { undecided, pitch, velocity }

extension _TonaCodeEditorLivePadExt on _TonaCodeEditorPanelState {
  Map<String, Color> _buildStripColorMap() {
    final map = <String, Color>{};
    for (final strip in widget.controller.arrangementTrackStrips) {
      map[strip.trackId.trim().toLowerCase()] = strip.color;
    }
    return map;
  }

  CodePadGeometrySnapshot _resolveCodePadGeometry({
    required BuildContext context,
    required String source,
    required List<String> lines,
    required TextStyle style,
    required StrutStyle strutStyle,
    required double maxTextWidth,
    required bool wordWrap,
    required bool isLightMode,
    required Map<String, Color> stripColorsById,
  }) {
    final c = widget.controller;
    final lens = c.lens;
    final isMainSynced =
        c.activeTrackFile == 'main.tona' && source == c.sourceCode;
    final textScaler = MediaQuery.textScalerOf(context);
    final cached = _cachedCodePadGeometry;
    if (cached != null &&
        _cachedPadSource == source &&
        _cachedPadStyle == style &&
        (!wordWrap ||
            c.dockingEngine.isDraggingSplitter ||
            (_cachedPadWidth - maxTextWidth).abs() < 0.05) &&
        _cachedPadWrap == wordWrap &&
        _cachedPadLightMode == isLightMode &&
        _cachedPadMainSynced == isMainSynced &&
        _cachedPadScaler == textScaler &&
        identical(_cachedPadLens, lens)) {
      return cached;
    }
    final computed = computeCodePadGeometry(
      textSpan: _textController.buildTextSpan(
        context: context,
        style: style,
        withComposing: false,
      ),
      source: source,
      lines: lines,
      lens: lens,
      stripColorsById: stripColorsById,
      style: style,
      strutStyle: strutStyle,
      textScaler: textScaler,
      maxTextWidth: maxTextWidth,
      caretMargin:
          _TonaCodeEditorPanelState._editorCursorWidth +
          _TonaCodeEditorPanelState._renderEditableCaretGap,
      wordWrap: wordWrap,
      isLightMode: isLightMode,
      isMainFileSynced: isMainSynced,
    );
    _cachedPadSource = source;
    _cachedPadStyle = style;
    _cachedPadWidth = maxTextWidth;
    _cachedPadWrap = wordWrap;
    _cachedPadLightMode = isLightMode;
    _cachedPadMainSynced = isMainSynced;
    _cachedPadScaler = textScaler;
    _cachedPadLens = lens;
    _cachedCodePadGeometry = computed;
    return computed;
  }

  void _emitAuditionPulse(Rect contentRect, Color accentColor) {
    _auditionPulseTimer?.cancel();
    _auditionPulseNotifier.value = CodePadAuditionPulse(
      contentRect: contentRect,
      accentColor: accentColor,
      startedAtMs: DateTime.now().millisecondsSinceEpoch,
    );
    _auditionPulseTimer = Timer(
      const Duration(
        milliseconds: CodePadConstants.auditionPulseDurationMs + 16,
      ),
      () {
        if (mounted) {
          _auditionPulseNotifier.value = null;
        }
      },
    );
  }

  void _dismissInlineTagPopover() {
    if (_activeTagPopover != null) {
      _rebuildEditor(() => _activeTagPopover = null);
    }
  }

  void _togglePinnedVizId(String vizId) {
    _rebuildEditor(() {
      if (_pinnedVizIds.contains(vizId)) {
        _pinnedVizIds.remove(vizId);
      } else {
        _pinnedVizIds.add(vizId);
      }
    });
  }

  void _toggleMasterVizKind() {
    _rebuildEditor(() => _masterVizKind = _masterVizKind.next);
  }

  bool _isAltPressed() => HardwareKeyboard.instance.isAltPressed;

  bool _isShiftPressed() => HardwareKeyboard.instance.isShiftPressed;

  String _resolveRestFillNote(MelodicSequenceLens seq, int stepIndex) {
    for (int offset = 1; offset < seq.steps.length; offset++) {
      final left = stepIndex - offset;
      if (left >= 0 &&
          !seq.steps[left].isRest &&
          seq.steps[left].pitches.isNotEmpty) {
        return seq.steps[left].pitches.first.noteName;
      }
      final right = stepIndex + offset;
      if (right < seq.steps.length &&
          !seq.steps[right].isRest &&
          seq.steps[right].pitches.isNotEmpty) {
        return seq.steps[right].pitches.first.noteName;
      }
    }
    final root = widget.controller.lens.root.trim();
    return root.isNotEmpty ? root : 'C3';
  }

  void _auditionNoteToken(CodePadNoteToken tok) {
    _emitAuditionPulse(tok.contentRect, tok.accentColor);
    if (tok.valueLens != null) {
      final fallbackTrack =
          widget.controller.selectedInstrumentId ??
          (widget.controller.lens.instruments.isNotEmpty
              ? widget.controller.lens.instruments.first.instrumentId
              : null);
      widget.controller.auditionNote(
        noteName: tok.noteLabel,
        instrumentId: tok.trackId == 'global' ? fallbackTrack : tok.trackId,
        velocity: CodePadConstants.defaultAuditionVelocity,
        durationMs: CodePadConstants.defaultAuditionDurationMs,
      );
      if (tok.valueLens!.allowedTags.isNotEmpty) {
        _rebuildEditor(() {
          _activeTagPopover = _CodePadTagPopoverState(
            lens: tok.valueLens!,
            anchorContentRect: tok.contentRect,
            accentColor: tok.accentColor,
          );
        });
      }
      return;
    }
    if (tok.isRest && tok.sequence != null && tok.stepIndex != null) {
      final fillNote = _resolveRestFillNote(tok.sequence!, tok.stepIndex!);
      widget.controller.updatePianoRollStep(
        seqIndex: tok.sequence!.sequenceIndex,
        stepIndex: tok.stepIndex!,
        noteNames: <String>[fillNote],
        velocity: CodePadConstants.defaultAuditionVelocity,
        audition: true,
      );
      return;
    }
    if (tok.pitches.isNotEmpty) {
      for (final p in tok.pitches) {
        widget.controller.auditionNote(
          pitch: p.midi,
          noteName: p.noteName,
          instrumentId: tok.trackId,
          velocity: p.effectiveVelocity(tok.velocity),
          durationMs: CodePadConstants.defaultAuditionDurationMs,
        );
      }
    } else if (tok.noteLabel.trim().isNotEmpty && tok.noteLabel.trim() != '_') {
      widget.controller.auditionNote(
        noteName: tok.noteLabel.trim(),
        instrumentId: tok.trackId,
        velocity: tok.velocity,
        durationMs: CodePadConstants.defaultAuditionDurationMs,
      );
    }
  }

  void _toggleDrumStepToken(CodePadDrumStepToken tok) {
    final next = nextDrumStepState(tok.cell.state);
    _emitAuditionPulse(tok.contentRect, tok.accentColor);
    widget.controller.setDrumStep(
      patternIndex: tok.pattern.patternIndex,
      stepIndex: tok.stepIndex,
      state: next,
      velocity: next.defaultVelocity,
    );
  }

  void _paintDrumStepsBetweenContentX(
    CodePadGeometrySnapshot fallbackGeometry,
    int patternIndex,
    double fromContentX,
    double toContentX,
  ) {
    final activeGeom = _cachedCodePadGeometry ?? fallbackGeometry;
    final minX = math.min(fromContentX, toContentX) - 3.0;
    final maxX = math.max(fromContentX, toContentX) + 3.0;
    final crossed = <CodePadDrumStepToken>[
      for (final t in activeGeom.tokens)
        if (t is CodePadDrumStepToken &&
            t.pattern.patternIndex == patternIndex &&
            t.contentRect.right >= minX &&
            t.contentRect.left <= maxX)
          t,
    ]..sort(
      (CodePadDrumStepToken a, CodePadDrumStepToken b) =>
          toContentX >= fromContentX
              ? a.stepIndex.compareTo(b.stepIndex)
              : b.stepIndex.compareTo(a.stepIndex),
    );
    for (final t in crossed) {
      if (_drumPaintLastStep == t.stepIndex) continue;
      _drumPaintLastStep = t.stepIndex;
      DrumStepState currentState = t.cell.state;
      for (final pat in widget.controller.lens.drumPatterns) {
        if (pat.patternIndex == patternIndex) {
          for (final c in pat.steps) {
            if (c.stepIndex == t.stepIndex) {
              currentState = c.state;
              break;
            }
          }
          break;
        }
      }
      final target =
          _drumPaintTargetState ??
          (currentState == DrumStepState.off
              ? DrumStepState.hit
              : DrumStepState.off);
      _drumPaintTargetState = target;
      _emitAuditionPulse(t.contentRect, t.accentColor);
      if (currentState != target) {
        widget.controller.setDrumStep(
          patternIndex: patternIndex,
          stepIndex: t.stepIndex,
          state: target,
          velocity: target.defaultVelocity,
        );
      }
    }
  }

  /// Renders the borderless, monochrome-when-idle Code Pad mode controls in the editor header bar.
  Widget _buildCodePadModeControls({
    required StudioThemeData studioTheme,
    required bool isLightMode,
    required bool isCompact,
    required bool showCodeFirstToggle,
  }) {
    final c = widget.controller;
    final isPerform = c.isCodePadPerformMode;
    final isPlayheadOn = c.preferencesVm.editorInlinePlayhead;
    final isPlaying = c.isPlaying;
    final vizMode = c.preferencesVm.editorInlineVizMode;
    final isFullStage = c.isCodeFirstMode;
    final gap = isCompact ? 2.5 : 3.5;
    final btnW = isCompact ? 24.0 : 26.0;

    final activeCyan = adaptCodePadAccent(
      AppConstants.accentCyan,
      isLightMode: isLightMode,
    );
    final activeAmber = adaptCodePadAccent(
      AppConstants.accentAmber,
      isLightMode: isLightMode,
    );
    final activeGreen = adaptCodePadAccent(
      AppConstants.statusGreen,
      isLightMode: isLightMode,
    );

    Widget buildIconToggle({
      required Key key,
      required String tooltip,
      required TonaIcon icon,
      required Color bg,
      required Color fg,
      required VoidCallback onTap,
    }) => Tooltip(
      message: tooltip,
      child: InkWell(
        key: key,
        onTap: onTap,
        borderRadius: BorderRadius.circular(5.0),
        child: Container(
          width: btnW,
          height: 24.0,
          alignment: Alignment.center,
          decoration: BoxDecoration(
            color: bg,
            borderRadius: BorderRadius.circular(5.0),
          ),
          child: TonaSvgIcon(icon, size: 12.5, color: fg),
        ),
      ),
    );

    return Row(
      mainAxisSize: MainAxisSize.min,
      children: <Widget>[
        buildIconToggle(
          key: CodePadConstants.playLockToggleKey,
          tooltip:
              isPerform
                  ? 'Play / Tweak Lock: ON (click to return to Edit typing)'
                  : 'Play / Tweak Lock: OFF (click to tap notes/steps & slide values without keyboard)',
          icon: TonaIcon.touchApp,
          bg:
              isPerform
                  ? activeAmber.withValues(alpha: isLightMode ? 0.16 : 0.18)
                  : Colors.transparent,
          fg: isPerform ? activeAmber : studioTheme.secondaryText,
          onTap: () {
            final enteringPerform = !c.isCodePadPerformMode;
            if (enteringPerform) {
              _flushDebouncedCompile(quantized: false);
              _editorFocusNode.unfocus();
              _autocompletePopupVisible = false;
              _dismissHoverTooltip();
            } else {
              _dismissInlineTagPopover();
            }
            c.toggleCodePadInteractionMode();
          },
        ),
        SizedBox(width: gap),
        buildIconToggle(
          key: CodePadConstants.inlinePlayheadToggleKey,
          tooltip:
              isPlayheadOn
                  ? 'Inline Playhead: ON (click to hide)'
                  : 'Inline Playhead: OFF (click to show sweeping pattern playhead)',
          icon: TonaIcon.followPlayhead,
          bg:
              isPlayheadOn
                  ? (isPlaying
                      ? activeGreen.withValues(alpha: isLightMode ? 0.15 : 0.18)
                      : Colors.transparent)
                  : Colors.transparent,
          fg:
              isPlayheadOn
                  ? (isPlaying ? activeGreen : studioTheme.primaryText)
                  : studioTheme.secondaryText,
          onTap: () => unawaited(c.toggleCodePadInlinePlayhead()),
        ),
        SizedBox(width: gap),
        buildIconToggle(
          key: CodePadConstants.inlineVizToggleKey,
          tooltip:
              'Inline Visualizers: ${vizMode.label} (click for ${vizMode.next.label})',
          icon: TonaIcon.oscilloscope,
          bg: switch (vizMode) {
            CodePadInlineVizMode.off => Colors.transparent,
            CodePadInlineVizMode.compact => Colors.transparent,
            CodePadInlineVizMode.expanded => activeCyan.withValues(
              alpha: isLightMode ? 0.14 : 0.17,
            ),
          },
          fg: switch (vizMode) {
            CodePadInlineVizMode.off => studioTheme.secondaryText,
            CodePadInlineVizMode.compact => studioTheme.primaryText,
            CodePadInlineVizMode.expanded => activeCyan,
          },
          onTap: () => unawaited(c.cycleCodePadInlineVizMode()),
        ),
        if (showCodeFirstToggle) ...<Widget>[
          SizedBox(width: gap),
          buildIconToggle(
            key: CodePadConstants.codeFirstToggleKey,
            tooltip:
                isFullStage
                    ? 'Exit Code-First Full Stage (return to Split)'
                    : 'Code-First Full Stage (expand Code Pad across workspace)',
            icon: isFullStage ? TonaIcon.fullscreenExit : TonaIcon.fullscreen,
            bg:
                isFullStage
                    ? activeCyan.withValues(alpha: isLightMode ? 0.14 : 0.17)
                    : Colors.transparent,
            fg: isFullStage ? activeCyan : studioTheme.secondaryText,
            onTap: c.toggleCodeFirstMode,
          ),
        ],
      ],
    );
  }

  /// Wraps the core [textFieldWidget] with the zero-relayout backdrop fill painter,
  /// 60 FPS playhead overlay, direct glyph-aligned token scrub/tap hitboxes,
  /// non-overlapping EOL inline visualizer chips, floating scrub HUD, and inline `#tag` picker.
  Widget _buildInteractiveCodePadStack({
    required Widget textFieldWidget,
    required CodePadGeometrySnapshot geometry,
    required double viewportWidth,
    required double viewportHeight,
    required StudioThemeData studioTheme,
    required bool isLightMode,
  }) {
    final c = widget.controller;
    final interactionMode = c.codePadInteractionMode;
    final isPerform = interactionMode == CodePadInteractionMode.perform;
    final playheadEnabled = c.preferencesVm.editorInlinePlayhead;
    final vizMode = c.preferencesVm.editorInlineVizMode;
    final showEolGauges = vizMode != CodePadInlineVizMode.off;

    final scrollListenable = Listenable.merge(<Listenable>[
      _editorVerticalScroll,
      _editorHorizontalScroll,
    ]);
    final playheadRepaint = Listenable.merge(<Listenable>[
      c.telemetryNotifier,
      c.playheadBeatNotifier,
      _editorVerticalScroll,
      _editorHorizontalScroll,
      _auditionPulseNotifier,
    ]);

    return Listener(
      behavior: HitTestBehavior.translucent,
      onPointerSignal: (PointerSignalEvent event) {
        if (!isPerform || event is! PointerScrollEvent) return;
        if (_editorVerticalScroll.positions.length == 1 &&
            event.scrollDelta.dy.abs() > 0.1) {
          final pos = _editorVerticalScroll.position;
          final next = (pos.pixels + event.scrollDelta.dy).clamp(
            0.0,
            pos.maxScrollExtent,
          );
          if ((next - pos.pixels).abs() > 0.25) {
            _editorVerticalScroll.jumpTo(next);
          }
        }
        if (!_wordWrapEnabled &&
            _editorHorizontalScroll.positions.length == 1 &&
            event.scrollDelta.dx.abs() > 0.1) {
          final pos = _editorHorizontalScroll.position;
          final next = (pos.pixels + event.scrollDelta.dx).clamp(
            0.0,
            pos.maxScrollExtent,
          );
          if ((next - pos.pixels).abs() > 0.25) {
            _editorHorizontalScroll.jumpTo(next);
          }
        }
      },
      child: Stack(
        clipBehavior: Clip.none,
        children: <Widget>[
          // 1. Calm inline token fill bars & perform-mode tonal pills behind transparent TextField
          //    Clipped to match TextField's InputDecoration.contentPadding.bottom so overlays
          //    never bleed below the last visible line of text.
          Positioned.fill(
            bottom: CodePadConstants.editorTextFieldBottomPaddingPx,
            child: ClipRect(
              child: IgnorePointer(
                child: RepaintBoundary(
                  child: CustomPaint(
                    key: CodePadConstants.backdropOverlayPaintKey,
                    painter: CodePadBackdropOverlayPainter(
                      geometry: geometry,
                      interactionMode: interactionMode,
                      hoveredTokenKeyListenable: _hoveredPadTokenKeyNotifier,
                      activeScrubOverrideListenable:
                          _activeScrubOverrideNotifier,
                      remoteSlidies: c.remoteActiveSlidies,
                      studioTheme: studioTheme,
                      isLightMode: isLightMode,
                      verticalScroll: _editorVerticalScroll,
                      horizontalScroll: _editorHorizontalScroll,
                      wordWrap: _wordWrapEnabled,
                      repaint: Listenable.merge(<Listenable>[
                        scrollListenable,
                        _hoveredPadTokenKeyNotifier,
                        _activeScrubOverrideNotifier,
                      ]),
                    ),
                  ),
                ),
              ),
            ),
          ),

          // 2. Authoritative syntax-highlighted Flutter TextField
          Positioned.fill(
            child: IgnorePointer(ignoring: isPerform, child: textFieldWidget),
          ),

          // 3. Background 2D scroll & popover-dismiss surface in Play / Tweak Lock mode
          if (isPerform)
            Positioned.fill(
              child: GestureDetector(
                behavior: HitTestBehavior.translucent,
                onTap: _dismissInlineTagPopover,
                onPanUpdate: (DragUpdateDetails d) {
                  if (_editorVerticalScroll.positions.length == 1 &&
                      d.delta.dy.abs() > 0.05) {
                    final pos = _editorVerticalScroll.position;
                    final next = (pos.pixels - d.delta.dy).clamp(
                      0.0,
                      pos.maxScrollExtent,
                    );
                    _editorVerticalScroll.jumpTo(next);
                  }
                  if (!_wordWrapEnabled &&
                      _editorHorizontalScroll.positions.length == 1 &&
                      d.delta.dx.abs() > 0.05) {
                    final pos = _editorHorizontalScroll.position;
                    final next = (pos.pixels - d.delta.dx).clamp(
                      0.0,
                      pos.maxScrollExtent,
                    );
                    _editorHorizontalScroll.jumpTo(next);
                  }
                },
              ),
            ),

          // 4. 60 FPS zero-relayout sweeping playheads, active token glows & audition pulse
          Positioned.fill(
            bottom: CodePadConstants.editorTextFieldBottomPaddingPx,
            child: ClipRect(
              child: IgnorePointer(
                child: RepaintBoundary(
                  child: CustomPaint(
                    key: CodePadConstants.playheadOverlayPaintKey,
                    painter: CodePadPlayheadOverlayPainter(
                      geometry: geometry,
                      controller: c,
                      enabled: playheadEnabled,
                      isLightMode: isLightMode,
                      verticalScroll: _editorVerticalScroll,
                      horizontalScroll: _editorHorizontalScroll,
                      wordWrap: _wordWrapEnabled,
                      auditionPulseNotifier: _auditionPulseNotifier,
                      repaint: playheadRepaint,
                    ),
                  ),
                ),
              ),
            ),
          ),

          // 5. Scroll-aligned interactive token hitboxes + non-overlapping EOL inline visualizer chips
          //    Re-buckets widgets only every 240px while applying zero-rebuild GPU translation per frame.
          Positioned.fill(
            bottom: CodePadConstants.editorTextFieldBottomPaddingPx,
            child: ClipRect(
              child: ValueListenableBuilder<int>(
                valueListenable: _scrollBucketNotifier,
                builder: (BuildContext context, int bucket, _) {
                  final textViewportHeight = math.max(
                    0.0,
                    viewportHeight -
                        CodePadConstants.editorTextFieldBottomPaddingPx,
                  );
                  const double bucketPx =
                      _TonaCodeEditorPanelState._kHitboxScrollBucketPx;
                  final windowMinY = bucket * bucketPx - 160.0;
                  final windowMaxY =
                      (bucket + 1) * bucketPx + textViewportHeight + 160.0;
                  final children = <Widget>[];

                  for (final tok in geometry.tokens) {
                    final raw = tok.contentRect;
                    if (raw.bottom < windowMinY || raw.top > windowMaxY) {
                      continue;
                    }
                    final w = math.max(
                      CodePadConstants.minHitboxWidthPx,
                      raw.width + (isPerform ? 4.0 : 2.0),
                    );
                    final h = math.max(
                      CodePadConstants.minHitboxHeightPx,
                      raw.height,
                    );
                    final left = raw.center.dx - w * 0.5;
                    final top = raw.center.dy - h * 0.5;
                    children.add(
                      Positioned(
                        left: left,
                        top: top,
                        width: w,
                        height: h,
                        child: _buildTokenHitbox(
                          tok: tok,
                          geometry: geometry,
                          isPerform: isPerform,
                        ),
                      ),
                    );
                  }

                  if (showEolGauges) {
                    for (final gauge in geometry.gauges) {
                      final gy =
                          gauge.lineTopY +
                          math.max(
                            0.0,
                            (gauge.lineHeight -
                                    CodePadConstants.eolGaugeHeightPx) *
                                0.5,
                          );
                      if (gy + CodePadConstants.eolGaugeHeightPx < windowMinY ||
                          gy > windowMaxY) {
                        continue;
                      }
                      final gx = gauge.textRightX;
                      if (gx < 0.0 ||
                          (_wordWrapEnabled &&
                              gx + gauge.width >
                                  viewportWidth -
                                      CodePadConstants.eolGaugeRightMarginPx)) {
                        continue;
                      }
                      children.add(
                        Positioned(
                          left: gx,
                          top: gy,
                          width: gauge.width,
                          height: CodePadConstants.eolGaugeHeightPx,
                          child: CodePadEolGaugeChip(
                            gauge: gauge,
                            sections: geometry.sections,
                            controller: c,
                            studioTheme: studioTheme,
                            isPinned: _pinnedVizIds.contains(gauge.vizId),
                            onTogglePin: () => _togglePinnedVizId(gauge.vizId),
                          ),
                        ),
                      );
                    }
                  }

                  final bucketStack = Stack(
                    clipBehavior: Clip.none,
                    children: children,
                  );
                  return ListenableBuilder(
                    listenable: scrollListenable,
                    child: bucketStack,
                    builder: (BuildContext context, Widget? cachedChild) {
                      final scrollY = safeCodePadScrollOffset(
                        _editorVerticalScroll,
                      );
                      final scrollX =
                          _wordWrapEnabled
                              ? 0.0
                              : safeCodePadScrollOffset(
                                _editorHorizontalScroll,
                              );
                      return Transform.translate(
                        offset: Offset(-scrollX, -scrollY),
                        child: cachedChild,
                      );
                    },
                  );
                },
              ),
            ),
          ),

          // 6. Floating inline active-scrub HUD readout pill (zero editor rebuilds on drag)
          ValueListenableBuilder<_CodePadActiveHudState?>(
            valueListenable: _activeScrubHudNotifier,
            builder: (BuildContext context, _CodePadActiveHudState? hud, _) {
              if (hud == null) return const SizedBox.shrink();
              return _buildFloatingScrubHud(
                hud: hud,
                viewportWidth: viewportWidth,
                studioTheme: studioTheme,
              );
            },
          ),

          // 7. Floating inline `#tag` / root-note selector popover
          if (_activeTagPopover != null)
            _buildFloatingInlineTagPopover(
              popover: _activeTagPopover!,
              viewportWidth: viewportWidth,
              viewportHeight: viewportHeight,
              studioTheme: studioTheme,
            ),
        ],
      ),
    );
  }
}
