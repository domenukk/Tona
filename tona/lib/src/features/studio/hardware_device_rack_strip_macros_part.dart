part of 'hardware_device_rack_strip.dart';

extension _HardwareDeviceRackStripMacrosPart on _HardwareDeviceRackStripState {
  bool _isMelodicShuffleTarget(String trackId) {
    final lowerTrack = trackId.toLowerCase();
    if (lowerTrack == 'master' || lowerTrack.startsWith('bus_')) {
      return false;
    }
    final chain = _resolveDeviceChain(_resolveActiveTrackId());
    if (chain.isEmpty) {
      return true;
    }
    final genType = chain.first.deviceType.toLowerCase();
    return !(genType.contains('drum') ||
        genType.contains('sample') ||
        genType == 'audio' ||
        genType == 'bus' ||
        genType == 'return');
  }

  Widget _buildRackPinShuffleChordControls(
    StudioThemeData st,
    List<ArrangementTrackStrip> strips, {
    bool compact = false,
  }) => RackPinShuffleChordControls(
    studioTheme: st,
    isLightTheme: _isRackLightTheme(st),
    pinFxOnShuffle: _pinFxOnShuffle,
    chordAssistExpanded: _chordAssistExpanded,
    compact: compact,
    onTogglePinFx:
        () => _refreshDeviceRackState(() => _pinFxOnShuffle = !_pinFxOnShuffle),
    onShufflePreset: () {
      final targetTrack =
          widget.controller.selectedInstrumentId ?? strips.firstOrNull?.trackId;
      if (targetTrack == null ||
          targetTrack.isEmpty ||
          !_isMelodicShuffleTarget(targetTrack)) {
        return;
      }
      final nextExpr =
          kShuffleGeneratorPresets[_shufflePresetCursor %
              kShuffleGeneratorPresets.length];
      _shufflePresetCursor =
          (_shufflePresetCursor + 1) % kShuffleGeneratorPresets.length;
      widget.controller.swapTrackInstrument(
        targetTrack,
        nextExpr,
        pinFx: _pinFxOnShuffle,
      );
    },
    onToggleChordAssist: () {
      KeyboardMidiInputRouter.instance.chordAssist.setEnabled(
        !_chordAssistExpanded,
      );
    },
  );

