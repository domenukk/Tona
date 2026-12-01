part of 'adaptive_studio_viewport.dart';

extension _AdaptiveStudioViewportCardsPart on _AdaptiveStudioViewportState {
  Widget _buildDeviceDrawerHandle() {
    final studioTheme = _resolveMobileViewportTheme(context, widget.controller);
    return Center(
      child: GestureDetector(
        behavior: HitTestBehavior.opaque,
        onDoubleTap:
            () =>
                _refreshViewportState(() => _isMobileDeviceDrawerOpen = false),
        child: Container(
          key: const Key('mobile_drawer_grip_pill'),
          margin: const EdgeInsets.only(top: 8, bottom: 4),
          width: 36,
          height: 4,
          decoration: BoxDecoration(
            color: studioTheme.secondaryText,
            borderRadius: BorderRadius.circular(2.0),
          ),
        ),
      ),
    );
  }

  Widget _buildEmptyDeviceState() {
    final studioTheme = _resolveMobileViewportTheme(context, widget.controller);
    return Container(
      key: const Key('mobile_device_drawer_empty_state'),
      padding: const EdgeInsets.symmetric(vertical: 24, horizontal: 16),
      margin: const EdgeInsets.only(bottom: 12),
      decoration: _transparentBadgeDecoration(),
      child: Column(
        mainAxisSize: MainAxisSize.min,
        children: <Widget>[
          GestureDetector(
            behavior: HitTestBehavior.opaque,
            onDoubleTap:
                () => _refreshViewportState(
                  () => _isMobileDeviceDrawerOpen = false,
                ),
            child: Container(
              key: const Key('mobile_device_empty_icon_badge'),
              width: 32.0,
              height: 32.0,
              alignment: Alignment.center,
              decoration: _transparentBadgeDecoration(),
              child: TonaSvgIcon(
                TonaIcon.widgets,
                size: 18.0,
                color: studioTheme.secondaryText,
              ),
            ),
          ),
          const SizedBox(height: 8),
          GestureDetector(
            behavior: HitTestBehavior.opaque,
            onDoubleTap:
                () => _refreshViewportState(
                  () => _isMobileDeviceDrawerOpen = false,
                ),
            child: Container(
              key: const Key('mobile_device_empty_title_badge'),
              height: 20.0,
              padding: const EdgeInsets.symmetric(horizontal: 7.0),
              decoration: _transparentBadgeDecoration(),
              child: Center(
                widthFactor: 1.0,
                child: Text(
                  'No devices on this track',
                  style: TextStyle(
                    fontFamily: AppConstants.monoFontFamily,
                    fontSize: 10.5,
                    height: 1.0,
                    fontWeight: FontWeight.w700,
                    fontFeatures: const <FontFeature>[
                      FontFeature.tabularFigures(),
                    ],
                    color: studioTheme.primaryText,
                  ),
                ),
              ),
            ),
          ),
        ],
      ),
    );
  }

  String _deviceCardTitle(DeviceEntry device) {
    final type = device.deviceType;
    final norm = type.toLowerCase();
    if (norm.contains('lpf') ||
        norm.contains('filter') ||
        norm.contains('ladder')) {
      final rawVal = device.params.firstOrNull?.value;
      final hz =
          rawVal != null
              ? (rawVal > 0.0 && rawVal < 20.0 ? rawVal * 1000.0 : rawVal)
              : widget.controller.activeTrackFilterCutoffHz;
      return '$type · ${MobilePadPerformanceView.formatCutoffReadout(hz)}';
    }
    if (norm.contains('reverb') ||
        norm.contains('space') ||
        norm.contains('room')) {
      final mixParam =
          device.params
              .where((p) => p.value >= 0.0 && p.value <= 1.0)
              .lastOrNull;
      final mix =
          mixParam != null
              ? (mixParam.value * 100).round()
              : (widget.controller.activeDeviceReverbMix * 100).round();
      return '$type · $mix% Mix';
    }
    if (norm.contains('saw') ||
        norm.contains('poly') ||
        norm.contains('synth') ||
        norm.contains('wave')) {
      return '$type · ${widget.controller.activeSynthWaveform}';
    }
    return '$type (Slot ${device.slotIndex + 1})';
  }

