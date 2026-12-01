part of 'hardware_device_rack_strip.dart';

/// Specification for a parameter on an audio device card.
class DeviceParamSpec {
  const DeviceParamSpec({
    required this.id,
    required this.name,
    required this.min,
    required this.max,
    required this.defaultValue,
    required this.unit,
    this.aliases = const <String>[],
    this.enumTags = const <String>[],
    this.isBool = false,
    this.isPath = false,
  });

  final int id;
  final String name, unit;
  final double min, max, defaultValue;
  final List<String> aliases, enumTags;
  final bool isBool, isPath;
}

/// Control rendering and modulation capability classification for [DeviceCardParam].
enum DeviceParamControlKind {
  continuousKnob(supportsModulation: true),
  enumPills(supportsModulation: false),
  booleanToggle(supportsModulation: false),
  assetPath(supportsModulation: false);

  const DeviceParamControlKind({required this.supportsModulation});
  final bool supportsModulation;
}

/// Resolved parameter view model on an active device card.
class DeviceCardParam {
  const DeviceCardParam({
    required this.id,
    required this.name,
    required this.value,
    required this.min,
    required this.max,
    required this.defaultValue,
    required this.unit,
    required this.formattedValue,
    this.enumTags = const <String>[],
    this.isBool = false,
    this.isPath = false,
  });

  final ParamId id;
  final String name, unit, formattedValue;
  final double value, min, max, defaultValue;
  final List<String> enumTags;
  final bool isBool, isPath;

  DeviceParamControlKind get kind {
    if (isBool) return DeviceParamControlKind.booleanToggle;
    if (isPath) return DeviceParamControlKind.assetPath;
    if (enumTags.isNotEmpty) return DeviceParamControlKind.enumPills;
    return DeviceParamControlKind.continuousKnob;
  }
}

/// Resolved device view model representing a single card in the device chain rack.
class DeviceCardData {
  const DeviceCardData({
    required this.id,
    required this.deviceType,
    required this.name,
    required this.slotIndex,
    required this.bypassed,
    required this.params,
    this.modulators = const <ModulatorEntry>[],
  });

  final DeviceId id;
  final String deviceType, name;
  final int slotIndex;
  final bool bypassed;
  final List<DeviceCardParam> params;
  final List<ModulatorEntry> modulators;