  Widget _buildTopTrackSelectorAndCodeRow(
    List<ArrangementTrackStrip> strips,
    double cutoffHz,
    InCodeValueLens? cutoffLens,
  ) {
    final st = _effectiveStudioTheme;
    final effectiveSelectedId =
        _effectiveSelectedInstrumentId ??
        (strips.isNotEmpty ? strips.first.trackId : null);
    final activeIdx =
        effectiveSelectedId == null
            ? -1
            : strips.indexWhere((s) => s.trackId == effectiveSelectedId);
    final isOverlayNarrow =
        widget.compactSplitPane ||
        ((!widget.controller.dockingEngine.isRightCollapsed ||
                widget.controller.coProducerDrawerOpen) &&
            MediaQuery.sizeOf(context).width <= 960.0);
    final orderedIndices =
        (isOverlayNarrow && activeIdx >= 3)
            ? <int>[
              activeIdx,
              for (int j = 0; j < strips.length; j++)
                if (j != activeIdx) j,
            ]
            : <int>[for (int j = 0; j < strips.length; j++) j];
    final visibleIndices = orderedIndices;
    final userMacros = _resolveEffectiveUserMacros();

    Widget buildTrackPill(int i) {
      final isSel = effectiveSelectedId == strips[i].trackId;
      final effectiveTrackDotColor =
          (_isRackLightTheme(st) && strips[i].color.computeLuminance() > 0.35)
              ? Color.lerp(strips[i].color, const Color(0xFF0F172A), 0.42)!
              : strips[i].color;
      return Padding(
        padding: const EdgeInsets.only(right: 4.0),
        child: Tooltip(
          message: '${i + 1} · ${strips[i].name}',
          child: TonaZeroLatencyTap.ink(
            gestureKey: Key('live_studio_track_select_$i'),
            onTap: () {
              widget.controller.setStatusBanner(null);
              widget.controller.selectTrackByIndex(i);
            },
            onDoubleTap: () {
              widget.controller.setStatusBanner(null);
              widget.controller.selectTrackByIndex(0);
            },
            borderRadius: BorderRadius.circular(5.0),
            child: Container(
              key: Key('device_rack_track_select_badge_$i'),
              height: 24.0,
              constraints: const BoxConstraints(minWidth: 24.0),
              padding: const EdgeInsets.symmetric(horizontal: 6.0),
              decoration: BoxDecoration(
                color:
                    isSel
                        ? strips[i].color.withValues(alpha: 0.18)
                        : Colors.transparent,
                borderRadius: BorderRadius.circular(5.0),
                border: Border.all(
                  color: isSel ? effectiveTrackDotColor : Colors.transparent,
                  width: 0.8,
                ),
              ),
              child: Center(
                widthFactor: 1.0,
                child: Row(
                  mainAxisSize: MainAxisSize.min,
                  children: <Widget>[
                    Container(
                      key: Key('device_rack_track_dot_$i'),
                      width: 6.5,
                      height: 6.5,
                      decoration: BoxDecoration(
                        color: effectiveTrackDotColor,
                        shape: BoxShape.circle,
                        boxShadow:
                            isSel
                                ? <BoxShadow>[
                                  BoxShadow(
                                    color: effectiveTrackDotColor.withValues(
                                      alpha:
                                          _isRackLightTheme(st) ? 0.42 : 0.65,
                                    ),
                                    blurRadius: 4.0,
                                  ),
                                ]
                                : null,
                      ),
                    ),
                    const SizedBox(width: 4.0),
                    Text(
                      strips[i].name,
                      style: TextStyle(
                        fontFamily: AppConstants.monoFontFamily,
                        fontSize: 10.0,
                        height: 1.0,
                        fontWeight: isSel ? FontWeight.w700 : FontWeight.w600,
                        color: isSel ? st.primaryText : st.secondaryText,
                        fontFeatures: const <FontFeature>[
                          FontFeature.tabularFigures(),
                        ],
                      ),
                    ),
                  ],
                ),
              ),
            ),
          ),
        ),
      );
    }

    final macroAccent =
        _isRackLightTheme(st) ? const Color(0xFF0369A1) : st.accentCyan;

    final Widget addTrackBtn = InkWell(
      key: const Key('device_rack_add_track_btn'),
      onTap:
          () => _dispatch(
            StudioIntentAddTrack(
              name: 'synth_${strips.length + 1}',
              trackType: 'Synth',
            ),
          ),
      borderRadius: BorderRadius.circular(5.0),
      child: Container(
        width: 24.0,
        height: 24.0,
        alignment: Alignment.center,
        decoration: BoxDecoration(
          color: st.interactiveSurface.withValues(alpha: 0.35),
          borderRadius: BorderRadius.circular(5.0),
        ),
        child: TonaSvgIcon(TonaIcon.add, size: 10.0, color: st.secondaryText),
      ),
    );

    final Widget macrosToggleBtn = Tooltip(
      message: 'User Macros Editor (${userMacros.length})',
      child: InkWell(
        key: const Key('device_rack_macros_toggle_btn'),
        borderRadius: BorderRadius.circular(5.0),
        onTap:
            () => _refreshDeviceRackState(
              () => _macroEditorExpanded = !_macroEditorExpanded,
            ),
        child: Container(
          height: 24.0,
          constraints: const BoxConstraints(minWidth: 24.0),
          padding: const EdgeInsets.symmetric(horizontal: 6.0),
          alignment: Alignment.center,
          decoration: BoxDecoration(
            color:
                _macroEditorExpanded
                    ? macroAccent.withValues(alpha: 0.16)
                    : st.interactiveSurface.withValues(alpha: 0.35),
            borderRadius: BorderRadius.circular(5.0),
            border:
                _macroEditorExpanded
                    ? Border.all(color: macroAccent, width: 0.8)
                    : null,
          ),
          child: Text(
            userMacros.isEmpty ? 'Macros' : 'Macros (${userMacros.length})',
            style: TextStyle(
              fontFamily: AppConstants.monoFontFamily,
              fontSize: 10.0,
              height: 1.0,
              fontWeight:
                  _macroEditorExpanded ? FontWeight.w700 : FontWeight.w600,
              color: _macroEditorExpanded ? macroAccent : st.secondaryText,
              fontFeatures: const <FontFeature>[FontFeature.tabularFigures()],
            ),
          ),
        ),
      ),
    );

    return SizedBox(
      height: 24.0,
      child: LayoutBuilder(
        builder: (BuildContext context, BoxConstraints rowBox) {
          final double rowMaxW =
              rowBox.maxWidth.isFinite ? rowBox.maxWidth : 900.0;
          final bool showTrackStrip = !widget.hideRedundantTrackStrip;
          final bool compactActionControls =
              widget.compactSplitPane || rowMaxW < 620.0;
          final bool pinActionTools = rowMaxW >= 320.0;
          final double macrosW = userMacros.isEmpty ? 52.0 : 72.0;
          final double pinnedToolsW =
              (showTrackStrip ? 4.0 + 24.0 : 0.0) +
              4.0 +
              macrosW +
              (compactActionControls ? 92.0 : 136.0);
          final double availTrackW = math.max(
            48.0,
            rowMaxW -
                23.0 -
                (pinActionTools ? pinnedToolsW : 0.0) -
                (widget.compactSplitPane ? 0.0 : 30.0),
          );
          final double estimatedTrackW =
              showTrackStrip
                  ? visibleIndices.fold<double>(
                    0.0,
                    (double acc, int idx) =>
                        acc +
                        math.max(24.0, 24.5 + strips[idx].name.length * 6.2) +
                        4.0,
                  )
                  : 0.0;
          final bool overflowsTrackRow =
              showTrackStrip &&
              pinActionTools &&
              estimatedTrackW > availTrackW + 2.0;
          Widget trackScroll = ClipRect(
            child: SingleChildScrollView(
              scrollDirection: Axis.horizontal,
              clipBehavior: Clip.hardEdge,
              padding: EdgeInsets.only(right: overflowsTrackRow ? 10.0 : 0.0),
              child: Row(
                children: <Widget>[
                  if (showTrackStrip)
                    for (final int i in visibleIndices) buildTrackPill(i),
                  if (!pinActionTools) ...<Widget>[
                    if (showTrackStrip) ...<Widget>[
                      addTrackBtn,
                      const SizedBox(width: 4.0),
                    ],
                    macrosToggleBtn,
                    _buildRackPinShuffleChordControls(
                      st,
                      strips,
                      compact: compactActionControls,
                    ),
                  ],
                ],
              ),
            ),
          );
          if (overflowsTrackRow) {
            trackScroll = HorizontalEdgeFadeMask(
              fadeStartStop: 0.90,
              child: trackScroll,
            );
          }
          return Row(
            children: <Widget>[
              Padding(
                padding: const EdgeInsets.only(right: 5.0),
                child: LiveTonaTinReelBadge(
                  key: const Key('device_rack_tona_reel_badge'),
                  controller: widget.controller,
                  size: 18.0,
                  perspective3d: false,
                  tooltip: 'Tonband Rack Reel',
                ),
              ),
              Expanded(
                child:
                    pinActionTools
                        ? Row(
                          children: <Widget>[
                            if (showTrackStrip)
                              Flexible(child: trackScroll)
                            else
                              const Spacer(),
                            if (showTrackStrip) ...<Widget>[
                              const SizedBox(width: 4.0),
                              addTrackBtn,
                            ],
                            const SizedBox(width: 4.0),
                            macrosToggleBtn,
                            _buildRackPinShuffleChordControls(
                              st,
                              strips,
                              compact: compactActionControls,
                            ),
                          ],
                        )
                        : trackScroll,
              ),
              if (!widget.compactSplitPane) ...<Widget>[
                const SizedBox(width: 6.0),
                Draggable<StudioPanelId>(
                  data: StudioPanelId.tonaScriptCodeDrawer,
                  feedback: Material(
                    color: Colors.transparent,
                    child: Container(
                      padding: const EdgeInsets.symmetric(
                        horizontal: 8.0,
                        vertical: 4.0,
                      ),
                      decoration: BoxDecoration(
                        color: macroAccent,
                        borderRadius: BorderRadius.circular(5.0),
                      ),
                      child: TonaSvgIcon(
                        TonaIcon.code,
                        size: 13.0,
                        color:
                            _isRackLightTheme(st) ? Colors.white : Colors.black,
                      ),
                    ),
                  ),
                  child: Tooltip(
                    message: 'Toggle or Drag Code',
                    child: InkWell(
                      key: const Key('dock_tab_tonaScriptCodeDrawer'),
                      borderRadius: BorderRadius.circular(5.0),
                      onTap: widget.controller.toggleCodeDrawer,
                      child: Container(
                        height: 22.0,
                        padding: const EdgeInsets.symmetric(horizontal: 6.0),
                        decoration: BoxDecoration(
                          color: st.interactiveSurface.withValues(alpha: 0.6),
                          borderRadius: BorderRadius.circular(5.0),
                        ),
                        child: Center(
                          widthFactor: 1.0,
                          child: TonaSvgIcon(
                            TonaIcon.code,
                            size: 12.0,
                            color:
                                widget.controller.codeDrawerVisible
                                    ? macroAccent
                                    : st.secondaryText,
                          ),
                        ),
                      ),
                    ),
                  ),
                ),
              ],
            ],
          );
        },
      ),
    );
  }

