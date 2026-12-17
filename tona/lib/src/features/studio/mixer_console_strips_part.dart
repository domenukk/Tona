part of 'center_primary_workspace.dart';

final class _MixerStripDragPreviews {
  final Map<String, double> faderBaselineByTrack = <String, double>{};
  final Map<String, double> sendDbByKey = <String, double>{};
  final Map<String, double> sendBaselineByKey = <String, double>{};
  final Map<String, double> panByTrack = <String, double>{};
  final Map<String, double> panBaselineByTrack = <String, double>{};
  final Map<String, double> widthByTrack = <String, double>{};
  final ValueNotifier<int> tick = ValueNotifier<int>(0);
  void bump() => tick.value++;
}

final Expando<_MixerStripDragPreviews> _mixerDragPreviewsByState =
    Expando<_MixerStripDragPreviews>('mixerStripDragPreviews');

extension _CenterPrimaryWorkspaceMixerStripsPart
    on _CenterPrimaryWorkspaceState {
  _MixerStripDragPreviews get _mixerDragPreviews =>
      _mixerDragPreviewsByState[this] ??= _MixerStripDragPreviews();

  Future<void> _showAutomationContextMenu(
    BuildContext context,
    Offset globalPosition,
    String targetPath,
    String label,
  ) async {
    final overlay =
        Overlay.maybeOf(context)?.context.findRenderObject() as RenderBox?;
    if (overlay == null) {
      widget.controller.showAutomationLaneForTarget(targetPath);
      return;
    }
    final chosen = await showMenu<String>(
      context: context,
      position: RelativeRect.fromRect(
        Rect.fromLTWH(globalPosition.dx, globalPosition.dy, 1.0, 1.0),
        Offset.zero & overlay.size,
      ),
      items: <PopupMenuEntry<String>>[
        PopupMenuItem<String>(
          value: targetPath,
          height: 30.0,
          child: Text(
            'Show Automation Lane ($label)',
            style: const TextStyle(
              fontFamily: AppConstants.monoFontFamily,
              fontSize: 10.5,
              fontFeatures: <FontFeature>[FontFeature.tabularFigures()],
            ),
          ),
        ),
      ],
    );
    if (chosen != null) {
      widget.controller.showAutomationLaneForTarget(chosen);
    }
  }

  Widget _buildConsoleChannelStrip({
    required ArrangementTrackStrip strip,
    required int index,
    required StudioThemeData studioTheme,
    double width = 132.0,
  }) {
    final strips = widget.controller.arrangementTrackStrips;
    final effectiveSelectedId =
        widget.controller.selectedInstrumentId ??
        widget.controller.selectedArrangementTrackId ??
        (strips.isNotEmpty ? strips.first.trackId : null);
    final isSelected =
        effectiveSelectedId == strip.trackId ||
        widget.controller.isTrackMultiSelected(strip.trackId);
    final isFolderBus = widget.controller.isFolderBusTrack(strip.trackId);
    final isFolderCollapsed =
        isFolderBus && widget.controller.isFolderBusCollapsed(strip.trackId);
    final allDevs = widget.controller.devicesForTrack(strip.trackId);
    final rawSlots = allDevs.take(2).toList(growable: false);
    final totalSlotChars = rawSlots.fold<int>(
      0,
      (int sum, String s) => sum + s.length,
    );
    final isDenseStrip =
        allDevs.length > 2 ||
        (rawSlots.length >= 2 &&
            (width < 156.0 || totalSlotChars * 6.5 + 36.0 > width - 12.0));
    final slotLabels = <String>[
      for (final s in rawSlots)
        if (isDenseStrip &&
            (s.toLowerCase() == 'drummachine' || s.toLowerCase() == 'drum'))
          'Drum'
        else if (isDenseStrip && s.toLowerCase() == 'compressor')
          'Comp'
        else if (isDenseStrip && s.toLowerCase() == 'multibandcompressor')
          'MBComp'
        else if (isDenseStrip && s.toLowerCase().startsWith('poly'))
          'Poly'
        else if (isDenseStrip && s.toLowerCase() == 'transientshaper')
          'Trans'
        else if (isDenseStrip &&
            (s.toLowerCase() == 'stereowidener' ||
                s.toLowerCase() == 'widener'))
          'Widen'
        else if (isDenseStrip && s.toLowerCase() == 'spectralfreeze')
          'Freeze'
        else if (isDenseStrip && s.toLowerCase().contains('ping'))
          'PPDly'
        else if (isDenseStrip && s.toLowerCase() == 'convolutionreverb')
          'ConvRev'
        else if (isDenseStrip && s.toLowerCase().startsWith('wave'))
          'Wave'
        else if (isDenseStrip && s.toLowerCase() == 'tinepiano')
          'Tine'
        else if (isDenseStrip && s.toLowerCase() == 'reedpiano')
          'Reed'
        else if (isDenseStrip && s.toLowerCase() == 'fmsynth')
          'FM'
        else if (isDenseStrip && s.toLowerCase() == 'modalsynth')
          'Modal'
        else if (isDenseStrip && s.toLowerCase() == 'stereoimager')
          'Image'
        else if (isDenseStrip && allDevs.length > 2)
          switch (s.toLowerCase()) {
            final l when l.startsWith('tine') => 'Tine',
            final l when l.startsWith('reed') => 'Reed',
            final l when l.startsWith('chor') => 'Chor',
            final l when l.startsWith('phas') => 'Phas',
            final l when l.startsWith('rev') => 'Rev',
            final l when l.startsWith('ladd') => 'Ladr',
            final l when l.startsWith('gran') => 'Gran',
            final l when l.startsWith('del') => 'Dly',
            final l when l.startsWith('mono') => 'Mono',
            _ => s,
          }
        else
          s,
      if (allDevs.length > 2) '+${allDevs.length - 2}',
    ];

    final effectiveBarColor =
        (_isMixerLightTheme(studioTheme) &&
                strip.color.computeLuminance() > 0.45)
            ? Color.lerp(strip.color, const Color(0xFF0F172A), 0.35)!
            : strip.color;

    return Container(
      key: Key('mixer_channel_strip_${strip.trackId}'),
      width: width,
      decoration: BoxDecoration(
        color:
            isSelected
                ? studioTheme.interactiveSurface.withValues(alpha: 0.45)
                : Colors.transparent,
        borderRadius: BorderRadius.circular(5.0),
      ),
      padding: EdgeInsets.symmetric(
        horizontal: width < 126.0 ? 4.0 : 6.0,
        vertical: 6.0,
      ),
      child: Column(
        children: <Widget>[
          TonaZeroLatencyTap.ink(
            onTap: () {
              final hw = HardwareKeyboard.instance;
              final toggleMod = hw.isControlPressed || hw.isMetaPressed;
              final rangeMod = hw.isShiftPressed;
              widget.controller.handleTrackHeaderTapSelection(
                strip.trackId,
                toggleModifier: toggleMod,
                rangeModifier: rangeMod,
              );
            },
            onDoubleTap: () {
              if (strips.isNotEmpty) {
                widget.controller.selectInstrument(strips.first.trackId);
              }
            },
            borderRadius: BorderRadius.circular(5.0),
            child: Column(
              children: <Widget>[
                Container(
                  key: Key('mixer_strip_color_bar_${strip.trackId}'),
                  width: double.infinity,
                  height: 3.5,
                  decoration: BoxDecoration(
                    color: effectiveBarColor,
                    borderRadius: BorderRadius.circular(2.0),
                  ),
                ),
                const SizedBox(height: 3.0),
                Container(
                  key: Key('mixer_strip_title_badge_${strip.trackId}'),
                  height: 20.0,
                  padding: EdgeInsets.symmetric(
                    horizontal: strip.name.length >= 14 ? 1.0 : 5.0,
                  ),
                  decoration: _mixerTransparentDeco(),
                  child: Row(
                    mainAxisSize: MainAxisSize.min,
                    mainAxisAlignment: MainAxisAlignment.center,
                    children: <Widget>[
                      if (isFolderBus)
                        GestureDetector(
                          key: Key('mixer_folder_chevron_${strip.trackId}'),
                          behavior: HitTestBehavior.opaque,
                          onTap:
                              () => widget.controller.toggleFolderBusCollapsed(
                                strip.trackId,
                              ),
                          child: Padding(
                            padding: const EdgeInsets.only(right: 3.0),
                            child: TonaSvgIcon(
                              isFolderCollapsed
                                  ? TonaIcon.chevronRight
                                  : TonaIcon.chevronDown,
                              size: 11.0,
                              color: studioTheme.secondaryText,
                            ),
                          ),
                        ),
                      Flexible(
                        child: Text(
                          strip.name,
                          maxLines: 1,
                          overflow: TextOverflow.ellipsis,
                          style: TextStyle(
                            fontSize: 11.0,
                            height: 1.0,
                            fontWeight:
                                isSelected ? FontWeight.w700 : FontWeight.w600,
                            fontFeatures: const <FontFeature>[
                              FontFeature.tabularFigures(),
                            ],
                            color: studioTheme.primaryText,
                          ),
                        ),
                      ),
                    ],
                  ),
                ),
              ],
            ),
          ),
          const SizedBox(height: 4.0),
          TonaZeroLatencyTap.ink(
            onTap: () {
              widget.controller.selectInstrument(strip.trackId);
              widget.controller.selectWorkbenchTab(StudioWorkbenchTab.devices);
            },
            onDoubleTap: () {
              if (strips.isNotEmpty) {
                widget.controller.selectInstrument(strips.first.trackId);
              }
            },
            borderRadius: BorderRadius.circular(5.0),
            child: Container(
              key: Key('mixer_device_slots_${strip.trackId}'),
              height: 24.0,
              padding: const EdgeInsets.symmetric(horizontal: 4.0),
              decoration: BoxDecoration(
                color: studioTheme.interactiveSurface,
                borderRadius: BorderRadius.circular(5.0),
              ),
              child: Center(
                widthFactor: 1.0,
                child: Row(
                  mainAxisSize: MainAxisSize.min,
                  children: <Widget>[
                    if (slotLabels.isEmpty)
                      _buildMiniDevicePill(
                        '+',
                        studioTheme,
                        key: Key(
                          'mixer_device_slot_badge_${strip.trackId}_empty',
                        ),
                      )
                    else
                      for (
                        int sIdx = 0;
                        sIdx < slotLabels.length;
                        sIdx++
                      ) ...<Widget>[
                        if (sIdx > 0) SizedBox(width: isDenseStrip ? 1.0 : 2.0),
                        if (slotLabels[sIdx].startsWith('+'))
                          _buildMiniDevicePill(
                            slotLabels[sIdx],
                            studioTheme,
                            dense: isDenseStrip,
                            key: Key(
                              'mixer_device_slot_badge_${strip.trackId}_$sIdx',
                            ),
                          )
                        else
                          Flexible(
                            flex: slotLabels[sIdx].length.clamp(4, 10),
                            child: _buildMiniDevicePill(
                              slotLabels[sIdx],
                              studioTheme,
                              dense: isDenseStrip,
                              key: Key(
                                'mixer_device_slot_badge_${strip.trackId}_$sIdx',
                              ),
                            ),
                          ),
                      ],
                  ],
                ),
              ),
            ),
          ),
          const SizedBox(height: 5.0),
          _buildChannelOutputBusPill(strip, studioTheme, stripWidth: width),
          const SizedBox(height: 5.0),
          if (MediaQuery.sizeOf(context).height >= 640.0) ...<Widget>[
            Row(
              key: Key('mixer_sends_${strip.trackId}'),
              mainAxisAlignment: MainAxisAlignment.spaceAround,
              children: <Widget>[
                _buildMiniSendRotary(
                  strip.trackId,
                  0,
                  'A',
                  strip.sendADb,
                  AppConstants.accentLavender,
                  studioTheme,
                ),
                _buildMiniSendRotary(
                  strip.trackId,
                  1,
                  'B',
                  strip.sendBDb,
                  AppConstants.accentCyan,
                  studioTheme,
                ),
              ],
            ),
            const SizedBox(height: 4.0),
          ],
          _buildChannelPanPill(strip, studioTheme),
          const SizedBox(height: 4.0),
          _buildChannelPhaseAndWidthRow(strip, studioTheme),
          const SizedBox(height: 6.0),
          Row(
            mainAxisAlignment: MainAxisAlignment.center,
            children: <Widget>[
              _buildStateButton(
                key: Key('in_place_mute_${strip.trackId}'),
                label: 'M',
                isActive: strip.isMuted,
                activeColor: AppConstants.accentCoral,
                studioTheme: studioTheme,
                onTap:
                    () => widget.controller.toggleMuteSelectedTracksOrSingle(
                      strip.trackId,
                    ),
              ),
              const SizedBox(width: 4.0),
              _buildStateButton(
                key: Key('in_place_solo_${strip.trackId}'),
                label: 'S',
                isActive: strip.isSoloed,
                activeColor: AppConstants.accentAmber,
                studioTheme: studioTheme,
                onTap:
                    () => widget.controller.toggleSoloSelectedTracksOrSingle(
                      strip.trackId,
                    ),
              ),
              const SizedBox(width: 4.0),
              _buildStateButton(
                key: Key('in_place_arm_${strip.trackId}'),
                label: 'R',
                icon: TonaIcon.recordDot,
                isActive: strip.isArmed,
                activeColor: AppConstants.accentCoral,
                studioTheme: studioTheme,
                onTap: () => widget.controller.toggleTrackArm(strip.trackId),
              ),
            ],
          ),
          const SizedBox(height: 6.0),
          Expanded(
            child: KeyedSubtree(
              key: Key('in_place_fader_${strip.trackId}'),
              child: RepaintBoundary(
                key: Key('mixer_strip_meter_repaint_boundary_${strip.trackId}'),
                child: ValueListenableBuilder<RuntimeTelemetryFrame>(
                  valueListenable: widget.controller.telemetryNotifier,
                  child: _buildMixerDbScaleColumn(
                    studioTheme,
                    key: Key('mixer_db_scale_${strip.trackId}'),
                  ),
                  builder: (
                    BuildContext context,
                    RuntimeTelemetryFrame notifierTele,
                    Widget? cachedDbScale,
                  ) {
                    final tele =
                        (notifierTele.peakL > 0.0001 ||
                                notifierTele.peakR > 0.0001 ||
                                notifierTele.rmsL > 0.0001 ||
                                notifierTele.trackPeaks.isNotEmpty ||
                                notifierTele.compressorGrDb.isNotEmpty ||
                                notifierTele.currentBeat > 0.0)
                            ? notifierTele
                            : widget.controller.telemetry;
                    final anySoloed = widget.controller.arrangementTrackStrips
                        .any((ArrangementTrackStrip s) => s.isSoloed);
                    final isSoloSafeGroupOrReturn =
                        widget.controller.isFolderBusTrack(strip.trackId) ||
                        widget.controller.mixer.declaredBuses.contains(
                          strip.trackId,
                        ) ||
                        widget.controller.mixer.isInternalReturnBus(
                          strip.trackId,
                        );
                    final isEffectivelyAudible = widget.controller
                        .isTrackEffectivelyAudible(strip.trackId);
                    final peaks = resolveLiveMixerStripPeakLevels(
                      strip: strip,
                      anySoloed: anySoloed,
                      telemetry: tele,
                      isSoloSafeBus: isSoloSafeGroupOrReturn,
                      isEffectivelyAudible: isEffectivelyAudible,
                    );
                    _mixerPeakHold.recordLinearPeak(
                      strip.trackId,
                      peaks.$1,
                      peaks.$2,
                    );
                    final stripRms = _mixerPeakHold.recordBallisticRms(
                      strip.trackId,
                      peaks.$1,
                      peaks.$2,
                    );
                    final trackGrDb = resolveMixerCompressorGrDb(
                      tele,
                      strip.trackId,
                    );
                    final stripDbEntryCtrl = _mixerPeakHold
                        .dbEntryControllerFor(strip.trackId);
                    return Column(
                      children: <Widget>[
                        ValueListenableBuilder<int>(
                          valueListenable: _mixerPeakHold.tick,
                          builder:
                              (_, _, _) => _buildPeakHoldAndGrRow(
                                stripKey: strip.trackId,
                                peakHoldDb:
                                    _mixerPeakHold.peakDbById[strip.trackId] ??
                                    -60.0,
                                grDb: trackGrDb,
                                studioTheme: studioTheme,
                              ),
                        ),
                        const SizedBox(height: 2.0),
                        Expanded(
                          child: Row(
                            mainAxisAlignment: MainAxisAlignment.center,
                            crossAxisAlignment: CrossAxisAlignment.stretch,
                            children: <Widget>[
                              if (cachedDbScale != null) cachedDbScale,
                              ValueListenableBuilder<int>(
                                valueListenable: _mixerPeakHold.tick,
                                builder:
                                    (_, _, _) => TactileLogFader(
                                      key: Key(
                                        'mixer_tactile_log_fader_${strip.trackId}',
                                      ),
                                      label: strip.name,
                                      volumeDb: strip.volumeDb,
                                      peakLevelL: peaks.$1,
                                      peakLevelR: peaks.$2,
                                      rmsLevelL: stripRms.$1,
                                      rmsLevelR: stripRms.$2,
                                      clipLatched: _mixerPeakHold.isClipped(
                                        strip.trackId,
                                      ),
                                      onResetClipAndPeak: ({
                                        required bool altPressed,
                                      }) {
                                        if (altPressed) {
                                          _mixerPeakHold.resetAllPeaks();
                                        } else {
                                          _mixerPeakHold.resetPeak(
                                            strip.trackId,
                                          );
                                        }
                                      },
                                      onHoverInfoChanged:
                                          widget.controller.setHoverInfo,
                                      onRequestExternalDbEdit:
                                          stripDbEntryCtrl.startDirectEntry,
                                      height: 220.0,
                                      width: 48.0,
                                      accentColor: strip.color,
                                      showDbReadout: false,
                                      onChanged: (double db) {
                                        _mixerDragPreviews.faderBaselineByTrack
                                            .putIfAbsent(
                                              strip.trackId,
                                              () => strip.volumeDb,
                                            );
                                        widget.controller.updateTrackVolumeLive(
                                          strip.trackId,
                                          db,
                                        );
                                        widget.controller
                                            .recordLiveAutomationSample(
                                              '${strip.trackId}.gain',
                                              db,
                                            );
                                      },
                                      onChangeEnd: (double db) {
                                        final baseline =
                                            _mixerDragPreviews
                                                .faderBaselineByTrack
                                                .remove(strip.trackId) ??
                                            strip.volumeDb;
                                        final handledByAuto = widget.controller
                                            .commitLiveAutomationPass(
                                              targetPath:
                                                  '${strip.trackId}.gain',
                                              fallbackBaselineValue: baseline,
                                            );
                                        if (!handledByAuto) {
                                          widget.controller.updateTrackVolume(
                                            strip.trackId,
                                            db,
                                          );
                                        }
                                      },
                                    ),
                              ),
                            ],
                          ),
                        ),
                      ],
                    );
                  },
                ),
              ),
            ),
          ),
          const SizedBox(height: 3.0),
          _buildCleanDbReadoutBadge(
            key: Key('mixer_fader_db_badge_${strip.trackId}'),
            db: strip.volumeDb,
            studioTheme: studioTheme,
            entryController: _mixerPeakHold.dbEntryControllerFor(strip.trackId),
            onSubmittedDb: (double nextDb) {
              widget.controller.updateTrackVolumeLive(strip.trackId, nextDb);
              widget.controller.updateTrackVolume(strip.trackId, nextDb);
            },
            onDoubleTap: () {
              widget.controller.updateTrackVolumeLive(strip.trackId, 0.0);
              widget.controller.updateTrackVolume(strip.trackId, 0.0);
            },
          ),
        ],
      ),
    );
  }

  Color _readableMixerColor(Color c, StudioThemeData studioTheme) =>
      (_isMixerLightTheme(studioTheme) && c.computeLuminance() > 0.20)
          ? Color.lerp(c, const Color(0xFF0F172A), 0.62)!
          : c;

  Widget _buildCleanDbReadoutBadge({
    required Key key,
    required double db,
    required StudioThemeData studioTheme,
    required ValueChanged<double> onSubmittedDb,
    TactileLogFaderEntryController? entryController,
    VoidCallback? onDoubleTap,
    double maxDb = 6.0,
  }) {
    return TactileInlineDbBadge(
      badgeKey: key,
      volumeDb: db,
      studioTheme: studioTheme,
      maxDb: maxDb,
      entryController: entryController,
      onSubmittedDb: onSubmittedDb,
      onDoubleTapReset: onDoubleTap,
      width: 58.0,
      height: 16.0,
      letterSpacing: -0.2,
    );
  }

  Widget _buildMiniDevicePill(
    String label,
    StudioThemeData studioTheme, {
    Key? key,
    bool dense = false,
  }) => _mixerClearBadge(
    key: key,
    height: 18.0,
    padding: EdgeInsets.symmetric(horizontal: dense ? 1.5 : 2.5),
    child: Text(
      label,
      maxLines: 1,
      overflow: TextOverflow.clip,
      style: _mixerMonoStyle(
        studioTheme.secondaryText,
        letterSpacing: dense ? -0.35 : 0.0,
      ),
    ),
  );

  Widget _buildMiniSendRotary(
    String trackId,
    int sendIndex,
    String label,
    double db,
    Color color,
    StudioThemeData studioTheme,
  ) {
    final sendKey = '${label.toLowerCase()}_$trackId';
    final previews = _mixerDragPreviews;
    final sendSlot = SendBusSlot.fromIndex(sendIndex) ?? SendBusSlot.sendA;
    final sendParamName = sendSlot.levelDbParam;
    final sendTarget = '$trackId.$sendParamName';
    return ValueListenableBuilder<int>(
      valueListenable: previews.tick,
      builder: (BuildContext context, _, _) {
        final effectiveDb = previews.sendDbByKey[sendKey] ?? db;
        final norm = ((effectiveDb + 48.0) / 48.0).clamp(0.0, 1.0);
        final isActive = effectiveDb > -47.5;
        final dialColor = _readableMixerColor(color, studioTheme);
        final isPre = widget.controller.mixer.isSendPreFader(
          trackId,
          sendIndex,
        );
        return SizedBox(
          width: 42.0,
          child: Column(
            children: <Widget>[
              MouseRegion(
                cursor: SystemMouseCursors.resizeUpDown,
                child: GestureDetector(
                  key: Key('mixer_send_$sendKey'),
                  behavior: HitTestBehavior.opaque,
                  onSecondaryTapUp:
                      (TapUpDetails d) => _showAutomationContextMenu(
                        context,
                        d.globalPosition,
                        sendTarget,
                        '$trackId Send $label',
                      ),
                  onDoubleTap: () {
                    _sendPointerDownPos.remove(sendKey);
                    previews.sendDbByKey.remove(sendKey);
                    previews.bump();
                    widget.controller.setTrackSend(trackId, sendIndex, -60.0);
                  },
                  onVerticalDragStart: (_) {
                    _sendPointerDownPos.remove(sendKey);
                    previews.sendBaselineByKey[sendKey] = db;
                    previews.sendDbByKey[sendKey] = effectiveDb;
                  },
                  onVerticalDragUpdate: (DragUpdateDetails d) {
                    _sendPointerDownPos.remove(sendKey);
                    final cur = previews.sendDbByKey[sendKey] ?? effectiveDb;
                    final delta = d.primaryDelta ?? 0.0;
                    final scale =
                        HardwareKeyboard.instance.isShiftPressed ? 0.06 : 0.4;
                    final nextDb = (cur - delta * scale).clamp(-60.0, 6.0);
                    previews.sendDbByKey[sendKey] = nextDb;
                    previews.bump();
                    widget.controller.setLiveNodeParameter(
                      trackId,
                      sendParamName,
                      nextDb,
                    );
                    widget.controller.recordLiveAutomationSample(
                      sendTarget,
                      nextDb,
                    );
                  },
                  onVerticalDragEnd: (_) {
                    final committed = previews.sendDbByKey.remove(sendKey);
                    final baseline =
                        previews.sendBaselineByKey.remove(sendKey) ?? db;
                    previews.bump();
                    if (committed != null) {
                      final handledByAuto = widget.controller
                          .commitLiveAutomationPass(
                            targetPath: sendTarget,
                            fallbackBaselineValue: baseline,
                          );
                      if (!handledByAuto) {
                        widget.controller.setTrackSend(
                          trackId,
                          sendIndex,
                          committed,
                        );
                      }
                    }
                  },
                  onVerticalDragCancel: () {
                    previews.sendDbByKey.remove(sendKey);
                    previews.sendBaselineByKey.remove(sendKey);
                    previews.bump();
                  },
                  child: Column(
                    children: <Widget>[
                      _mixerClearBadge(
                        key: Key(
                          'mixer_send_badge_${label.toLowerCase()}_$trackId',
                        ),
                        height: 15.0,
                        padding: const EdgeInsets.symmetric(horizontal: 2.0),
                        child: Text(
                          isActive ? '$label ${effectiveDb.round()}' : label,
                          maxLines: 1,
                          softWrap: false,
                          style: _mixerMonoStyle(
                            isActive ? dialColor : studioTheme.secondaryText,
                          ),
                        ),
                      ),
                      const SizedBox(height: 2.0),
                      Container(
                        key: Key(
                          'mixer_send_dial_${label.toLowerCase()}_$trackId',
                        ),
                        width: 18.0,
                        height: 18.0,
                        decoration: BoxDecoration(
                          shape: BoxShape.circle,
                          color:
                              isActive
                                  ? dialColor.withValues(
                                    alpha:
                                        _isMixerLightTheme(studioTheme)
                                            ? 0.16
                                            : 0.22,
                                  )
                                  : studioTheme.interactiveSurface,
                          border:
                              isActive
                                  ? Border.all(
                                    color: dialColor.withValues(alpha: 0.95),
                                    width: 0.8,
                                  )
                                  : null,
                        ),
                        alignment: Alignment(
                          (norm - 0.5) * 1.1,
                          (0.5 - norm) * 1.1,
                        ),
                        child: Container(
                          width: 3.5,
                          height: 3.5,
                          decoration: BoxDecoration(
                            shape: BoxShape.circle,
                            color:
                                isActive
                                    ? dialColor
                                    : studioTheme.secondaryText,
                          ),
                        ),
                      ),
                    ],
                  ),
                ),
              ),
              const SizedBox(height: 2.0),
              InkWell(
                key: Key('mixer_send_pre_${label.toLowerCase()}_$trackId'),
                borderRadius: BorderRadius.circular(5.0),
                onTap: () {
                  widget.controller.setLiveNodeParameter(
                    trackId,
                    sendSlot.preFaderParam,
                    !isPre
                        ? StudioParamBounds.maxUnit
                        : StudioParamBounds.minUnit,
                  );
                  widget.controller.mixer.toggleSendPreFader(
                    trackId,
                    sendIndex,
                  );
                },
                child: Container(
                  height: 20.0,
                  constraints: const BoxConstraints(minWidth: 28.0),
                  padding: const EdgeInsets.symmetric(horizontal: 4.0),
                  decoration: BoxDecoration(
                    color:
                        isPre
                            ? dialColor.withValues(alpha: 0.18)
                            : studioTheme.interactiveSurface,
                    borderRadius: BorderRadius.circular(5.0),
                  ),
                  alignment: Alignment.center,
                  child: Text(
                    isPre ? 'PRE' : 'PST',
                    style: _mixerMonoStyle(
                      isPre ? dialColor : studioTheme.secondaryText,
                      fontWeight: FontWeight.w600,
                    ),
                  ),
                ),
              ),
            ],
          ),
        );
      },
    );
  }

  Widget _buildStateButton({
    required Key key,
    required String label,
    required bool isActive,
    required Color activeColor,
    required StudioThemeData studioTheme,
    required VoidCallback onTap,
    TonaIcon? icon,
  }) {
    final isLight = _isMixerLightTheme(studioTheme);
    final effectiveActive =
        (isLight && activeColor.computeLuminance() > 0.25)
            ? Color.lerp(activeColor, const Color(0xFF0F172A), 0.42)!
            : activeColor;
    final activeFg =
        effectiveActive.computeLuminance() < 0.38 ? Colors.white : Colors.black;
    final fg = isActive ? activeFg : studioTheme.secondaryText;
    return InkWell(
      key: key,
      onTap: onTap,
      borderRadius: BorderRadius.circular(5.0),
      child: Container(
        width: 24.0,
        height: 24.0,
        alignment: Alignment.center,
        decoration: BoxDecoration(
          color: isActive ? effectiveActive : studioTheme.interactiveSurface,
          borderRadius: BorderRadius.circular(5.0),
        ),
        child:
            icon != null
                ? TonaSvgIcon(icon, size: 11.0, color: fg)
                : Text(
                  label,
                  style: _mixerMonoStyle(fg, fontWeight: FontWeight.w800),
                ),
      ),
    );
  }

  ArrangementTrackStrip _liveStrip(ArrangementTrackStrip fallback) =>
      widget.controller.arrangementTrackStrips
          .where((ArrangementTrackStrip s) => s.trackId == fallback.trackId)
          .firstOrNull ??
      fallback;

  void _nudgeStripPanLive(ArrangementTrackStrip strip, double signedDelta) {
    final previews = _mixerDragPreviews;
    previews.panBaselineByTrack.putIfAbsent(
      strip.trackId,
      () => _liveStrip(strip).pan,
    );
    final cur = previews.panByTrack[strip.trackId] ?? _liveStrip(strip).pan;
    final div = HardwareKeyboard.instance.isShiftPressed ? 500.0 : 50.0;
    final next = (cur + signedDelta / div).clamp(-1.0, 1.0);
    previews.panByTrack[strip.trackId] = next;
    previews.bump();
    widget.controller.updateTrackPanLive(strip.trackId, next);
    widget.controller.recordLiveAutomationSample('${strip.trackId}.pan', next);
  }

  void _commitStripPanDrag(ArrangementTrackStrip strip) {
    final previews = _mixerDragPreviews;
    final committed = previews.panByTrack.remove(strip.trackId);
    final baseline =
        previews.panBaselineByTrack.remove(strip.trackId) ??
        _liveStrip(strip).pan;
    previews.bump();
    if (committed != null) {
      final handledByAuto = widget.controller.commitLiveAutomationPass(
        targetPath: '${strip.trackId}.pan',
        fallbackBaselineValue: baseline,
      );
      if (!handledByAuto) {
        widget.controller.updateTrackPan(strip.trackId, committed);
      }
    }
  }

  Widget _buildChannelOutputBusPill(
    ArrangementTrackStrip strip,
    StudioThemeData studioTheme, {
    double stripWidth = 132.0,
  }) {
    final isCompactBusStrip = stripWidth < 112.0;
    final currentBus = _liveStrip(strip).outputBus;
    final routedTonaBus = widget.controller.mixer.trackBusTarget(strip.trackId);
    final declaredBuses = widget.controller.mixer.declaredBuses;
    final isRouted =
        routedTonaBus != null || currentBus != HardwareOutputBus.master1_2;
    final busAccent = _readableMixerColor(
      routedTonaBus != null
          ? AppConstants.accentCyan
          : (currentBus == HardwareOutputBus.cue3_4
              ? AppConstants.accentLavender
              : AppConstants.accentAmber),
      studioTheme,
    );
    final fg = isRouted ? busAccent : studioTheme.secondaryText;
    final displayLabel =
        routedTonaBus != null
            ? ((isCompactBusStrip && routedTonaBus.length > 5)
                ? routedTonaBus
                : 'Bus: $routedTonaBus')
            : (isCompactBusStrip ? currentBus.compactLabel : currentBus.label);
    return Row(
      mainAxisSize: MainAxisSize.min,
      mainAxisAlignment: MainAxisAlignment.center,
      children: <Widget>[
        Flexible(
          child: Tooltip(
            message: 'Tap to cycle hardware output (${currentBus.label})',
            waitDuration: const Duration(milliseconds: 350),
            child: InkWell(
              key: Key('in_place_output_bus_${strip.trackId}'),
              borderRadius: BorderRadius.circular(5.0),
              onTap: () {
                if (routedTonaBus != null) {
                  widget.controller.mixer.routeTrackToBus(strip.trackId, null);
                }
                widget.controller.updateTrackOutputBus(
                  strip.trackId,
                  _liveStrip(strip).outputBus.nextBus,
                );
              },
              child: Container(
                height: 24.0,
                padding: EdgeInsets.symmetric(
                  horizontal: isCompactBusStrip ? 2.5 : 3.0,
                ),
                decoration: BoxDecoration(
                  color:
                      isRouted
                          ? busAccent.withValues(alpha: 0.14)
                          : studioTheme.interactiveSurface,
                  borderRadius: BorderRadius.circular(5.0),
                ),
                child: _mixerClearBadge(
                  key: Key('mixer_output_bus_badge_${strip.trackId}'),
                  height: 20.0,
                  padding: EdgeInsets.zero,
                  child: Text(
                    displayLabel,
                    maxLines: 1,
                    softWrap: false,
                    overflow: TextOverflow.clip,
                    style: _mixerMonoStyle(
                      fg,
                      fontWeight: FontWeight.w600,
                      letterSpacing: displayLabel.length >= 10 ? -0.25 : 0.0,
                    ),
                  ),
                ),
              ),
            ),
          ),
        ),
        const SizedBox(width: 2.0),
        PopupMenuButton<String>(
          key: Key('mixer_bus_route_menu_${strip.trackId}'),
          tooltip: 'Route track output to Bus() or Master',
          padding: EdgeInsets.zero,
          color: studioTheme.surface,
          shape: RoundedRectangleBorder(
            borderRadius: BorderRadius.circular(5.0),
            side: BorderSide(color: studioTheme.divider, width: 0.8),
          ),
          onSelected: (String choice) {
            if (choice == '__new_bus__') {
              final nextBusName = 'bus_${declaredBuses.length + 1}';
              widget.controller.mixer.routeTrackToBus(
                strip.trackId,
                nextBusName,
              );
            } else if (choice == '__master__') {
              widget.controller.mixer.routeTrackToBus(strip.trackId, null);
            } else {
              widget.controller.mixer.routeTrackToBus(strip.trackId, choice);
            }
          },
          itemBuilder:
              (BuildContext context) => <PopupMenuEntry<String>>[
                PopupMenuItem<String>(
                  value: '__master__',
                  height: 28.0,
                  child: Text(
                    'Master',
                    style: _mixerMonoStyle(
                      routedTonaBus == null
                          ? studioTheme.primaryText
                          : studioTheme.secondaryText,
                    ),
                  ),
                ),
                for (final String bus in declaredBuses)
                  PopupMenuItem<String>(
                    value: bus,
                    height: 28.0,
                    child: Text(
                      'Bus: $bus',
                      style: _mixerMonoStyle(
                        routedTonaBus == bus
                            ? busAccent
                            : studioTheme.primaryText,
                      ),
                    ),
                  ),
                PopupMenuItem<String>(
                  value: '__new_bus__',
                  height: 28.0,
                  child: Text(
                    '+ Bus',
                    style: _mixerMonoStyle(
                      _readableMixerColor(AppConstants.accentCyan, studioTheme),
                    ),
                  ),
                ),
              ],
          child: Container(
            width: isCompactBusStrip ? 20.0 : 24.0,
            height: 24.0,
            alignment: Alignment.center,
            decoration: BoxDecoration(
              color: studioTheme.interactiveSurface,
              borderRadius: BorderRadius.circular(5.0),
            ),
            child: TonaSvgIcon(TonaIcon.chevronDown, size: 11.0, color: fg),
          ),
        ),
      ],
    );
  }
}