  factory DeviceCardData.fromEntry(
    DeviceEntry entry,
    List<ModuleCatalogEntry> catalog, [
    List<ModulatorEntry> modulators = const <ModulatorEntry>[],
    TonaDocumentLens? lens,
    String? trackName,
  ]) {
    final specs = lookupDeviceParamSpecs(entry.deviceType, catalog);
    final slotLensValues = resolveSlotInCodeValues(
      entry: entry,
      lens: lens,
      trackName: trackName,
    );
    final params = <DeviceCardParam>[];

    for (int idx = 0; idx < entry.params.length; idx++) {
      final p = entry.params[idx];
      final specById = findDeviceParamSpec(specs, p.id.value);
      final candidate =
          (idx < slotLensValues.length) ? slotLensValues[idx] : null;
      // Match exact-value AST param or canonical registry name/alias (never blind sparse index).
      final lv =
          (candidate != null &&
                  candidate.numericValue != null &&
                  (candidate.numericValue! - p.value).abs() <= 1e-3 &&
                  !params.any(
                    (e) =>
                        e.name.toLowerCase() ==
                        candidate.paramName.toLowerCase(),
                  ))
              ? candidate
              : slotLensValues.firstWhereOrNull(
                (v) =>
                    v.numericValue != null &&
                    !params.any(
                      (e) => e.name.toLowerCase() == v.paramName.toLowerCase(),
                    ) &&
                    (v.paramName.toLowerCase() == specById.name.toLowerCase() ||
                        specById.aliases.any(
                          (a) => a.toLowerCase() == v.paramName.toLowerCase(),
                        )),
              );
      if (slotLensValues.isNotEmpty &&
          lv == null &&
          specById.name.startsWith('param_')) {
        continue;
      }
      final val = lv?.numericValue ?? p.value;
      final spec =
          lv != null
              ? deviceParamSpecFromLensValue(p.id.value, val, lv, specs)
              : specById;
      final resolvedName = lv?.paramName ?? spec.name;
      if (lv == null &&
          resolvedName.startsWith('param_') &&
          (params.isNotEmpty || specs.isNotEmpty)) {
        continue;
      }
      if (params.any(
        (existing) => existing.name.toLowerCase() == resolvedName.toLowerCase(),
      )) {
        continue;
      }
      params.add(
        DeviceCardParam(
          id: p.id,
          name: resolvedName,
          value: val,
          min: spec.min,
          max: spec.max,
          defaultValue: spec.defaultValue,
          unit: spec.unit,
          formattedValue: formatDeviceParamValue(
            val,
            spec.unit,
            spec.min,
            spec.max,
            paramName: resolvedName,
          ),
          enumTags: spec.enumTags,
          isBool: spec.isBool,
          isPath: spec.isPath,
        ),
      );
    }

    if (slotLensValues.isNotEmpty) {
      for (final lv in slotLensValues) {
        final numVal = lv.numericValue,
            matchedSpec = findDeviceParamSpecByNameOrAlias(specs, lv.paramName);
        if (numVal == null ||
            (matchedSpec == null && entry.params.isEmpty && specs.isNotEmpty) ||
            params.any(
              (e) => e.name.toLowerCase() == lv.paramName.toLowerCase(),
            )) {
          continue;
        }
        final spec = deviceParamSpecFromLensValue(
          matchedSpec?.id ?? (params.length + 1),
          numVal,
          lv,
          specs,
        );
        params.add(
          DeviceCardParam(
            id: ParamId(spec.id),
            name: lv.paramName,
            value: numVal,
            min: spec.min,
            max: spec.max,
            defaultValue: spec.defaultValue,
            unit: spec.unit,
            formattedValue: formatDeviceParamValue(
              numVal,
              spec.unit,
              spec.min,
              spec.max,
              paramName: lv.paramName,
            ),
            enumTags: spec.enumTags,
            isBool: spec.isBool,
            isPath: spec.isPath,
          ),
        );
      }
    } else if (params.isEmpty && entry.params.isNotEmpty) {
      for (final p in entry.params) {
        final spec = findDeviceParamSpec(specs, p.id.value);
        params.add(
          DeviceCardParam(
            id: p.id,
            name: spec.name,
            value: p.value,
            min: spec.min,
            max: spec.max,
            defaultValue: spec.defaultValue,
            unit: spec.unit,
            formattedValue: formatDeviceParamValue(
              p.value,
              spec.unit,
              spec.min,
              spec.max,
              paramName: spec.name,
            ),
            enumTags: spec.enumTags,
            isBool: spec.isBool,
            isPath: spec.isPath,
          ),
        );
      }
    }

    if (params.isEmpty && specs.isNotEmpty) {
      for (final spec in specs) {
        final isDrumGain =
            entry.deviceType.toLowerCase() == 'drum' && spec.name == 'gain';
        final defVal = isDrumGain ? 0.8 : spec.defaultValue,
            defMax = isDrumGain ? 1.0 : spec.max;
        params.add(
          DeviceCardParam(
            id: ParamId(spec.id),
            name: spec.name,
            value: defVal,
            min: spec.min,
            max: defMax,
            defaultValue: defVal,
            unit: spec.unit,
            formattedValue: formatDeviceParamValue(
              defVal,
              spec.unit,
              spec.min,
              defMax,
              paramName: spec.name,
            ),
            enumTags: spec.enumTags,
            isBool: spec.isBool,
            isPath: spec.isPath,
          ),
        );
      }
    } else if (specs.isNotEmpty) {
      _appendMissingPathDeviceParams(params, specs);
    }

    bool resolvedBypassed = entry.bypassed;
    if (lens != null && trackName != null && entry.slotIndex > 0) {
      final chain = lens.deviceChains.firstWhereOrNull(
        (c) => c.trackName == trackName,
      );
      if (chain != null) {
        final effectDevs =
            chain.devices
                .where(
                  (d) =>
                      d.methodName.toLowerCase() != 'slice' &&
                      d.methodName.toLowerCase() != 'chop',
                )
                .toList();
        if (entry.slotIndex - 1 < effectDevs.length) {
          resolvedBypassed = effectDevs[entry.slotIndex - 1].isBypassed;
        }
      }
    }

    return DeviceCardData(
      id: entry.id,
      deviceType: entry.deviceType,
      name: entry.deviceType,
      slotIndex: entry.slotIndex,
      bypassed: resolvedBypassed,
      params: params,
      modulators: modulators
          .where((m) => m.targetDeviceId == entry.id)
          .toList(growable: false),
    );
  }
}