  List<UserMacroEntry> _resolveEffectiveUserMacros() {
    final base = widget.controller.deviceChain.userMacros;
    final byLower = <String, UserMacroEntry>{
      for (final UserMacroEntry m in base) m.name.toLowerCase(): m,
    };
    final ordered = <UserMacroEntry>[...base];
    // Supplement with AST-projected TrackModulatorLens entries (`macro` blocks)
    // including multi-line `macro name = val { ... }` definitions (`M40.3`).
    final groupedLens = <String, List<UserMacroMapping>>{};
    final displayNames = <String, String>{};
    for (final TrackModulatorLens mod
        in widget.controller.lens.trackModulators) {
      if (mod.kind.toLowerCase() != 'macro') continue;
      final name = mod.name.trim();
      if (name.isEmpty) continue;
      final key = name.toLowerCase();
      displayNames.putIfAbsent(key, () => name);
      final target = mod.targetParam?.trim() ?? '';
      final depth = mod.depthText?.trim() ?? '';
      final list = groupedLens.putIfAbsent(key, () => <UserMacroMapping>[]);
      final dotsIdx = depth.indexOf('..');
      if (target.isNotEmpty && dotsIdx > 0) {
        final lo = depth.substring(0, dotsIdx).trim();
        final hi = depth.substring(dotsIdx + 2).trim();
        if (lo.isNotEmpty &&
            hi.isNotEmpty &&
            !list.any((UserMacroMapping m) => m.target == target)) {
          list.add(UserMacroMapping(target: target, minExpr: lo, maxExpr: hi));
        }
      }
    }
    for (final MapEntry<String, List<UserMacroMapping>> e
        in groupedLens.entries) {
      final rawName = displayNames[e.key] ?? e.key;
      final lensVal = _resolveMacroValueFromLens(rawName);
      final existingEntry = byLower[e.key];
      if (existingEntry != null) {
        if (e.value.length > existingEntry.mappings.length) {
          final idx = ordered.indexOf(existingEntry);
          final upgraded = existingEntry.copyWith(mappings: e.value);
          byLower[e.key] = upgraded;
          if (idx >= 0) ordered[idx] = upgraded;
        }
        continue;
      }
      final entry = UserMacroEntry(
        name: rawName,
        value: lensVal,
        mappings: e.value,
      );
      byLower[e.key] = entry;
      ordered.add(entry);
    }
    return ordered;
  }

