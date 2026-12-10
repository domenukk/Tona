part of 'device_rack_controls.dart';

/// Formats raw engine parameter identifiers (e.g. `low_freq`, `high_freq`,
/// `peak1_gain`, `pre_delay`) into clean musical UI labels without underscores.
String formatDeviceParamLabel(String rawName) {
  final trimmed = rawName.trim();
  if (trimmed.isEmpty) {
    return '';
  }
  final lower = trimmed.toLowerCase();
  const explicitLabels = <String, String>{
    'low_freq': 'Low Freq',
    'high_freq': 'High Freq',
    'mid_freq': 'Mid Freq',
    'peak1_freq': 'Mid Freq',
    'peak2_freq': 'Mid 2 Freq',
    'low_gain': 'Low Gain',
    'high_gain': 'High Gain',
    'mid_gain': 'Mid Gain',
    'peak1_gain': 'Mid Gain',
    'peak2_gain': 'Mid 2 Gain',
    'low_q': 'Low Q',
    'mid_q': 'Mid Q',
    'high_q': 'High Q',
    'peak1_q': 'Mid Q',
    'peak2_q': 'Mid 2 Q',
    'pre_delay': 'Pre-Delay',
    'room_size': 'Room Size',
    'stereo_width': 'Width',
    'dry_wet': 'Dry/Wet',
    'makeup_gain': 'Makeup',
    'knee_db': 'Knee',
    'lfo_rate': 'LFO Rate',
    'lfo_depth': 'LFO Depth',
    'mod_rate': 'Mod Rate',
    'mod_depth': 'Mod Depth',
    'env_amount': 'Env Amt',
    'filter_env': 'Filter Env',
    'sub_level': 'Sub Level',
    'noise_level': 'Noise',
    'sample_rate': 'Rate',
    'bit_depth': 'Bits',
    'input_gain': 'Input',
    'output_gain': 'Output',
    'target_loudness': 'Target',
    'input_dbu': 'In dBu',
    'stereo_mode': 'Stereo',
    'dc_block': 'DC Block',
    'model_path': 'Model',
  };
  final mapped = explicitLabels[lower];
  if (mapped != null) {
    return mapped;
  }
  if (!trimmed.contains('_')) {
    return trimmed.length == 1
        ? trimmed.toUpperCase()
        : '${trimmed[0].toUpperCase()}${trimmed.substring(1)}';
  }
  final Set<String> uppercaseAcronyms = <String>{
    TonaUnit.hz.suffix,
    TonaUnit.db.suffix,
    TonaUnit.ms.suffix,
    'lfo',
    'fm',
    'am',
    'eq',
    'fx',
    'hp',
    'lp',
    'bp',
    'q',
    'cv',
    TonaUnit.bpm.suffix,
    'nam',
    'dc',
    TonaUnit.dbu.suffix,
  };
  final words = <String>[];
  for (final rawPart in trimmed.split('_')) {
    if (rawPart.isEmpty) {
      continue;
    }
    final lp = rawPart.toLowerCase();
    if (uppercaseAcronyms.contains(lp)) {
      if (lp == TonaUnit.db.suffix) {
        words.add(TonaUnit.db.symbol);
      } else if (lp == TonaUnit.dbu.suffix) {
        words.add(TonaUnit.dbu.symbol);
      } else if (lp == TonaUnit.hz.suffix) {
        words.add(TonaUnit.hz.symbol);
      } else {
        words.add(lp.toUpperCase());
      }
    } else {
      words.add('${lp[0].toUpperCase()}${lp.substring(1)}');
    }
  }
  return words.join(' ');
}

