part of 'hardware_device_rack_strip.dart';

extension _HardwareDeviceRackStripCardsPart on _HardwareDeviceRackStripState {
  ParamId _defaultModulatorTargetParamId(DeviceCardData device) {
    final firstContinuous = device.params.firstWhereOrNull(
      (DeviceCardParam p) => p.kind.supportsModulation,
    );
    if (firstContinuous != null) return firstContinuous.id;
    return device.params.isNotEmpty ? device.params.first.id : const ParamId(1);
  }

  List<DeviceCardParam> _modulatableDeviceParams(DeviceCardData device) {
    final continuous = device.params
        .where((DeviceCardParam p) => p.kind.supportsModulation)
        .toList(growable: false);
    return continuous.isNotEmpty ? continuous : device.params;
  }

  Widget _buildMonochromeModulatorAddBar(
    TrackId trackId,
    DeviceCardData device,
    StudioThemeData st,
  ) {
    final targetParamId = _defaultModulatorTargetParamId(device);
    Widget buildAddBtn(Key key, String badgeKey, String label, String modType) {
      void addMod() => _dispatch(
        StudioIntentAddModulator(
          trackId: trackId,
          modulatorType: modType,
          targetDeviceId: device.id,
          targetParamId: targetParamId,
        ),
      );
      return TonaZeroLatencyTap(
        gestureKey: key,
        behavior: HitTestBehavior.opaque,
        onTap: addMod,
        onDoubleTap: addMod,
        child: Container(
          key: Key(badgeKey),
          height: ModulatorSlotBarConstants.defaultChipHeight,
          padding: const EdgeInsets.symmetric(horizontal: 5.0),
          decoration: BoxDecoration(
            color: st.interactiveSurface,
            borderRadius: BorderRadius.circular(
              ModulatorSlotBarConstants.defaultBorderRadius,
            ),
          ),
          child: Center(
            widthFactor: 1.0,
            child: Text(
              label,
              style: TextStyle(
                fontFamily: AppConstants.monoFontFamily,
                color: st.secondaryText,
                fontSize: 10.0,
                height: 1.0,
                fontWeight: FontWeight.w500,
                fontFeatures: const <FontFeature>[FontFeature.tabularFigures()],
              ),
            ),
          ),
        ),
      );
    }

    return SizedBox(
      height: 24.0,
      child: Padding(
        padding: const EdgeInsets.symmetric(
          horizontal: ModulatorSlotBarConstants.paddingHorizontal,
          vertical: ModulatorSlotBarConstants.paddingVertical,
        ),
        child: SingleChildScrollView(
          scrollDirection: Axis.horizontal,
          child: Row(
            mainAxisSize: MainAxisSize.min,
            children: <Widget>[
              buildAddBtn(
                ModulatorSlotBarConstants.btnAddLfoKey,
                'mod_add_badge_plus_lfo',
                ModulatorSlotBarConstants.addLfoLabel,
                ModulatorSlotBarConstants.lfoType,
              ),
              const SizedBox(
                width: ModulatorSlotBarConstants.horizontalSpacing,
              ),
              buildAddBtn(
                ModulatorSlotBarConstants.btnAddEnvFollowKey,
                'mod_add_badge_plus_envfollow',
                ModulatorSlotBarConstants.addEnvFollowLabel,
                ModulatorSlotBarConstants.envFollowType,
              ),
            ],
          ),
        ),
      ),
    );
  }

  String _resolveTrackName(TrackId trackId) {
    final strips = widget.controller.arrangementTrackStrips;
    if (trackId.value > 0 && trackId.value <= strips.length) {
      return strips[trackId.value - 1].name;
    }
    final sel = widget.controller.selectedInstrumentId;
    return strips.firstWhereOrNull((s) => s.trackId == sel)?.name ??
        'track${trackId.value}';
  }

  List<String> _resolveAvailableSidechainSources(TrackId trackId) {
    final currentName = _resolveTrackName(trackId);
    final sources = <String>{
      for (final s in widget.controller.arrangementTrackStrips)
        if (s.name.isNotEmpty && s.name != currentName) s.name,
    };
    if (sources.isNotEmpty) return sources.toList(growable: false);
    return <String>{
      for (final inst in widget.controller.lens.instruments)
        if (inst.instrumentId.isNotEmpty && inst.instrumentId != currentName)
          inst.instrumentId,
    }.toList(growable: false);
  }

  String? _scanSidechainArg(String text) {
    final idx = text.toLowerCase().indexOf('sidechain:');
    if (idx < 0) return null;
    int pos = idx + 10;
    while (pos < text.length &&
        (text.codeUnitAt(pos) <= 0x20 || text.codeUnitAt(pos) == 0x23)) {
      pos++;
    }
    final start = pos;
    while (pos < text.length) {
      final c = text.codeUnitAt(pos);
      if ((c >= 0x41 && c <= 0x5A) ||
          (c >= 0x61 && c <= 0x7A) ||
          (c >= 0x30 && c <= 0x39) ||
          c == 0x5F) {
        pos++;
      } else {
        break;
      }
    }
    final ident = text.substring(start, pos);
    return (ident.isNotEmpty && ident.toLowerCase() != 'none') ? ident : null;
  }

