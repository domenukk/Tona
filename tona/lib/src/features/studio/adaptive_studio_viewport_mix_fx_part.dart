part of 'adaptive_studio_viewport.dart';

class _CompactMixAndFxView extends StatefulWidget {
  const _CompactMixAndFxView({
    super.key,
    required this.controller,
    required this.onOpenDeviceDrawer,
  });
  final TonaStudioController controller;
  final VoidCallback onOpenDeviceDrawer;

  @override
  State<_CompactMixAndFxView> createState() => _CompactMixAndFxViewState();
}

class _CompactMixAndFxViewState extends State<_CompactMixAndFxView> {
  static const double _kMobileMixerStripWidth = 128.0;
  static const double _kMobileMasterStripWidth = 72.0;
  static const double _kMobileTouchFloor = 40.0;

  final ValueNotifier<(double, double)?> _liveBodeDragNotifier =
      ValueNotifier<(double, double)?>(null);
  final ScrollController _mixerScrollController = ScrollController();
  final Map<String, Timer> _pendingDoubleTapTimers = <String, Timer>{};
  final Map<String, double> _liveTrackDb = <String, double>{};
  final Map<String, double> _liveTrackPan = <String, double>{};
  double? _liveMasterDb;

  TonaStudioController get controller => widget.controller;
  VoidCallback get onOpenDeviceDrawer => widget.onOpenDeviceDrawer;

  void _mutateMixState(VoidCallback fn) {
    if (mounted) setState(fn);
  }

  VoidCallback _bindTapWithDoubleTap(
    String tapId, {
    required VoidCallback onTap,
    required VoidCallback onDoubleTap,
  }) => () {
    final existing = _pendingDoubleTapTimers.remove(tapId);
    if (existing != null && existing.isActive) {
      existing.cancel();
      onDoubleTap();
      return;
    }
    _pendingDoubleTapTimers[tapId] = Timer(
      const Duration(milliseconds: 280),
      () => _pendingDoubleTapTimers.remove(tapId),
    );
    onTap();
  };