extension _HardwareDeviceRackStripChainResolverPart
    on _HardwareDeviceRackStripState {
  List<DeviceCardData> _resolveDeviceChain(TrackId activeTrackId) {
    final slice = widget.controller.store.devicesSlice;
    final trackEntry =
        slice != null ? _findTrackDevicesEntry(slice, activeTrackId) : null;
    final activeMods = trackEntry?.modulators ?? const <ModulatorEntry>[];
    final activeInst = _findActiveInstrument(activeTrackId);
    List<DeviceCardData> cards = const <DeviceCardData>[];
    if (widget.devices != null) {
      cards = widget.devices!
          .map(
            (e) => DeviceCardData.fromEntry(
              e,
              widget.controller.moduleCatalog,
              activeMods,
              widget.controller.lens,
              activeInst?.instrumentId,
            ),
          )
          .toList(growable: false);
    } else if (trackEntry != null) {
      cards = trackEntry.devices
          .map(
            (e) => DeviceCardData.fromEntry(
              e,
              widget.controller.moduleCatalog,
              activeMods,
              widget.controller.lens,
              activeInst?.instrumentId,
            ),
          )
          .toList(growable: false);
    } else if (widget.controller.lens.instruments.isNotEmpty &&
        activeInst != null) {
      cards = _deriveDevicesFromLens(activeInst);
    }
    final selectedId =
        _effectiveSelectedInstrumentId ?? activeInst?.instrumentId;
    final trackCutoffLens =
        selectedId != null
            ? widget.controller.cutoffLensForTrack(selectedId)
            : widget.controller.activeCutoffLens;
    if (cards.isNotEmpty &&
        trackCutoffLens != null &&
        (selectedId == null || trackCutoffLens.ownerId == selectedId) &&
        !cards.first.deviceType.toLowerCase().contains('drum') &&
        !cards.any(
          (c) => c.params.any((p) => p.name.toLowerCase() == 'cutoff'),
        )) {
      final hz =
          trackCutoffLens.numericValue ??
          widget.controller.activeTrackFilterCutoffHz;
      final first = cards.first;
      cards = <DeviceCardData>[
        DeviceCardData(
          id: first.id,
          deviceType: first.deviceType,
          name: first.name,
          slotIndex: first.slotIndex,
          bypassed: first.bypassed,
          modulators: first.modulators,
          params: <DeviceCardParam>[
            ...first.params,
            DeviceCardParam(
              id: const ParamId(99),
              name: 'cutoff',
              value: hz,
              min: 20.0,
              max: 20000.0,
              defaultValue: 1200.0,
              unit: 'Hz',
              formattedValue: formatDeviceParamValue(hz, 'Hz', 20.0, 20000.0),
            ),
          ],
        ),
        ...cards.skip(1),
      ];
    }
    return cards;
  }

  TrackDevicesEntry? _findTrackDevicesEntry(
    DevicesSlice slice,
    TrackId activeTrackId,
  ) {
    for (final td in slice.trackDevices) {
      if (td.trackId == activeTrackId) return td;
    }
    final sel = _effectiveSelectedInstrumentId;
    final strips = widget.controller.arrangementTrackStrips;
    final idx = strips.indexWhere((s) => s.trackId == sel);
    if (idx >= 0) {
      for (final td in slice.trackDevices) {
        if (td.trackId.value == idx + 1 || td.trackId.value == idx) return td;
      }
    }
    if (slice.trackDevices.length == 1 && strips.isEmpty) {
      return slice.trackDevices.first;
    }
    return null;
  }

  InstrumentRoutingLens? _findActiveInstrument([TrackId? activeTrackId]) {
    final sel = _effectiveSelectedInstrumentId;
    final instruments = widget.controller.lens.instruments;
    if (sel != null) {
      final matched = instruments.firstWhereOrNull(
        (i) => i.instrumentId == sel,
      );
      if (matched != null) return matched;
      final strip = widget.controller.arrangementTrackStrips.firstWhereOrNull(
        (s) => s.trackId == sel || s.name == sel,
      );
      if (strip != null) {
        final byStrip = instruments.firstWhereOrNull(
          (i) => i.instrumentId.toLowerCase() == strip.name.toLowerCase(),
        );
        if (byStrip != null) return byStrip;
      }
    }
    if (activeTrackId != null) {
      final tName = _resolveTrackName(activeTrackId).toLowerCase();
      final byTrack = instruments.firstWhereOrNull(
        (i) => i.instrumentId.toLowerCase() == tName,
      );
      if (byTrack != null) return byTrack;
      if (activeTrackId.value >= 1 &&
          activeTrackId.value <= instruments.length) {
        return instruments[activeTrackId.value - 1];
      }
    }
    return instruments.firstOrNull;
  }

  List<DeviceCardData> _deriveDevicesFromLens(InstrumentRoutingLens inst) {
    final result = <DeviceCardData>[];
    final chainLens = widget.controller.lens.deviceChains.firstWhereOrNull(
      (c) => c.trackName == inst.instrumentId,
    );
    final instParams = _extractParamsForOwner(
      inst.instrumentId,
      inst.moduleType,
      span: chainLens?.baseSpan,
    );
    result.add(
      DeviceCardData(
        id: const DeviceId(1),
        deviceType: inst.moduleType,
        name: inst.moduleType,
        slotIndex: 0,
        bypassed: widget.controller.isModuleBypassed(inst.instrumentId),
        params: instParams,
      ),
    );

    if (chainLens != null && chainLens.devices.isNotEmpty) {
      for (int i = 0; i < chainLens.devices.length; i++) {
        final dev = chainLens.devices[i];
        final matchedFx =
            (i < inst.effects.length)
                ? inst.effects[i]
                : inst.effects.firstWhereOrNull(
                  (fx) =>
                      fx.effectId.toLowerCase() == dev.methodName.toLowerCase(),
                );
        final resolvedType = matchedFx?.moduleType ?? dev.methodName;
        final ownerId = matchedFx?.effectId ?? dev.methodName;
        final fxParams = _extractParamsForOwner(
          ownerId,
          resolvedType,
          fallbackOwnerId: inst.instrumentId,
          span: dev.span,
        );
        result.add(
          DeviceCardData(
            id: DeviceId(i + 2),
            deviceType: resolvedType,
            name: dev.methodName,
            slotIndex: i + 1,
            bypassed:
                dev.isBypassed ||
                widget.controller.isModuleBypassed(ownerId) ||
                widget.controller.isModuleBypassed(dev.methodName),
            params: fxParams,
          ),
        );
      }
      return result;
    }

    for (int i = 0; i < inst.effects.length; i++) {
      final fx = inst.effects[i];
      final fxParams = _extractParamsForOwner(fx.effectId, fx.moduleType);
      result.add(
        DeviceCardData(
          id: DeviceId(i + 2),
          deviceType: fx.moduleType,
          name: fx.moduleType,
          slotIndex: i + 1,
          bypassed: widget.controller.isModuleBypassed(fx.effectId),
          params: fxParams,
        ),
      );
    }
    return result;
  }

  List<DeviceCardParam> _extractParamsForOwner(
    String ownerId,
    String moduleType, {
    String? fallbackOwnerId,
    SourceByteSpan? span,
  }) {
    final specs = lookupDeviceParamSpecs(
      moduleType,
      widget.controller.moduleCatalog,
    );
    final lensValues = widget.controller.lens.inCodeValues
        .where((v) {
          if (span != null &&
              span.endByte > span.startByte &&
              v.span.endByte > 0) {
            if (v.span.startByte >= span.startByte &&
                v.span.endByte <= span.endByte) {
              return true;
            }
          }
          if (v.ownerId == ownerId) return true;
          return fallbackOwnerId != null &&
              v.ownerId == fallbackOwnerId &&
              span == null;
        })
        .toList(growable: false);
    final result = <DeviceCardParam>[];
    for (final spec in specs) {
      final matched = lensValues.firstWhereOrNull(
        (v) =>
            v.paramName.toLowerCase() == spec.name.toLowerCase() ||
            spec.aliases.any(
              (a) => a.toLowerCase() == v.paramName.toLowerCase(),
            ),
      );
      final val = matched?.numericValue ?? spec.defaultValue;
      final paramName = matched?.paramName ?? spec.name;
      final skipAliasUnit =
          matched != null &&
          (matched.unit == null || matched.unit!.isEmpty) &&
          matched.minVal == 0.0 &&
          matched.maxVal == 1.0 &&
          val >= 0.0 &&
          val <= 1.0 &&
          spec.unit.isNotEmpty &&
          (spec.name.toLowerCase() != matched.paramName.toLowerCase() ||
              (spec.aliases.isNotEmpty &&
                  spec.aliases.first.toLowerCase() !=
                      matched.paramName.toLowerCase()));
      final pMin = skipAliasUnit ? 0.0 : spec.min,
          pMax = skipAliasUnit ? 1.0 : spec.max;
      final pUnit = skipAliasUnit ? '' : spec.unit;
      if (!result.any((p) => p.name.toLowerCase() == paramName.toLowerCase())) {
        result.add(
          DeviceCardParam(
            id: ParamId(spec.id),
            name: paramName,
            value: val,
            min: pMin,
            max: pMax,
            defaultValue: spec.defaultValue,
            unit: pUnit,
            formattedValue: formatDeviceParamValue(
              val,
              pUnit,
              pMin,
              pMax,
              paramName: paramName,
            ),
            enumTags: spec.enumTags,
            isBool: spec.isBool,
            isPath: spec.isPath,
          ),
        );
      }
    }
    for (final lv in lensValues) {
      final numVal = lv.numericValue;
      if (numVal != null &&
          !result.any(
            (p) => p.name.toLowerCase() == lv.paramName.toLowerCase(),
          )) {
        final unitStr = lv.unit ?? '';
        result.add(
          DeviceCardParam(
            id: ParamId(result.length + 1),
            name: lv.paramName,
            value: numVal,
            min: lv.minVal,
            max: lv.maxVal,
            defaultValue: numVal,
            unit: unitStr,
            formattedValue: formatDeviceParamValue(
              numVal,
              unitStr,
              lv.minVal,
              lv.maxVal,
              paramName: lv.paramName,
            ),
          ),
        );
      }
    }
    return result;
  }
}