  String? _scanArrowSidechainRoute(String line, String targetName) {
    final trimmed = line.trim();
    if (trimmed.isEmpty || trimmed.startsWith('//')) return null;
    final lower = trimmed.toLowerCase();
    if (!lower.endsWith('.sidechain')) return null;
    int arrowPos = trimmed.indexOf('->');
    int arrowLen = 2;
    if (arrowPos <= 0) {
      arrowPos = trimmed.indexOf('>');
      arrowLen = 1;
    }
    if (arrowPos <= 0) return null;
    final src = trimmed.substring(0, arrowPos).trim();
    final rhs = trimmed.substring(arrowPos + arrowLen).trim();
    if (src.isEmpty || src.contains(' ')) return null;
    if (rhs.startsWith('$targetName.')) return src;
    return null;
  }

  String? _resolveAstSidechainSource(String targetName, DeviceCardData device) {
    final chain = widget.controller.lens.deviceChains.firstWhereOrNull(
      (c) => c.trackName == targetName,
    );
    final devName = device.name.toLowerCase(),
        devType = device.deviceType.toLowerCase();
    final matched = chain?.devices.firstWhereOrNull(
      (d) =>
          d.methodName.toLowerCase() == devName ||
          d.methodName.toLowerCase() == devType ||
          (device.slotIndex > 0 && d.slotIndex == device.slotIndex - 1),
    );
    if (matched != null) {
      final fromArgs = _scanSidechainArg(matched.argsText);
      if (fromArgs != null) return fromArgs;
    }
    for (final line in widget.controller.sourceCode.split('\n')) {
      final t = line.trimLeft();
      if (t.startsWith('let $targetName') ||
          t.startsWith('$targetName ') ||
          t.startsWith('$targetName=')) {
        final fromLine = _scanSidechainArg(t);
        if (fromLine != null) return fromLine;
      }
      final fromArrow = _scanArrowSidechainRoute(t, targetName);
      if (fromArrow != null) return fromArrow;
    }
    return null;
  }

  Widget _buildSidechainPicker(
    TrackId trackId,
    DeviceCardData device, {
    bool compact = false,
  }) {
    final targetName = _resolveTrackName(trackId);
    final key = '${trackId.value}_${device.id.value}';
    final raw =
        _localSidechainSources.containsKey(key)
            ? _localSidechainSources[key]
            : _resolveAstSidechainSource(targetName, device);
    final selected =
        (raw == null || raw.isEmpty || raw.toLowerCase() == 'none')
            ? null
            : raw;
    return SidechainSourcePicker(
      targetTrack: targetName,
      targetDevice: device.name,
      availableSources: _resolveAvailableSidechainSources(trackId),
      selectedSource: selected,
      compact: compact,
      onSourceChanged: (String? source) {
        _refreshDeviceRackState(
          () => _localSidechainSources[key] = source ?? 'none',
        );
        widget.controller.applySidechainRouting(
          targetTrack: targetName,
          sourceTrack: (source == null || source.isEmpty) ? 'none' : source,
          targetDevice: device.name.toLowerCase(),
        );
      },
      studioTheme: _effectiveStudioTheme,
    );
  }

  bool _isActiveTrackMuted(TrackId trackId) {
    final strips = widget.controller.arrangementTrackStrips;
    final sel = _effectiveSelectedInstrumentId;
    if (sel != null && sel.isNotEmpty) {
      final matched = strips.firstWhereOrNull(
        (s) => s.trackId == sel || s.name.toLowerCase() == sel.toLowerCase(),
      );
      if (matched != null) return matched.isMuted;
    }
    return (trackId.value > 0 && trackId.value <= strips.length)
        ? strips[trackId.value - 1].isMuted
        : false;
  }

  Widget _buildSlotZeroInstrumentSwapBadge({
    required String trackName,
    required String fallbackModuleType,
    required StudioThemeData studioTheme,
    required bool compact,
  }) {
    final isFrozen = widget.controller.isTrackFrozen(trackName);
    final badgeLabel = resolveTrackInstrumentBadgeLabel(
      widget.controller,
      trackName,
      fallbackModuleType: fallbackModuleType,
    );
    final fg = isFrozen ? studioTheme.accentCyan : studioTheme.secondaryText;
    return TrackInstrumentPickerMenu(
      trackId: trackName,
      controller: widget.controller,
      menuButtonKey: Key('device_rack_slot0_instrument_picker_$trackName'),
      studioTheme: studioTheme,
      tooltip:
          isFrozen
              ? 'Frozen Audio Stem ($badgeLabel) — Swap Instrument'
              : 'Swap Instrument ($badgeLabel)',
      onInstrumentSelected:
          (String expr) =>
              widget.controller.swapTrackInstrument(trackName, expr),
      child: Container(
        key: Key('device_rack_slot0_instrument_badge_$trackName'),
        height: 24.0,
        constraints: const BoxConstraints(minWidth: 24.0),
        padding: EdgeInsets.symmetric(horizontal: compact ? 4.5 : 6.0),
        decoration: BoxDecoration(
          color:
              isFrozen
                  ? studioTheme.accentCyan.withValues(alpha: 0.14)
                  : studioTheme.interactiveSurface.withValues(alpha: 0.72),
          borderRadius: BorderRadius.circular(5.0),
        ),
        alignment: Alignment.center,
        child: Row(
          mainAxisSize: MainAxisSize.min,
          children: <Widget>[
            if (isFrozen) ...<Widget>[
              Text(
                'FRZ',
                maxLines: 1,
                softWrap: false,
                style: TextStyle(
                  fontFamily: AppConstants.monoFontFamily,
                  fontSize: 10.0,
                  height: 1.0,
                  fontWeight: FontWeight.w700,
                  color: fg,
                  fontFeatures: const <FontFeature>[
                    FontFeature.tabularFigures(),
                  ],
                ),
              ),
              const SizedBox(width: 2.5),
            ],
            TonaSvgIcon(
              TonaIcon.swapHoriz,
              size: 13.0,
              color: isFrozen ? fg : studioTheme.secondaryText,
            ),
          ],
        ),
      ),
    );
  }

