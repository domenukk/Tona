part of 'live_scene_clip_launcher_grid.dart';

/// Compacts step-array pattern labels (`[_ _ _ _ X _ _ _ ...]`) into clean single-line
/// summaries without regular expressions, collapsing long rest/whitespace runs so cells never
/// chop mid-bracket (e.g. `[     X`) (`M40.8h`).
String compactLiveLauncherPatternSummary(String raw) {
  final trimmed = raw.trim();
  if (trimmed.isEmpty) return trimmed;
  if (!trimmed.startsWith('[')) return trimmed;
  final hasClosing = trimmed.endsWith(']');
  final inner =
      hasClosing
          ? trimmed.substring(1, trimmed.length - 1).trim()
          : trimmed.substring(1).trim();
  if (inner.isEmpty) return '[_]';
  final rawTokens = <String>[];
  final sb = StringBuffer();
  for (int i = 0; i < inner.length; i++) {
    final cu = inner.codeUnitAt(i);
    if (cu == 0x20 || cu == 0x09 || cu == 0x0A || cu == 0x0D) {
      if (sb.isNotEmpty) {
        rawTokens.add(sb.toString());
        sb.clear();
      }
    } else {
      sb.writeCharCode(cu);
    }
  }
  if (sb.isNotEmpty) rawTokens.add(sb.toString());
  if (rawTokens.isEmpty) return '[_]';

  bool isRestToken(String t) => t == '_' || t == '-' || t == '.';

  final collapsed = <String>[];
  int i = 0;
  while (i < rawTokens.length) {
    final tok = rawTokens[i];
    if (isRestToken(tok)) {
      int run = 1;
      while (i + run < rawTokens.length && isRestToken(rawTokens[i + run])) {
        run++;
      }
      collapsed.add('_');
      i += run;
    } else {
      collapsed.add(tok);
      i++;
    }
  }
  return '[${collapsed.join(' ')}]';
}