List<DeviceCardParam> selectVisibleDeviceParams(
  List<DeviceCardParam> params,
  bool compact,
) {
  if (compact) {
    final compactList =
        (params.any((p) => p.enumTags.isNotEmpty) &&
                    params.where((p) => p.enumTags.isEmpty).length >= 2
                ? params.where((p) => p.enumTags.isEmpty).take(4)
                : params.take(4))
            .toList();
    final extraCutoff =
        compactList.any((p) => p.name.toLowerCase() == 'cutoff')
            ? null
            : params.firstWhereOrNull((p) => p.name.toLowerCase() == 'cutoff');
    if (extraCutoff != null) {
      if (compactList.length >= 4) {
        compactList.removeLast();
      }
      compactList.add(extraCutoff);
    }
    return compactList;
  }
  if (params.any((p) => p.name == 'high_gain') &&
      params.any((p) => p.name == 'low_gain')) {
    const eqOrder = <String>[
      'low_freq',
      'low_gain',
      'peak1_freq',
      'peak1_gain',
      'high_freq',
      'high_gain',
    ];
    final eqParams = <DeviceCardParam>[
      for (final name in eqOrder) ...params.where((p) => p.name == name),
    ];
    if (eqParams.length >= 6) {
      return eqParams.take(6).toList();
    }
  }
  final base =
      params.take(params.any((p) => p.enumTags.isNotEmpty) ? 3 : 6).toList();
  final extraCutoff =
      base.any((p) => p.name.toLowerCase() == 'cutoff')
          ? null
          : params.firstWhereOrNull((p) => p.name.toLowerCase() == 'cutoff');
  if (extraCutoff != null) {
    base.add(extraCutoff);
  }
  final extraBool =
      base.any((p) => p.isBool)
          ? null
          : params.firstWhereOrNull((p) => p.isBool);
  if (extraBool != null) {
    base.add(extraBool);
  }
  final extraPath =
      base.any((p) => p.isPath)
          ? null
          : params.firstWhereOrNull((p) => p.isPath);
  if (extraPath != null) {
    base.add(extraPath);
  }
  return base;
}

DeviceParamSpec findDeviceParamSpec(
  List<DeviceParamSpec> specs,
  int paramIdVal,
) {
  for (final s in specs) {
    if (s.id == paramIdVal) {
      return s;
    }
  }
  if (paramIdVal > 0 && paramIdVal <= specs.length) {
    return specs[paramIdVal - 1];
  }
  if (paramIdVal >= 0 && paramIdVal < specs.length) {
    return specs[paramIdVal];
  }
  return DeviceParamSpec(
    id: paramIdVal,
    name: 'param_$paramIdVal',
    min: 0.0,
    max: 1.0,
    defaultValue: 0.5,
    unit: '',
  );
}

DeviceParamSpec? findDeviceParamSpecByNameOrAlias(
  List<DeviceParamSpec> specs,
  String paramName,
) {
  final lower = paramName.toLowerCase();
  for (final s in specs) {
    if (s.name.toLowerCase() == lower) {
      return s;
    }
  }
  for (final s in specs) {
    if (s.aliases.any((a) => a.toLowerCase() == lower)) {
      return s;
    }
  }
  return null;
}

DeviceParamSpec deviceParamSpecFromLensValue(
  int paramId,
  double val,
  InCodeValueLens lv,
  List<DeviceParamSpec> specs,
) {
  final matchedSpec = findDeviceParamSpecByNameOrAlias(specs, lv.paramName);
  final isUnitlessNormalized =
      (lv.unit == null || lv.unit!.isEmpty) &&
      lv.minVal == 0.0 &&
      lv.maxVal == 1.0 &&
      val >= 0.0 &&
      val <= 1.0;
  final skipAliasUnitSpec =
      isUnitlessNormalized &&
      matchedSpec != null &&
      matchedSpec.unit.isNotEmpty &&
      (matchedSpec.name.toLowerCase() != lv.paramName.toLowerCase() ||
          (matchedSpec.aliases.isNotEmpty &&
              matchedSpec.aliases.first.toLowerCase() !=
                  lv.paramName.toLowerCase()));
  if (skipAliasUnitSpec) {
    return DeviceParamSpec(
      id: paramId,
      name: lv.paramName,
      min: 0.0,
      max: 1.0,
      defaultValue: lv.defaultVal,
      unit: '',
      enumTags: matchedSpec.enumTags,
      isBool: matchedSpec.isBool,
      isPath: matchedSpec.isPath,
    );
  }
  final lvUnit = TonaUnit.parse(lv.unit);
  final specUnit = TonaUnit.parse(matchedSpec?.unit);
  final bool specHasSecondsBoundsInMs =
      lvUnit == TonaUnit.ms &&
      matchedSpec != null &&
      matchedSpec.min < TonaUnit.secondsMinBoundForMsHeuristic &&
      matchedSpec.max <= TonaUnit.secondsMaxBoundForMsHeuristic;
  final unitMatchesSpec =
      !specHasSecondsBoundsInMs &&
      (lvUnit == TonaUnit.normalized ||
          (matchedSpec != null &&
              (lvUnit == TonaUnit.other
                  ? matchedSpec.unit.toLowerCase() == lv.unit!.toLowerCase()
                  : specUnit == lvUnit)));
  if (matchedSpec != null &&
      unitMatchesSpec &&
      val >= matchedSpec.min &&
      val <= matchedSpec.max) {
    return matchedSpec;
  }
  final double unitScale =
      (lvUnit == TonaUnit.ms &&
              lv.minVal < TonaUnit.secondsMinBoundForMsHeuristic &&
              lv.maxVal <= TonaUnit.secondsMaxBoundForMsHeuristic)
          ? TonaUnit.secondsToMsScale
          : ((lvUnit == TonaUnit.khz &&
                  specUnit == TonaUnit.hz &&
                  lv.maxVal > TonaUnit.hzMinMaxBoundForKhzHeuristic)
              ? TonaUnit.hzToKhzScale
              : TonaUnit.identityScale);
  return DeviceParamSpec(
    id: paramId,
    name: lv.paramName,
    min: math.min(lv.minVal * unitScale, val),
    max: math.max(lv.maxVal * unitScale, val),
    defaultValue: lv.defaultVal * unitScale,
    unit: lv.unit ?? matchedSpec?.unit ?? '',
    enumTags: matchedSpec?.enumTags ?? const <String>[],
    isBool: matchedSpec?.isBool ?? false,
    isPath: matchedSpec?.isPath ?? false,
  );
}