  @override
  void dispose() {
    for (final timer in _pendingDoubleTapTimers.values) {
      timer.cancel();
    }
    _pendingDoubleTapTimers.clear();
    _liveBodeDragNotifier.dispose();
    _mixerScrollController.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    return ListenableBuilder(
      listenable: Listenable.merge(<Listenable?>[
        controller,
        controller.themeManager,
        StudioThemeScope.maybeOf(context)?.themeManager,
      ]),
      builder: (BuildContext context, _) {
        final strips = controller.visibleOrderedTrackStrips();
        final selTrack =
            controller.selectedInstrumentId ??
            controller.selectedArrangementTrackId;
        final activeTrackWave =
            controller.lens.inCodeValues
                .where(
                  (v) =>
                      v.ownerId == selTrack &&
                      (v.paramName == 'waveform' || v.paramName == 'wave'),
                )
                .firstOrNull
                ?.rawText ??
            controller.activeSynthWaveform;
        final activeInst =
            controller.lens.instruments
                .where((i) => i.instrumentId == selTrack)
                .firstOrNull ??
            controller.lens.instruments.firstOrNull;
        final trackNumId =
            activeInst != null
                ? controller.resolveTrackIdForDevice(activeInst.instrumentId)
                : null;
        final firstDevType =
            controller.store.devicesSlice?.trackDevices
                .where((t) => t.trackId == trackNumId)
                .firstOrNull
                ?.devices
                .firstOrNull
                ?.deviceType;
        final resolvedGenLabel =
            (firstDevType != null && firstDevType.isNotEmpty)
                ? firstDevType
                : (activeInst?.moduleType ?? 'MasterSynth');

        final studioTheme = _resolveMobileViewportTheme(context, controller);
        final isLightMode =
            studioTheme.mode == StudioThemeMode.abletonLight ||
            studioTheme.background.computeLuminance() > 0.45;
        final activeCyan =
            isLightMode ? const Color(0xFF0369A1) : AppConstants.accentCyan;
        final activeTeal =
            isLightMode ? const Color(0xFF0F766E) : AppConstants.accentTeal;
        final activeLavender =
            isLightMode ? const Color(0xFF6D28D9) : AppConstants.accentLavender;
        return Container(
          color: studioTheme.background,
          padding: const EdgeInsets.symmetric(horizontal: 10, vertical: 6),
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: <Widget>[
              _buildMixTopHeaderRow(
                strips: strips,
                selTrack: selTrack,
                studioTheme: studioTheme,
                activeCyan: activeCyan,
              ),
              const SizedBox(height: 4),
              Expanded(
                flex: 5,
                child: _buildMobileMixerCard(
                  strips: strips,
                  selTrack: selTrack,
                  studioTheme: studioTheme,
                  isLightMode: isLightMode,
                ),
              ),
              const SizedBox(height: 6),
              Expanded(
                flex: 5,
                child: Container(
                  key: const Key('mobile_mix_device_fx_card'),
                  padding: const EdgeInsets.symmetric(
                    horizontal: 10,
                    vertical: 6,
                  ),
                  decoration: _transparentBadgeDecoration(),
                  child: Column(
                    crossAxisAlignment: CrossAxisAlignment.stretch,
                    children: <Widget>[
                      SizedBox(
                        height: _kMobileTouchFloor,
                        child: _buildMobileTrackPillsRow(
                          strips: strips,
                          studioTheme: studioTheme,
                          isLightMode: isLightMode,
                        ),
                      ),
                      const SizedBox(height: 4),
                      _buildMobileFxAndWaveformRow(
                        strips: strips,
                        selTrack: selTrack,
                        activeInst: activeInst,
                        resolvedGenLabel: resolvedGenLabel,
                        activeTrackWave: activeTrackWave,
                        studioTheme: studioTheme,
                        isLightMode: isLightMode,
                        activeCyan: activeCyan,
                        activeTeal: activeTeal,
                        activeLavender: activeLavender,
                      ),
                      const SizedBox(height: 4),
                      Expanded(
                        flex: 5,
                        child: _buildMobileBodePad(
                          selTrack: selTrack,
                          studioTheme: studioTheme,
                          isLightMode: isLightMode,
                        ),
                      ),
                      const SizedBox(height: 4),
                      Expanded(
                        flex: 6,
                        child: _buildMobileMixKnobsRow(selTrack: selTrack),
                      ),
                    ],
                  ),
                ),
              ),
            ],
          ),
        );
      },
    );
  }

  Widget _buildMixTopHeaderRow({
    required List<ArrangementTrackStrip> strips,
    required String? selTrack,
    required StudioThemeData studioTheme,
    required Color activeCyan,
  }) {
    return SizedBox(
      height: _kMobileTouchFloor,
      child: Row(
        mainAxisAlignment: MainAxisAlignment.spaceBetween,
        children: <Widget>[
          GestureDetector(
            behavior: HitTestBehavior.opaque,
            onDoubleTap: () {
              _liveBodeDragNotifier.value = null;
              controller.resetMobileSynthParameters(trackId: selTrack);
            },
            child: Container(
              key: const Key('mobile_mix_fx_title_badge'),
              height: 28.0,
              padding: const EdgeInsets.symmetric(horizontal: 8.0),
              decoration: _transparentBadgeDecoration(),
              child: Center(
                widthFactor: 1.0,
                child: Row(
                  mainAxisSize: MainAxisSize.min,
                  children: <Widget>[
                    TonaSvgIcon(
                      TonaIcon.sliders,
                      size: 13.0,
                      color: studioTheme.secondaryText,
                    ),
                    const SizedBox(width: 6.0),
                    Text(
                      'Mix & FX',
                      style: _monoBadgeTextStyle(
                        studioTheme.primaryText,
                        fontSize: 10.5,
                      ),
                    ),
                  ],
                ),
              ),
            ),
          ),
          if (strips.length > 2) ...<Widget>[
            const SizedBox(width: 4),
            GestureDetector(
              key: const Key('mobile_mix_scroll_affordance_pill'),
              behavior: HitTestBehavior.opaque,
              onTap: () {
                if (!_mixerScrollController.hasClients) return;
                final pos = _mixerScrollController.position;
                final next = pos.pixels + _kMobileMixerStripWidth;
                _mixerScrollController.animateTo(
                  next > pos.maxScrollExtent + 20.0
                      ? 0.0
                      : next.clamp(0.0, pos.maxScrollExtent),
                  duration: const Duration(milliseconds: 180),
                  curve: Curves.easeOutCubic,
                );
              },
              child: ConstrainedBox(
                constraints: const BoxConstraints(
                  minWidth: _kMobileTouchFloor,
                  minHeight: _kMobileTouchFloor,
                ),
                child: Center(
                  widthFactor: 1.0,
                  child: Container(
                    key: const Key('mobile_mix_scroll_affordance_badge'),
                    height: 26.0,
                    padding: const EdgeInsets.symmetric(horizontal: 7.0),
                    decoration: BoxDecoration(
                      color: studioTheme.interactiveSurface,
                      borderRadius: BorderRadius.circular(5.0),
                    ),
                    child: Center(
                      widthFactor: 1.0,
                      child: Row(
                        mainAxisSize: MainAxisSize.min,
                        children: <Widget>[
                          Text(
                            '${strips.length} ch',
                            style: _monoBadgeTextStyle(
                              studioTheme.secondaryText,
                            ),
                          ),
                          const SizedBox(width: 2.5),
                          TonaSvgIcon(
                            TonaIcon.chevronRight,
                            size: 10.0,
                            color: studioTheme.secondaryText,
                          ),
                        ],
                      ),
                    ),
                  ),
                ),
              ),
            ),
          ],
          const SizedBox(width: 4),
          GestureDetector(
            key: const Key('mobile_open_rack_sheet_button'),
            behavior: HitTestBehavior.opaque,
            onTap: _bindTapWithDoubleTap(
              'open_rack_sheet',
              onTap: onOpenDeviceDrawer,
              onDoubleTap:
                  () =>
                      controller.resetMobileSynthParameters(trackId: selTrack),
            ),
            child: ConstrainedBox(
              constraints: const BoxConstraints(
                minWidth: _kMobileTouchFloor,
                minHeight: _kMobileTouchFloor,
              ),
              child: Center(
                widthFactor: 1.0,
                child: Container(
                  key: const Key('mobile_open_rack_sheet_badge'),
                  height: 28.0,
                  padding: const EdgeInsets.symmetric(horizontal: 10.0),
                  decoration: BoxDecoration(
                    color: studioTheme.interactiveSurface,
                    borderRadius: BorderRadius.circular(5.0),
                  ),
                  child: Center(
                    widthFactor: 1.0,
                    child: Row(
                      mainAxisSize: MainAxisSize.min,
                      children: <Widget>[
                        TonaSvgIcon(
                          TonaIcon.sliders,
                          size: 13.0,
                          color: studioTheme.secondaryText,
                        ),
                        const SizedBox(width: 5.0),
                        Text(
                          'Rack Sheet',
                          style: _monoBadgeTextStyle(studioTheme.secondaryText),
                        ),
                      ],
                    ),
                  ),
                ),
              ),
            ),
          ),
        ],
      ),
    );
  }

  Widget _buildMobileMixerCard({
    required List<ArrangementTrackStrip> strips,
    required String? selTrack,
    required StudioThemeData studioTheme,
    required bool isLightMode,
  }) {
    return GestureDetector(
      behavior: HitTestBehavior.translucent,
      onDoubleTap: () {
        if (!TactileLogFader.activeDefaultDoubleClickReset) return;
        setState(() => _liveMasterDb = 0.0);
        controller.setMasterVolumeDb(0.0);
        if (_mixerScrollController.hasClients) {
          _mixerScrollController.jumpTo(0.0);
        }
      },
      child: Container(
        key: const Key('mobile_mix_fader_card'),
        padding: const EdgeInsets.symmetric(horizontal: 2, vertical: 4),
        decoration: _transparentBadgeDecoration(),
        child: RepaintBoundary(
          child: ValueListenableBuilder<RuntimeTelemetryFrame>(
            valueListenable: controller.telemetryNotifier,
            builder: (BuildContext context, RuntimeTelemetryFrame tele, _) {
              final peakL = math.max(tele.peakL, controller.telemetry.peakL);
              final peakR = math.max(tele.peakR, controller.telemetry.peakR);
              return InPlaceArrangementMixer(
                tracks: strips,
                isVisible: true,
                horizontalDockMode: true,
                scrollController: _mixerScrollController,
                onSelectTrack: (int idx) {
                  if (idx >= 0 && idx < strips.length) {
                    controller.selectInstrument(strips[idx].trackId);
                  }
                },
                masterVolumeDb: controller.masterVolumeDb,
                onMasterVolumeChanged: controller.setMasterVolumeDb,
                masterPeakL: peakL,
                masterPeakR: peakR,
                onVolumeChanged: controller.updateTrackVolumeLive,
                onVolumeDragEnd: controller.updateTrackVolume,
                onPanChanged: controller.updateTrackPan,
                onToggleMute: controller.toggleTrackMute,
                onToggleSolo: controller.toggleTrackSolo,
                onToggleArm: controller.toggleTrackArm,
                onOutputBusChanged: controller.updateTrackOutputBus,
                child: _buildMobileHorizontalMixerConsole(
                  strips: strips,
                  selTrack: selTrack,
                  studioTheme: studioTheme,
                  isLightMode: isLightMode,
                  masterPeakL: peakL,
                  masterPeakR: peakR,
                ),
              );
            },
          ),
        ),
      ),
    );
  }

  Widget _buildMobileTrackPillsRow({
    required List<ArrangementTrackStrip> strips,
    required StudioThemeData studioTheme,
    required bool isLightMode,
  }) {
    final compact = strips.length >= 5;
    return ListView.separated(
      key: const Key('mobile_mix_track_pills_scroll'),
      scrollDirection: Axis.horizontal,
      itemCount: strips.length,
      separatorBuilder: (_, _) => SizedBox(width: compact ? 3 : 5),
      itemBuilder: (_, int idx) {
        final s = strips[idx];
        final isSelected =
            (controller.selectedInstrumentId ?? strips.firstOrNull?.trackId) ==
            s.trackId;
        final c =
            (isLightMode && s.color.computeLuminance() > 0.22)
                ? Color.lerp(s.color, const Color(0xFF0F172A), 0.58)!
                : s.color;
        return GestureDetector(
          key: Key('mobile_mix_track_pill_${s.trackId}'),
          behavior: HitTestBehavior.opaque,
          onTap: _bindTapWithDoubleTap(
            'mix_track_pill_${s.trackId}',
            onTap: () {
              controller.selectInstrument(s.trackId);
              final stripIdx = strips.indexWhere(
                (st) => st.trackId == s.trackId,
              );
              if (stripIdx >= 0 && _mixerScrollController.hasClients) {
                final pos = _mixerScrollController.position;
                final totalW = pos.viewportDimension + pos.maxScrollExtent;
                final stripW =
                    (strips.isNotEmpty && totalW > 0.0)
                        ? totalW / strips.length
                        : _kMobileMixerStripWidth;
                final centered =
                    stripIdx * stripW - (pos.viewportDimension - stripW) * 0.5;
                _mixerScrollController.jumpTo(
                  centered.clamp(0.0, pos.maxScrollExtent),
                );
              }
            },
            onDoubleTap: () {
              if (!TactileLogFader.activeDefaultDoubleClickReset) return;
              controller.selectInstrument(s.trackId);
              controller.setTrackVolumeDb(s.trackId, 0.0);
            },
          ),
          child: ConstrainedBox(
            constraints: const BoxConstraints(
              minWidth: _kMobileTouchFloor,
              minHeight: _kMobileTouchFloor,
            ),
            child: Center(
              widthFactor: 1.0,
              child: Container(
                key: Key('mobile_mix_track_badge_${s.trackId}'),
                height: 26.0,
                padding: EdgeInsets.symmetric(horizontal: compact ? 7.0 : 9.0),
                decoration: BoxDecoration(
                  color:
                      isSelected
                          ? c.withValues(alpha: isLightMode ? 0.16 : 0.24)
                          : studioTheme.interactiveSurface,
                  borderRadius: BorderRadius.circular(5.0),
                ),
                child: Center(
                  widthFactor: 1.0,
                  child: Row(
                    mainAxisSize: MainAxisSize.min,
                    children: <Widget>[
                      Container(
                        width: 5.5,
                        height: 5.5,
                        decoration: BoxDecoration(
                          color: isSelected ? c : studioTheme.secondaryText,
                          shape: BoxShape.circle,
                        ),
                      ),
                      const SizedBox(width: 4.5),
                      Text(
                        s.name,
                        style: _monoBadgeTextStyle(
                          isSelected
                              ? studioTheme.primaryText
                              : studioTheme.secondaryText,
                        ),
                      ),
                    ],
                  ),
                ),
              ),
            ),
          ),
        );
      },
    );
  }

  Widget _buildMobileFxAndWaveformRow({
    required List<ArrangementTrackStrip> strips,
    required String? selTrack,
    required InstrumentRoutingLens? activeInst,
    required String resolvedGenLabel,
    required String activeTrackWave,
    required StudioThemeData studioTheme,
    required bool isLightMode,
    required Color activeCyan,
    required Color activeTeal,
    required Color activeLavender,
  }) {
    final maxShownFx =
        (activeInst != null &&
                activeInst.effects.isNotEmpty &&
                activeInst.effects.first.effectId.length >= 11)
            ? 1
            : 2;
    return Row(
      children: <Widget>[
        Expanded(
          child: SingleChildScrollView(
            scrollDirection: Axis.horizontal,
            child: Row(
              mainAxisSize: MainAxisSize.min,
              children: <Widget>[
                GestureDetector(
                  behavior: HitTestBehavior.opaque,
                  onDoubleTap:
                      () => controller.resetMobileSynthParameters(
                        trackId: selTrack,
                      ),
                  child: Container(
                    key: Key(
                      'mobile_mix_gen_badge_${activeInst?.instrumentId ?? "master"}',
                    ),
                    height: 24.0,
                    padding: const EdgeInsets.symmetric(horizontal: 5.0),
                    decoration: _transparentBadgeDecoration(),
                    child: Center(
                      widthFactor: 1.0,
                      child: Text(
                        resolvedGenLabel,
                        style: _monoBadgeTextStyle(activeTeal),
                      ),
                    ),
                  ),
                ),
                if (activeInst != null) ...<Widget>[
                  for (final fx in activeInst.effects.take(
                    maxShownFx,
                  )) ...<Widget>[
                    Padding(
                      padding: const EdgeInsets.symmetric(horizontal: 1.5),
                      child: TonaSvgIcon(
                        TonaIcon.chevronRight,
                        size: 9.0,
                        color: studioTheme.secondaryText,
                      ),
                    ),
                    GestureDetector(
                      behavior: HitTestBehavior.opaque,
                      onDoubleTap:
                          () => controller.removeEffect(
                            instrumentId: activeInst.instrumentId,
                            effectId: fx.effectId,
                          ),
                      child: CompactTactileStripLabelBadge(
                        key: Key(
                          'mobile_mix_fx_badge_${activeInst.instrumentId}_${fx.effectId}',
                        ),
                        text: fx.effectId,
                        textColor: activeLavender,
                        height: 24.0,
                      ),
                    ),
                  ],
                  if (activeInst.effects.length > maxShownFx) ...<Widget>[
                    Padding(
                      padding: const EdgeInsets.symmetric(horizontal: 1.5),
                      child: TonaSvgIcon(
                        TonaIcon.chevronRight,
                        size: 9.0,
                        color: studioTheme.secondaryText,
                      ),
                    ),
                    GestureDetector(
                      behavior: HitTestBehavior.opaque,
                      onDoubleTap: onOpenDeviceDrawer,
                      child: Container(
                        key: Key(
                          'mobile_mix_fx_more_badge_${activeInst.instrumentId}',
                        ),
                        height: 24.0,
                        padding: const EdgeInsets.symmetric(horizontal: 4.5),
                        decoration: _transparentBadgeDecoration(),
                        child: Center(
                          widthFactor: 1.0,
                          child: Text(
                            '+${activeInst.effects.length - maxShownFx} FX',
                            style: _monoBadgeTextStyle(
                              activeCyan,
                              height: null,
                            ),
                          ),
                        ),
                      ),
                    ),
                  ],
                ],
              ],
            ),
          ),
        ),
        const SizedBox(width: 3),
        for (final (String tag, TonaIcon wIcon) in const <(String, TonaIcon)>[
          ('#saw', TonaIcon.waveSaw),
          ('#sine', TonaIcon.waveSine),
          ('#square', TonaIcon.waveSquare),
          ('#triangle', TonaIcon.waveTriangle),
        ])
          _buildMobileWaveformButton(
            tag: tag,
            wIcon: wIcon,
            strips: strips,
            activeTrackWave: activeTrackWave,
            studioTheme: studioTheme,
            isLightMode: isLightMode,
            activeCyan: activeCyan,
          ),
      ],
    );
  }

  Widget _buildMobileWaveformButton({
    required String tag,
    required TonaIcon wIcon,
    required List<ArrangementTrackStrip> strips,
    required String activeTrackWave,
    required StudioThemeData studioTheme,
    required bool isLightMode,
    required Color activeCyan,
  }) {
    final isWaveActive = activeTrackWave.toLowerCase().contains(
      tag.substring(1),
    );
    return Padding(
      padding: const EdgeInsets.only(left: 2.5),
      child: KeyedSubtree(
        key: switch (tag) {
          '#square' => const Key('mobile_mix_wave_#sqr'),
          '#triangle' => const Key('mobile_mix_wave_#tri'),
          '#sine' => const Key('mobile_mix_wave_#sin'),
          _ => null,
        },
        child: InkWell(
          key: Key('mobile_mix_wave_$tag'),
          onTap: _bindTapWithDoubleTap(
            'mix_wave_$tag',
            onTap: () {
              final targetTrack =
                  controller.selectedInstrumentId ??
                  strips.firstOrNull?.trackId;
              final waveLens =
                  controller.lens.inCodeValues
                      .where(
                        (v) =>
                            (v.ownerId == targetTrack || targetTrack == null) &&
                            (v.paramName == 'waveform' ||
                                v.paramName == 'wave'),
                      )
                      .firstOrNull;
              if (waveLens != null) {
                controller.selectInCodeTag(waveLens, tag);
              } else {
                controller.cycleActiveSynthWaveform();
              }
            },
            onDoubleTap: () {
              final targetTrack =
                  controller.selectedInstrumentId ??
                  strips.firstOrNull?.trackId;
              controller.setSynthWaveform('#saw', instrumentId: targetTrack);
            },
          ),
          borderRadius: BorderRadius.circular(5.0),
          child: Container(
            key: Key('mobile_mix_wave_badge_$tag'),
            height: 24.0,
            padding: const EdgeInsets.symmetric(horizontal: 5.0),
            decoration: BoxDecoration(
              color:
                  isWaveActive
                      ? activeCyan.withValues(alpha: isLightMode ? 0.16 : 0.24)
                      : studioTheme.interactiveSurface,
              borderRadius: BorderRadius.circular(5.0),
              border:
                  isWaveActive
                      ? Border.all(
                        color: activeCyan.withValues(alpha: 0.7),
                        width: 0.8,
                      )
                      : null,
            ),
            child: Center(
              widthFactor: 1.0,
              child: TonaSvgIcon(
                wIcon,
                size: 13.0,
                color: isWaveActive ? activeCyan : studioTheme.secondaryText,
              ),
            ),
          ),
        ),
      ),
    );
  }
}