  double _resolveMacroValueFromLens(String macroName) {
    final lower = macroName.toLowerCase();
    for (final v in widget.controller.lens.inCodeValues) {
      if (v.ownerId.toLowerCase() == lower && v.numericValue != null) {
        final raw = v.numericValue!;
        final isPct = (v.unit ?? '').trim().replaceFirst('.', '') == '%';
        return (isPct ? (raw / 100.0) : raw).clamp(0.0, 1.0);
      }
    }
    return 0.5;
  }

  String _resolveMacroDefaultTrack() =>
      _effectiveSelectedInstrumentId ??
      widget.controller.selectedInstrumentId ??
      widget.controller.arrangementTrackStrips.firstOrNull?.trackId ??
      widget.controller.lens.instruments.firstOrNull?.instrumentId ??
      '';

  Widget _buildUserMacroEditorStrip(BuildContext context, StudioThemeData st) {
    final macros = _resolveEffectiveUserMacros();
    final accent =
        _isRackLightTheme(st) ? const Color(0xFF0369A1) : st.accentCyan;
    final defaultTrack = _resolveMacroDefaultTrack();

    return Container(
      key: const Key('device_rack_macro_editor_bar'),
      height: 26.0,
      margin: const EdgeInsets.only(top: 2.0),
      padding: const EdgeInsets.symmetric(horizontal: 6.0),
      decoration: BoxDecoration(
        color: st.surface,
        borderRadius: BorderRadius.circular(5.0),
      ),
      child: Row(
        children: <Widget>[
          InkWell(
            key: const Key('btn_add_user_macro'),
            borderRadius: BorderRadius.circular(5.0),
            onTap:
                () => _showUpsertUserMacroDialog(
                  context,
                  st,
                  defaultTrack: defaultTrack,
                ),
            child: Container(
              height: 18.0,
              padding: const EdgeInsets.symmetric(horizontal: 6.0),
              decoration: BoxDecoration(
                color: st.interactiveSurface,
                borderRadius: BorderRadius.circular(5.0),
              ),
              alignment: Alignment.center,
              child: Text(
                '+ Macro',
                style: TextStyle(
                  fontFamily: AppConstants.monoFontFamily,
                  fontSize: 10.0,
                  height: 1.0,
                  fontWeight: FontWeight.w700,
                  color: st.primaryText,
                  fontFeatures: const <FontFeature>[
                    FontFeature.tabularFigures(),
                  ],
                ),
              ),
            ),
          ),
          const SizedBox(width: 6.0),
          Expanded(
            child:
                macros.isEmpty
                    ? Text(
                      'No macros declared — tap + Macro to bind parameters',
                      maxLines: 1,
                      overflow: TextOverflow.ellipsis,
                      style: TextStyle(
                        fontFamily: AppConstants.monoFontFamily,
                        fontSize: 10.0,
                        height: 1.0,
                        color: st.secondaryText,
                        fontFeatures: const <FontFeature>[
                          FontFeature.tabularFigures(),
                        ],
                      ),
                    )
                    : SingleChildScrollView(
                      scrollDirection: Axis.horizontal,
                      child: Row(
                        children: <Widget>[
                          for (final UserMacroEntry m in macros)
                            _buildUserMacroChip(context, m, st, accent),
                        ],
                      ),
                    ),
          ),
        ],
      ),
    );
  }

