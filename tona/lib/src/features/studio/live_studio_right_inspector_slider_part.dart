part of 'live_studio_right_inspector.dart';

extension _LiveStudioRightInspectorShellTabsExt
    on LiveStudioRightInspectorState {
  Widget _buildHeaderTabPill(RightDockTab tab, StudioThemeData studioTheme) {
    final isSelected = _selectedTab == tab;
    final isLight =
        studioTheme.mode == StudioThemeMode.abletonLight ||
        studioTheme.background.computeLuminance() > 0.45;
    final activeCyan =
        isLight ? const Color(0xFF0369A1) : studioTheme.accentCyan;
    final (Key tabKey, TonaIcon tabIcon) = switch (tab) {
      RightDockTab.code => (RightDockKeys.tabCode, TonaIcon.code),
      RightDockTab.inspector => (RightDockKeys.tabInspector, TonaIcon.sliders),
      RightDockTab.ai => (RightDockKeys.tabAi, TonaIcon.sparkles),
      RightDockTab.history => (RightDockKeys.tabHistory, TonaIcon.timeline),
    };
    return Padding(
      padding: const EdgeInsets.only(right: 4.0),
      child: Tooltip(
        message: tab.label,
        child: InkWell(
          key: tabKey,
          onTap: () => selectTab(tab),
          borderRadius: BorderRadius.circular(5.0),
          child: Container(
            height: 28.0,
            constraints: const BoxConstraints(minHeight: 28.0, minWidth: 32.0),
            padding: const EdgeInsets.symmetric(horizontal: 8.0),
            decoration: BoxDecoration(
              color:
                  isSelected
                      ? studioTheme.accentCyan.withValues(alpha: 0.18)
                      : Colors.transparent,
              borderRadius: BorderRadius.circular(5.0),
              border: Border.all(
                color: isSelected ? activeCyan : Colors.transparent,
                width: 0.8,
              ),
            ),
            child: Center(
              widthFactor: 1.0,
              child: TonaSvgIcon(
                tabIcon,
                size: 13.0,
                color: isSelected ? activeCyan : studioTheme.secondaryText,
              ),
            ),
          ),
        ),
      ),
    );
  }

  Widget _buildActiveTabPanel(StudioThemeData studioTheme) =>
      switch (_selectedTab) {
        RightDockTab.code => _buildCodePanel(studioTheme),
        RightDockTab.inspector => _buildInspectorPanel(studioTheme),
        RightDockTab.ai => _buildAiPanel(),
        RightDockTab.history => _buildHistoryPanel(studioTheme),
      };

  Widget _buildInspectorPanel(StudioThemeData studioTheme) => Container(
    key: RightDockKeys.panelInspector,
    color: studioTheme.surface,
    child: Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: <Widget>[
        Container(
          height: 30.0,
          color: studioTheme.card,
          padding: const EdgeInsets.symmetric(horizontal: 6.0),
          child: Row(
            mainAxisAlignment: MainAxisAlignment.spaceAround,
            children: <Widget>[
              for (final (Key k, String l, String id)
                  in const <(Key, String, String)>[
                    (RightDockKeys.contextTabClip, 'Clip', 'clip'),
                    (RightDockKeys.contextTabTrack, 'Track', 'track'),
                    (RightDockKeys.contextTabNote, 'Note', 'note'),
                    (RightDockKeys.contextTabProject, 'Project', 'project'),
                  ])
                _buildInspectorContextTab(k, l, id, studioTheme),
            ],
          ),
        ),
        Divider(height: 1, thickness: 0.8, color: studioTheme.divider),
        Expanded(
          child: ListView(
            padding: const EdgeInsets.all(10.0),
            children: <Widget>[
              switch (_inspectorContext) {
                'clip' => _buildClipContextContent(studioTheme),
                'note' => _buildNoteContextContent(studioTheme),
                'project' => _buildProjectContextContent(studioTheme),
                _ => _buildTrackContextContent(studioTheme),
              },
            ],
          ),
        ),
      ],
    ),
  );

  Widget _buildTrackFileTab(String filePath, StudioThemeData studioTheme) {
    final isActive = widget.controller.activeTrackFile == filePath;
    final isLight =
        studioTheme.mode == StudioThemeMode.abletonLight ||
        studioTheme.background.computeLuminance() > 0.45;
    final activeCyan =
        isLight ? const Color(0xFF0369A1) : studioTheme.accentCyan;
    final leaf = filePath.split('/').last;
    final shortLabel =
        filePath == 'main.tona' ? 'main.tona' : leaf.replaceAll('.tona', '');
    return Padding(
      padding: const EdgeInsets.only(right: 4.0),
      child: Tooltip(
        message: filePath,
        child: TonaZeroLatencyTap.ink(
          gestureKey: Key('inspector_track_file_tab_$leaf'),
          onTap: () => widget.controller.selectTrackFile(filePath),
          onDoubleTap: () => widget.controller.selectTrackFile('main.tona'),
          child: Container(
            key: Key('inspector_track_file_tab_badge_$leaf'),
            height: 20.0,
            padding: const EdgeInsets.symmetric(horizontal: 7.0),
            decoration: BoxDecoration(
              color: isActive ? studioTheme.surface : Colors.transparent,
              borderRadius: BorderRadius.circular(5.0),
              border: Border.all(
                color: isActive ? activeCyan : Colors.transparent,
                width: 0.8,
              ),
            ),
            child: Center(
              widthFactor: 1.0,
              child: Text(
                shortLabel,
                style: TextStyle(
                  fontFamily: AppConstants.monoFontFamily,
                  fontSize: 10.0,
                  height: 1.0,
                  fontWeight: isActive ? FontWeight.w700 : FontWeight.w500,
                  fontFeatures: const <FontFeature>[
                    FontFeature.tabularFigures(),
                  ],
                  color: isActive ? activeCyan : studioTheme.secondaryText,
                ),
              ),
            ),
          ),
        ),
      ),
    );
  }

  Widget _buildAddTrackButton(int count, StudioThemeData studioTheme) =>
      Tooltip(
        message: 'Add Track',
        child: TonaZeroLatencyTap.ink(
          gestureKey: const Key('inspector_add_workspace_track_file_button'),
          onTap:
              () => widget.controller.spawnTrackFile(
                'tracks/${count.toString().padLeft(2, "0")}_track.tona',
              ),
          onDoubleTap: () => widget.controller.selectTrackFile('main.tona'),
          borderRadius: BorderRadius.circular(5.0),
          child: Container(
            padding: const EdgeInsets.symmetric(horizontal: 7.0, vertical: 4.0),
            decoration: BoxDecoration(
              color: studioTheme.interactiveSurface,
              borderRadius: BorderRadius.circular(5.0),
            ),
            child: TonaSvgIcon(
              TonaIcon.add,
              size: 11.0,
              color: studioTheme.secondaryText,
            ),
          ),
        ),
      );
}