/// Immutable per-slot topology fingerprint used to detect external chain reorders or removals (`M41.10`).
final class _RenderedDeviceSlotSignature {
  const _RenderedDeviceSlotSignature({
    required this.deviceId,
    required this.deviceTypeLower,
    required this.slotIndex,
  });

  final int deviceId;
  final String deviceTypeLower;
  final int slotIndex;

  @override
  bool operator ==(Object other) =>
      other is _RenderedDeviceSlotSignature &&
      other.deviceId == deviceId &&
      other.deviceTypeLower == deviceTypeLower &&
      other.slotIndex == slotIndex;

  @override
  int get hashCode => Object.hash(deviceId, deviceTypeLower, slotIndex);
}

/// Snapshot of local optimistic overrides attached to a single device card prior to reorder/remove (`M41.10`).
final class _DeviceSlotLocalSnapshot {
  const _DeviceSlotLocalSnapshot({
    required this.deviceTypeLower,
    required this.paramValues,
    required this.lastAstValues,
    required this.modulatorDepths,
    required this.bypassState,
    required this.lastAstBypass,
    required this.sidechainSource,
    required this.hasSidechainOverride,
    required this.selectedModulatorId,
    required this.hasSelectedModulator,
  });

  final String deviceTypeLower;
  final Map<int, double> paramValues;
  final Map<int, double> lastAstValues;
  final Map<(int, int), double> modulatorDepths;
  final bool? bypassState;
  final bool? lastAstBypass;
  final String? sidechainSource;
  final bool hasSidechainOverride;
  final int? selectedModulatorId;
  final bool hasSelectedModulator;
}