  Widget _buildUserMacroChip(
    BuildContext context,
    UserMacroEntry macro,
    StudioThemeData st,
    Color accent,
  ) {
    final autoTarget = 'macro.${macro.name}';
    final isLatched = widget.controller.isAutomationTargetLatched(autoTarget);
    final latchedVal = widget.controller.latchedAutomationValueFor(autoTarget);
    final isScrubbing = _localMacroValues.containsKey(macro.name) || isLatched;
    final liveVal =
        _localMacroValues[macro.name] ??
        (isLatched && latchedVal != null ? latchedVal : macro.value);
    final pct = (liveVal * 100.0).round();
    return Padding(
      padding: const EdgeInsets.only(right: 6.0),
      child: GestureDetector(
        key: Key('user_macro_chip_${macro.name}'),
        behavior: HitTestBehavior.opaque,
        onHorizontalDragUpdate: (DragUpdateDetails d) {
          final next = ((_localMacroValues[macro.name] ?? macro.value) +
                  (d.primaryDelta ?? 0.0) / 80.0)
              .clamp(0.0, 1.0);
          _refreshDeviceRackState(() => _localMacroValues[macro.name] = next);
          widget.controller.setLiveNodeParameter('macro', macro.name, next);
          widget.controller.deviceChain.scrubUserMacroLive(macro.name, next);
          widget.controller.recordLiveAutomationSample(autoTarget, next);
        },
        onHorizontalDragEnd: (_) {
          final committed = _localMacroValues.remove(macro.name);
          if (committed != null) {
            widget.controller.deviceChain.upsertUserMacro(
              macro.copyWith(value: committed),
            );
          }
          widget.controller.releaseLiveAutomationTouch(
            autoTarget,
            fallbackBaselineValue: macro.value,
          );
          _refreshDeviceRackState(() {});
        },
        child: Container(
          height: 18.0,
          padding: const EdgeInsets.symmetric(horizontal: 5.0),
          decoration: BoxDecoration(
            color: st.interactiveSurface,
            borderRadius: BorderRadius.circular(5.0),
            border: isScrubbing ? Border.all(color: accent, width: 0.8) : null,
          ),
          child: Row(
            mainAxisSize: MainAxisSize.min,
            children: <Widget>[
              Text(
                '${macro.name} $pct%',
                style: TextStyle(
                  fontFamily: AppConstants.monoFontFamily,
                  fontSize: 10.0,
                  height: 1.0,
                  fontWeight: FontWeight.w600,
                  color: isScrubbing ? accent : st.primaryText,
                  fontFeatures: const <FontFeature>[
                    FontFeature.tabularFigures(),
                  ],
                ),
              ),
              const SizedBox(width: 4.0),
              InkWell(
                key: Key('user_macro_edit_${macro.name}'),
                onTap:
                    () => _showUpsertUserMacroDialog(
                      context,
                      st,
                      existing: macro,
                      defaultTrack: _resolveMacroDefaultTrack(),
                    ),
                borderRadius: BorderRadius.circular(5.0),
                child: Padding(
                  padding: const EdgeInsets.symmetric(horizontal: 2.0),
                  child: Text(
                    'Edit',
                    style: TextStyle(
                      fontFamily: AppConstants.monoFontFamily,
                      fontSize: 10.0,
                      height: 1.0,
                      color: st.secondaryText,
                      fontFeatures: const <FontFeature>[
                        FontFeature.tabularFigures(),
                      ],
                    ),
                  ),
                ),
              ),
              const SizedBox(width: 2.0),
              InkWell(
                key: Key('user_macro_delete_${macro.name}'),
                onTap:
                    () => widget.controller.deviceChain.removeUserMacro(
                      macro.name,
                    ),
                borderRadius: BorderRadius.circular(5.0),
                child: TonaSvgIcon(
                  TonaIcon.close,
                  size: 10.0,
                  color: st.secondaryText,
                ),
              ),
            ],
          ),
        ),
      ),
    );
  }

  Future<void> _showUpsertUserMacroDialog(
    BuildContext context,
    StudioThemeData st, {
    UserMacroEntry? existing,
    required String defaultTrack,
  }) async {
    final resolvedTrack =
        defaultTrack.isNotEmpty ? defaultTrack : _resolveMacroDefaultTrack();
    if (existing == null && resolvedTrack.isEmpty) {
      return;
    }
    await showDialog<void>(
      context: context,
      builder:
          (BuildContext dialogCtx) => _UserMacroEditorDialog(
            studioTheme: st,
            existing: existing,
            defaultName:
                'macro_${widget.controller.deviceChain.userMacros.length + 1}',
            defaultTrack: resolvedTrack,
            onSave: (UserMacroEntry entry, String? previousName) {
              if (previousName != null &&
                  previousName.toLowerCase() != entry.name.toLowerCase()) {
                widget.controller.deviceChain.renameUserMacro(
                  previousName,
                  entry.name,
                );
              }
              widget.controller.deviceChain.upsertUserMacro(entry);
            },
          ),
    );
  }

