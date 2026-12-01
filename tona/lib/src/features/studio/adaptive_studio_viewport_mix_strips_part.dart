part of 'adaptive_studio_viewport.dart';

extension _CompactMixAndFxStripsExt on _CompactMixAndFxViewState {
  Widget _buildMobileHorizontalMixerConsole({
    required List<ArrangementTrackStrip> strips,
    required String? selTrack,
    required StudioThemeData studioTheme,
    required bool isLightMode,
    required double masterPeakL,
    required double masterPeakR,
  }) => LayoutBuilder(
    builder: (BuildContext context, BoxConstraints constraints) {
      final consoleHeight =
          constraints.maxHeight.isFinite && constraints.maxHeight > 120.0
              ? constraints.maxHeight
              : 240.0;
      final innerHeight = consoleHeight.clamp(118.0, 2000.0);
      return Container(
        key: const Key('horizontal_arrangement_mixer_console'),
        width: double.infinity,
        height: consoleHeight,
        decoration: BoxDecoration(
          color: studioTheme.surface,
          borderRadius: BorderRadius.circular(5.0),
        ),
        child: ClipRRect(
          borderRadius: BorderRadius.circular(5.0),
          child: Row(
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: <Widget>[
              Expanded(
                child: LayoutBuilder(
                  builder: (BuildContext context, BoxConstraints scrollBox) {
                    final visibleCols =
                        strips.isEmpty ? 1 : math.min(strips.length, 2);
                    final stripW =
                        (scrollBox.maxWidth.isFinite &&
                                scrollBox.maxWidth > 0.0)
                            ? math.max(
                              _CompactMixAndFxViewState._kMobileMixerStripWidth,
                              (scrollBox.maxWidth / visibleCols)
                                  .floorToDouble(),
                            )
                            : _CompactMixAndFxViewState._kMobileMixerStripWidth;
                    return ClipRect(
                      child: SingleChildScrollView(
                        key: const Key('mobile_mix_tracks_scroll'),
                        controller: _mixerScrollController,
                        scrollDirection: Axis.horizontal,
                        physics: const ClampingScrollPhysics(),
                        child: SizedBox(
                          height: innerHeight,
                          child: Row(
                            crossAxisAlignment: CrossAxisAlignment.stretch,
                            children: <Widget>[
                              for (int i = 0; i < strips.length; i++)
                                _buildMobileTrackMixerStrip(
                                  track: strips[i],
                                  index: i,
                                  stripWidth: stripW,
                                  isSelected:
                                      (selTrack ??
                                          strips.firstOrNull?.trackId) ==
                                      strips[i].trackId,
                                  studioTheme: studioTheme,
                                  isLightMode: isLightMode,
                                ),
                            ],
                          ),
                        ),
                      ),
                    );
                  },
                ),
              ),
              Container(width: 0.8, color: studioTheme.divider),
              _buildMobileMasterMixerStrip(
                studioTheme: studioTheme,
                isLightMode: isLightMode,
                masterPeakL: masterPeakL,
                masterPeakR: masterPeakR,
              ),
            ],
          ),
        ),
      );
    },
  );