extension _HardwareDeviceRackStripOverrideHygienePart
    on _HardwareDeviceRackStripState {
  List<_RenderedDeviceSlotSignature> _buildSlotSignatures(
    List<DeviceCardData> cards,
  ) => <_RenderedDeviceSlotSignature>[
    for (final DeviceCardData c in cards)
      _RenderedDeviceSlotSignature(
        deviceId: c.id.value,
        deviceTypeLower: c.deviceType.trim().toLowerCase(),
        slotIndex: c.slotIndex,
      ),
  ];

  void _recordRenderedChainSignature(
    TrackId trackId,
    List<DeviceCardData> cards,
  ) {
    _lastChainSlotsByTrack[trackId.value] = _buildSlotSignatures(cards);
  }

  _DeviceSlotLocalSnapshot _snapshotDeviceSlotOverrides(
    TrackId trackId,
    DeviceCardData card,
  ) {
    final prefix = '${trackId.value}_${card.id.value}_';
    final paramValues = <int, double>{};
    _localParamValues.forEach((String k, double v) {
      if (k.startsWith(prefix)) {
        final pid = int.tryParse(k.substring(prefix.length));
        if (pid != null) paramValues[pid] = v;
      }
    });
    final lastAst = <int, double>{};
    _lastAstValues.forEach((String k, double v) {
      if (k.startsWith(prefix)) {
        final pid = int.tryParse(k.substring(prefix.length));
        if (pid != null) lastAst[pid] = v;
      }
    });
    final modNeedle = '::${card.id.value}::';
    final modDepths = <(int, int), double>{};
    _localModulatorDepths.forEach((String k, double v) {
      final midIdx = k.indexOf(modNeedle);
      if (midIdx > 0) {
        final modId = int.tryParse(k.substring(0, midIdx));
        final paramId = int.tryParse(k.substring(midIdx + modNeedle.length));
        if (modId != null && paramId != null) {
          modDepths[(modId, paramId)] = v;
        }
      }
    });
    final scKey = '${trackId.value}_${card.id.value}';
    return _DeviceSlotLocalSnapshot(
      deviceTypeLower: card.deviceType.trim().toLowerCase(),
      paramValues: paramValues,
      lastAstValues: lastAst,
      modulatorDepths: modDepths,
      bypassState: _localBypassStates[card.id.value],
      lastAstBypass: _lastAstBypassStates[card.id.value],
      sidechainSource: _localSidechainSources[scKey],
      hasSidechainOverride: _localSidechainSources.containsKey(scKey),
      selectedModulatorId: _selectedModulatorIds[card.id.value],
      hasSelectedModulator: _selectedModulatorIds.containsKey(card.id.value),
    );
  }

  void _purgeDeviceOverridesForId(TrackId trackId, int deviceIdVal) {
    final prefix = '${trackId.value}_${deviceIdVal}_';
    _localParamValues.removeWhere((String k, _) => k.startsWith(prefix));
    _lastAstValues.removeWhere((String k, _) => k.startsWith(prefix));
    final modNeedle = '::$deviceIdVal::';
    _localModulatorDepths.removeWhere((String k, _) => k.contains(modNeedle));
    _localBypassStates.remove(deviceIdVal);
    _lastAstBypassStates.remove(deviceIdVal);
    _localSidechainSources.remove('${trackId.value}_$deviceIdVal');
    _selectedModulatorIds.remove(deviceIdVal);
    _hoveredDeviceCardIds.remove(deviceIdVal);
    if (_primaryCutoffParamKey != null &&
        _primaryCutoffParamKey!.startsWith(prefix)) {
      _primaryCutoffParamKey = null;
    }
  }

  void _clearAllOverridesForTrack(
    TrackId trackId,
    Iterable<int> knownDeviceIds,
  ) {
    final trackPrefix = '${trackId.value}_';
    _localParamValues.removeWhere((String k, _) => k.startsWith(trackPrefix));
    _lastAstValues.removeWhere((String k, _) => k.startsWith(trackPrefix));
    _localSidechainSources.removeWhere(
      (String k, _) => k.startsWith(trackPrefix),
    );
    for (final idVal in knownDeviceIds) {
      _purgeDeviceOverridesForId(trackId, idVal);
    }
  }

  void _restoreDeviceSlotOverrides(
    TrackId trackId,
    DeviceCardData targetCard,
    _DeviceSlotLocalSnapshot snap,
  ) {
    if (targetCard.deviceType.trim().toLowerCase() != snap.deviceTypeLower) {
      return;
    }
    for (final MapEntry<int, double> e in snap.lastAstValues.entries) {
      _lastAstValues[_paramKey(trackId, targetCard.id, ParamId(e.key))] =
          e.value;
    }
    for (final MapEntry<int, double> e in snap.paramValues.entries) {
      _localParamValues[_paramKey(trackId, targetCard.id, ParamId(e.key))] =
          e.value;
    }
    for (final MapEntry<(int, int), double> e in snap.modulatorDepths.entries) {
      _localModulatorDepths[_modDepthKey(
            e.key.$1,
            targetCard.id,
            ParamId(e.key.$2),
          )] =
          e.value;
    }
    if (snap.lastAstBypass != null) {
      _lastAstBypassStates[targetCard.id.value] = snap.lastAstBypass!;
    }
    if (snap.bypassState != null && snap.bypassState != targetCard.bypassed) {
      _localBypassStates[targetCard.id.value] = snap.bypassState!;
    }
    if (snap.hasSidechainOverride) {
      _localSidechainSources['${trackId.value}_${targetCard.id.value}'] =
          snap.sidechainSource;
    }
    if (snap.hasSelectedModulator) {
      _selectedModulatorIds[targetCard.id.value] = snap.selectedModulatorId;
    }
  }

  void _scrubStaleControllerBypassKeys(
    TrackId trackId,
    Iterable<DeviceCardData> cards,
  ) {
    final inst = _findActiveInstrument(trackId);
    final hasAstChain =
        inst != null &&
        widget.controller.lens.deviceChains.any(
          (c) => c.trackName == inst.instrumentId,
        );
    final dc = widget.controller.deviceChain;
    for (final c in cards) {
      final keys = <String>{
        '${c.id.value}',
        if (hasAstChain) ...<String>[
          c.deviceType,
          c.name,
          c.deviceType.toLowerCase(),
          c.name.toLowerCase(),
        ],
      };
      for (final k in keys) {
        if (dc.isModuleBypassed(k)) {
          dc.toggleModuleBypass(k);
        }
      }
    }
    if (hasAstChain) {
      widget.controller.syncStoreSlicesFromCurrentState();
    }
  }

  void _reconcileDeviceChainTopology(
    TrackId activeTrackId,
    List<DeviceCardData> currentCards,
  ) {
    final nextSigs = _buildSlotSignatures(currentCards);
    final prevSigs = _lastChainSlotsByTrack[activeTrackId.value];
    final activeIds = <int>{for (final c in currentCards) c.id.value};

    if (prevSigs != null) {
      var changed = prevSigs.length != nextSigs.length;
      if (!changed) {
        for (int i = 0; i < nextSigs.length; i++) {
          if (prevSigs[i] != nextSigs[i]) {
            changed = true;
            break;
          }
        }
      }
      if (changed) {
        final unionIds = <int>{
          ...activeIds,
          for (final s in prevSigs) s.deviceId,
        };
        _clearAllOverridesForTrack(activeTrackId, unionIds);
      }
    }
    _lastChainSlotsByTrack[activeTrackId.value] = nextSigs;
  }
}