const Set<String> _kNonDeviceParamNames = <String>{
  'bpm',
  'tempo',
  'root',
  'scale',
  'duration',
  'dur',
  'db',
  'vol',
  'repeat',
  'step',
  'hits',
  'steps',
};

List<InCodeValueLens> resolveSlotInCodeValues({
  required DeviceEntry entry,
  required TonaDocumentLens? lens,
  required String? trackName,
}) {
  if (lens == null || lens.inCodeValues.isEmpty) {
    return const <InCodeValueLens>[];
  }
  final ownerLower = (trackName ?? '').toLowerCase();
  final deviceLower = entry.deviceType.toLowerCase();
  final inst =
      ownerLower.isNotEmpty
          ? lens.instruments.firstWhereOrNull(
            (i) => i.instrumentId.toLowerCase() == ownerLower,
          )
          : lens.instruments.firstOrNull;
  final matchedInstFx = inst?.effects.firstWhereOrNull(
    (fx) =>
        fx.effectId.toLowerCase() == deviceLower ||
        fx.moduleType.toLowerCase() == deviceLower,
  );
  final chain =
      trackName != null
          ? lens.deviceChains.firstWhereOrNull((c) => c.trackName == trackName)
          : lens.deviceChains.firstOrNull;
  if (chain != null) {
    final effectDevices = chain.devices
        .where(
          (d) =>
              d.methodName.toLowerCase() != 'slice' &&
              d.methodName.toLowerCase() != 'chop',
        )
        .toList(growable: false);
    final matchedChainDev = effectDevices.firstWhereOrNull(
      (d) =>
          d.methodName.toLowerCase() == deviceLower ||
          (entry.slotIndex > 0 &&
              effectDevices.indexOf(d) == entry.slotIndex - 1),
    );
    final isBaseSlot =
        entry.slotIndex == 0 &&
        matchedChainDev == null &&
        matchedInstFx == null;
    final targetSpan =
        isBaseSlot
            ? chain.baseSpan
            : (matchedChainDev?.span ??
                matchedInstFx?.hopSpan ??
                ((inst != null &&
                        entry.slotIndex > 0 &&
                        entry.slotIndex - 1 < inst.effects.length)
                    ? inst.effects[entry.slotIndex - 1].hopSpan
                    : null));
    if (targetSpan != null && targetSpan.endByte > targetSpan.startByte) {
      final inSpan = lens.inCodeValues
          .where(
            (v) =>
                v.numericValue != null &&
                !_kNonDeviceParamNames.contains(v.paramName.toLowerCase()) &&
                v.span.startByte >= targetSpan.startByte &&
                v.span.endByte <= targetSpan.endByte,
          )
          .toList(growable: false);
      if (inSpan.isNotEmpty ||
          (entry.slotIndex > 0 && effectDevices.isNotEmpty)) {
        return inSpan;
      }
    }
  }
  return lens.inCodeValues
      .where((v) {
        if (v.numericValue == null ||
            _kNonDeviceParamNames.contains(v.paramName.toLowerCase())) {
          return false;
        }
        if (entry.slotIndex == 0 && matchedInstFx == null) {
          final declEnd = math.max(
            chain?.declarationSpan.endByte ?? 0,
            inst?.declarationSpan.endByte ?? 0,
          );
          if (declEnd > 0 && v.span.endByte > 0 && v.span.startByte > declEnd) {
            return false;
          }
        }
        final ownerVal = v.ownerId.toLowerCase().replaceAll('_', '');
        final devVal = deviceLower.replaceAll('_', '');
        if (ownerVal == devVal ||
            (ownerVal.isNotEmpty &&
                devVal.isNotEmpty &&
                (devVal.contains(ownerVal) || ownerVal.contains(devVal)))) {
          return true;
        }
        if (matchedInstFx != null &&
            (v.ownerId.toLowerCase() == matchedInstFx.effectId.toLowerCase() ||
                v.ownerId.toLowerCase() ==
                    matchedInstFx.moduleType.toLowerCase())) {
          return true;
        }
        if (matchedInstFx != null &&
            matchedInstFx.hopSpan.endByte > matchedInstFx.hopSpan.startByte &&
            v.span.startByte >= matchedInstFx.hopSpan.startByte &&
            v.span.endByte <= matchedInstFx.hopSpan.endByte) {
          return true;
        }
        if (entry.slotIndex == 0 &&
            matchedInstFx == null &&
            ownerLower.isNotEmpty &&
            (v.ownerId.toLowerCase() == ownerLower ||
                (inst != null &&
                    (v.ownerId.toLowerCase() == inst.moduleType.toLowerCase() ||
                        ownerVal ==
                            inst.moduleType.toLowerCase().replaceAll(
                              '_',
                              '',
                            ))))) {
          if (inst != null &&
              inst.effects.any(
                (fx) =>
                    v.span.startByte >= fx.hopSpan.startByte &&
                    v.span.endByte <= fx.hopSpan.endByte,
              )) {
            return false;
          }
          if (chain != null &&
              chain.devices.any(
                (d) =>
                    d.methodName.toLowerCase() != 'slice' &&
                    d.methodName.toLowerCase() != 'chop' &&
                    v.span.startByte >= d.span.startByte &&
                    v.span.endByte <= d.span.endByte,
              )) {
            return false;
          }
          return true;
        }
        return false;
      })
      .toList(growable: false);
}