  Widget _buildMobileTrackMixerStrip({
    required ArrangementTrackStrip track,
    required int index,
    double stripWidth = _CompactMixAndFxViewState._kMobileMixerStripWidth,
    required bool isSelected,
    required StudioThemeData studioTheme,
    required bool isLightMode,
  }) {
    final effectiveDb = _liveTrackDb[track.trackId] ?? track.volumeDb;
    final effectivePan = _liveTrackPan[track.trackId] ?? track.pan;
    final effectiveTrackColor =
        (isLightMode && track.color.computeLuminance() > 0.22)
            ? Color.lerp(track.color, const Color(0xFF0F172A), 0.58)!
            : track.color;
    final haloColor = track.activePeerTouchHalo;
    final effectiveHaloColor =
        (isLightMode &&
                haloColor != null &&
                haloColor.computeLuminance() > 0.35)
            ? Color.lerp(haloColor, const Color(0xFF0F172A), 0.42)!
            : haloColor;
    final isCueBus = track.outputBus == HardwareOutputBus.cue3_4;
    final busColor =
        isCueBus
            ? (isLightMode
                ? const Color(0xFF6D28D9)
                : AppConstants.accentLavender)
            : studioTheme.secondaryText;
    final compactBusLabel = isCueBus ? 'Cue 3/4' : 'Main';
    return Container(
      key: Key('in_place_strip_${track.trackId}'),
      width: stripWidth,
      padding: const EdgeInsets.fromLTRB(4.0, 4.0, 4.0, 4.0),
      decoration: BoxDecoration(
        color:
            effectiveHaloColor != null
                ? effectiveHaloColor.withValues(
                  alpha: isLightMode ? 0.10 : 0.12,
                )
                : (isSelected
                    ? studioTheme.interactiveSurface.withValues(alpha: 0.38)
                    : Colors.transparent),
        borderRadius: BorderRadius.circular(5.0),
        border:
            effectiveHaloColor != null
                ? Border.all(color: effectiveHaloColor, width: 0.8)
                : null,
      ),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.center,
        children: <Widget>[
          InkWell(
            onTap: _bindTapWithDoubleTap(
              'strip_title_${track.trackId}',
              onTap: () => controller.selectInstrument(track.trackId),
              onDoubleTap: () {
                final first = controller.arrangementTrackStrips.firstOrNull;
                if (first != null) controller.selectInstrument(first.trackId);
              },
            ),
            borderRadius: BorderRadius.circular(5.0),
            child: _buildMobileStripLabelBadge(
              badgeKey: Key('in_place_strip_title_badge_${track.trackId}'),
              text: '${index + 1}. ${track.name}',
              textColor:
                  isSelected
                      ? studioTheme.primaryText
                      : studioTheme.secondaryText,
              dotColor: effectiveTrackColor,
            ),
          ),
          const SizedBox(height: 1.5),
          InkWell(
            key: Key('in_place_output_bus_${track.trackId}'),
            onTap: _bindTapWithDoubleTap(
              'strip_bus_${track.trackId}',
              onTap:
                  () => controller.updateTrackOutputBus(
                    track.trackId,
                    track.outputBus.nextBus,
                  ),
              onDoubleTap:
                  () => controller.updateTrackOutputBus(
                    track.trackId,
                    HardwareOutputBus.master1_2,
                  ),
            ),
            borderRadius: BorderRadius.circular(5.0),
            child: _buildMobileStripLabelBadge(
              badgeKey: Key('in_place_vertical_bus_badge_${track.trackId}'),
              text: compactBusLabel,
              textColor: busColor,
            ),
          ),
          const SizedBox(height: 3.0),
          Expanded(
            child: Row(
              crossAxisAlignment: CrossAxisAlignment.stretch,
              children: <Widget>[
                Expanded(
                  child: LayoutBuilder(
                    builder: (BuildContext context, BoxConstraints colBox) {
                      final mutePill = _buildMobileStripStatePill(
                        key: Key('in_place_mute_${track.trackId}'),
                        label: 'M',
                        isActive: track.isMuted,
                        activeColor: AppConstants.accentCoral,
                        studioTheme: studioTheme,
                        isLightMode: isLightMode,
                        onTap: () => controller.toggleTrackMute(track.trackId),
                      );
                      final soloPill = _buildMobileStripStatePill(
                        key: Key('in_place_solo_${track.trackId}'),
                        label: 'S',
                        isActive: track.isSoloed,
                        activeColor: AppConstants.accentAmber,
                        studioTheme: studioTheme,
                        isLightMode: isLightMode,
                        onTap: () => controller.toggleTrackSolo(track.trackId),
                      );
                      if (colBox.maxHeight < 80.0 || colBox.maxWidth < 78.0) {
                        return SingleChildScrollView(
                          scrollDirection: Axis.horizontal,
                          child: Row(
                            mainAxisSize: MainAxisSize.min,
                            children: <Widget>[mutePill, soloPill],
                          ),
                        );
                      }
                      final panPill = _buildMobilePanPill(
                        trackId: track.trackId,
                        pan: effectivePan,
                        studioTheme: studioTheme,
                        isLightMode: isLightMode,
                      );
                      final armPill = _buildMobileStripStatePill(
                        key: Key('in_place_arm_${track.trackId}'),
                        label: 'R',
                        isActive: track.isArmed,
                        activeColor: AppConstants.accentCoral,
                        studioTheme: studioTheme,
                        isLightMode: isLightMode,
                        onTap: () => controller.toggleTrackArm(track.trackId),
                      );
                      return Column(
                        mainAxisAlignment: MainAxisAlignment.center,
                        children: <Widget>[
                          Row(
                            mainAxisAlignment: MainAxisAlignment.center,
                            children: <Widget>[mutePill, soloPill],
                          ),
                          Row(
                            mainAxisAlignment: MainAxisAlignment.center,
                            children: <Widget>[panPill, armPill],
                          ),
                        ],
                      );
                    },
                  ),
                ),
                const SizedBox(width: 2.0),
                KeyedSubtree(
                  key: Key('in_place_fader_${track.trackId}'),
                  child: Column(
                    children: <Widget>[
                      Expanded(
                        child: CompactTactileVerticalFader(
                          key: Key('mixer_tactile_log_fader_${track.trackId}'),
                          volumeDb: effectiveDb,
                          readVolumeDb:
                              () =>
                                  _liveTrackDb[track.trackId] ?? track.volumeDb,
                          peakLevel: math.max(
                            track.peakLevelL,
                            track.peakLevelR,
                          ),
                          width: 34.0,
                          accentColor: effectiveTrackColor,
                          studioTheme: studioTheme,
                          onChanged: (double newDb) {
                            _mutateMixState(
                              () => _liveTrackDb[track.trackId] = newDb,
                            );
                            controller.updateTrackVolumeLive(
                              track.trackId,
                              newDb,
                            );
                          },
                          onChangeEnd: () {
                            final endDb =
                                _liveTrackDb.remove(track.trackId) ??
                                effectiveDb;
                            _mutateMixState(() {});
                            controller.postIntent(
                              StudioIntentSetTrackVolumeDb(
                                trackId: controller.resolveTrackIdForDevice(
                                  track.trackId,
                                ),
                                volume: Db(endDb),
                              ),
                            );
                          },
                          onReset: () {
                            _mutateMixState(
                              () => _liveTrackDb.remove(track.trackId),
                            );
                            controller.setTrackVolumeDb(track.trackId, 0.0);
                          },
                        ),
                      ),
                      const SizedBox(height: 2.0),
                      CompactTactileStripDbBadge(
                        badgeKey: Key(
                          'in_place_fader_db_badge_${track.trackId}',
                        ),
                        volumeDb: effectiveDb,
                        studioTheme: studioTheme,
                        onDoubleTap: () {
                          if (!TactileLogFader.activeDefaultDoubleClickReset) {
                            return;
                          }
                          _mutateMixState(
                            () => _liveTrackDb.remove(track.trackId),
                          );
                          controller.setTrackVolumeDb(track.trackId, 0.0);
                        },
                      ),
                    ],
                  ),
                ),
              ],
            ),
          ),
        ],
      ),
    );
  }

  Widget _buildMobileMasterMixerStrip({
    required StudioThemeData studioTheme,
    required bool isLightMode,
    required double masterPeakL,
    required double masterPeakR,
  }) {
    final effectiveMasterDb = _liveMasterDb ?? controller.masterVolumeDb;
    final masterAccent =
        isLightMode ? const Color(0xFF0369A1) : AppConstants.accentCyan;
    void resetMaster() {
      if (!TactileLogFader.activeDefaultDoubleClickReset) return;
      _mutateMixState(() => _liveMasterDb = null);
      controller.setMasterVolumeDb(0.0);
    }

    return Container(
      width: _CompactMixAndFxViewState._kMobileMasterStripWidth,
      padding: const EdgeInsets.fromLTRB(4.0, 4.0, 4.0, 4.0),
      color: studioTheme.card,
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.center,
        children: <Widget>[
          GestureDetector(
            behavior: HitTestBehavior.opaque,
            onDoubleTap: resetMaster,
            child: _buildMobileStripLabelBadge(
              badgeKey: const Key('in_place_master_title_badge'),
              text: 'Main',
              textColor: studioTheme.primaryText,
            ),
          ),
          const SizedBox(height: 1.5),
          _buildMobileStripLabelBadge(
            badgeKey: const Key('in_place_master_output_bus_badge'),
            text: 'Out 1/2',
            textColor: studioTheme.secondaryText,
          ),
          const SizedBox(height: 3.0),
          Expanded(
            child: CompactTactileVerticalFader(
              key: const Key('master_bus_tactile_log_fader'),
              volumeDb: effectiveMasterDb,
              readVolumeDb: () => _liveMasterDb ?? controller.masterVolumeDb,
              peakLevel: math.max(masterPeakL, masterPeakR),
              width: 36.0,
              accentColor: masterAccent,
              studioTheme: studioTheme,
              onChanged: (double newDb) {
                final clamped = newDb.clamp(-60.0, 12.0);
                _mutateMixState(() => _liveMasterDb = clamped);
                controller.setLiveNodeParameter('master', 'gain_db', clamped);
              },
              onChangeEnd: () {
                final endDb = _liveMasterDb ?? controller.masterVolumeDb;
                _mutateMixState(() => _liveMasterDb = null);
                controller.setMasterVolumeDb(endDb);
              },
              onReset: resetMaster,
            ),
          ),
          const SizedBox(height: 2.0),
          CompactTactileStripDbBadge(
            badgeKey: const Key('in_place_fader_db_badge_master'),
            volumeDb: effectiveMasterDb,
            studioTheme: studioTheme,
            onDoubleTap: resetMaster,
          ),
        ],
      ),
    );
  }

  Widget _buildMobileStripLabelBadge({
    required Key badgeKey,
    required String text,
    required Color textColor,
    Color? dotColor,
    double height = 18.0,
  }) => CompactTactileStripLabelBadge(
    key: badgeKey,
    text: text,
    textColor: textColor,
    dotColor: dotColor,
    height: height,
  );

  Widget _buildMobilePanPill({
    required String trackId,
    required double pan,
    required StudioThemeData studioTheme,
    required bool isLightMode,
  }) {
    void commitPan(double endPan) {
      _mutateMixState(() => _liveTrackPan.remove(trackId));
      controller.postIntent(
        StudioIntentSetTrackPan(
          trackId: controller.resolveTrackIdForDevice(trackId),
          pan: Pan(endPan.clamp(-1.0, 1.0)),
        ),
      );
    }

    final livePan = (_liveTrackPan[trackId] ?? pan).clamp(-1.0, 1.0);
    final pct = (livePan * 100.0).round();
    final panLabel = pct == 0 ? 'C' : (pct < 0 ? '${pct.abs()}L' : '${pct}R');
    final isOffCenter = pct != 0;
    final panAccent =
        isLightMode ? const Color(0xFF0F766E) : AppConstants.accentTeal;
    return GestureDetector(
      key: Key('mobile_mix_pan_$trackId'),
      behavior: HitTestBehavior.opaque,
      onDoubleTap: () {
        if (TactileLogFader.activeDefaultDoubleClickReset) commitPan(0.0);
      },
      onHorizontalDragStart: (_) => _liveTrackPan[trackId] = livePan,
      onHorizontalDragUpdate: (DragUpdateDetails d) {
        final next = ((_liveTrackPan[trackId] ?? livePan) +
                (d.primaryDelta ?? 0.0) / 48.0)
            .clamp(-1.0, 1.0);
        _mutateMixState(() => _liveTrackPan[trackId] = next);
        controller.setLiveNodeParameter(trackId, 'pan', next);
      },
      onHorizontalDragEnd: (_) {
        final endPan = _liveTrackPan[trackId];
        if (endPan != null) commitPan(endPan);
      },
      onHorizontalDragCancel:
          () => _mutateMixState(() => _liveTrackPan.remove(trackId)),
      child: ConstrainedBox(
        constraints: const BoxConstraints(
          minWidth: _CompactMixAndFxViewState._kMobileTouchFloor,
          minHeight: _CompactMixAndFxViewState._kMobileTouchFloor,
        ),
        child: Center(
          child: Container(
            width: 34.0,
            height: 24.0,
            alignment: Alignment.center,
            decoration: BoxDecoration(
              color:
                  isOffCenter
                      ? panAccent.withValues(alpha: 0.16)
                      : studioTheme.interactiveSurface,
              borderRadius: BorderRadius.circular(5.0),
            ),
            child: Text(
              panLabel,
              maxLines: 1,
              softWrap: false,
              style: _monoBadgeTextStyle(
                isOffCenter ? panAccent : studioTheme.secondaryText,
              ),
            ),
          ),
        ),
      ),
    );
  }

  Widget _buildMobileStripStatePill({
    required Key key,
    required String label,
    required bool isActive,
    required Color activeColor,
    required StudioThemeData studioTheme,
    required bool isLightMode,
    required VoidCallback onTap,
  }) {
    final resolvedBg =
        (isLightMode && activeColor.computeLuminance() > 0.35)
            ? Color.lerp(activeColor, const Color(0xFF0F172A), 0.45)!
            : activeColor;
    final fg =
        isActive
            ? (resolvedBg.computeLuminance() > 0.48
                ? Colors.black
                : Colors.white)
            : studioTheme.secondaryText;
    return GestureDetector(
      key: key,
      behavior: HitTestBehavior.opaque,
      onTap: onTap,
      child: ConstrainedBox(
        constraints: const BoxConstraints(
          minWidth: _CompactMixAndFxViewState._kMobileTouchFloor,
          minHeight: _CompactMixAndFxViewState._kMobileTouchFloor,
        ),
        child: Center(
          child: Container(
            width: 32.0,
            height: 24.0,
            alignment: Alignment.center,
            decoration: BoxDecoration(
              color: isActive ? resolvedBg : studioTheme.interactiveSurface,
              borderRadius: BorderRadius.circular(5.0),
            ),
            child: Text(label, style: _monoBadgeTextStyle(fg)),
          ),
        ),
      ),
    );
  }
}