  Widget _buildEmptyDeviceRack(BuildContext context) {
    final st = _effectiveStudioTheme;
    final emptyCyan =
        _isRackLightTheme(st) ? const Color(0xFF0369A1) : st.accentCyan;
    void insertDefaultDevice() {
      final intent = StudioIntentInsertDevice(
        trackId: _resolveActiveTrackId(),
        deviceType: 'LPF',
        slotIndex: 0,
      );
      widget.onDispatchIntent?.call(intent);
      widget.controller.postIntent(intent);
    }

    return Container(
      key: const Key('device_rack_empty_slot'),
      margin: const EdgeInsets.symmetric(horizontal: 4.0, vertical: 4.0),
      padding: const EdgeInsets.symmetric(horizontal: 16.0, vertical: 5.0),
      decoration: BoxDecoration(
        color: Colors.transparent,
        borderRadius: BorderRadius.circular(5.0),
        border: Border.all(color: Colors.transparent, width: 0.8),
      ),
      child: Row(
        mainAxisSize: MainAxisSize.min,
        children: <Widget>[
          GestureDetector(
            behavior: HitTestBehavior.opaque,
            onDoubleTap: insertDefaultDevice,
            child: _rackBadge(
              const Key('device_rack_empty_icon_badge'),
              28.0,
              TonaSvgIcon(TonaIcon.add, size: 15.0, color: emptyCyan),
              w: 28.0,
            ),
          ),
          const SizedBox(width: 10.0),
          Flexible(
            child: GestureDetector(
              behavior: HitTestBehavior.opaque,
              onDoubleTap: insertDefaultDevice,
              child: _rackBadge(
                const Key('device_rack_empty_title_badge'),
                20.0,
                Text(
                  'No devices on this track',
                  maxLines: 1,
                  overflow: TextOverflow.ellipsis,
                  style: TextStyle(
                    fontFamily: AppConstants.monoFontFamily,
                    fontSize: 10.5,
                    height: 1.0,
                    fontWeight: FontWeight.w700,
                    fontFeatures: const <FontFeature>[
                      FontFeature.tabularFigures(),
                    ],
                    color: st.primaryText,
                  ),
                ),
                pad: const EdgeInsets.symmetric(horizontal: 6.0),
              ),
            ),
          ),
          const SizedBox(width: 16.0),
          ElevatedButton.icon(
            key: const Key('btn_add_device'),
            onPressed: insertDefaultDevice,
            icon: TonaSvgIcon(TonaIcon.add, size: 14.0, color: st.primaryText),
            label: const Text(
              'Add Device',
              style: TextStyle(
                fontSize: 10.0,
                height: 1.0,
                fontFeatures: <FontFeature>[FontFeature.tabularFigures()],
              ),
            ),
            style: ElevatedButton.styleFrom(
              backgroundColor: st.interactiveSurface,
              foregroundColor: st.primaryText,
              minimumSize: const Size(0, 24.0),
              fixedSize: const Size.fromHeight(24.0),
              tapTargetSize: MaterialTapTargetSize.shrinkWrap,
              visualDensity: VisualDensity.compact,
              padding: const EdgeInsets.symmetric(horizontal: 10.0),
              shape: RoundedRectangleBorder(
                borderRadius: BorderRadius.circular(5.0),
                side: BorderSide(color: st.divider, width: 0.8),
              ),
            ),
          ),
        ],
      ),
    );
  }
}

class _UserMacroEditorDialog extends StatefulWidget {
  const _UserMacroEditorDialog({
    required this.studioTheme,
    required this.defaultName,
    required this.defaultTrack,
    required this.onSave,
    this.existing,
  });

  final StudioThemeData studioTheme;
  final String defaultName;
  final String defaultTrack;
  final UserMacroEntry? existing;
  final void Function(UserMacroEntry entry, String? previousName) onSave;

  @override
  State<_UserMacroEditorDialog> createState() => _UserMacroEditorDialogState();
}

final class _MacroMappingFieldRow {
  _MacroMappingFieldRow({
    required String target,
    required String minExpr,
    required String maxExpr,
  }) : targetCtrl = TextEditingController(text: target),
       minCtrl = TextEditingController(text: minExpr),
       maxCtrl = TextEditingController(text: maxExpr);

  final TextEditingController targetCtrl;
  final TextEditingController minCtrl;
  final TextEditingController maxCtrl;

  void dispose() {
    targetCtrl.dispose();
    minCtrl.dispose();
    maxCtrl.dispose();
  }
}

class _UserMacroEditorDialogState extends State<_UserMacroEditorDialog> {
  late final TextEditingController _nameCtrl;
  late final List<_MacroMappingFieldRow> _mappingRows;

  @override
  void initState() {
    super.initState();
    _nameCtrl = TextEditingController(
      text: widget.existing?.name ?? widget.defaultName,
    );
    final existingMappings =
        widget.existing?.mappings ?? const <UserMacroMapping>[];
    if (existingMappings.isNotEmpty) {
      _mappingRows = <_MacroMappingFieldRow>[
        for (final UserMacroMapping m in existingMappings)
          _MacroMappingFieldRow(
            target: m.target,
            minExpr: m.minExpr,
            maxExpr: m.maxExpr,
          ),
      ];
    } else if (widget.defaultTrack.isNotEmpty) {
      _mappingRows = <_MacroMappingFieldRow>[
        _MacroMappingFieldRow(
          target: '${widget.defaultTrack}.cutoff',
          minExpr: '400hz',
          maxExpr: '6khz',
        ),
      ];
    } else {
      _mappingRows = <_MacroMappingFieldRow>[];
    }
  }