  double _resolveClampedParam(
    TrackId trackId,
    DeviceId deviceId,
    DeviceCardParam param,
  ) {
    final key = _paramKey(trackId, deviceId, param.id);
    if (_lastAstValues[key] != param.value) {
      _localParamValues.remove(key);
      _lastAstValues[key] = param.value;
    }
    final raw = _localParamValues[key] ?? param.value;
    return param.max >= param.min ? raw.clamp(param.min, param.max) : raw;
  }

  bool _isHostedExternalPlugin(DeviceCardData device, TrackId trackId) {
    final dt = device.deviceType.trim().toLowerCase();
    if (dt == 'vst3' ||
        dt == 'clap' ||
        dt == 'vst3_host' ||
        dt == 'clap_host' ||
        dt.contains('vst3') ||
        dt.endsWith('.clap')) {
      return true;
    }
    if (device.slotIndex == 0) {
      final mod =
          _findActiveInstrument(trackId)?.moduleType.trim().toLowerCase() ?? '';
      if (mod == 'vst3' || mod == 'clap') return true;
    }
    return false;
  }

  bool _isEmbeddedTonaRackPlugin(
    DeviceCardData device,
    TrackId trackId,
    String? trackName,
  ) => isEmbeddedTonaRackPluginDeclaration(
    deviceName: device.name,
    deviceType: device.deviceType,
    trackName: trackName,
    sourceCode: widget.controller.sourceCode,
  );

  Future<void> _openRemotePluginViewportDialog(
    BuildContext context,
    TrackId trackId,
    DeviceCardData device,
    String? trackName,
  ) async {
    DeviceCardParam? matchParam(String name) {
      final low = name.toLowerCase();
      return device.params.firstWhereOrNull((DeviceCardParam p) {
        final pn = p.name.toLowerCase();
        return pn == low ||
            (low == 'cutoff' && pn == 'freq') ||
            (low == 'resonance' && (pn == 'res' || pn == 'q')) ||
            (low == 'drive' && pn == 'drv') ||
            (low == 'mix' && pn == 'wet');
      });
    }

    double? readParam(String name) {
      final m = matchParam(name);
      return m == null ? null : _resolveClampedParam(trackId, device.id, m);
    }

    final isEmbeddedRack = _isEmbeddedTonaRackPlugin(
      device,
      trackId,
      trackName,
    );
    final resolvedTrackName =
        (trackName != null && trackName.trim().isNotEmpty)
            ? trackName.trim()
            : _resolveTrackName(trackId);
    final initialPatchJson =
        isEmbeddedRack
            ? await widget.controller.getTonaRackPatch(resolvedTrackName)
            : null;
    if (!context.mounted) return;
    final pluginIdStr = '${device.id.value}';

    await RemoteVstPluginViewport.showModalDialog(
      context,
      pluginId: pluginIdStr,
      pluginName: _formatDeviceHeaderDisplayName(device.name),
      theme: _effectiveStudioTheme,
      themeManager:
          StudioThemeScope.maybeOf(context)?.themeManager ??
          widget.controller.themeManager,
      isWebPlatform: widget.isWebPlatform,
      isEmbeddedTonaRack: isEmbeddedRack,
      initialPatchJson: initialPatchJson,
      isPlaying: widget.controller.transport.isPlaying,
      bpm: widget.controller.transport.bpm,
      beat: widget.controller.transport.playheadBeat,
      onPatchChanged:
          isEmbeddedRack
              ? (String patchJson) {
                unawaited(
                  widget.controller.saveTonaRackPatch(
                    resolvedTrackName,
                    patchJson,
                  ),
                );
              }
              : null,
      cutoff: readParam('cutoff'),
      resonance: readParam('resonance'),
      drive: readParam('drive'),
      mix: readParam('mix'),
      onParameterChanged: (String paramName, double val) {
        if (isEmbeddedRack) {
          postEmbeddedTonaRackParam(pluginIdStr, paramName, val);
        }
        final m = matchParam(paramName);
        if (m != null) {
          _handleParamLive(
            trackId,
            device.id,
            m.id,
            m.name,
            val,
            nodeName: trackName,
            slotIndex: device.slotIndex,
          );
        }
      },
      onParameterChangeEnd: (String paramName, double val) {
        final m = matchParam(paramName);
        if (m != null) _handleParamChanged(trackId, device.id, m.id, val);
      },
    );
  }