String _resolveMacroOrParamName(
  ModuleParameterSpec param,
  List<String> macroParams,
) {
  for (final m in macroParams) {
    if (m.toLowerCase() == param.name.toLowerCase() ||
        param.aliases.any((a) => a.toLowerCase() == m.toLowerCase())) {
      return m;
    }
  }
  return param.name;
}

String sanitizeAlnum(String input) {
  final buf = StringBuffer();
  for (final unit in input.toLowerCase().codeUnits) {
    if ((unit >= 0x61 && unit <= 0x7A) || (unit >= 0x30 && unit <= 0x39)) {
      buf.writeCharCode(unit);
    }
  }
  return buf.toString();
}

List<DeviceParamSpec> lookupDeviceParamSpecs(
  String deviceType,
  List<ModuleCatalogEntry> catalog,
) {
  final norm = sanitizeAlnum(deviceType);
  const skipped = <String>{
    'in',
    'in_audio',
    'audio_in',
    'input',
    'sidechain',
    'midi',
    'bypass',
    'param_mod_id',
  };
  for (final cat in catalog) {
    final catNorm = sanitizeAlnum(cat.canonicalName);
    if (catNorm == norm ||
        (catNorm.length >= 6 && norm.startsWith(catNorm)) ||
        cat.aliases.any((a) => sanitizeAlnum(a) == norm)) {
      final filtered = cat.parameters
          .where((p) => !skipped.contains(p.name.toLowerCase()))
          .toList(growable: false);
      if (filtered.isNotEmpty) {
        return <DeviceParamSpec>[
          for (int i = 0; i < filtered.length; i++)
            DeviceParamSpec(
              id: i + 1,
              name: _resolveMacroOrParamName(filtered[i], cat.macroParameters),
              min: filtered[i].minValue,
              max: filtered[i].maxValue,
              defaultValue: filtered[i].defaultValue,
              unit:
                  (filtered[i].minValue == 0.0 &&
                          (filtered[i].maxValue - 1.0).abs() <= 1e-4 &&
                          TonaUnit.parse(
                            filtered[i].unit,
                          ).suppressesNormalizedCatalogUnit)
                      ? ''
                      : filtered[i].unit,
              aliases: <String>[filtered[i].name, ...filtered[i].aliases],
              enumTags: filtered[i].enumTags,
              isBool: filtered[i].isBool,
              isPath: filtered[i].isPath,
            ),
        ];
      }
    }
  }
  return const <DeviceParamSpec>[];
}