  @override
  void dispose() {
    _nameCtrl.dispose();
    for (final row in _mappingRows) {
      row.dispose();
    }
    super.dispose();
  }

  void _addMappingRow() {
    if (widget.defaultTrack.isEmpty) {
      return;
    }
    setState(() {
      _mappingRows.add(
        _MacroMappingFieldRow(
          target: '${widget.defaultTrack}.res',
          minExpr: '0.1',
          maxExpr: '0.8',
        ),
      );
    });
  }

  void _removeMappingRow(int index) {
    if (_mappingRows.length <= 1 || index < 0 || index >= _mappingRows.length) {
      return;
    }
    final removed = _mappingRows.removeAt(index);
    removed.dispose();
    setState(() {});
  }

  InputDecoration _fieldDeco(String label) {
    final st = widget.studioTheme;
    return InputDecoration(
      labelText: label,
      isDense: true,
      filled: true,
      fillColor: st.background,
      labelStyle: TextStyle(
        fontFamily: AppConstants.monoFontFamily,
        fontSize: 10.5,
        color: st.secondaryText,
        fontFeatures: const <FontFeature>[FontFeature.tabularFigures()],
      ),
      border: OutlineInputBorder(
        borderRadius: BorderRadius.circular(5.0),
        borderSide: BorderSide(color: st.divider, width: 0.8),
      ),
      enabledBorder: OutlineInputBorder(
        borderRadius: BorderRadius.circular(5.0),
        borderSide: BorderSide(color: st.divider, width: 0.8),
      ),
    );
  }