class _BorderlessInspectorLiveSlider extends StatefulWidget {
  const _BorderlessInspectorLiveSlider({
    super.key,
    required this.sliderKey,
    required this.label,
    required this.displayValue,
    required this.value,
    required this.min,
    required this.max,
    required this.color,
    required this.onChanged,
    this.defaultValue,
    this.theme,
    this.onLiveChanged,
    this.onChangeEnd,
  });
  final Key sliderKey;
  final String label, displayValue;
  final double value, min, max;
  final double? defaultValue;
  final Color color;
  final StudioThemeData? theme;
  final ValueChanged<double> onChanged;
  final ValueChanged<double>? onLiveChanged, onChangeEnd;
  @override
  State<_BorderlessInspectorLiveSlider> createState() =>
      _BorderlessInspectorLiveSliderState();
}

class _BorderlessInspectorLiveSliderState
    extends State<_BorderlessInspectorLiveSlider> {
  double? _dragValue;
  bool _isDragging = false;
  void _resetSliderToDefault(double resolvedDefault) {
    if (mounted) setState(() => _dragValue = null);
    widget.onLiveChanged?.call(resolvedDefault);
    widget.onChanged(resolvedDefault);
    widget.onChangeEnd?.call(resolvedDefault);
  }

  Widget _buildSliderBadge(
    Key key,
    String text,
    Color color,
    double resolvedDefault, {
    FontWeight? fontWeight,
  }) => GestureDetector(
    behavior: HitTestBehavior.opaque,
    onDoubleTap: () => _resetSliderToDefault(resolvedDefault),
    child: Container(
      key: key,
      height: 14.0,
      padding: const EdgeInsets.symmetric(horizontal: 5.0),
      decoration: _clipBadgeDeco(),
      child: Center(
        widthFactor: 1.0,
        child: Text(
          text,
          style: TextStyle(
            fontSize: 10.0,
            height: 1.0,
            fontFamily: AppConstants.monoFontFamily,
            fontWeight: fontWeight,
            fontFeatures: const <FontFeature>[FontFeature.tabularFigures()],
            color: color,
          ),
        ),
      ),
    ),
  );

  @override
  Widget build(BuildContext context) => ListenableBuilder(
    listenable: Listenable.merge(<Listenable?>[
      StudioThemeScope.maybeOf(context)?.themeManager,
    ]),
    builder: (BuildContext ctx, _) => _buildSlider(ctx),
  );

  Widget _buildSlider(BuildContext context) {
    final studioTheme = StudioThemeScope.resolveEffective(
      context,
      explicit: widget.theme,
    );
    final isLightTheme =
        studioTheme.mode == StudioThemeMode.abletonLight ||
        studioTheme.background.computeLuminance() > 0.45;
    final effectiveColor =
        isLightTheme && widget.color.computeLuminance() > 0.35
            ? (Color.lerp(widget.color, const Color(0xFF0F172A), 0.45) ??
                widget.color)
            : widget.color;
    final resolvedDefault =
        widget.defaultValue ??
        ((widget.min <= 0.0 && widget.max >= 0.0) ? 0.0 : widget.min);
    final labelColor = studioTheme.secondaryText;
    return RepaintBoundary(
      child: Padding(
        padding: const EdgeInsets.only(bottom: 1.5),
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: <Widget>[
            Row(
              mainAxisAlignment: MainAxisAlignment.spaceBetween,
              children: <Widget>[
                _buildSliderBadge(
                  Key('inspector_slider_label_badge_${widget.label}'),
                  widget.label,
                  labelColor,
                  resolvedDefault,
                ),
                _buildSliderBadge(
                  Key('inspector_slider_badge_${widget.label}'),
                  widget.displayValue,
                  _isDragging ? effectiveColor : studioTheme.secondaryText,
                  resolvedDefault,
                  fontWeight: FontWeight.w700,
                ),
              ],
            ),
            SizedBox(
              height: 14.0,
              child: SliderTheme(
                data: SliderTheme.of(context).copyWith(
                  trackHeight: 2.0,
                  thumbShape: const RoundSliderThumbShape(
                    enabledThumbRadius: 4.5,
                  ),
                  overlayShape: SliderComponentShape.noOverlay,
                ),
                child: Slider(
                  key: widget.sliderKey,
                  value: (_dragValue ?? widget.value).clamp(
                    widget.min,
                    widget.max,
                  ),
                  min: widget.min,
                  max: widget.max,
                  activeColor: effectiveColor,
                  inactiveColor: studioTheme.divider,
                  onChangeStart: (v) {
                    if (mounted) {
                      setState(() {
                        _isDragging = true;
                        _dragValue = v;
                      });
                    }
                  },
                  onChanged: (v) {
                    if (mounted) setState(() => _dragValue = v);
                    final liveCb = widget.onLiveChanged;
                    (_isDragging && liveCb != null ? liveCb : widget.onChanged)(
                      v,
                    );
                  },
                  onChangeEnd: (v) {
                    final wasDrag = _isDragging;
                    if (mounted) {
                      setState(() {
                        _isDragging = false;
                        _dragValue = null;
                      });
                    }
                    final endCb = widget.onChangeEnd;
                    if (endCb != null) {
                      endCb(v);
                    } else if (wasDrag && widget.onLiveChanged != null) {
                      widget.onChanged(v);
                    }
                  },
                ),
              ),
            ),
          ],
        ),
      ),
    );
  }
}

