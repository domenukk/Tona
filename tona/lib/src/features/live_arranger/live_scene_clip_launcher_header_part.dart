part of 'live_scene_clip_launcher_grid.dart';

extension _LiveSceneClipLauncherHeaderExt on _LiveSceneClipLauncherGridState {
  Widget _buildAddSceneRow({
    required StudioThemeData theme,
    required double tableW,
  }) {
    return Padding(
      padding: const EdgeInsets.only(top: 4.0, bottom: 2.0),
      child: SizedBox(
        width: tableW,
        child: Align(
          alignment: Alignment.centerLeft,
          child: InkWell(
            key: const Key('live_launcher_add_scene_btn'),
            onTap: _handleAddScene,
            borderRadius: BorderRadius.circular(5.0),
            child: Container(
              key: const Key('live_launcher_add_scene_badge'),
              height: 28.0,
              padding: const EdgeInsets.symmetric(horizontal: 12.0),
              decoration: BoxDecoration(
                color: theme.card,
                borderRadius: BorderRadius.circular(5.0),
              ),
              child: Row(
                mainAxisSize: MainAxisSize.min,
                children: <Widget>[
                  Text(
                    '+ Add Scene',
                    style: TextStyle(
                      fontFamily: AppConstants.monoFontFamily,
                      fontSize: 10.0,
                      height: 1.0,
                      fontWeight: FontWeight.w700,
                      fontFeatures: const <FontFeature>[
                        FontFeature.tabularFigures(),
                      ],
                      color: theme.secondaryText,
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

  Widget _buildTopBar(StudioThemeData theme) {
    return SingleChildScrollView(
      scrollDirection: Axis.horizontal,
      child: Row(
        children: <Widget>[
          GestureDetector(
            behavior: HitTestBehavior.opaque,
            onDoubleTap: _resetLauncherToDefault,
            child: Container(
              key: const Key('live_launcher_header_title_badge'),
              height: 24.0,
              padding: const EdgeInsets.symmetric(horizontal: 8.0),
              decoration: BoxDecoration(
                color: Colors.transparent,
                borderRadius: BorderRadius.circular(5.0),
              ),
              child: Center(
                widthFactor: 1.0,
                child: Row(
                  mainAxisSize: MainAxisSize.min,
                  children: <Widget>[
                    TonaSvgIcon(
                      TonaIcon.grid,
                      size: 13.0,
                      color: theme.secondaryText,
                    ),
                    const SizedBox(width: 6.0),
                    Text(
                      'Scene & Clip Launcher',
                      style: TextStyle(
                        fontFamily: AppConstants.monoFontFamily,
                        fontSize: 10.5,
                        height: 1.0,
                        fontWeight: FontWeight.w800,
                        letterSpacing: 0.4,
                        fontFeatures: const <FontFeature>[
                          FontFeature.tabularFigures(),
                        ],
                        color: theme.primaryText,
                      ),
                    ),
                  ],
                ),
              ),
            ),
          ),
          const SizedBox(width: 8.0),
          GestureDetector(
            behavior: HitTestBehavior.opaque,
            onDoubleTap: _resetLauncherToDefault,
            child: Container(
              key: const Key('live_launcher_quantize_label_badge'),
              height: 24.0,
              padding: const EdgeInsets.symmetric(horizontal: 6.0),
              decoration: BoxDecoration(
                color: Colors.transparent,
                borderRadius: BorderRadius.circular(5.0),
              ),
              child: Center(
                widthFactor: 1.0,
                child: Text(
                  'Quantize:',
                  style: TextStyle(
                    fontFamily: AppConstants.monoFontFamily,
                    fontSize: 10.0,
                    height: 1.0,
                    fontWeight: FontWeight.w700,
                    fontFeatures: const <FontFeature>[
                      FontFeature.tabularFigures(),
                    ],
                    color: theme.secondaryText,
                  ),
                ),
              ),
            ),
          ),
          const SizedBox(width: 6.0),
          _buildQuantizePill(
            'session_quantize_none',
            '0',
            LiveLaunchQuantization.immediate,
            theme,
          ),
          _buildQuantizePill(
            'session_quantize_div1_16',
            '1/16',
            LiveLaunchQuantization.div1_16,
            theme,
          ),
          _buildQuantizePill(
            'session_quantize_div1_4',
            '1/4',
            LiveLaunchQuantization.div1_4,
            theme,
          ),
          _buildQuantizePill(
            'session_quantize_bar1',
            '1 Bar',
            LiveLaunchQuantization.bar1,
            theme,
          ),
          _buildQuantizePill(
            'session_quantize_bar2',
            '2 Bars',
            LiveLaunchQuantization.bar2,
            theme,
          ),
          _buildQuantizePill(
            'session_quantize_bar4',
            '4 Bars',
            LiveLaunchQuantization.bar4,
            theme,
          ),
          const SizedBox(width: 8.0),
          _buildBackToArrangementPill(theme),
          const SizedBox(width: 4.0),
          _buildSessionRecordPill(theme),
        ],
      ),
    );
  }

  Widget _buildBackToArrangementPill(StudioThemeData theme) {
    final hasOverrides = widget.controller.hasSessionOverrides;
    final isLightMode =
        theme.mode == StudioThemeMode.abletonLight ||
        theme.background.computeLuminance() > 0.45;
    final activeAmber =
        isLightMode ? const Color(0xFF92400E) : AppConstants.accentAmber;
    return Tooltip(
      message: 'Return all session-overridden tracks to Arrangement timeline',
      child: InkWell(
        key: const Key('live_back_to_arrangement_btn'),
        onTap: () => widget.controller.backToArrangement(now: true),
        borderRadius: BorderRadius.circular(5.0),
        child: Container(
          key: const Key('live_back_to_arrangement_badge'),
          height: 24.0,
          padding: const EdgeInsets.symmetric(horizontal: 8.0),
          decoration: BoxDecoration(
            color:
                hasOverrides
                    ? activeAmber.withValues(alpha: isLightMode ? 0.18 : 0.24)
                    : theme.card,
            borderRadius: BorderRadius.circular(5.0),
            border:
                hasOverrides
                    ? Border.all(color: activeAmber, width: 0.8)
                    : null,
          ),
          child: Center(
            widthFactor: 1.0,
            child: Row(
              mainAxisSize: MainAxisSize.min,
              children: <Widget>[
                TonaSvgIcon(
                  TonaIcon.timeline,
                  size: 11.0,
                  color: hasOverrides ? activeAmber : theme.secondaryText,
                ),
                const SizedBox(width: 4.0),
                Text(
                  'Back to Arrangement',
                  style: TextStyle(
                    fontFamily: AppConstants.monoFontFamily,
                    fontSize: 10.0,
                    height: 1.0,
                    fontWeight:
                        hasOverrides ? FontWeight.w800 : FontWeight.w600,
                    fontFeatures: const <FontFeature>[
                      FontFeature.tabularFigures(),
                    ],
                    color: hasOverrides ? activeAmber : theme.secondaryText,
                  ),
                ),
              ],
            ),
          ),
        ),
      ),
    );
  }

  Widget _buildSessionRecordPill(StudioThemeData theme) {
    final armed = widget.controller.sessionRecordArmed;
    final isLightMode =
        theme.mode == StudioThemeMode.abletonLight ||
        theme.background.computeLuminance() > 0.45;
    final activeRose =
        isLightMode ? const Color(0xFFBE123C) : AppConstants.accentRose;
    return Tooltip(
      message:
          armed
              ? 'Stop Session Recording and commit launches to song { }'
              : 'Record Live Session launches into song { } arrangement',
      child: InkWell(
        key: const Key('live_session_record_btn'),
        onTap: widget.controller.toggleSessionRecording,
        borderRadius: BorderRadius.circular(5.0),
        child: Container(
          key: const Key('live_session_record_badge'),
          height: 24.0,
          padding: const EdgeInsets.symmetric(horizontal: 8.0),
          decoration: BoxDecoration(
            color:
                armed
                    ? activeRose.withValues(alpha: isLightMode ? 0.18 : 0.25)
                    : theme.card,
            borderRadius: BorderRadius.circular(5.0),
            border: armed ? Border.all(color: activeRose, width: 0.8) : null,
          ),
          child: Center(
            widthFactor: 1.0,
            child: Row(
              mainAxisSize: MainAxisSize.min,
              children: <Widget>[
                TonaSvgIcon(
                  TonaIcon.recordDot,
                  size: 10.0,
                  color: armed ? activeRose : theme.secondaryText,
                ),
                const SizedBox(width: 4.0),
                Text(
                  armed ? 'Rec Session (On)' : 'Rec Session',
                  style: TextStyle(
                    fontFamily: AppConstants.monoFontFamily,
                    fontSize: 10.0,
                    height: 1.0,
                    fontWeight: armed ? FontWeight.w800 : FontWeight.w600,
                    fontFeatures: const <FontFeature>[
                      FontFeature.tabularFigures(),
                    ],
                    color: armed ? activeRose : theme.secondaryText,
                  ),
                ),
              ],
            ),
          ),
        ),
      ),
    );
  }

  Widget _buildTrackStopRow(
    List<ArrangementTrackStrip> strips,
    StudioThemeData theme, {
    required double sceneColW,
    required double trackColW,
    required double rightColW,
  }) {
    final isLightMode =
        theme.mode == StudioThemeMode.abletonLight ||
        theme.background.computeLuminance() > 0.45;
    final activeCoral =
        isLightMode ? const Color(0xFFB91C1C) : AppConstants.accentCoral;
    return Padding(
      padding: const EdgeInsets.symmetric(vertical: 3.0),
      child: Row(
        mainAxisSize: MainAxisSize.min,
        children: <Widget>[
          SizedBox(
            width: sceneColW,
            height: 24.0,
            child: Align(
              alignment: Alignment.centerLeft,
              child: Padding(
                padding: const EdgeInsets.symmetric(horizontal: 6.0),
                child: Text(
                  'Track Stop',
                  style: TextStyle(
                    fontFamily: AppConstants.monoFontFamily,
                    fontSize: 10.0,
                    height: 1.0,
                    fontWeight: FontWeight.w700,
                    fontFeatures: const <FontFeature>[
                      FontFeature.tabularFigures(),
                    ],
                    color: theme.mutedText,
                  ),
                ),
              ),
            ),
          ),
          for (final s in strips)
            Builder(
              builder: (BuildContext context) {
                final st = widget.controller.trackSessionState(s.trackId);
                final isStopped = st.isStopped;
                return Container(
                  width: trackColW,
                  margin: const EdgeInsets.symmetric(horizontal: 3.0),
                  child: InkWell(
                    key: Key('live_track_stop_btn_${s.trackId}'),
                    onTap:
                        () => widget.controller.stopClipTrack(
                          s.trackId,
                          now:
                              _quantization == LiveLaunchQuantization.immediate,
                        ),
                    borderRadius: BorderRadius.circular(5.0),
                    child: Container(
                      key: Key('live_track_stop_badge_${s.trackId}'),
                      height: 24.0,
                      alignment: Alignment.center,
                      decoration: BoxDecoration(
                        color:
                            isStopped
                                ? activeCoral.withValues(alpha: 0.20)
                                : theme.card,
                        borderRadius: BorderRadius.circular(5.0),
                        border:
                            isStopped
                                ? Border.all(color: activeCoral, width: 0.8)
                                : null,
                      ),
                      child: Row(
                        mainAxisSize: MainAxisSize.min,
                        children: <Widget>[
                          TonaSvgIcon(
                            TonaIcon.stop,
                            size: 10.0,
                            color:
                                isStopped ? activeCoral : theme.secondaryText,
                          ),
                          const SizedBox(width: 4.0),
                          Text(
                            isStopped ? 'Stopped' : 'Stop',
                            style: TextStyle(
                              fontFamily: AppConstants.monoFontFamily,
                              fontSize: 10.0,
                              height: 1.0,
                              fontWeight:
                                  isStopped ? FontWeight.w800 : FontWeight.w600,
                              fontFeatures: const <FontFeature>[
                                FontFeature.tabularFigures(),
                              ],
                              color:
                                  isStopped ? activeCoral : theme.secondaryText,
                            ),
                          ),
                        ],
                      ),
                    ),
                  ),
                );
              },
            ),
          SizedBox(width: rightColW),
        ],
      ),
    );
  }

  Widget _buildQuantizePill(
    String keyName,
    String label,
    LiveLaunchQuantization q,
    StudioThemeData theme,
  ) {
    final isSelected = _quantization == q;
    final isLightMode =
        theme.mode == StudioThemeMode.abletonLight ||
        theme.background.computeLuminance() > 0.45;
    final activeCyan =
        isLightMode ? const Color(0xFF0369A1) : AppConstants.accentCyan;
    return Padding(
      padding: const EdgeInsets.only(right: 4.0),
      child: InkWell(
        key: Key(keyName),
        onTap:
            () => _handleZeroLatencyTap(
              keyName,
              onSingleTap: () {
                _mutateState(() => _quantization = q);
                widget.controller.setLiveQuantizeDivision(
                  label,
                  q.beatsForMeter(_beatsPerBar),
                );
                _lastSyncedCode = _currentCode;
              },
              onDoubleTap: _resetLauncherToDefault,
            ),
        borderRadius: BorderRadius.circular(5.0),
        child: Container(
          key: Key('live_quantize_pill_box_$keyName'),
          height: 24.0,
          padding: const EdgeInsets.symmetric(horizontal: 7.0),
          decoration: BoxDecoration(
            color: isSelected ? activeCyan.withValues(alpha: 0.22) : theme.card,
            borderRadius: BorderRadius.circular(5.0),
            border:
                isSelected ? Border.all(color: activeCyan, width: 0.8) : null,
          ),
          child: Center(
            widthFactor: 1.0,
            child: Text(
              label,
              style: TextStyle(
                fontFamily: AppConstants.monoFontFamily,
                fontSize: 10.0,
                fontWeight: FontWeight.w700,
                color: isSelected ? activeCyan : theme.secondaryText,
                fontFeatures: const <FontFeature>[FontFeature.tabularFigures()],
              ),
            ),
          ),
        ),
      ),
    );
  }

  Widget _buildTrackColumnsHeader(
    List<ArrangementTrackStrip> strips,
    StudioThemeData theme, {
    double sceneColW = 140.0,
    double trackColW = 150.0,
    double rightColW = 316.0,
  }) {
    final isLightMode =
        theme.mode == StudioThemeMode.abletonLight ||
        theme.background.computeLuminance() > 0.45;
    return Row(
      mainAxisSize: MainAxisSize.min,
      children: <Widget>[
        GestureDetector(
          behavior: HitTestBehavior.opaque,
          onDoubleTap: _resetLauncherToDefault,
          child: Container(
            key: const Key('live_launcher_scene_col_header'),
            width: sceneColW,
            height: 24.0,
            alignment: Alignment.centerLeft,
            padding: const EdgeInsets.symmetric(horizontal: 5.0),
            decoration: BoxDecoration(
              color: Colors.transparent,
              borderRadius: BorderRadius.circular(5.0),
            ),
            child: Container(
              key: const Key('live_launcher_scene_title_badge'),
              height: 18.0,
              padding: const EdgeInsets.symmetric(horizontal: 5.0),
              decoration: BoxDecoration(
                color: Colors.transparent,
                borderRadius: BorderRadius.circular(5.0),
              ),
              child: Center(
                widthFactor: 1.0,
                child: Row(
                  mainAxisSize: MainAxisSize.min,
                  children: <Widget>[
                    Flexible(
                      child: Text(
                        sceneColW < 115.0 ? 'Scene' : 'Scene / Section',
                        maxLines: 1,
                        overflow: TextOverflow.ellipsis,
                        style: TextStyle(
                          fontFamily: AppConstants.monoFontFamily,
                          fontSize: 10.0,
                          height: 1.0,
                          fontWeight: FontWeight.w700,
                          fontFeatures: const <FontFeature>[
                            FontFeature.tabularFigures(),
                          ],
                          color: theme.secondaryText,
                        ),
                      ),
                    ),
                  ],
                ),
              ),
            ),
          ),
        ),
        for (final s in strips)
          InkWell(
            onTap:
                () => _handleZeroLatencyTap(
                  'track_hdr_${s.trackId}',
                  onSingleTap:
                      () => widget.controller.selectInstrument(s.trackId),
                  onDoubleTap:
                      () => widget.controller.updateTrackVolume(s.trackId, 0.0),
                ),
            borderRadius: BorderRadius.circular(5.0),
            child: Container(
              key: Key('live_launcher_track_header_${s.trackId}'),
              width: trackColW,
              height: 24.0,
              alignment: Alignment.centerLeft,
              margin: const EdgeInsets.symmetric(horizontal: 3.0),
              padding: EdgeInsets.symmetric(
                horizontal:
                    trackColW < 88.0 ? 2.5 : (trackColW < 115.0 ? 4.0 : 6.0),
              ),
              decoration: BoxDecoration(
                color: theme.card,
                borderRadius: BorderRadius.circular(5.0),
              ),
              child: Row(
                children: <Widget>[
                  if (widget.controller.isFolderBusTrack(s.trackId))
                    GestureDetector(
                      key: Key('live_launcher_folder_chevron_${s.trackId}'),
                      behavior: HitTestBehavior.opaque,
                      onTap:
                          () => widget.controller.toggleFolderBusCollapsed(
                            s.trackId,
                          ),
                      child: Padding(
                        padding: const EdgeInsets.only(right: 2.5),
                        child: TonaSvgIcon(
                          widget.controller.isFolderBusCollapsed(s.trackId)
                              ? TonaIcon.chevronRight
                              : TonaIcon.chevronDown,
                          size: 10.0,
                          color: theme.secondaryText,
                        ),
                      ),
                    ),
                  Container(
                    width: trackColW < 88.0 ? 6.0 : 7.0,
                    height: trackColW < 88.0 ? 6.0 : 7.0,
                    decoration: BoxDecoration(
                      color: s.color,
                      shape: BoxShape.circle,
                    ),
                  ),
                  SizedBox(
                    width:
                        trackColW < 88.0
                            ? 2.5
                            : (trackColW < 115.0 ? 3.5 : 5.0),
                  ),
                  Flexible(
                    child: Container(
                      key: Key('live_launcher_track_title_badge_${s.trackId}'),
                      height: 18.0,
                      padding: EdgeInsets.symmetric(
                        horizontal:
                            trackColW < 88.0
                                ? 1.0
                                : (trackColW < 115.0 ? 2.0 : 5.0),
                      ),
                      decoration: BoxDecoration(
                        color: Colors.transparent,
                        borderRadius: BorderRadius.circular(5.0),
                      ),
                      child: Center(
                        widthFactor: 1.0,
                        child: Row(
                          mainAxisSize: MainAxisSize.min,
                          children: <Widget>[
                            Flexible(
                              child: Text(
                                _LiveSceneClipLauncherGridState._formatLauncherTrackColumnTitle(
                                  s.name,
                                  trackColW,
                                ),
                                maxLines: 1,
                                overflow: TextOverflow.ellipsis,
                                style: TextStyle(
                                  fontFamily: AppConstants.monoFontFamily,
                                  fontSize: 10.0,
                                  height: 1.0,
                                  letterSpacing:
                                      (trackColW < 92.0 && s.name.length >= 8)
                                          ? -0.45
                                          : ((trackColW < 115.0 &&
                                                  s.name.length >= 10)
                                              ? -0.45
                                              : 0.0),
                                  fontWeight: FontWeight.w700,
                                  color:
                                      (isLightMode &&
                                              s.color.computeLuminance() > 0.20)
                                          ? Color.lerp(
                                            s.color,
                                            const Color(0xFF0F172A),
                                            0.60,
                                          )!
                                          : s.color,
                                  fontFeatures: const <FontFeature>[
                                    FontFeature.tabularFigures(),
                                  ],
                                ),
                              ),
                            ),
                          ],
                        ),
                      ),
                    ),
                  ),
                ],
              ),
            ),
          ),
        GestureDetector(
          behavior: HitTestBehavior.opaque,
          onDoubleTap: _resetLauncherToDefault,
          child: Container(
            key: const Key('live_launcher_right_col_header'),
            width: rightColW,
            height: 24.0,
            alignment: Alignment.centerLeft,
            margin: const EdgeInsets.only(left: 3.0),
            padding: const EdgeInsets.symmetric(horizontal: 5.0),
            decoration: BoxDecoration(
              color: Colors.transparent,
              borderRadius: BorderRadius.circular(5.0),
            ),
            child: Container(
              key: const Key('live_launcher_right_title_badge'),
              height: 18.0,
              padding: const EdgeInsets.symmetric(horizontal: 5.0),
              decoration: BoxDecoration(
                color: Colors.transparent,
                borderRadius: BorderRadius.circular(5.0),
              ),
              child: Center(
                widthFactor: 1.0,
                child: Row(
                  mainAxisSize: MainAxisSize.min,
                  children: <Widget>[
                    Flexible(
                      child: Text(
                        rightColW < 170.0
                            ? 'Launch & Morph'
                            : (rightColW < 220.0
                                ? 'Scene Launch & Morph'
                                : 'Scene Launch & Follow Action'),
                        maxLines: 1,
                        overflow: TextOverflow.ellipsis,
                        style: TextStyle(
                          fontFamily: AppConstants.monoFontFamily,
                          fontSize: 10.0,
                          height: 1.0,
                          fontWeight: FontWeight.w700,
                          fontFeatures: const <FontFeature>[
                            FontFeature.tabularFigures(),
                          ],
                          color: theme.secondaryText,
                        ),
                      ),
                    ),
                  ],
                ),
              ),
            ),
          ),
        ),
      ],
    );
  }
}