  @override
  Widget build(BuildContext context) {
    final st = widget.studioTheme;
    final fieldStyle = TextStyle(
      fontFamily: AppConstants.monoFontFamily,
      fontSize: 11.0,
      color: st.primaryText,
      fontFeatures: const <FontFeature>[FontFeature.tabularFigures()],
    );
    return Actions(
      actions: <Type, Action<Intent>>{
        DismissIntent: CallbackAction<DismissIntent>(
          onInvoke: (_) {
            Navigator.maybeOf(context)?.maybePop();
            return null;
          },
        ),
      },
      child: FocusTraversalGroup(
        policy: WidgetOrderTraversalPolicy(),
        child: Dialog(
          key: const Key('user_macro_editor_dialog'),
          backgroundColor: st.surface,
          surfaceTintColor: Colors.transparent,
          shape: RoundedRectangleBorder(
            borderRadius: BorderRadius.circular(10.0),
            side: BorderSide.none,
          ),
          child: ConstrainedBox(
            constraints: const BoxConstraints(maxWidth: 380.0),
            child: SingleChildScrollView(
              padding: const EdgeInsets.all(14.0),
              child: Column(
                mainAxisSize: MainAxisSize.min,
                crossAxisAlignment: CrossAxisAlignment.stretch,
                children: <Widget>[
                  Text(
                    widget.existing == null
                        ? 'New Performance Macro'
                        : 'Edit Macro',
                    style: TextStyle(
                      fontFamily: AppConstants.monoFontFamily,
                      fontSize: 12.0,
                      fontWeight: FontWeight.w700,
                      color: st.primaryText,
                      fontFeatures: const <FontFeature>[
                        FontFeature.tabularFigures(),
                      ],
                    ),
                  ),
                  const SizedBox(height: 10.0),
                  TextField(
                    key: const Key('input_user_macro_name'),
                    controller: _nameCtrl,
                    style: fieldStyle,
                    decoration: _fieldDeco('Macro Name'),
                  ),
                  for (int i = 0; i < _mappingRows.length; i++) ...<Widget>[
                    const SizedBox(height: 8.0),
                    Row(
                      children: <Widget>[
                        Expanded(
                          child: TextField(
                            key:
                                i == 0
                                    ? const Key('input_user_macro_target')
                                    : Key('input_user_macro_target_$i'),
                            controller: _mappingRows[i].targetCtrl,
                            style: fieldStyle,
                            decoration: _fieldDeco(
                              i == 0
                                  ? (widget.defaultTrack.isNotEmpty
                                      ? 'Target Path (e.g. ${widget.defaultTrack}.cutoff)'
                                      : 'Target Path')
                                  : 'Target ${i + 1}',
                            ),
                          ),
                        ),
                        if (_mappingRows.length > 1) ...<Widget>[
                          const SizedBox(width: 6.0),
                          InkWell(
                            key: Key('btn_remove_user_macro_mapping_$i'),
                            onTap: () => _removeMappingRow(i),
                            borderRadius: BorderRadius.circular(5.0),
                            child: Container(
                              width: 24.0,
                              height: 24.0,
                              alignment: Alignment.center,
                              child: TonaSvgIcon(
                                TonaIcon.close,
                                size: 11.0,
                                color: st.secondaryText,
                              ),
                            ),
                          ),
                        ],
                      ],
                    ),
                    const SizedBox(height: 6.0),
                    Row(
                      children: <Widget>[
                        Expanded(
                          child: TextField(
                            key:
                                i == 0
                                    ? const Key('input_user_macro_min')
                                    : Key('input_user_macro_min_$i'),
                            controller: _mappingRows[i].minCtrl,
                            style: fieldStyle,
                            decoration: _fieldDeco('Min'),
                          ),
                        ),
                        const SizedBox(width: 8.0),
                        Expanded(
                          child: TextField(
                            key:
                                i == 0
                                    ? const Key('input_user_macro_max')
                                    : Key('input_user_macro_max_$i'),
                            controller: _mappingRows[i].maxCtrl,
                            style: fieldStyle,
                            decoration: _fieldDeco('Max'),
                          ),
                        ),
                      ],
                    ),
                  ],
                  const SizedBox(height: 8.0),
                  Align(
                    alignment: Alignment.centerLeft,
                    child: TextButton.icon(
                      key: const Key('btn_add_user_macro_mapping'),
                      style: TextButton.styleFrom(
                        tapTargetSize: MaterialTapTargetSize.shrinkWrap,
                        foregroundColor: st.primaryText,
                        padding: const EdgeInsets.symmetric(
                          horizontal: 8.0,
                          vertical: 4.0,
                        ),
                      ),
                      onPressed: _addMappingRow,
                      icon: TonaSvgIcon(
                        TonaIcon.add,
                        size: 11.0,
                        color: st.primaryText,
                      ),
                      label: Text(
                        'Add Mapping',
                        style: TextStyle(
                          fontFamily: AppConstants.monoFontFamily,
                          fontSize: 10.5,
                          color: st.primaryText,
                          fontFeatures: const <FontFeature>[
                            FontFeature.tabularFigures(),
                          ],
                        ),
                      ),
                    ),
                  ),
                  const SizedBox(height: 12.0),
                  Row(
                    mainAxisAlignment: MainAxisAlignment.end,
                    children: <Widget>[
                      TextButton(
                        key: const Key('btn_cancel_user_macro'),
                        style: TextButton.styleFrom(
                          tapTargetSize: MaterialTapTargetSize.shrinkWrap,
                          foregroundColor: st.secondaryText,
                          shape: RoundedRectangleBorder(
                            borderRadius: BorderRadius.circular(5.0),
                            side: BorderSide(color: st.divider, width: 0.8),
                          ),
                        ),
                        onPressed: () => Navigator.of(context).pop(),
                        child: Text(
                          'Cancel',
                          style: TextStyle(
                            fontSize: 11.0,
                            color: st.secondaryText,
                            fontFeatures: const <FontFeature>[
                              FontFeature.tabularFigures(),
                            ],
                          ),
                        ),
                      ),
                      const SizedBox(width: 8.0),
                      ElevatedButton(
                        key: const Key('btn_save_user_macro'),
                        style: ElevatedButton.styleFrom(
                          tapTargetSize: MaterialTapTargetSize.shrinkWrap,
                          backgroundColor: st.interactiveSurface,
                          foregroundColor: st.primaryText,
                          shape: RoundedRectangleBorder(
                            borderRadius: BorderRadius.circular(5.0),
                            side: BorderSide(color: st.divider, width: 0.8),
                          ),
                        ),
                        onPressed: () {
                          final cleanName = _nameCtrl.text.trim();
                          final mappings = <UserMacroMapping>[
                            for (final _MacroMappingFieldRow row
                                in _mappingRows)
                              if (row.targetCtrl.text.trim().isNotEmpty &&
                                  row.minCtrl.text.trim().isNotEmpty &&
                                  row.maxCtrl.text.trim().isNotEmpty)
                                UserMacroMapping(
                                  target: row.targetCtrl.text.trim(),
                                  minExpr: row.minCtrl.text.trim(),
                                  maxExpr: row.maxCtrl.text.trim(),
                                ),
                          ];
                          if (cleanName.isNotEmpty && mappings.isNotEmpty) {
                            widget.onSave(
                              UserMacroEntry(
                                name: cleanName,
                                value: widget.existing?.value ?? 0.5,
                                mappings: mappings,
                              ),
                              widget.existing?.name,
                            );
                          }
                          Navigator.maybeOf(context)?.maybePop();
                        },
                        child: Text(
                          'Save',
                          style: TextStyle(
                            fontSize: 11.0,
                            fontWeight: FontWeight.w700,
                            color: st.primaryText,
                            fontFeatures: const <FontFeature>[
                              FontFeature.tabularFigures(),
                            ],
                          ),
                        ),
                      ),
                    ],
                  ),
                ],
              ),
            ),
          ),
        ),
      ),
    );
  }
}