  Widget _buildDeviceCard(
    DeviceCardData device,
    int cardIndex,
    TrackId trackId, [
    int totalCards = 1,
    Key? headerRoleKey,
    bool isFirstWithName = true,
    bool isNarrowRack = false,
    double? narrowCardW,
    bool isCompactHeaderRack = false,
    bool showSidechainPicker = true,
    bool hasLockedGeneratorAtSlot0 = false,
    List<DeviceCardData> allCards = const <DeviceCardData>[],
  ]) {
    final isLockedGeneratorSlot = hasLockedGeneratorAtSlot0 && cardIndex == 0;
    final minReorderSlot = hasLockedGeneratorAtSlot0 ? 1 : 0;
    final st = _effectiveStudioTheme;
    if (_lastAstBypassStates[device.id.value] != device.bypassed) {
      _localBypassStates.remove(device.id.value);
      _lastAstBypassStates[device.id.value] = device.bypassed;
    }
    final isBypassed = _localBypassStates[device.id.value] ?? device.bypassed;
    final isTrackMuted = _isActiveTrackMuted(trackId);
    final isCardFrozen = isBypassed || isTrackMuted;
    final rawAccent = _accentForDevice(device.deviceType);
    final accent =
        isCardFrozen
            ? Color.lerp(rawAccent, const Color(0xFF565E70), 0.72)!
            : rawAccent;
    final isLightMode = _isRackLightTheme(st);
    final readableAccent =
        (!isCardFrozen && isLightMode && accent.computeLuminance() > 0.22)
            ? Color.lerp(accent, const Color(0xFF0F172A), 0.58)!
            : accent;
    final isKeyedDynamics =
        _isKeyedDynamicsType(device.deviceType) ||
        _isKeyedDynamicsType(device.name);
    final trackName =
        widget.controller.selectedInstrumentId ??
        _findActiveInstrument(trackId)?.instrumentId ??
        widget.controller.arrangementTrackStrips.firstOrNull?.trackId;
    final peerDeviceColor = resolveRemoteActiveEditColor(
      widget.controller,
      trackId: trackName,
      deviceId: device.name,
    );
    final effectivePeerDeviceColor =
        (isLightMode &&
                peerDeviceColor != null &&
                peerDeviceColor.computeLuminance() > 0.35)
            ? Color.lerp(peerDeviceColor, const Color(0xFF0F172A), 0.42)!
            : peerDeviceColor;
    final commentElementId = '${trackName ?? trackId.value}:${device.name}';
    final resolvedCommentLine = widget.controller.resolveScriptLineForUiElement(
      elementKind: 'device_card',
      trackId: trackName,
      deviceId: device.name,
    );
    final hasOpenComments = widget.controller
        .commentsForElement(
          elementKind: 'device_card',
          elementId: commentElementId,
          line: resolvedCommentLine,
          trackId: trackName,
          deviceId: device.name,
        )
        .any((ReviewCommentThread t) => !t.isResolved);
    final isCardHovered = _hoveredDeviceCardIds.contains(device.id.value);
    final isTightSplitCard = narrowCardW != null && narrowCardW <= 228.0;
    final isBoundedCardWidth = narrowCardW != null && narrowCardW.isFinite;
    final showCommentBadge =
        hasOpenComments ||
        peerDeviceColor != null ||
        (!isTightSplitCard && isCardHovered);
    void resetAllDeviceParams() {
      for (final p in device.params) {
        if (!p.isPath) {
          _handleParamLive(
            trackId,
            device.id,
            p.id,
            p.name,
            p.defaultValue,
            nodeName: trackName,
            slotIndex: device.slotIndex,
          );
          _handleParamChanged(trackId, device.id, p.id, p.defaultValue);
        }
      }
    }

    final Widget titleTapWidget = TonaZeroLatencyTap.ink(
      onDoubleTap: resetAllDeviceParams,
      onTap: () {
        if (trackName != null && trackName.isNotEmpty) {
          widget.controller.selectInstrument(trackName);
          final line =
              widget.controller.resolveScriptLineForUiElement(
                elementKind: 'device_card',
                trackId: trackName,
                deviceId: device.name,
              ) ??
              widget.controller.resolveScriptLineForUiElement(
                elementKind: 'track_header',
                trackId: trackName,
              );
          if (line != null) {
            widget.controller.focusScriptAtLineAndBroadcast(
              line,
              trackId: trackName,
            );
          }
        }
      },
      borderRadius: BorderRadius.circular(5.0),
      child: Container(
        key: Key('device_card_name_badge_${device.id.value}'),
        decoration: BoxDecoration(
          color: Colors.transparent,
          borderRadius: BorderRadius.circular(5.0),
          border: Border.all(color: Colors.transparent, width: 0.8),
        ),
        child: _rackBadge(
          Key('device_card_title_badge_${device.id.value}'),
          18.0,
          Text(
            _formatDeviceHeaderDisplayName(device.name),
            maxLines: 1,
            overflow: TextOverflow.ellipsis,
            style: TextStyle(
              fontFamily: AppConstants.monoFontFamily,
              fontSize: 10.0,
              letterSpacing: isTightSplitCard ? -0.35 : 0.0,
              height: 1.0,
              fontWeight: FontWeight.w700,
              color: isCardFrozen ? const Color(0xFF888F9E) : st.primaryText,
              fontFeatures: const <FontFeature>[FontFeature.tabularFigures()],
            ),
          ),
          pad: EdgeInsets.symmetric(horizontal: isTightSplitCard ? 2.0 : 5.0),
        ),
      ),
    );

    final List<Widget> headerChildren = <Widget>[
      DeviceCardBypassButton(
        deviceId: device.id,
        isBypassed: isBypassed,
        accentColor: rawAccent,
        onTap:
            () => _handleToggleBypass(
              trackId,
              device.id,
              isBypassed,
              device.slotIndex,
              trackName,
            ),
        onDoubleTap: () {
          if (isBypassed) {
            _handleToggleBypass(
              trackId,
              device.id,
              isBypassed,
              device.slotIndex,
              trackName,
            );
          }
        },
      ),
      SizedBox(width: isTightSplitCard ? 2.0 : 5.0),
      GestureDetector(
        behavior: HitTestBehavior.opaque,
        onDoubleTap: resetAllDeviceParams,
        child: _rackBadge(
          Key('device_card_slot_badge_${device.id.value}'),
          18.0,
          Text(
            '${cardIndex + 1}',
            style: TextStyle(
              fontSize: 10.0,
              height: 1.0,
              fontWeight: FontWeight.w700,
              color: readableAccent,
              fontFamily: AppConstants.monoFontFamily,
              fontFeatures: const <FontFeature>[FontFeature.tabularFigures()],
            ),
          ),
          w: isTightSplitCard ? 15.0 : 18.0,
        ),
      ),
      SizedBox(width: isTightSplitCard ? 2.0 : 5.0),
      if (isBoundedCardWidth)
        Expanded(
          child: Align(alignment: Alignment.centerLeft, child: titleTapWidget),
        )
      else
        titleTapWidget,
      if (isLockedGeneratorSlot &&
          trackName != null &&
          trackName.isNotEmpty &&
          !widget.controller.isFolderBusTrack(trackName)) ...<Widget>[
        SizedBox(width: isTightSplitCard ? 2.5 : 5.0),
        _buildSlotZeroInstrumentSwapBadge(
          trackName: trackName,
          fallbackModuleType: device.deviceType,
          studioTheme: st,
          compact: isTightSplitCard || isNarrowRack,
        ),
      ],
      if (!isNarrowRack &&
          !isBoundedCardWidth &&
          device.deviceType.toLowerCase().replaceAll('_', '') !=
              device.name.toLowerCase().replaceAll('_', '')) ...<Widget>[
        const SizedBox(width: 6.0),
        GestureDetector(
          behavior: HitTestBehavior.opaque,
          onDoubleTap: resetAllDeviceParams,
          child: _rackBadge(
            Key('device_card_type_badge_${device.id.value}'),
            18.0,
            Text(
              device.deviceType,
              style: TextStyle(
                fontFamily: AppConstants.monoFontFamily,
                fontSize: 10.0,
                height: 1.0,
                color: st.secondaryText,
                fontFeatures: const <FontFeature>[FontFeature.tabularFigures()],
              ),
            ),
            pad: const EdgeInsets.symmetric(horizontal: 5.0),
          ),
        ),
      ],
      if (!isCompactHeaderRack &&
          !isBoundedCardWidth &&
          totalCards <= 2) ...<Widget>[
        const SizedBox(width: 6.0),
        DeviceCardMicroActions(
          device: device,
          accentColor: accent,
          isFrozen: isCardFrozen,
          resolveParamValue:
              (DeviceCardParam p) =>
                  _resolveClampedParam(trackId, device.id, p),
          onParamChanged: (DeviceCardParam p, double newVal) {
            _handleParamLive(
              trackId,
              device.id,
              p.id,
              p.name,
              newVal,
              nodeName: trackName,
              slotIndex: device.slotIndex,
            );
            _handleParamChanged(trackId, device.id, p.id, newVal);
          },
        ),
      ],
      ClipRect(
        child: Align(
          alignment: Alignment.center,
          widthFactor: showCommentBadge ? 1.0 : 0.0,
          child: Opacity(
            opacity: showCommentBadge ? 1.0 : 0.0,
            child: IgnorePointer(
              ignoring: !showCommentBadge,
              child: Padding(
                padding: EdgeInsets.only(left: isTightSplitCard ? 2.5 : 5.0),
                child: InlineElementCommentBadge(
                  controller: widget.controller,
                  elementKind: 'device_card',
                  elementId: commentElementId,
                  trackId: trackName,
                  deviceId: device.name,
                ),
              ),
            ),
          ),
        ),
      ),
      if (_isHostedExternalPlugin(device, trackId)) ...<Widget>[
        SizedBox(width: isTightSplitCard ? 2.5 : 5.0),
        (widget.isWebPlatform &&
                !_isEmbeddedTonaRackPlugin(device, trackId, trackName))
            ? Tooltip(
              message: 'Native VST3/CLAP plugin GUI requires Tona Desktop',
              child: InkWell(
                key: Key('device_plugin_web_desktop_only_${device.id.value}'),
                borderRadius: BorderRadius.circular(5.0),
                onTap:
                    () => _openRemotePluginViewportDialog(
                      context,
                      trackId,
                      device,
                      trackName,
                    ),
                child: Container(
                  height: 24.0,
                  padding: const EdgeInsets.symmetric(horizontal: 6.0),
                  decoration: BoxDecoration(
                    color: st.interactiveSurface,
                    borderRadius: BorderRadius.circular(5.0),
                  ),
                  alignment: Alignment.center,
                  child: Text(
                    'Desktop Only',
                    style: TextStyle(
                      fontFamily: AppConstants.monoFontFamily,
                      fontSize: 10.0,
                      height: 1.0,
                      fontWeight: FontWeight.w600,
                      color: st.secondaryText,
                      fontFeatures: const <FontFeature>[
                        FontFeature.tabularFigures(),
                      ],
                    ),
                  ),
                ),
              ),
            )
            : RemoteVstOpenGuiPillButton(
              pluginId: '${device.id.value}',
              theme: st,
              onTap:
                  () => _openRemotePluginViewportDialog(
                    context,
                    trackId,
                    device,
                    trackName,
                  ),
            ),
      ],
      SizedBox(
        width:
            isTightSplitCard
                ? 2.0
                : ((isCompactHeaderRack && totalCards >= 3) ? 3.5 : 6.0),
      ),
      DeviceCardHeaderActions(
        trackId: trackId,
        deviceId: device.id,
        cardIndex: cardIndex,
        totalCards: totalCards,
        accentColor: accent,
        isLockedGeneratorSlot: isLockedGeneratorSlot,
        minReorderSlot: minReorderSlot,
        compact:
            isTightSplitCard ||
            isNarrowRack ||
            (isCompactHeaderRack && totalCards >= 3),
        ultraCompact: isTightSplitCard,
        dragHandleWrapper:
            !isLockedGeneratorSlot && cardIndex >= minReorderSlot
                ? (Widget handle) => Draggable<int>(
                  key: Key('device_card_draggable_fx_${device.id.value}'),
                  data: cardIndex,
                  feedback: Material(
                    color: Colors.transparent,
                    child: Container(
                      height: 24.0,
                      padding: const EdgeInsets.symmetric(horizontal: 8.0),
                      decoration: BoxDecoration(
                        color: st.surface,
                        borderRadius: BorderRadius.circular(5.0),
                        border: Border.all(color: readableAccent, width: 0.8),
                      ),
                      alignment: Alignment.center,
                      child: Text(
                        _formatDeviceHeaderDisplayName(device.name),
                        style: TextStyle(
                          fontFamily: AppConstants.monoFontFamily,
                          fontSize: 10.0,
                          fontWeight: FontWeight.w700,
                          color: st.primaryText,
                          fontFeatures: const <FontFeature>[
                            FontFeature.tabularFigures(),
                          ],
                        ),
                      ),
                    ),
                  ),
                  child: handle,
                )
                : null,
        onOpenPresets: () => _handleOpenDevicePresets(context, trackId, device),
        onRemove:
            () => _handleRemoveDevice(
              trackId,
              device.id,
              isLockedGeneratorSlot: isLockedGeneratorSlot,
            ),
        onReorder:
            (int newSlotIndex) => _handleReorderDevice(
              trackId,
              device.id,
              newSlotIndex,
              isLockedGeneratorSlot: isLockedGeneratorSlot,
              minSlotIndex: minReorderSlot,
            ),
      ),
    ];

    final Widget cardShell = MouseRegion(
      onEnter:
          (_) => _refreshDeviceRackState(
            () => _hoveredDeviceCardIds.add(device.id.value),
          ),
      onExit:
          (_) => _refreshDeviceRackState(
            () => _hoveredDeviceCardIds.remove(device.id.value),
          ),
      child: Container(
        key:
            isFirstWithName
                ? Key('device_card_${device.name}')
                : Key('device_card_${device.name}_$cardIndex'),
        width: isBoundedCardWidth ? narrowCardW : null,
        constraints:
            isBoundedCardWidth
                ? BoxConstraints(
                  minWidth: math.min(176.0, narrowCardW),
                  maxWidth: narrowCardW,
                )
                : const BoxConstraints(minWidth: 184.0),
        padding: EdgeInsets.symmetric(
          horizontal:
              (totalCards >= 4 || isTightSplitCard)
                  ? 4.0
                  : (isCompactHeaderRack ? 6.0 : 8.0),
          vertical: 4.0,
        ),
        decoration: BoxDecoration(
          color: isCardFrozen ? st.surface : st.background,
          borderRadius: BorderRadius.circular(5.0),
          border:
              effectivePeerDeviceColor != null
                  ? Border.all(color: effectivePeerDeviceColor, width: 0.8)
                  : null,
        ),
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: <Widget>[
            isBoundedCardWidth
                ? Row(key: headerRoleKey, children: headerChildren)
                : SingleChildScrollView(
                  scrollDirection: Axis.horizontal,
                  child: Row(
                    key: headerRoleKey,
                    mainAxisSize: MainAxisSize.min,
                    children: headerChildren,
                  ),
                ),
            const SizedBox(height: 4.0),
            // Body Row
            Expanded(
              child: _buildDeviceCardBodyRow(
                context: context,
                trackId: trackId,
                device: device,
                accent: accent,
                totalCards: totalCards,
                isNarrowRack: isNarrowRack,
                isCompactHeaderRack: isCompactHeaderRack,
                isCardFrozen: isCardFrozen,
                isKeyedDynamics: isKeyedDynamics,
                showSidechainPicker: showSidechainPicker,
              ),
            ),
            if (widget.expandedGraphicalRack) ...<Widget>[
              const SizedBox(height: 2.0),
              device.modulators.isEmpty
                  ? _buildMonochromeModulatorAddBar(trackId, device, st)
                  : DeviceModulatorSlotBar(
                    trackId: trackId,
                    deviceId: device.id,
                    targetParamId: _defaultModulatorTargetParamId(device),
                    availableParamIds: <ParamId>[
                      for (final p in _modulatableDeviceParams(device)) p.id,
                    ],
                    paramNamesById: <int, String>{
                      for (final p in device.params)
                        p.id.value:
                            device.slotIndex > 0
                                ? '${device.deviceType.toLowerCase()}.${p.name.toLowerCase()}'
                                : p.name.toLowerCase(),
                    },
                    availableSidechainSources:
                        _resolveAvailableSidechainSources(trackId),
                    onDispatchStudioEvent:
                        widget.controller.dispatchStudioEvent,
                    modulators: device.modulators,
                    selectedModulatorId: _selectedModulatorIds[device.id.value],
                    onSelectModulator:
                        (int modId) => _refreshDeviceRackState(
                          () =>
                              _selectedModulatorIds[device.id.value] =
                                  _selectedModulatorIds[device.id.value] ==
                                          modId
                                      ? null
                                      : modId,
                        ),
                    height: 24.0,
                    onDispatchIntent: _dispatch,
                  ),
            ],
          ],
        ),
      ),
    );
    if (isLockedGeneratorSlot || cardIndex < minReorderSlot) {
      return cardShell;
    }
    return DragTarget<int>(
      key: Key('device_card_drop_target_${device.id.value}'),
      onWillAcceptWithDetails:
          (DragTargetDetails<int> d) =>
              d.data >= minReorderSlot && d.data != cardIndex,
      onAcceptWithDetails: (DragTargetDetails<int> d) {
        final fromIdx = d.data;
        if (fromIdx >= minReorderSlot &&
            fromIdx < allCards.length &&
            fromIdx != cardIndex) {
          _handleReorderDevice(
            trackId,
            allCards[fromIdx].id,
            cardIndex,
            minSlotIndex: minReorderSlot,
          );
        }
      },
      builder:
          (BuildContext context, List<int?> candidateData, _) => Container(
            decoration:
                candidateData.isNotEmpty
                    ? BoxDecoration(
                      borderRadius: BorderRadius.circular(5.0),
                      border: Border.all(color: readableAccent, width: 0.8),
                    )
                    : null,
            child: cardShell,
          ),
    );
  }

  Widget _buildDeviceCardBodyRow({
    required BuildContext context,
    required TrackId trackId,
    required DeviceCardData device,
    required Color accent,
    required int totalCards,
    required bool isNarrowRack,
    required bool isCompactHeaderRack,
    required bool isCardFrozen,
    required bool isKeyedDynamics,
    required bool showSidechainPicker,
  }) {
    final screenW = MediaQuery.sizeOf(context).width;
    final bothDocksOpen =
        !widget.controller.dockingEngine.isLeftCollapsed &&
        !widget.controller.dockingEngine.isRightCollapsed;
    final compactKnobs =
        isNarrowRack ||
        totalCards >= 4 ||
        (totalCards >= 3 && (screenW < 1320.0 || bothDocksOpen));
    final visibleParams =
        selectVisibleDeviceParams(
          device.params,
          compactKnobs,
        ).take((screenW <= 820.0 && totalCards >= 3) ? 2 : 99).toList();
    return LayoutBuilder(
      builder: (BuildContext context, BoxConstraints bodyBox) {
        final bool capToWholeSplitKnobs =
            widget.compactSplitPane &&
            bodyBox.hasBoundedWidth &&
            bodyBox.maxWidth < 232.0;
        final int maxWholeKnobs =
            capToWholeSplitKnobs
                ? ((math.max(54.0, bodyBox.maxWidth - 68.0) + 2.0) / 56.0)
                    .floor()
                    .clamp(1, math.max(1, visibleParams.length))
                : visibleParams.length;
        final renderedParams =
            capToWholeSplitKnobs
                ? _capDeviceCardParamsForWidth(
                  trackId: trackId,
                  device: device,
                  visibleParams: visibleParams,
                  maxCount: maxWholeKnobs,
                )
                : visibleParams;
        final knobsScroll = ClipRect(
          child: SingleChildScrollView(
            scrollDirection: Axis.horizontal,
            clipBehavior: Clip.hardEdge,
            padding: EdgeInsets.only(right: isNarrowRack ? 4.0 : 2.0),
            child: Row(
              mainAxisSize: MainAxisSize.min,
              children: <Widget>[
                for (final (int pi, DeviceCardParam param)
                    in renderedParams.indexed) ...<Widget>[
                  if (pi > 0)
                    SizedBox(
                      width: (isNarrowRack || totalCards >= 3) ? 2.0 : 4.0,
                    ),
                  _buildKnobForParam(
                    trackId,
                    device,
                    param,
                    accent,
                    compactKnob: isNarrowRack || totalCards >= 3,
                  ),
                ],
              ],
            ),
          ),
        );
        final maxUnboundedW =
            isNarrowRack
                ? 120.0
                : (screenW <= 800.0
                    ? 112.0
                    : ((device.params.any((p) => p.enumTags.isNotEmpty) ||
                            device.params.length > 4)
                        ? 440.0
                        : 336.0));
        return Row(
          mainAxisSize: MainAxisSize.min,
          children: <Widget>[
            RepaintBoundary(
              child: ValueListenableBuilder<int>(
                valueListenable: _visualizerRepaintNotifier,
                builder:
                    (_, _, _) => DeviceCardMiniVisualizer(
                      trackId: trackId,
                      trackName:
                          widget.controller.selectedInstrumentId ??
                          _findActiveInstrument(trackId)?.instrumentId ??
                          '',
                      device: device,
                      accentColor: accent,
                      controller: widget.controller,
                      compact:
                          isNarrowRack ||
                          isCompactHeaderRack ||
                          totalCards >= 3 ||
                          screenW <= 800.0,
                      isFrozen: isCardFrozen,
                      resolveParamValue:
                          (DeviceCardParam p) =>
                              _resolveClampedParam(trackId, device.id, p),
                      onParamChanged:
                          (ParamId paramId, double newVal) =>
                              _handleParamChanged(
                                trackId,
                                device.id,
                                paramId,
                                newVal,
                              ),
                    ),
              ),
            ),
            SizedBox(width: isCompactHeaderRack ? 4.0 : 6.0),
            bodyBox.hasBoundedWidth
                ? Flexible(child: knobsScroll)
                : ConstrainedBox(
                  constraints: BoxConstraints(maxWidth: maxUnboundedW),
                  child: knobsScroll,
                ),
            if (isKeyedDynamics && showSidechainPicker) ...<Widget>[
              SizedBox(
                width: (isCompactHeaderRack || totalCards >= 3) ? 4.0 : 8.0,
              ),
              _buildSidechainPicker(
                trackId,
                device,
                compact: isCompactHeaderRack || totalCards >= 2,
              ),
            ],
          ],
        );
      },
    );
  }

  List<DeviceCardParam> _capDeviceCardParamsForWidth({
    required TrackId trackId,
    required DeviceCardData device,
    required List<DeviceCardParam> visibleParams,
    required int maxCount,
  }) {
    if (visibleParams.length <= maxCount) {
      return visibleParams;
    }
    final List<DeviceCardParam> capped = visibleParams.take(maxCount).toList();
    if (capped.isEmpty) {
      return capped;
    }
    final strips = widget.controller.arrangementTrackStrips;
    final int stripIdx = trackId.value - 1;
    final String trackKey =
        (stripIdx >= 0 && stripIdx < strips.length)
            ? strips[stripIdx].trackId
            : (widget.controller.selectedInstrumentId ??
                _resolveTrackName(trackId));
    final List<DeviceCardParam> priorityOverflow = <DeviceCardParam>[];
    for (final DeviceCardParam p in device.params) {
      final bool alreadyIncluded = capped.any(
        (DeviceCardParam existing) =>
            existing.id == p.id && existing.name == p.name,
      );
      if (alreadyIncluded) continue;
      final bool hasPeerScrub =
          widget.controller.activePeerKnobScrubFor(
            trackId: trackKey,
            deviceIdx: device.slotIndex,
            paramId: p.name,
          ) !=
          null;
      if (hasPeerScrub) {
        priorityOverflow.insert(0, p);
      } else if (p.name.toLowerCase() == StudioParamKeys.cutoff) {
        priorityOverflow.add(p);
      }
    }
    for (int i = 0; i < priorityOverflow.length && i < capped.length; i++) {
      capped[capped.length - 1 - i] = priorityOverflow[i];
    }
    return capped;
  }
}