  String _deviceCardSubtitle(DeviceEntry device, [String? selectedTrack]) {
    final norm = device.deviceType.toLowerCase();
    if (norm.contains('lpf') ||
        norm.contains('filter') ||
        norm.contains('ladder')) {
      final resParam = device.params.length > 1 ? device.params[1] : null;
      final q =
          resParam != null
              ? resParam.value.toStringAsFixed(2)
              : widget.controller.activeDeviceResonance.toStringAsFixed(2);
      return 'ZDF 4-Pole 24dB/oct · Q $q';
    }
    if (norm.contains('reverb') ||
        norm.contains('space') ||
        norm.contains('room')) {
      return 'FDN Stereo Diffusion · Decay ${widget.controller.activeReverbDecaySec.toStringAsFixed(1)}s';
    }
    if (norm.contains('saw') ||
        norm.contains('poly') ||
        norm.contains('synth') ||
        norm.contains('wave')) {
      return 'Wave: ${widget.controller.activeSynthWaveform} · Drive ${(widget.controller.activeDeviceDrive * 100).round()}%';
    }
    if (device.params.isNotEmpty) {
      final trackLower = (selectedTrack ?? '').toLowerCase();
      final lensVals =
          widget.controller.lens.inCodeValues
              .where(
                (v) =>
                    v.numericValue != null &&
                    (v.ownerId.toLowerCase() == norm ||
                        (device.slotIndex == 0 &&
                            trackLower.isNotEmpty &&
                            v.ownerId.toLowerCase() == trackLower)),
              )
              .toList();
      final catParams =
          widget.controller.moduleCatalog
              .where(
                (m) =>
                    m.canonicalName.toLowerCase() == norm ||
                    m.aliases.any((a) => a.toLowerCase() == norm),
              )
              .firstOrNull
              ?.parameters;
      return <String>[
        for (int i = 0; i < math.min(3, device.params.length); i++)
          '${i < lensVals.length ? formatDeviceParamLabel(lensVals[i].paramName) : (catParams != null && i < catParams.length ? formatDeviceParamLabel(catParams[i].name) : 'P${device.params[i].id.value}')}: ${i < lensVals.length ? lensVals[i].displayValue : device.params[i].value.toStringAsFixed(2)}',
      ].join(' · ');
    }
    return 'DSP Module #${device.id.value}';
  }

  Color _deviceCardColor(String deviceType, {bool isLightMode = false}) {
    final norm = deviceType.toLowerCase();
    if (norm.contains('saw') ||
        norm.contains('poly') ||
        norm.contains('synth') ||
        norm.contains('wave') ||
        norm.contains('drum')) {
      return isLightMode ? const Color(0xFFB45309) : AppConstants.accentAmber;
    }
    if (norm.contains('lpf') ||
        norm.contains('hpf') ||
        norm.contains('filter') ||
        norm.contains('ladder')) {
      return isLightMode ? const Color(0xFF0369A1) : AppConstants.accentCyan;
    }
    if (norm.contains('reverb') ||
        norm.contains('space') ||
        norm.contains('room')) {
      return isLightMode
          ? const Color(0xFF6D28D9)
          : AppConstants.accentLavender;
    }
    if (norm.contains('delay') || norm.contains('echo')) {
      return isLightMode ? const Color(0xFF0F766E) : AppConstants.accentTeal;
    }
    return isLightMode ? const Color(0xFF0369A1) : AppConstants.accentCyan;
  }