extension _LiveStudioRightInspectorClipHelpersExt
    on LiveStudioRightInspectorState {
  Widget _buildCompactOptionChip({
    required Key key,
    required String label,
    required bool isSelected,
    required Color activeColor,
    required StudioThemeData studioTheme,
    required VoidCallback onTap,
  }) => TonaZeroLatencyTap.ink(
    gestureKey: key,
    onTap: onTap,
    borderRadius: BorderRadius.circular(5.0),
    child: Container(
      height: 20.0,
      padding: const EdgeInsets.symmetric(horizontal: 5.0),
      decoration: BoxDecoration(
        color:
            isSelected
                ? activeColor.withValues(alpha: 0.2)
                : Colors.transparent,
        borderRadius: BorderRadius.circular(5.0),
        border: Border.all(
          color:
              isSelected
                  ? activeColor
                  : studioTheme.divider.withValues(alpha: 0.4),
          width: 0.8,
        ),
      ),
      alignment: Alignment.center,
      child: Text(
        label,
        maxLines: 1,
        overflow: TextOverflow.ellipsis,
        style: _clipMono(
          isSelected ? activeColor : studioTheme.secondaryText,
          weight: isSelected ? FontWeight.w700 : FontWeight.w500,
        ),
      ),
    ),
  );

  Widget _buildCurveChip(
    Key key,
    String label,
    String tooltip,
    TonaIcon curveIcon,
    AutomationCurveShape shape,
    ArrangementClipBlock clip,
    StudioThemeData studioTheme,
  ) {
    final isSelected = (_clipCurveShape == shape) || (clip.curveShape == shape);
    final isLight =
        studioTheme.mode == StudioThemeMode.abletonLight ||
        studioTheme.background.computeLuminance() > 0.45;
    final activeCyan =
        isLight ? const Color(0xFF0369A1) : studioTheme.accentCyan;
    final fg = isSelected ? activeCyan : studioTheme.secondaryText;
    return Tooltip(
      message: tooltip,
      child: TonaZeroLatencyTap.ink(
        gestureKey: key,
        onTap: () => _commitClipFade(clip, curveShape: shape),
        onDoubleTap:
            () =>
                _commitClipFade(clip, curveShape: AutomationCurveShape.sCurve),
        child: Container(
          padding: const EdgeInsets.symmetric(horizontal: 5.5, vertical: 3.0),
          decoration: BoxDecoration(
            color:
                isSelected
                    ? studioTheme.accentCyan.withValues(alpha: 0.2)
                    : Colors.transparent,
            borderRadius: BorderRadius.circular(5.0),
            border: Border.all(
              color: isSelected ? activeCyan : Colors.transparent,
              width: 0.8,
            ),
          ),
          child: Center(
            widthFactor: 1.0,
            child: Row(
              mainAxisSize: MainAxisSize.min,
              children: <Widget>[
                TonaSvgIcon(curveIcon, size: 11.0, color: fg),
                const SizedBox(width: 2.5),
                Text(label, style: _clipMono(fg)),
              ],
            ),
          ),
        ),
      ),
    );
  }

  Widget _buildBorderlessInfoCell({
    required Key key,
    required String label,
    required String value,
    required Color color,
  }) {
    final st = _effectiveInspectorTheme(context);
    final isProjectCell =
        key == const Key('inspector_project_meter_selector') ||
        key == const Key('inspector_project_root_key');
    final isSel =
        isProjectCell ||
        key == const Key('inspector_track_type_selector') ||
        key == const Key('inspector_track_input_routing') ||
        key == const Key('inspector_track_output_routing');
    final valColor =
        isProjectCell ? color : (isSel ? st.primaryText : st.secondaryText);
    return Container(
      key: key,
      padding: const EdgeInsets.symmetric(horizontal: 3.5, vertical: 3.5),
      decoration: BoxDecoration(
        color: isSel ? st.card : Colors.transparent,
        borderRadius: BorderRadius.circular(5.0),
      ),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: <Widget>[
          Container(
            key: Key('inspector_info_label_badge_$label'),
            decoration: _clipBadgeDeco(),
            child: Container(
              key: Key('inspector_clip_stat_label_badge_$label'),
              height: 15.0,
              padding: const EdgeInsets.symmetric(horizontal: 3.0),
              decoration: _clipBadgeDeco(),
              child: Center(
                widthFactor: 1.0,
                child: Text(
                  label,
                  maxLines: 1,
                  overflow: TextOverflow.clip,
                  style: _clipMono(st.secondaryText, letterSpacing: -0.3),
                ),
              ),
            ),
          ),
          const SizedBox(height: 2.0),
          Container(
            key: Key('inspector_info_value_badge_$label'),
            height: 16.0,
            padding: const EdgeInsets.symmetric(horizontal: 3.0),
            decoration: _clipBadgeDeco(),
            child: Center(
              widthFactor: 1.0,
              child: Text(
                value,
                maxLines: 1,
                overflow: TextOverflow.clip,
                style: _clipMono(
                  valColor,
                  weight: FontWeight.w700,
                  letterSpacing: value.length >= 10 ? -0.55 : 0.0,
                ),
              ),
            ),
          ),
        ],
      ),
    );
  }

  Widget _buildBorderlessSliderField({
    required Key key,
    required String label,
    required String displayValue,
    required double value,
    required double min,
    required double max,
    required Color color,
    required ValueChanged<double> onChanged,
    double? defaultValue,
    ValueChanged<double>? onLiveChanged,
    ValueChanged<double>? onChangeEnd,
  }) => _BorderlessInspectorLiveSlider(
    key: ValueKey<Key>(key),
    sliderKey: key,
    label: label,
    displayValue: displayValue,
    value: value,
    min: min,
    max: max,
    defaultValue: defaultValue,
    color: color,
    theme: _effectiveInspectorTheme(context),
    onChanged: onChanged,
    onLiveChanged: onLiveChanged,
    onChangeEnd: onChangeEnd,
  );

  void _previewClipGain(ArrangementClipBlock clip, double gainDb) {
    _refreshInspectorState(() {
      _clipGain = _lastSyncedClipGain = gainDb;
    });
    final cur = widget.controller.arranger.findClipBlock(clip.clipId) ?? clip;
    widget.controller.arranger.insertClipBlock(cur.copyWith(gainDb: gainDb));
  }

  void _commitClipGain(ArrangementClipBlock clip, double gainDb) {
    _previewClipGain(clip, gainDb);
    final cur = widget.controller.arranger.findClipBlock(clip.clipId) ?? clip;
    if (widget.controller.isCanonicalAudioTrack(cur.trackId) ||
        cur.isAudioClip) {
      widget.controller.updateAudioClipSongProperties(
        clip: cur,
        gainDb: gainDb,
      );
    } else {
      widget.controller.dispatchStudioEvent(<String, Object?>{
        'event_kind': 'update_clip_gain_and_tension',
        'track_id': cur.trackId,
        'clip_id': cur.clipId,
        'start_beat': cur.startBeat,
        'gain_db': gainDb,
        'curve_tension': cur.tension,
      });
      widget.controller.arranger.insertClipBlock(cur.copyWith(gainDb: gainDb));
    }
  }

  void _previewClipFade(
    ArrangementClipBlock clip, {
    double? fadeInBeats,
    double? fadeOutBeats,
    AutomationCurveShape? curveShape,
  }) {
    final effectiveFadeIn = fadeInBeats ?? _clipFadeIn;
    final effectiveFadeOut = fadeOutBeats ?? _clipFadeOut;
    final effectiveShape = curveShape ?? _clipCurveShape;
    _refreshInspectorState(() {
      _clipFadeIn = _lastSyncedClipFadeIn = effectiveFadeIn;
      _clipFadeOut = _lastSyncedClipFadeOut = effectiveFadeOut;
      _clipCurveShape = effectiveShape;
    });
    final cur = widget.controller.arranger.findClipBlock(clip.clipId) ?? clip;
    widget.controller.arranger.insertClipBlock(
      cur.copyWith(
        fadeInBeats: effectiveFadeIn,
        fadeOutBeats: effectiveFadeOut,
        curveShape: effectiveShape,
      ),
    );
  }

  void _commitClipFade(
    ArrangementClipBlock clip, {
    double? fadeInBeats,
    double? fadeOutBeats,
    AutomationCurveShape? curveShape,
  }) {
    _previewClipFade(
      clip,
      fadeInBeats: fadeInBeats,
      fadeOutBeats: fadeOutBeats,
      curveShape: curveShape,
    );
    final effectiveFadeIn = fadeInBeats ?? _clipFadeIn;
    final effectiveFadeOut = fadeOutBeats ?? _clipFadeOut;
    final effectiveShape = curveShape ?? _clipCurveShape;
    final cur = widget.controller.arranger.findClipBlock(clip.clipId) ?? clip;
    if (widget.controller.isCanonicalAudioTrack(cur.trackId) ||
        cur.isAudioClip) {
      widget.controller.updateAudioClipSongProperties(
        clip: cur,
        fadeInBeats: effectiveFadeIn,
        fadeOutBeats: effectiveFadeOut,
        fadeCurve: effectiveShape,
      );
    } else if (curveShape != null) {
      final curveTag =
          effectiveShape == AutomationCurveShape.linear
              ? 'lin'
              : (effectiveShape == AutomationCurveShape.sCurve
                  ? 'smooth'
                  : 'exp');
      _dispatchClipProps(cur, <String, Object?>{
        'fade_in_beats': effectiveFadeIn,
        'fade_out_beats': effectiveFadeOut,
        'fade_curve': curveTag,
      });
    } else {
      widget.controller.dispatchStudioEvent(<String, Object?>{
        'event_kind': 'update_clip_fade',
        'track_id': cur.trackId,
        'clip_id': cur.clipId,
        'start_beat': cur.startBeat,
        'fade_in_beats': effectiveFadeIn,
        'fade_out_beats': effectiveFadeOut,
      });
    }
    widget.controller.arranger.insertClipBlock(
      cur.copyWith(
        fadeInBeats: effectiveFadeIn,
        fadeOutBeats: effectiveFadeOut,
        curveShape: effectiveShape,
      ),
    );
  }

  Widget _buildTrackButtonRow(
    String trackId,
    ArrangementTrackStrip? trackStrip,
  ) => Row(
    children: <Widget>[
      _buildTrackBtn(
        const Key('inspector_track_mute'),
        'Mute',
        TonaIcon.volumeOff,
        trackStrip?.isMuted ?? false,
        AppConstants.statusError,
        () {
          widget.controller.postIntent(
            StudioIntentToggleTrackMute(trackId: _resolveTid(trackId)),
          );
          _refreshInspectorState(() {});
        },
      ),
      const SizedBox(width: 4.0),
      _buildTrackBtn(
        const Key('inspector_track_solo'),
        'Solo',
        TonaIcon.headphones,
        trackStrip?.isSoloed ?? false,
        AppConstants.statusWarning,
        () {
          widget.controller.postIntent(
            StudioIntentToggleTrackSolo(trackId: _resolveTid(trackId)),
          );
          _refreshInspectorState(() {});
        },
      ),
      const SizedBox(width: 4.0),
      _buildTrackBtn(
        const Key('inspector_track_arm'),
        'Arm',
        TonaIcon.recordDot,
        trackStrip?.isArmed ?? false,
        AppConstants.statusError,
        () {
          widget.controller.postIntent(
            StudioIntentToggleTrackArm(trackId: _resolveTid(trackId)),
          );
          _refreshInspectorState(() {});
        },
      ),
      const SizedBox(width: 4.0),
      _buildTrackBtn(
        RightDockKeys.inspectorDeleteTrackButton,
        'Delete',
        TonaIcon.trash,
        false,
        AppConstants.statusError,
        () {
          widget.controller.deleteTrackWithAutoSnapshot(trackId);
          _refreshInspectorState(() {});
        },
      ),
    ],
  );

  List<NoteEntry> _getNotesForContext() {
    final storeNotes = widget.controller.store.patternEditorSlice?.notes;
    if (storeNotes != null && storeNotes.isNotEmpty) return storeNotes;
    final activeClip = _getActiveClip();
    final clipNotes = activeClip?.notes;
    if (clipNotes != null && clipNotes.isNotEmpty) return clipNotes;
    final trackId =
        activeClip?.trackId ?? widget.controller.selectedArrangementTrackId;
    if (trackId != null) {
      return widget.controller.arranger.synthesizeNotesForTrackAndDuration(
        trackId,
        activeClip?.lengthBeats ?? 4.0,
      );
    }
    return const <NoteEntry>[];
  }

  TextStyle _inspectorMonoStyle(
    Color color, {
    FontWeight fontWeight = FontWeight.w600,
  }) => TextStyle(
    fontFamily: AppConstants.monoFontFamily,
    fontSize: 10.0,
    height: 1.0,
    fontWeight: fontWeight,
    fontFeatures: const <FontFeature>[FontFeature.tabularFigures()],
    color: color,
  );

  Widget _buildInspectorBusMenu(
    String selectedTrackId,
    StudioThemeData studioTheme,
  ) => PopupMenuButton<String>(
    key: const Key('inspector_track_bus_route_menu'),
    tooltip: 'Route track to Bus()',
    padding: EdgeInsets.zero,
    color: studioTheme.surface,
    shape: RoundedRectangleBorder(
      borderRadius: BorderRadius.circular(5.0),
      side: BorderSide(color: studioTheme.divider, width: 0.8),
    ),
    onSelected: (String choice) {
      final bus =
          choice == '__master__'
              ? null
              : (choice == '__new_bus__'
                  ? 'bus_${widget.controller.mixer.declaredBuses.length + 1}'
                  : choice);
      widget.controller.mixer.routeTrackToBus(selectedTrackId, bus);
      _refreshInspectorState(() {});
    },
    itemBuilder:
        (_) => <PopupMenuEntry<String>>[
          PopupMenuItem<String>(
            value: '__master__',
            height: 28.0,
            child: Text(
              'Master (out)',
              style: _inspectorMonoStyle(studioTheme.primaryText),
            ),
          ),
          for (final String b in widget.controller.mixer.declaredBuses)
            PopupMenuItem<String>(
              value: b,
              height: 28.0,
              child: Text(
                'Bus: $b',
                style: _inspectorMonoStyle(studioTheme.primaryText),
              ),
            ),
          PopupMenuItem<String>(
            value: '__new_bus__',
            height: 28.0,
            child: Text(
              '+ New Bus()',
              style: _inspectorMonoStyle(studioTheme.accentCyan),
            ),
          ),
        ],
    child: Container(
      width: 18.0,
      height: 36.0,
      alignment: Alignment.center,
      decoration: BoxDecoration(
        color: studioTheme.card,
        borderRadius: BorderRadius.circular(5.0),
      ),
      child: TonaSvgIcon(
        TonaIcon.chevronDown,
        size: 11.0,
        color: studioTheme.secondaryText,
      ),
    ),
  );

  Widget _buildInspectorTogglePill({
    required Key key,
    required String label,
    required bool active,
    required Color activeColor,
    required StudioThemeData studioTheme,
    required VoidCallback onTap,
  }) {
    final isLight =
        studioTheme.mode == StudioThemeMode.abletonLight ||
        studioTheme.background.computeLuminance() > 0.45;
    final fg =
        active
            ? (isLight && activeColor.computeLuminance() > 0.35
                ? (Color.lerp(activeColor, const Color(0xFF0F172A), 0.48) ??
                    activeColor)
                : activeColor)
            : studioTheme.secondaryText;
    return Expanded(
      child: InkWell(
        key: key,
        borderRadius: BorderRadius.circular(5.0),
        onTap: onTap,
        child: Container(
          height: 22.0,
          alignment: Alignment.center,
          padding: const EdgeInsets.symmetric(horizontal: 4.0),
          decoration: BoxDecoration(
            color: active ? fg.withValues(alpha: 0.16) : studioTheme.card,
            borderRadius: BorderRadius.circular(5.0),
            border: active ? Border.all(color: fg, width: 0.8) : null,
          ),
          child: Text(
            label,
            maxLines: 1,
            overflow: TextOverflow.ellipsis,
            style: _inspectorMonoStyle(
              fg,
              fontWeight: active ? FontWeight.w700 : FontWeight.w500,
            ),
          ),
        ),
      ),
    );
  }
}