String formatDeviceParamValue(
  double val,
  String unit,
  double min,
  double max, {
  String? paramName,
}) {
  final parsedUnit = TonaUnit.parse(unit);
  final isNormalizedZeroToOne =
      min == 0.0 && (max - 1.0).abs() <= 1e-4 && val >= 0.0 && val <= 1.0;
  switch (parsedUnit) {
    case TonaUnit.hz:
      if (isNormalizedZeroToOne) {
        return '${(val * 100).round()}%';
      }
      if (val >= TonaUnit.hzToKhzThreshold) {
        return '${(val * TonaUnit.hzToKhzScale).toStringAsFixed(1)} ${TonaUnit.khz.symbol}';
      }
      if (val < 10.0 && (val - val.roundToDouble()).abs() >= 0.01) {
        final hasHundredths =
            (val * 10.0 - (val * 10.0).roundToDouble()).abs() >= 0.01;
        return '${val.toStringAsFixed(hasHundredths ? 2 : 1)} ${TonaUnit.hz.symbol}';
      }
      return '${val.toStringAsFixed(0)} ${TonaUnit.hz.symbol}';
    case TonaUnit.khz:
      return '${val.toStringAsFixed(1)} ${TonaUnit.khz.symbol}';
    case TonaUnit.ms:
      if (isNormalizedZeroToOne) {
        return '${(val * 100).round()}%';
      }
      return (val >= 1.0 && (val - val.roundToDouble()).abs() < 0.05)
          ? '${val.round()} ${TonaUnit.ms.symbol}'
          : '${val.toStringAsFixed(1)} ${TonaUnit.ms.symbol}';
    case TonaUnit.db:
      return '${val.toStringAsFixed(1)} ${TonaUnit.db.symbol}';
    case TonaUnit.seconds:
      return '${val.toStringAsFixed(2)} ${TonaUnit.seconds.symbol}';
    case TonaUnit.cents:
      return '${val.toStringAsFixed(0)} ${TonaUnit.cents.symbol}';
    case TonaUnit.semitones:
      if (isNormalizedZeroToOne) {
        return '${(val * 100).round()}%';
      }
      if (val.abs() < 10.0 && (val - val.roundToDouble()).abs() >= 0.01) {
        final hasHundredths =
            (val * 10.0 - (val * 10.0).roundToDouble()).abs() >= 0.01;
        return '${val.toStringAsFixed(hasHundredths ? 2 : 1)} ${TonaUnit.semitones.symbol}';
      }
      return '${val.toStringAsFixed(0)} ${TonaUnit.semitones.symbol}';
    case TonaUnit.dbu:
    case TonaUnit.percent:
    case TonaUnit.bpm:
    case TonaUnit.beats:
    case TonaUnit.bars:
    case TonaUnit.other:
    case TonaUnit.normalized:
      break;
  }
  if (unit.isEmpty) {
    final lowerName = (paramName ?? '').toLowerCase();
    if (lowerName == 'slice' ||
        lowerName == 'slices' ||
        lowerName == 'pitch' ||
        lowerName == 'voices') {
      return (val - val.roundToDouble()).abs() < 1e-4
          ? '${val.round()}'
          : val.toStringAsFixed(2);
    }
    if (lowerName == 'start' || lowerName == 'end') {
      return val.toStringAsFixed(2);
    }
    if (val.abs() > 2.0 && max <= 1.0) {
      if (lowerName == 'decay' ||
          lowerName == 'attack' ||
          lowerName == 'release' ||
          lowerName == 'time' ||
          lowerName == 'pre_delay' ||
          lowerName == 'haas_ms') {
        return (val >= 1.0 && (val - val.roundToDouble()).abs() < 0.05)
            ? '${val.round()} ms'
            : '${val.toStringAsFixed(1)} ms';
      }
      if (lowerName.contains('cutoff') ||
          lowerName.contains('freq') ||
          lowerName == 'brightness' ||
          lowerName == 'tone' ||
          lowerName == 'crossover') {
        return val >= 1000.0
            ? '${(val / 1000.0).toStringAsFixed(1)} kHz'
            : '${val.toStringAsFixed(0)} Hz';
      }
      return val.toStringAsFixed(1);
    }
    if ((lowerName == 'feedback' ||
            lowerName == 'room' ||
            lowerName == 'size' ||
            lowerName == 'mix' ||
            lowerName == 'damping' ||
            lowerName == 'depth' ||
            lowerName == 'res' ||
            lowerName == 'resonance' ||
            lowerName == 'q') &&
        val >= 0.0 &&
        val <= 1.0) {
      return '${(val * 100).round()}%';
    }
    return (min == 0.0 && (max - 1.0).abs() <= 0.1 && val.abs() <= 2.0)
        ? '${(val * 100).round()}%'
        : val.toStringAsFixed(2);
  }
  return '${val.toStringAsFixed(1)} $unit';
}