  Widget _buildDynamicDeviceCard(
    DeviceEntry device,
    TrackId trackId,
    int index,
    String? selectedTrack, {
    bool renderInlineSynthControls = false,
    bool includeReverbOnSynth = false,
    bool renderReverbKnobOnFx = false,
  }) {
    final studioTheme = _resolveMobileViewportTheme(context, widget.controller);
    final isLightMode =
        studioTheme.mode == StudioThemeMode.abletonLight ||
        studioTheme.background.computeLuminance() > 0.45;
    final color = _deviceCardColor(device.deviceType, isLightMode: isLightMode);
    final title = _deviceCardTitle(device);
    final subtitle = _deviceCardSubtitle(device, selectedTrack);
    final isBypassed =
        device.bypassed ||
        widget.controller.isModuleBypassed(device.id.value.toString());
    final vals =
        (renderInlineSynthControls || renderReverbKnobOnFx)
            ? _resolveDrawerTrackSynthValues(selectedTrack)
            : null;
    if (renderInlineSynthControls && vals != null) {
      _bodeCurveLiveNotifier.value = (vals.cutoffHz, vals.resNorm);
    }

    Widget switchWidget = Switch(
      key: Key('mobile_device_bypass_switch_${device.id.value}'),
      value: !isBypassed,
      activeThumbColor: color,
      activeTrackColor: color.withValues(alpha: isLightMode ? 0.25 : 0.35),
      inactiveThumbColor: studioTheme.secondaryText,
      inactiveTrackColor: studioTheme.interactiveSurface,
      materialTapTargetSize: MaterialTapTargetSize.shrinkWrap,
      onChanged:
          (bool enabled) => _refreshViewportState(
            () => widget.controller.toggleModuleBypass(
              device.id.value.toString(),
              trackId: trackId,
              deviceId: device.id,
              deviceIndex: device.slotIndex,
              bypass: !enabled,
            ),
          ),
    );
    if (selectedTrack != null && index == 1) {
      switchWidget = KeyedSubtree(
        key: Key('mobile_device_bypass_switch_$selectedTrack'),
        child: switchWidget,
      );
    }

    Widget titleBadge = GestureDetector(
      behavior: HitTestBehavior.opaque,
      onDoubleTap: () {
        if (isBypassed) {
          _refreshViewportState(
            () => widget.controller.toggleModuleBypass(
              device.id.value.toString(),
              trackId: trackId,
              deviceId: device.id,
              deviceIndex: device.slotIndex,
              bypass: false,
            ),
          );
        }
      },
      child: Container(
        key: Key('mobile_device_card_title_badge_${device.id.value}'),
        height: 18.0,
        padding: const EdgeInsets.symmetric(horizontal: 5.0),
        decoration: _transparentBadgeDecoration(),
        child: Center(
          widthFactor: 1.0,
          child: Text(
            title,
            maxLines: 1,
            overflow: TextOverflow.ellipsis,
            style: TextStyle(
              fontFamily: AppConstants.monoFontFamily,
              fontSize: 10.5,
              height: 1.0,
              fontWeight: FontWeight.w700,
              fontFeatures: const <FontFeature>[FontFeature.tabularFigures()],
              color: studioTheme.primaryText,
            ),
          ),
        ),
      ),
    );
    if (selectedTrack != null && index == 1) {
      titleBadge = KeyedSubtree(
        key: Key('mobile_device_card_title_badge_$selectedTrack'),
        child: titleBadge,
      );
    }

    Widget cardWidget = Container(
      key: Key('mobile_device_card_${device.id.value}'),
      padding: const EdgeInsets.all(10),
      decoration: _transparentBadgeDecoration(),
      child: Column(
        mainAxisSize: MainAxisSize.min,
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: <Widget>[
          Row(
            children: <Widget>[
              GestureDetector(
                behavior: HitTestBehavior.opaque,
                onDoubleTap: () {
                  _bodeCurveLiveNotifier.value = (1000.0, 0.30);
                  widget.controller.resetMobileSynthParameters(
                    trackId: selectedTrack,
                  );
                },
                child: Container(
                  key: Key('mobile_device_card_accent_bar_${device.id.value}'),
                  width: 6.0,
                  height: 30.0,
                  decoration: BoxDecoration(
                    color: color.withValues(alpha: 0.72),
                    borderRadius: BorderRadius.circular(2.5),
                  ),
                ),
              ),
              const SizedBox(width: 10),
              Expanded(
                child: Column(
                  mainAxisSize: MainAxisSize.min,
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: <Widget>[
                    titleBadge,
                    const SizedBox(height: 3.0),
                    GestureDetector(
                      behavior: HitTestBehavior.opaque,
                      onDoubleTap: () {
                        if (isBypassed) {
                          _refreshViewportState(
                            () => widget.controller.toggleModuleBypass(
                              device.id.value.toString(),
                              trackId: trackId,
                              deviceId: device.id,
                              deviceIndex: device.slotIndex,
                              bypass: false,
                            ),
                          );
                        }
                      },
                      child: Container(
                        key: Key(
                          'mobile_device_card_subtitle_badge_${device.id.value}',
                        ),
                        height: 16.0,
                        padding: const EdgeInsets.symmetric(horizontal: 5.0),
                        decoration: _transparentBadgeDecoration(),
                        child: Center(
                          widthFactor: 1.0,
                          child: Text(
                            subtitle,
                            maxLines: 1,
                            overflow: TextOverflow.ellipsis,
                            style: TextStyle(
                              fontFamily: AppConstants.monoFontFamily,
                              fontSize: 10.0,
                              height: 1.0,
                              fontFeatures: const <FontFeature>[
                                FontFeature.tabularFigures(),
                              ],
                              color: studioTheme.secondaryText,
                            ),
                          ),
                        ),
                      ),
                    ),
                  ],
                ),
              ),
              switchWidget,
            ],
          ),
          if (renderInlineSynthControls && vals != null) ...<Widget>[
            const SizedBox(height: 8),
            Align(
              alignment: Alignment.centerRight,
              child: _buildDrawerWaveSelectorStrip(
                selectedTrackStr: selectedTrack,
                studioTheme: studioTheme,
                isLightMode: isLightMode,
              ),
            ),
            const SizedBox(height: 8),
            _buildDrawerBodeCurve(
              selectedTrackStr: selectedTrack,
              studioTheme: studioTheme,
              isLightMode: isLightMode,
            ),
            const SizedBox(height: 8),
            _buildDrawerSynthKnobsRow(
              selectedTrackStr: selectedTrack,
              cutoffHz: vals.cutoffHz,
              resNorm: vals.resNorm,
              driveNorm: vals.driveNorm,
              reverbNorm: vals.reverbNorm,
              studioTheme: studioTheme,
              includeReverbMix: includeReverbOnSynth,
            ),
          ] else if (renderReverbKnobOnFx && vals != null) ...<Widget>[
            const SizedBox(height: 8),
            Align(
              alignment: Alignment.centerLeft,
              child: _buildDrawerReverbMixKnob(
                selectedTrackStr: selectedTrack,
                reverbNorm: vals.reverbNorm,
                studioTheme: studioTheme,
              ),
            ),
          ],
        ],
      ),
    );
    if (selectedTrack != null && index == 1) {
      cardWidget = KeyedSubtree(
        key: Key('mobile_device_card_$selectedTrack'),
        child: cardWidget,
      );
    }
    return Material(type: MaterialType.transparency, child: cardWidget);
  }
}