extension _LiveSceneClipLauncherGridCellsPart
    on _LiveSceneClipLauncherGridState {
  Widget _buildSceneRow({
    required int sceneIndex,
    required SectionLens section,
    required List<ArrangementTrackStrip> strips,
    required String? activeSectionName,
    required LiveSlice? liveSlice,
    required ParsedLiveBlock parsedLive,
    required StudioThemeData theme,
    double sceneColW = 140.0,
    double trackColW = 150.0,
    double rightColW = 316.0,
  }) {
    final cleanSectionName = section.name.replaceFirst('#', '').trim();
    final cleanActiveSec =
        activeSectionName?.replaceFirst('#', '').trim().toLowerCase();
    final isPlaying =
        cleanActiveSec != null &&
        cleanActiveSec.isNotEmpty &&
        cleanSectionName.toLowerCase() == cleanActiveSec;
    final isQueued = !isPlaying && _queuedSceneIndex == sceneIndex;

    final sliceAction =
        liveSlice != null && sceneIndex < liveSlice.scenes.length
            ? liveSlice.scenes[sceneIndex].action
            : null;
    final vmAction = widget.controller.live.sceneFollowActions[sceneIndex];
    final parsedAction = parsedLive.getActionForSection(section.name);

    final followBadgeText =
        (sliceAction != null && sliceAction.isNotEmpty)
            ? sliceAction
            : ((vmAction != null && vmAction.isNotEmpty)
                ? vmAction
                : (parsedAction?.badgeText ?? ''));

    final isLightMode =
        theme.mode == StudioThemeMode.abletonLight ||
        theme.background.computeLuminance() > 0.45;
    final activeGreen =
        isLightMode ? const Color(0xFF047857) : AppConstants.statusGreen;
    final activeAmber =
        isLightMode ? const Color(0xFF92400E) : AppConstants.accentAmber;

    return Padding(
      padding: const EdgeInsets.symmetric(vertical: 3.0),
      child: Row(
        mainAxisSize: MainAxisSize.min,
        children: <Widget>[
          SizedBox(
            width: sceneColW,
            child: InkWell(
              key: Key('live_scene_header_btn_$sceneIndex'),
              onTap:
                  () => _handleZeroLatencyTap(
                    'scene_hdr_$sceneIndex',
                    onSingleTap:
                        () => _handleSceneLaunch(sceneIndex, section.name),
                    onDoubleTap:
                        () => _handleSceneLaunch(
                          sceneIndex,
                          section.name,
                          immediate: true,
                        ),
                  ),
              borderRadius: BorderRadius.circular(5.0),
              child: Container(
                key: Key('live_scene_header_card_$sceneIndex'),
                height: 36.0,
                padding: const EdgeInsets.symmetric(horizontal: 6.0),
                decoration: BoxDecoration(
                  color:
                      isPlaying
                          ? activeGreen.withValues(alpha: 0.14)
                          : theme.card,
                  borderRadius: BorderRadius.circular(5.0),
                  border:
                      isPlaying
                          ? Border.all(color: activeGreen, width: 0.8)
                          : null,
                ),
                child: Row(
                  children: <Widget>[
                    Container(
                      key: Key('live_scene_accent_bar_$sceneIndex'),
                      width: 4.0,
                      height: 22.0,
                      decoration: BoxDecoration(
                        color: isPlaying ? activeGreen : theme.divider,
                        borderRadius: BorderRadius.circular(2.0),
                      ),
                    ),
                    const SizedBox(width: 6.0),
                    Expanded(
                      child: Column(
                        crossAxisAlignment: CrossAxisAlignment.start,
                        mainAxisAlignment: MainAxisAlignment.center,
                        mainAxisSize: MainAxisSize.min,
                        children: <Widget>[
                          Container(
                            key: Key('live_scene_name_badge_$sceneIndex'),
                            height: 15.0,
                            padding: EdgeInsets.symmetric(
                              horizontal: sceneColW < 115.0 ? 2.0 : 4.5,
                            ),
                            decoration: BoxDecoration(
                              color: Colors.transparent,
                              borderRadius: BorderRadius.circular(5.0),
                              border: Border.all(
                                color: Colors.transparent,
                                width: 0.8,
                              ),
                            ),
                            child: Center(
                              widthFactor: 1.0,
                              child: Text(
                                '#${_formatLauncherSceneRowName(cleanSectionName, sceneColW)}',
                                maxLines: 1,
                                overflow: TextOverflow.ellipsis,
                                style: TextStyle(
                                  fontFamily: AppConstants.monoFontFamily,
                                  fontSize: 10.0,
                                  height: 1.0,
                                  letterSpacing:
                                      (sceneColW < 115.0 &&
                                              cleanSectionName.length >= 9)
                                          ? -0.55
                                          : 0.0,
                                  fontWeight: FontWeight.w700,
                                  color:
                                      isPlaying
                                          ? activeGreen
                                          : theme.primaryText,
                                  fontFeatures: const <FontFeature>[
                                    FontFeature.tabularFigures(),
                                  ],
                                ),
                              ),
                            ),
                          ),
                          const SizedBox(height: 1.5),
                          GestureDetector(
                            behavior: HitTestBehavior.opaque,
                            onTap:
                                () => _handleZeroLatencyTap(
                                  'scene_bars_$sceneIndex',
                                  onSingleTap:
                                      () => _handleSceneLaunch(
                                        sceneIndex,
                                        section.name,
                                      ),
                                  onDoubleTap:
                                      () => widget.controller.setLoopRegion(
                                        section.startBeat,
                                        section.durationBeats,
                                      ),
                                ),
                            child: Container(
                              key: Key('live_scene_bars_badge_$sceneIndex'),
                              height: 14.0,
                              padding: const EdgeInsets.symmetric(
                                horizontal: 4.5,
                              ),
                              decoration: BoxDecoration(
                                color: Colors.transparent,
                                borderRadius: BorderRadius.circular(5.0),
                                border: Border.all(
                                  color: Colors.transparent,
                                  width: 0.8,
                                ),
                              ),
                              child: Center(
                                widthFactor: 1.0,
                                child: Text(
                                  '${(section.durationBeats / _beatsPerBar).round()} bars',
                                  maxLines: 1,
                                  overflow: TextOverflow.clip,
                                  style: TextStyle(
                                    fontFamily: AppConstants.monoFontFamily,
                                    fontSize: 10.0,
                                    height: 1.0,
                                    color: theme.secondaryText,
                                    fontFeatures: const <FontFeature>[
                                      FontFeature.tabularFigures(),
                                    ],
                                  ),
                                ),
                              ),
                            ),
                          ),
                        ],
                      ),
                    ),
                  ],
                ),
              ),
            ),
          ),
          for (final strip in strips)
            _buildClipSlotCell(
              sceneIndex: sceneIndex,
              section: section,
              strip: strip,
              isPlaying: isPlaying,
              isQueued: isQueued,
              liveSlice: liveSlice,
              theme: theme,
              trackColW: trackColW,
            ),
          SizedBox(
            width: rightColW,
            child: Padding(
              padding: const EdgeInsets.only(left: 8.0),
              child: Row(
                mainAxisAlignment: MainAxisAlignment.spaceBetween,
                children: <Widget>[
                  Flexible(
                    child: InkWell(
                      key: Key('live_scene_launch_btn_$sceneIndex'),
                      onTap:
                          () => _handleZeroLatencyTap(
                            'scene_launch_$sceneIndex',
                            onSingleTap:
                                () => _handleSceneLaunch(
                                  sceneIndex,
                                  section.name,
                                ),
                            onDoubleTap:
                                () => _handleSceneLaunch(
                                  sceneIndex,
                                  section.name,
                                  immediate: true,
                                ),
                          ),
                      borderRadius: BorderRadius.circular(5.0),
                      child: Container(
                        key: Key('session_scene_launch_$sceneIndex'),
                        height: 28.0,
                        padding: const EdgeInsets.symmetric(horizontal: 6.0),
                        decoration: BoxDecoration(
                          color:
                              isPlaying
                                  ? activeGreen.withValues(alpha: 0.22)
                                  : (isQueued
                                      ? activeAmber.withValues(alpha: 0.22)
                                      : theme.card),
                          borderRadius: BorderRadius.circular(5.0),
                          border:
                              isPlaying
                                  ? Border.all(color: activeGreen, width: 0.8)
                                  : (isQueued
                                      ? Border.all(
                                        color: activeAmber,
                                        width: 0.8,
                                      )
                                      : null),
                        ),
                        child: Center(
                          widthFactor: 1.0,
                          child: Row(
                            mainAxisSize: MainAxisSize.min,
                            children: <Widget>[
                              TonaSvgIcon(
                                TonaIcon.play,
                                size: 14.0,
                                color:
                                    isPlaying
                                        ? activeGreen
                                        : (isQueued
                                            ? activeAmber
                                            : theme.secondaryText),
                              ),
                              const SizedBox(width: 4.0),
                              Flexible(
                                child: Container(
                                  key: Key(
                                    'live_scene_launch_badge_$sceneIndex',
                                  ),
                                  height: 18.0,
                                  padding: const EdgeInsets.symmetric(
                                    horizontal: 5.0,
                                  ),
                                  decoration: BoxDecoration(
                                    color: Colors.transparent,
                                    borderRadius: BorderRadius.circular(5.0),
                                    border: Border.all(
                                      color: Colors.transparent,
                                      width: 0.8,
                                    ),
                                  ),
                                  child: Center(
                                    widthFactor: 1.0,
                                    child: Text(
                                      rightColW < 170.0
                                          ? 'Launch'
                                          : ((followBadgeText.isNotEmpty ||
                                                  rightColW < 220.0 ||
                                                  (rightColW < 290.0 &&
                                                      cleanSectionName.length >=
                                                          8))
                                              ? '#$cleanSectionName'
                                              : 'Launch #$cleanSectionName'),
                                      key: Key(
                                        'live_scene_launch_label_$sceneIndex',
                                      ),
                                      maxLines: 1,
                                      overflow: TextOverflow.ellipsis,
                                      style: TextStyle(
                                        fontFamily: AppConstants.monoFontFamily,
                                        fontSize: 10.0,
                                        height: 1.0,
                                        letterSpacing:
                                            cleanSectionName.length > 12
                                                ? -0.40
                                                : 0.0,
                                        fontWeight: FontWeight.w700,
                                        color:
                                            isPlaying
                                                ? activeGreen
                                                : (isQueued
                                                    ? activeAmber
                                                    : theme.primaryText),
                                        fontFeatures: const <FontFeature>[
                                          FontFeature.tabularFigures(),
                                        ],
                                      ),
                                    ),
                                  ),
                                ),
                              ),
                            ],
                          ),
                        ),
                      ),
                    ),
                  ),
                  const SizedBox(width: 6.0),
                  if (followBadgeText.isNotEmpty) ...<Widget>[
                    Expanded(
                      child: Align(
                        alignment: Alignment.centerLeft,
                        child: GestureDetector(
                          key: Key('scene_follow_action_btn_$sceneIndex'),
                          behavior: HitTestBehavior.opaque,
                          onTap:
                              () => _handleZeroLatencyTap(
                                'follow_action_$sceneIndex',
                                onSingleTap: () {
                                  final current =
                                      LiveSceneFollowActionPreset.tryFromLabel(
                                        followBadgeText,
                                      );
                                  final next =
                                      current?.nextPreset ??
                                      LiveSceneFollowActionPreset.next;
                                  widget.controller.setSceneFollowAction(
                                    sceneIndex,
                                    next.label,
                                  );
                                },
                                onDoubleTap:
                                    () =>
                                        widget.controller.setSceneFollowAction(
                                          sceneIndex,
                                          LiveSceneFollowActionPreset
                                              .next
                                              .label,
                                        ),
                              ),
                          child: Container(
                            key: Key('scene_follow_action_badge_$sceneIndex'),
                            height: 28.0,
                            padding: const EdgeInsets.symmetric(
                              horizontal: 5.0,
                            ),
                            decoration: BoxDecoration(
                              color: Colors.transparent,
                              borderRadius: BorderRadius.circular(5.0),
                              border: Border.all(
                                color: Colors.transparent,
                                width: 0.8,
                              ),
                            ),
                            child: Center(
                              widthFactor: 1.0,
                              child: Row(
                                mainAxisSize: MainAxisSize.min,
                                children: <Widget>[
                                  TonaSvgIcon(
                                    TonaIcon.subdirectoryArrowRight,
                                    size: 10.0,
                                    color: activeAmber,
                                  ),
                                  const SizedBox(width: 3.0),
                                  Flexible(
                                    child: Text(
                                      followBadgeText,
                                      maxLines: 1,
                                      overflow: TextOverflow.ellipsis,
                                      style: TextStyle(
                                        fontFamily: AppConstants.monoFontFamily,
                                        fontSize: 10.0,
                                        letterSpacing:
                                            followBadgeText.length >= 13
                                                ? -0.35
                                                : 0.0,
                                        fontWeight: FontWeight.w700,
                                        color: activeAmber,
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
                      ),
                    ),
                    const SizedBox(width: 6.0),
                  ],
                  Builder(
                    builder: (BuildContext context) {
                      final isMorphActive = _morphingSceneIndex == sceneIndex;
                      final activeLavender =
                          isLightMode
                              ? const Color(0xFF6D28D9)
                              : AppConstants.accentLavender;
                      return Tooltip(
                        message: 'Morph to #$cleanSectionName',
                        child: InkWell(
                          key: Key('session_scene_morph_$sceneIndex'),
                          onTap:
                              () => _handleZeroLatencyTap(
                                'scene_morph_$sceneIndex',
                                onSingleTap: () {
                                  _mutateState(
                                    () => _morphingSceneIndex = sceneIndex,
                                  );
                                  widget.controller.morphToSection(
                                    section.name,
                                    quantizedBeats: _quantization.beatsForMeter(
                                      _beatsPerBar,
                                    ),
                                  );
                                },
                                onDoubleTap: () {
                                  _mutateState(
                                    () => _morphingSceneIndex = sceneIndex,
                                  );
                                  widget.controller.morphToSection(
                                    section.name,
                                    quantizedBeats: 0.0,
                                  );
                                },
                              ),
                          borderRadius: BorderRadius.circular(5.0),
                          child: Container(
                            key: Key('scene_morph_btn_$sceneIndex'),
                            height: 28.0,
                            padding: const EdgeInsets.symmetric(
                              horizontal: 7.0,
                            ),
                            decoration: BoxDecoration(
                              color:
                                  isMorphActive
                                      ? activeLavender.withValues(
                                        alpha: isLightMode ? 0.16 : 0.20,
                                      )
                                      : theme.card,
                              borderRadius: BorderRadius.circular(5.0),
                              border:
                                  isMorphActive
                                      ? Border.all(
                                        color: activeLavender,
                                        width: 0.8,
                                      )
                                      : null,
                            ),
                            child: Center(
                              widthFactor: 1.0,
                              child: Row(
                                mainAxisSize: MainAxisSize.min,
                                children: <Widget>[
                                  TonaSvgIcon(
                                    TonaIcon.waveMorph,
                                    size: 11.5,
                                    color:
                                        isMorphActive
                                            ? activeLavender
                                            : theme.secondaryText,
                                  ),
                                  const SizedBox(width: 3.5),
                                  Text(
                                    'Morph',
                                    style: TextStyle(
                                      fontFamily: AppConstants.monoFontFamily,
                                      fontSize: 10.0,
                                      height: 1.0,
                                      fontWeight:
                                          isMorphActive
                                              ? FontWeight.w800
                                              : FontWeight.w700,
                                      fontFeatures: const <FontFeature>[
                                        FontFeature.tabularFigures(),
                                      ],
                                      color:
                                          isMorphActive
                                              ? activeLavender
                                              : theme.secondaryText,
                                    ),
                                  ),
                                ],
                              ),
                            ),
                          ),
                        ),
                      );
                    },
                  ),
                ],
              ),
            ),
          ),
        ],
      ),
    );
  }

  bool _launcherTrackHasGlobalBed(String trackId, String trackName) {
    final idLow = trackId.toLowerCase();
    final nameLow = trackName.toLowerCase();
    bool isGlobal(String sec) {
      final clean = sec.replaceFirst('#', '').trim().toLowerCase();
      return clean.isEmpty || clean == 'global';
    }

    return widget.controller.lens.drumPatterns.any(
          (DrumPatternLens d) =>
              (d.instrumentId.toLowerCase() == idLow ||
                  d.instrumentId.toLowerCase() == nameLow) &&
              isGlobal(d.sectionName),
        ) ||
        widget.controller.lens.melodicSequences.any(
          (MelodicSequenceLens m) =>
              (m.instrumentId.toLowerCase() == idLow ||
                  m.instrumentId.toLowerCase() == nameLow) &&
              isGlobal(m.sectionName),
        );
  }

  ArrangementClipBlock? _findHonestLauncherSlotClip(
    ArrangementTrackStrip strip,
    SectionLens section,
  ) {
    final cleanSec = section.name.replaceFirst('#', '').trim().toLowerCase();
    final activeInDeclared =
        section.activeInstruments.any(
          (String id) =>
              id.toLowerCase() == strip.trackId.toLowerCase() ||
              id.toLowerCase() == strip.name.toLowerCase(),
        ) ||
        (section.activeInstruments.isEmpty &&
            _launcherTrackHasGlobalBed(strip.trackId, strip.name));
    for (final clip in widget.controller.clipsForTrack(strip.trackId)) {
      final rawLabel = clip.label.trim();
      if (rawLabel.isEmpty) continue;
      if (rawLabel.startsWith('#')) {
        final afterHash = rawLabel.substring(1);
        final sepIdx = afterHash.indexOf(' ');
        final dotIdx = afterHash.indexOf('·');
        int endIdx = afterHash.length;
        if (sepIdx >= 0 && sepIdx < endIdx) endIdx = sepIdx;
        if (dotIdx >= 0 && dotIdx < endIdx) endIdx = dotIdx;
        final clipSec = afterHash.substring(0, endIdx).trim().toLowerCase();
        if (clipSec == cleanSec) {
          if (activeInDeclared) return clip;
          continue;
        }
        if (section.startBeat > 0.0 &&
            (clip.startBeat - section.startBeat).abs() < 0.5) {
          return clip;
        }
        continue;
      }
      if ((clip.startBeat - section.startBeat).abs() < 0.5) {
        return clip;
      }
    }
    return null;
  }

  String _resolveClipSlotLabel(
    ArrangementTrackStrip strip,
    SectionLens section, {
    double trackColW = 150.0,
  }) {
    final cleanSec = section.name.replaceFirst('#', '').trim();
    final secPrefix = '#$cleanSec';
    final clip = _findHonestLauncherSlotClip(strip, section);
    if (clip != null) {
      final rawLabel = clip.label.trim();
      final dotPrefix = '$secPrefix · ';
      String candidate =
          rawLabel.toLowerCase().startsWith(dotPrefix.toLowerCase())
              ? rawLabel.substring(dotPrefix.length).trim()
              : rawLabel;
      for (final String trackPrefix in <String>[
        '${strip.name} · ',
        '${strip.trackId} · ',
        '${strip.name} ',
        '${strip.trackId} ',
      ]) {
        if (candidate.toLowerCase().startsWith(trackPrefix.toLowerCase())) {
          final afterTrack = candidate.substring(trackPrefix.length).trim();
          if (afterTrack.isNotEmpty) {
            candidate = afterTrack;
            break;
          }
        }
      }
      if (candidate.isNotEmpty) {
        if (candidate.startsWith('[')) {
          return cleanSec.isEmpty
              ? strip.name
              : cleanSec[0].toUpperCase() + cleanSec.substring(1);
        }
        final compacted = compactLiveLauncherPatternSummary(candidate);
        if (compacted.startsWith('[') ||
            compacted.toLowerCase().startsWith('pattern')) {
          return cleanSec.isEmpty
              ? strip.name
              : _formatLauncherSceneRowName(
                cleanSec[0].toUpperCase() + cleanSec.substring(1),
                trackColW,
              );
        }
        if (compacted.toLowerCase() == strip.name.toLowerCase() ||
            compacted.toLowerCase() == strip.trackId.toLowerCase()) {
          return _LiveSceneClipLauncherGridState._formatLauncherTrackColumnTitle(
            strip.name,
            trackColW,
          );
        }
        return compacted;
      }
      return rawLabel;
    }
    return _LiveSceneClipLauncherGridState._formatLauncherTrackColumnTitle(
      strip.name,
      trackColW,
    );
  }

  String _formatLauncherSceneRowName(String rawCleanName, double colW) {
    final maxChars = colW < 105.0 ? 10 : (colW < 135.0 ? 12 : 16);
    if (rawCleanName.length <= maxChars || !rawCleanName.contains('_')) {
      return rawCleanName;
    }
    final parts = rawCleanName
        .split('_')
        .where((String p) => p.isNotEmpty)
        .toList(growable: false);
    if (parts.length < 2) return rawCleanName;
    final suffix = parts.last;
    final prefixBudget = math.max(3, maxChars - suffix.length - 1);
    final first = parts.first;
    final shortFirst =
        first.length > prefixBudget ? first.substring(0, prefixBudget) : first;
    return '${shortFirst}_$suffix';
  }

  bool _slotHasClipContent(ArrangementTrackStrip strip, SectionLens section) {
    if (_findHonestLauncherSlotClip(strip, section) != null) {
      return true;
    }
    return section.activeInstruments.any(
      (String id) =>
          id.toLowerCase() == strip.trackId.toLowerCase() ||
          id.toLowerCase() == strip.name.toLowerCase(),
    );
  }

  double _computeActiveCellProgress({
    required RuntimeTelemetryFrame tele,
    required SectionLens section,
    required double? queuedLaunchBeat,
    required bool isQueuedOnly,
  }) {
    final beat =
        tele.currentBeat > 0.0
            ? tele.currentBeat
            : math.max(
              widget.controller.transport.playheadBeatNotifier.value,
              widget.controller.telemetry.currentBeat,
            );
    if (isQueuedOnly && queuedLaunchBeat != null && queuedLaunchBeat > 0.0) {
      final rem = math.max(0.0, queuedLaunchBeat - beat);
      final span = math.max(
        0.25,
        section.durationBeats > 0.0 ? section.durationBeats : 4.0,
      );
      return (1.0 - (rem / span)).clamp(0.05, 1.0);
    }
    if (section.durationBeats <= 0.0) return 0.0;
    final relBeat = math.max(0.0, beat - section.startBeat);
    return (relBeat % section.durationBeats) / section.durationBeats;
  }

  Widget _buildClipSlotCell({
    required int sceneIndex,
    required SectionLens section,
    required ArrangementTrackStrip strip,
    required bool isPlaying,
    required bool isQueued,
    required LiveSlice? liveSlice,
    required StudioThemeData theme,
    double trackColW = 150.0,
  }) {
    bool slotPlaying = isPlaying;
    bool slotQueued = isQueued;
    bool trackStopped = false;
    final vmTrackSlot = widget.controller.trackSessionState(strip.trackId);
    if (vmTrackSlot.isOverridden) {
      trackStopped = vmTrackSlot.isStopped;
      slotPlaying = !trackStopped && vmTrackSlot.isSlotPlaying(sceneIndex);
      slotQueued = !trackStopped && vmTrackSlot.isSlotQueued(sceneIndex);
    } else if (liveSlice != null) {
      final resolvedTrackId = widget.controller.resolveTrackIdForDevice(
        strip.trackId,
      );
      final trackSlot =
          liveSlice.tracksSlots
              .where(
                (ts) =>
                    ts.trackId == resolvedTrackId ||
                    ts.trackId.value.toString() == strip.trackId,
              )
              .firstOrNull;
      if (trackSlot != null) {
        if (trackSlot.inSessionMode && trackSlot.activeSlot == sceneIndex) {
          slotPlaying = true;
        } else if (trackSlot.inSessionMode) {
          slotPlaying = false;
        }
      }
    }

    final hasClip = _slotHasClipContent(strip, section);
    if (!hasClip && !vmTrackSlot.isOverridden) {
      slotPlaying = false;
      slotQueued = false;
    }
    final ringStatus =
        slotPlaying
            ? ClipSlotRingStatus.playing
            : (slotQueued
                ? ClipSlotRingStatus.queued
                : ClipSlotRingStatus.idle);

    final cellKeyName = 'matrix_clip_launch_${sceneIndex}_${strip.trackId}';
    final legacyKeyName = 'session_clip_slot_${sceneIndex}_${strip.trackId}';
    final followKey = '$sceneIndex:${strip.trackId.toLowerCase()}';
    final rawCellFollow =
        liveSlice?.cellFollowActions[followKey] ??
        widget.controller.cellFollowActionFor(sceneIndex, strip.trackId);
    final cellFollow =
        rawCellFollow != null
            ? LiveSceneFollowActionPreset.tryFromLabel(rawCellFollow)
            : null;
    final slotLabel =
        hasClip
            ? _resolveClipSlotLabel(strip, section, trackColW: trackColW)
            : 'Stop';

    void cycleCellFollowAction() {
      final next = (cellFollow ?? LiveSceneFollowActionPreset.next).nextPreset;
      widget.controller.setCellFollowAction(
        sceneIndex,
        strip.trackId,
        next.scriptToken,
      );
    }

    final isLightMode =
        theme.mode == StudioThemeMode.abletonLight ||
        theme.background.computeLuminance() > 0.45;
    final activeAmber =
        isLightMode ? const Color(0xFF92400E) : AppConstants.accentAmber;
    final effectiveTrackColor =
        (isLightMode && strip.color.computeLuminance() > 0.35)
            ? Color.lerp(strip.color, const Color(0xFF0F172A), 0.42)!
            : strip.color;

    return Container(
      width: trackColW,
      margin: const EdgeInsets.symmetric(horizontal: 3.0),
      child: RepaintBoundary(
        key: Key(
          'live_clip_cell_repaint_boundary_${sceneIndex}_${strip.trackId}',
        ),
        child: InkWell(
          key: Key(cellKeyName),
          onSecondaryTap: hasClip ? cycleCellFollowAction : null,
          onTap:
              () => _handleZeroLatencyTap(
                cellKeyName,
                onSingleTap: () {
                  if (!hasClip && !slotPlaying && !slotQueued) {
                    widget.controller.stopClipTrack(
                      strip.trackId,
                      now: _quantization == LiveLaunchQuantization.immediate,
                    );
                    return;
                  }
                  widget.controller.launchClipSlot(
                    strip.trackId,
                    sceneIndex,
                    now: _quantization == LiveLaunchQuantization.immediate,
                  );
                },
                onDoubleTap:
                    () =>
                        hasClip
                            ? widget.controller.launchClipSlot(
                              strip.trackId,
                              sceneIndex,
                              now: true,
                            )
                            : widget.controller.stopClipTrack(
                              strip.trackId,
                              now: true,
                            ),
              ),
          borderRadius: BorderRadius.circular(5.0),
          child: Container(
            key: Key(legacyKeyName),
            height: 44.0,
            padding: const EdgeInsets.symmetric(horizontal: 4.0),
            decoration: BoxDecoration(
              color:
                  slotPlaying
                      ? effectiveTrackColor.withValues(
                        alpha: isLightMode ? 0.24 : 0.20,
                      )
                      : (slotQueued
                          ? activeAmber.withValues(
                            alpha: isLightMode ? 0.16 : 0.20,
                          )
                          : (hasClip
                              ? (trackStopped
                                  ? theme.surface.withValues(alpha: 0.65)
                                  : theme.card)
                              : theme.surface.withValues(alpha: 0.28))),
              borderRadius: BorderRadius.circular(5.0),
              border:
                  slotPlaying
                      ? Border.all(color: effectiveTrackColor, width: 0.8)
                      : (slotQueued
                          ? Border.all(color: activeAmber, width: 0.8)
                          : null),
            ),
            child: Row(
              children: <Widget>[
                if (slotPlaying || slotQueued) ...<Widget>[
                  RepaintBoundary(
                    key: Key(
                      'live_clip_ring_repaint_boundary_${sceneIndex}_${strip.trackId}',
                    ),
                    child: ValueListenableBuilder<RuntimeTelemetryFrame>(
                      valueListenable: widget.controller.telemetryNotifier,
                      builder: (
                        BuildContext context,
                        RuntimeTelemetryFrame tele,
                        _,
                      ) {
                        final liveProgress = _computeActiveCellProgress(
                          tele: tele,
                          section: section,
                          queuedLaunchBeat: vmTrackSlot.queuedLaunchBeat,
                          isQueuedOnly: slotQueued && !slotPlaying,
                        );
                        return ClipSlotProgressRing(
                          status: ringStatus,
                          progress: liveProgress,
                          accentColor: effectiveTrackColor,
                          size: 12.0,
                        );
                      },
                    ),
                  ),
                  const SizedBox(width: 2.5),
                ] else if (hasClip) ...<Widget>[
                  ClipSlotProgressRing(
                    status: ClipSlotRingStatus.idle,
                    progress: 0.0,
                    accentColor: theme.secondaryText,
                    size: 12.0,
                  ),
                  const SizedBox(width: 2.5),
                ] else ...<Widget>[
                  Padding(
                    padding: const EdgeInsets.only(left: 4.0, right: 3.0),
                    child: TonaSvgIcon(
                      key: Key(
                        'live_clip_empty_stop_${sceneIndex}_${strip.trackId}',
                      ),
                      TonaIcon.stop,
                      size: 8.5,
                      color: theme.mutedText,
                    ),
                  ),
                ],
                Expanded(
                  child: Column(
                    mainAxisAlignment: MainAxisAlignment.center,
                    crossAxisAlignment: CrossAxisAlignment.start,
                    mainAxisSize: MainAxisSize.min,
                    children: <Widget>[
                      Align(
                        alignment: Alignment.centerLeft,
                        child: Container(
                          key: Key(
                            'live_clip_slot_label_badge_${sceneIndex}_${strip.trackId}',
                          ),
                          height: 18.0,
                          padding: const EdgeInsets.symmetric(horizontal: 3.0),
                          decoration: BoxDecoration(
                            color: Colors.transparent,
                            borderRadius: BorderRadius.circular(5.0),
                            border: Border.all(
                              color: Colors.transparent,
                              width: 0.8,
                            ),
                          ),
                          child: Center(
                            widthFactor: 1.0,
                            child: Text(
                              slotLabel,
                              maxLines: 1,
                              overflow: TextOverflow.ellipsis,
                              style: TextStyle(
                                fontFamily: AppConstants.monoFontFamily,
                                fontSize: 10.0,
                                height: 1.0,
                                letterSpacing:
                                    slotLabel.length > 18
                                        ? -0.60
                                        : ((trackColW < 115.0 &&
                                                slotLabel.length >= 12)
                                            ? -0.45
                                            : 0.0),
                                fontWeight: FontWeight.w700,
                                fontFeatures: const <FontFeature>[
                                  FontFeature.tabularFigures(),
                                ],
                                color:
                                    slotPlaying
                                        ? theme.primaryText
                                        : (hasClip
                                            ? theme.secondaryText
                                            : theme.mutedText),
                              ),
                            ),
                          ),
                        ),
                      ),
                      if (hasClip)
                        Builder(
                          builder: (BuildContext _) {
                            final preview = _resolveClipPatternPreview(
                              strip,
                              section,
                            );
                            if (preview == null) {
                              return const SizedBox.shrink();
                            }
                            return Padding(
                              padding: const EdgeInsets.only(
                                left: 3.0,
                                top: 1.0,
                              ),
                              child: Text(
                                preview,
                                maxLines: 1,
                                overflow: TextOverflow.ellipsis,
                                style: TextStyle(
                                  fontFamily: AppConstants.monoFontFamily,
                                  fontSize: 10.0,
                                  height: 1.0,
                                  color:
                                      slotPlaying
                                          ? effectiveTrackColor
                                          : theme.mutedText,
                                  fontFeatures: const <FontFeature>[
                                    FontFeature.tabularFigures(),
                                  ],
                                ),
                              ),
                            );
                          },
                        ),
                    ],
                  ),
                ),
                if (hasClip && cellFollow != null)
                  Tooltip(
                    message:
                        'Cell Follow Action: ${cellFollow.label} (click to cycle)',
                    child: GestureDetector(
                      key: Key(
                        'live_clip_follow_btn_${sceneIndex}_${strip.trackId}',
                      ),
                      behavior: HitTestBehavior.opaque,
                      onTap: cycleCellFollowAction,
                      child: Padding(
                        padding: const EdgeInsets.only(right: 2.0),
                        child: Text(
                          cellFollow.label[0],
                          style: TextStyle(
                            fontFamily: AppConstants.monoFontFamily,
                            fontSize: 10.0,
                            fontWeight: FontWeight.w800,
                            fontFeatures: const <FontFeature>[
                              FontFeature.tabularFigures(),
                            ],
                            color: activeAmber,
                          ),
                        ),
                      ),
                    ),
                  ),
              ],
            ),
          ),
        ),
      ),
    );
  }

  void _handleSceneLaunch(
    int sceneIndex,
    String sectionName, {
    bool immediate = false,
  }) {
    _updateQueuedSceneForLaunch(sceneIndex);
    widget.controller.launchScene(
      sceneIndex,
      now: immediate || _quantization == LiveLaunchQuantization.immediate,
    );
  }
}
