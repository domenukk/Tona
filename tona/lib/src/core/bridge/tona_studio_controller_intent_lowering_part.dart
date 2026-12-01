part of 'tona_studio_controller.dart';

extension TonaStudioControllerIntentLoweringExt on TonaStudioController {
  /// First numeric suffix tried when an instrument identifier is already taken.
  ///
  /// Mirrors Rust `spawn_instrument_in_script` (`chain_mutations.rs`) so the optimistic
  /// local track id equals the id Rust writes into the script (no rename flicker).
  static const int _firstDuplicateIdentifierSuffix = 2;

  /// Returns [baseVar] or the first `baseVar_N` (N = 2, 3, …) not used by any instrument,
  /// compared case-insensitively exactly like the Rust script mutation.
  String _uniqueInstrumentIdentifier(String baseVar) {
    final taken = <String>{
      for (final inst in _lens.instruments) inst.instrumentId.toLowerCase(),
    };
    var candidate = baseVar;
    var suffix = _firstDuplicateIdentifierSuffix;
    while (taken.contains(candidate.toLowerCase())) {
      candidate = '${baseVar}_$suffix';
      suffix++;
    }
    return candidate;
  }

  /// Lowers a typed [StudioIntent] to AST source mutations and updates [store] slices immediately (`MC.3`, `M4.4`).
  void applyStudioIntentLocally(StudioIntent intent) {
    switch (intent) {
      case StudioIntentEditCodeText(:final newText):
        loadScript(newText, quantized: false);
      case StudioIntentInsertDevice(
        :final trackId,
        :final deviceId,
        :final deviceType,
        :final slotIndex,
      ):
        final prevCount =
            store.devicesSlice?.trackDevices
                .where((t) => t.trackId == trackId)
                .firstOrNull
                ?.devices
                .length ??
            0;
        final tIdx =
            (trackId.value - 1)
                .clamp(0, math.max<int>(0, _lens.instruments.length - 1))
                .toInt();
        final instId =
            (_lens.instruments.isNotEmpty && tIdx < _lens.instruments.length)
                ? _lens.instruments[tIdx].instrumentId
                : selectedInstrumentId;
        if (instId != null && instId.isNotEmpty) {
          _dispatchCommand(<String, dynamic>{
            'cmd': 'insert_effect',
            'instrument_id': instId,
            'effect_module': deviceType,
            'slot_index': slotIndex,
          });
        }
        final currentSlice = store.devicesSlice;
        if (currentSlice != null) {
          final updatedTracks = <TrackDevicesEntry>[];
          for (final td in currentSlice.trackDevices) {
            if (td.trackId == trackId && td.devices.length <= prevCount) {
              final list = List<DeviceEntry>.from(td.devices);
              final insertAt = slotIndex.clamp(0, list.length);
              final resolvedId =
                  deviceId ?? DeviceId(trackId.value * 100 + list.length + 1);
              list.insert(
                insertAt,
                DeviceEntry(
                  id: resolvedId,
                  deviceType: deviceType,
                  slotIndex: insertAt,
                  bypassed: false,
                  params: const <ParamEntry>[
                    ParamEntry(id: ParamId(1), value: 0.5),
                  ],
                ),
              );
              final reindexed = <DeviceEntry>[
                for (int i = 0; i < list.length; i++)
                  DeviceEntry(
                    id: list[i].id,
                    deviceType: list[i].deviceType,
                    slotIndex: i,
                    bypassed: list[i].bypassed,
                    params: list[i].params,
                  ),
              ];
              updatedTracks.add(
                TrackDevicesEntry(
                  trackId: td.trackId,
                  devices: reindexed,
                  modulators: td.modulators,
                  automationLanes: td.automationLanes,
                ),
              );
              continue;
            }
            updatedTracks.add(td);
          }
          store.devicesSliceNotifier.value = DevicesSlice(
            sliceVersion: SliceVersion(currentSlice.sliceVersion.value + 1),
            trackDevices: updatedTracks,
          );
        }
      case StudioIntentRemoveDevice(:final trackId, :final deviceId):
        final currentSlice = store.devicesSlice;
        final td =
            currentSlice?.trackDevices
                .where((t) => t.trackId == trackId)
                .firstOrNull;
        final prevCount = td?.devices.length ?? 0;
        final dev = td?.devices.where((d) => d.id == deviceId).firstOrNull;
        final tIdx = trackId.value - 1;
        if (tIdx >= 0 && tIdx < _lens.instruments.length) {
          final inst = _lens.instruments[tIdx];
          final chain =
              _lens.deviceChains
                  .where((c) => c.trackName == inst.instrumentId)
                  .firstOrNull;
          final effectChainDevs =
              chain?.devices
                  .where(
                    (d) =>
                        d.methodName.toLowerCase() != 'slice' &&
                        d.methodName.toLowerCase() != 'chop',
                  )
                  .toList() ??
              const <ChainedDeviceLens>[];
          String? effectIdToRemove;
          if (dev != null &&
              dev.slotIndex > 0 &&
              effectChainDevs.isEmpty &&
              dev.slotIndex - 1 < inst.effects.length) {
            effectIdToRemove = inst.effects[dev.slotIndex - 1].effectId;
          } else if (dev != null &&
              dev.slotIndex > 0 &&
              dev.slotIndex - 1 < effectChainDevs.length) {
            effectIdToRemove = effectChainDevs[dev.slotIndex - 1].methodName;
          } else if (dev != null &&
              dev.slotIndex > 0 &&
              dev.slotIndex - 1 < inst.effects.length) {
            effectIdToRemove = inst.effects[dev.slotIndex - 1].effectId;
          } else if (dev != null) {
            final matchedFx =
                inst.effects
                    .where(
                      (fx) =>
                          fx.effectId.toLowerCase() ==
                              dev.deviceType.toLowerCase() ||
                          _canonicalDeviceDisplayType(
                                fx.effectId,
                                fx.moduleType,
                              ).toLowerCase() ==
                              dev.deviceType.toLowerCase(),
                    )
                    .firstOrNull;
            effectIdToRemove = matchedFx?.effectId;
          }
          if (effectIdToRemove == null && dev != null) {
            if (dev.slotIndex > 0 &&
                dev.slotIndex - 1 < effectChainDevs.length) {
              effectIdToRemove = effectChainDevs[dev.slotIndex - 1].methodName;
            } else {
              final matchedChainDev =
                  effectChainDevs
                      .where(
                        (d) =>
                            d.methodName.toLowerCase() ==
                                dev.deviceType.toLowerCase() ||
                            _canonicalDeviceDisplayType(
                                  d.methodName,
                                  d.methodName,
                                ).toLowerCase() ==
                                dev.deviceType.toLowerCase(),
                      )
                      .firstOrNull;
              effectIdToRemove =
                  matchedChainDev?.methodName ?? dev.deviceType.toLowerCase();
            }
          }
          if (effectIdToRemove != null) {
            _dispatchCommand(<String, dynamic>{
              'cmd': 'remove_effect',
              'instrument_id': inst.instrumentId,
              'effect_id': effectIdToRemove,
              if (dev != null && dev.slotIndex > 0) 'slot_index': dev.slotIndex,
            });
          }
        }
        final latestSlice = store.devicesSlice;
        if (latestSlice != null) {
          final updatedTracks = <TrackDevicesEntry>[
            for (final entry in latestSlice.trackDevices)
              if (entry.trackId == trackId &&
                  (prevCount == 0 || entry.devices.length >= prevCount) &&
                  entry.devices.any((d) => d.id == deviceId))
                TrackDevicesEntry(
                  trackId: entry.trackId,
                  devices: <DeviceEntry>[
                    for (final (int idx, DeviceEntry d)
                        in entry.devices.where((d) => d.id != deviceId).indexed)
                      DeviceEntry(
                        id: d.id,
                        deviceType: d.deviceType,
                        slotIndex: idx,
                        bypassed: d.bypassed,
                        params: d.params,
                      ),
                  ],
                  modulators: entry.modulators,
                  automationLanes: entry.automationLanes,
                )
              else
                entry,
          ];
          store.devicesSliceNotifier.value = DevicesSlice(
            sliceVersion: SliceVersion(latestSlice.sliceVersion.value + 1),
            trackDevices: updatedTracks,
          );
        }
      case StudioIntentToggleDeviceBypass(:final trackId, :final deviceId):
        final currentSlice = store.devicesSlice;
        final td =
            currentSlice?.trackDevices
                .where((t) => t.trackId == trackId)
                .firstOrNull;
        final dev = td?.devices.where((d) => d.id == deviceId).firstOrNull;
        final nextBypassed =
            dev != null
                ? !dev.bypassed
                : !deviceChain.isModuleBypassed('${deviceId.value}');
        final moduleKey = dev?.deviceType ?? '${deviceId.value}';
        if (deviceChain.isModuleBypassed(moduleKey) != nextBypassed) {
          deviceChain.toggleModuleBypass(moduleKey);
        }
        if (moduleKey != '${deviceId.value}' &&
            deviceChain.isModuleBypassed('${deviceId.value}') != nextBypassed) {
          deviceChain.toggleModuleBypass('${deviceId.value}');
        }
        final tIdx = trackId.value - 1;
        final strips = arrangementTrackStrips;
        final stripTrackId =
            (tIdx >= 0 && tIdx < strips.length) ? strips[tIdx].trackId : null;
        final inst =
            (stripTrackId != null
                ? _lens.instruments
                    .where((i) => i.instrumentId == stripTrackId)
                    .firstOrNull
                : null) ??
            ((tIdx >= 0 && tIdx < _lens.instruments.length)
                ? _lens.instruments[tIdx]
                : null);
        final chain =
            inst != null
                ? _lens.deviceChains
                    .where((c) => c.trackName == inst.instrumentId)
                    .firstOrNull
                : null;
        final effectChainDevs =
            chain?.devices
                .where(
                  (d) =>
                      d.methodName.toLowerCase() != 'slice' &&
                      d.methodName.toLowerCase() != 'chop',
                )
                .toList() ??
            const <ChainedDeviceLens>[];
        final resolvedSlotIndex = dev?.slotIndex ?? 0;
        final fx =
            (inst != null &&
                    resolvedSlotIndex > 0 &&
                    effectChainDevs.isEmpty &&
                    resolvedSlotIndex - 1 < inst.effects.length)
                ? inst.effects[resolvedSlotIndex - 1]
                : null;
        final matchedChainDev =
            resolvedSlotIndex > 0
                ? (resolvedSlotIndex - 1 < effectChainDevs.length
                    ? effectChainDevs[resolvedSlotIndex - 1]
                    : effectChainDevs
                        .where(
                          (d) =>
                              dev != null &&
                              (d.methodName.toLowerCase() ==
                                      dev.deviceType.toLowerCase() ||
                                  _canonicalDeviceDisplayType(
                                        d.methodName,
                                        d.methodName,
                                      ).toLowerCase() ==
                                      dev.deviceType.toLowerCase()),
                        )
                        .firstOrNull)
                : null;
        final targetNode =
            resolvedSlotIndex == 0
                ? (inst != null
                    ? resolveGeneratorNodeTargetForTrack(
                      inst.instrumentId,
                      preferSrcWhenFxChained: true,
                    )
                    : (dev?.deviceType ?? '${deviceId.value}'))
                : (inst != null
                    ? StudioNodeKeys.fxSlotNode(
                      inst.instrumentId,
                      resolvedSlotIndex - 1,
                    )
                    : (fx?.effectId ??
                        matchedChainDev?.methodName ??
                        dev?.deviceType ??
                        '${deviceId.value}'));
        setLiveNodeParameter(
          targetNode,
          StudioParamKeys.bypass,
          nextBypassed ? StudioParamBounds.maxUnit : StudioParamBounds.minUnit,
        );
        final trackName = inst?.instrumentId ?? stripTrackId;
        final resolvedEffectId =
            resolvedSlotIndex > 0
                ? (fx?.effectId ??
                    matchedChainDev?.methodName ??
                    dev?.deviceType.toLowerCase())
                : null;
        if (webBridge != null) {
          webBridge!.postIntent(intent);
        } else if (trackName != null && trackName.isNotEmpty) {
          _executeSurgicalBridgeCommand(<String, dynamic>{
            'cmd': 'toggle_device_bypass',
            'track_id': trackId.value,
            'device_id': deviceId.value,
            'track_name': trackName,
            'instrument_id': trackName,
            'slot_index': resolvedSlotIndex,
            if (resolvedEffectId != null && resolvedEffectId.isNotEmpty)
              'effect_id': resolvedEffectId,
            'bypassed': nextBypassed,
            'event': <String, dynamic>{'bypassed': nextBypassed},
          });
        }
        final latestBypassSlice = store.devicesSlice ?? currentSlice;
        if (latestBypassSlice != null) {
          final updatedTracks = <TrackDevicesEntry>[
            for (final entry in latestBypassSlice.trackDevices)
              if (entry.trackId == trackId)
                TrackDevicesEntry(
                  trackId: entry.trackId,
                  devices: <DeviceEntry>[
                    for (final d in entry.devices)
                      if (d.id == deviceId)
                        DeviceEntry(
                          id: d.id,
                          deviceType: d.deviceType,
                          slotIndex: d.slotIndex,
                          bypassed: nextBypassed,
                          params: d.params,
                        )
                      else
                        d,
                  ],
                  modulators: entry.modulators,
                  automationLanes: entry.automationLanes,
                )
              else
                entry,
          ];
          store.devicesSliceNotifier.value = DevicesSlice(
            sliceVersion: SliceVersion(
              latestBypassSlice.sliceVersion.value + 1,
            ),
            trackDevices: updatedTracks,
          );
        }
      case StudioIntentReorderDevice(
        :final trackId,
        :final deviceId,
        :final newSlotIndex,
      ):
        final currentSlice = store.devicesSlice;
        int? movedFromIdx;
        int? movedToIdx;
        if (currentSlice != null) {
          final updatedTracks = <TrackDevicesEntry>[];
          for (final entry in currentSlice.trackDevices) {
            if (entry.trackId == trackId) {
              final list = List<DeviceEntry>.from(entry.devices);
              final oldIdx = list.indexWhere((d) => d.id == deviceId);
              if (oldIdx >= 1 && newSlotIndex >= 1) {
                final item = list.removeAt(oldIdx);
                final dest = newSlotIndex.clamp(1, list.length);
                movedFromIdx = oldIdx;
                movedToIdx = dest;
                list.insert(dest, item);
                updatedTracks.add(
                  TrackDevicesEntry(
                    trackId: entry.trackId,
                    devices: <DeviceEntry>[
                      for (int i = 0; i < list.length; i++)
                        DeviceEntry(
                          id: list[i].id,
                          deviceType: list[i].deviceType,
                          slotIndex: i,
                          bypassed: list[i].bypassed,
                          params: list[i].params,
                        ),
                    ],
                    modulators: entry.modulators,
                    automationLanes: entry.automationLanes,
                  ),
                );
                continue;
              }
            }
            updatedTracks.add(entry);
          }
          store.devicesSliceNotifier.value = DevicesSlice(
            sliceVersion: SliceVersion(currentSlice.sliceVersion.value + 1),
            trackDevices: updatedTracks,
          );
        }
        final tIdx = trackId.value - 1;
        if (tIdx >= 0 &&
            tIdx < _lens.instruments.length &&
            (movedFromIdx == null || movedFromIdx >= 1) &&
            (movedToIdx ?? newSlotIndex) >= 1) {
          final fxFrom = math.max(0, (movedFromIdx ?? 1) - 1);
          final fxTo = math.max(0, (movedToIdx ?? newSlotIndex) - 1);
          if (fxFrom != fxTo) {
            _dispatchCommand(<String, dynamic>{
              'cmd': 'reorder_device_in_chain',
              'instrument_id': _lens.instruments[tIdx].instrumentId,
              'from_index': fxFrom,
              'to_index': fxTo,
            });
          }
        }
      case StudioIntentSetDeviceParam(
        :final trackId,
        :final deviceId,
        :final paramId,
        :final value,
      ):
        final currentSlice = store.devicesSlice;
        final trackEntry =
            currentSlice?.trackDevices
                .where((t) => t.trackId == trackId)
                .firstOrNull;
        final dev =
            trackEntry?.devices.where((d) => d.id == deviceId).firstOrNull;
        final tIdx = trackId.value - 1;
        if (tIdx >= 0 && tIdx < _lens.instruments.length) {
          final inst = _lens.instruments[tIdx];
          final chain =
              _lens.deviceChains
                  .where((c) => c.trackName == inst.instrumentId)
                  .firstOrNull;
          final declSpan = chain?.baseSpan ?? inst.declarationSpan;
          final effectChainDevs =
              chain?.devices
                  .where(
                    (d) =>
                        d.methodName.toLowerCase() != 'slice' &&
                        d.methodName.toLowerCase() != 'chop',
                  )
                  .toList() ??
              const <ChainedDeviceLens>[];
          InCodeValueLens? targetLens;
          final pIdx = paramId.value - 1;
          if (dev == null || dev.slotIndex == 0) {
            final instValues =
                _lens.inCodeValues.where((v) {
                  if (v.ownerId != inst.instrumentId ||
                      v.numericValue == null) {
                    return false;
                  }
                  if (declSpan.endByte > declSpan.startByte &&
                      (v.span.startByte < declSpan.startByte ||
                          v.span.endByte > declSpan.endByte)) {
                    return false;
                  }
                  for (final fx in inst.effects) {
                    if (v.span.startByte >= fx.hopSpan.startByte &&
                        v.span.endByte <= fx.hopSpan.endByte) {
                      return false;
                    }
                  }
                  for (final d in effectChainDevs) {
                    if (v.span.startByte >= d.span.startByte &&
                        v.span.endByte <= d.span.endByte) {
                      return false;
                    }
                  }
                  return true;
                }).toList();
            if (pIdx >= 0 && pIdx < instValues.length) {
              targetLens = instValues[pIdx];
            }
          } else if (dev.slotIndex > 0) {
            if (dev.slotIndex - 1 < effectChainDevs.length) {
              final chainDev = effectChainDevs[dev.slotIndex - 1];
              final fxValues =
                  _lens.inCodeValues.where((v) {
                    if (v.numericValue == null) return false;
                    return v.span.startByte >= chainDev.span.startByte &&
                        v.span.endByte <= chainDev.span.endByte;
                  }).toList();
              if (pIdx >= 0 && pIdx < fxValues.length) {
                targetLens = fxValues[pIdx];
              }
            }
            if (targetLens == null && dev.slotIndex - 1 < inst.effects.length) {
              final fx = inst.effects[dev.slotIndex - 1];
              final fxValues =
                  _lens.inCodeValues.where((v) {
                    if (v.numericValue == null) return false;
                    if (v.span.startByte >= fx.hopSpan.startByte &&
                        v.span.endByte <= fx.hopSpan.endByte) {
                      return true;
                    }
                    return v.ownerId == fx.effectId;
                  }).toList();
              if (pIdx >= 0 && pIdx < fxValues.length) {
                targetLens = fxValues[pIdx];
              }
            }
          }
          if (targetLens != null) {
            scrubInCodeValue(targetLens, value);
          } else if (webBridge != null) {
            webBridge!.postIntent(intent);
          } else {
            dispatchStudioEvent(<String, dynamic>{
              'event_kind': 'set_device_param',
              'track_id': inst.instrumentId,
              'device_id': deviceId.value,
              'param_id': paramId.value,
              'value': value,
            });
          }
        }
        final latestSlice = store.devicesSlice;
        if (latestSlice != null) {
          final updatedTracks = <TrackDevicesEntry>[
            for (final entry in latestSlice.trackDevices)
              if (entry.trackId == trackId)
                TrackDevicesEntry(
                  trackId: entry.trackId,
                  devices: <DeviceEntry>[
                    for (final d in entry.devices)
                      if (d.id == deviceId)
                        DeviceEntry(
                          id: d.id,
                          deviceType: d.deviceType,
                          slotIndex: d.slotIndex,
                          bypassed: d.bypassed,
                          params: <ParamEntry>[
                            for (final p in d.params)
                              if (p.id == paramId)
                                ParamEntry(id: p.id, value: value)
                              else
                                p,
                            if (!d.params.any((p) => p.id == paramId))
                              ParamEntry(id: paramId, value: value),
                          ],
                        )
                      else
                        d,
                  ],
                  modulators: entry.modulators,
                  automationLanes: entry.automationLanes,
                )
              else
                entry,
          ];
          store.devicesSliceNotifier.value = DevicesSlice(
            sliceVersion: SliceVersion(latestSlice.sliceVersion.value + 1),
            trackDevices: updatedTracks,
          );
        }
      case StudioIntentAddTrack(:final name, :final trackType):
        final sanitized = _sanitizeTrackIdentifier(name);
        final rawVar =
            sanitized.isNotEmpty
                ? sanitized
                : 'track_${_lens.instruments.length + 1}';
        final baseVar = _startsWithAsciiDigit(rawVar) ? 'inst_$rawVar' : rawVar;
        final varName = _uniqueInstrumentIdentifier(baseVar);
        final rawType =
            trackType.trim().isNotEmpty ? trackType.trim() : name.trim();
        final moduleName = switch (rawType.toLowerCase()) {
          'instrument' || 'synth' => 'PolySynth',
          'drum kit' || 'drum' || 'drums' => 'DrumMachine',
          'audio' || 'sample' => 'Sampler',
          'bus / group' || 'bus' || 'group' => 'Bus',
          'return' => 'Reverb',
          'visual' || 'video' => 'VideoOut',
          _ => rawType,
        };
        spawnInstrument(varName: varName, moduleType: moduleName);
      case StudioIntentRenameTrack(:final trackId, :final name):
        final strips = arrangementTrackStrips;
        final idx = trackId.value - 1;
        final trackName =
            (idx >= 0 && idx < strips.length)
                ? strips[idx].trackId
                : (idx >= 0 && idx < _lens.instruments.length
                    ? _lens.instruments[idx].instrumentId
                    : null);
        final cleanName = name.trim();
        if (trackName != null && trackName.isNotEmpty && cleanName.isNotEmpty) {
          dispatchStudioEvent(<String, dynamic>{
            'event_kind': 'rename_track',
            'track_id': trackName,
            'new_name': cleanName,
          });
          syncStoreSlicesFromCurrentState();
        }
      case StudioIntentDuplicateTrack(:final trackId):
        final strips = arrangementTrackStrips;
        final idx = trackId.value - 1;
        final inst =
            (idx >= 0 && idx < _lens.instruments.length)
                ? _lens.instruments[idx]
                : null;
        final trackName =
            (idx >= 0 && idx < strips.length)
                ? strips[idx].trackId
                : (inst?.instrumentId ?? 'track_${trackId.value}');
        if (trackName.isNotEmpty) {
          dispatchStudioEvent(<String, dynamic>{
            'event_kind': 'duplicate_track',
            'track_id': trackName,
          });
          syncStoreSlicesFromCurrentState();
        }
      case StudioIntentReorderTrack(:final trackId, :final newIndex):
        final strips = arrangementTrackStrips;
        final idx = trackId.value - 1;
        final trackName =
            (idx >= 0 && idx < strips.length)
                ? strips[idx].trackId
                : (idx >= 0 && idx < _lens.instruments.length
                    ? _lens.instruments[idx].instrumentId
                    : null);
        if (trackName != null && trackName.isNotEmpty) {
          dispatchStudioEvent(<String, dynamic>{
            'event_kind': 'reorder_track',
            'track_id': trackName,
            'new_index': newIndex,
          });
          syncStoreSlicesFromCurrentState();
        }
      case StudioIntentDeleteTrack(:final trackId):
        final strips = arrangementTrackStrips;
        final idx = trackId.value - 1;
        final trackName =
            (idx >= 0 && idx < strips.length)
                ? strips[idx].trackId
                : (idx >= 0 && idx < _lens.instruments.length
                    ? _lens.instruments[idx].instrumentId
                    : null);
        if (trackName != null && trackName.isNotEmpty) {
          final trimmed = trackName.trim();
          final clean =
              trimmed.endsWith('.tona')
                  ? trimmed.substring(0, trimmed.length - '.tona'.length)
                  : (trimmed.endsWith('.vs')
                      ? trimmed.substring(0, trimmed.length - '.vs'.length)
                      : trimmed);
          if (clean.isNotEmpty) {
            dispatchStudioEvent(<String, dynamic>{
              'event_kind': 'delete_track',
              'track_id': clean,
            });
            syncStoreSlicesFromCurrentState();
          }
        }
      case StudioIntentSetTrackColor(:final trackId, :final colorHex):
        final strips = arrangementTrackStrips;
        final idx = trackId.value - 1;
        final trackName =
            (idx >= 0 && idx < strips.length)
                ? strips[idx].trackId
                : (idx >= 0 && idx < _lens.instruments.length
                    ? _lens.instruments[idx].instrumentId
                    : 'track_${trackId.value}');
        final color = TonaStudioControllerDelegates.parseTrackColorHex(
          colorHex,
        );
        setTrackColor(trackName, color);
        dispatchStudioEvent(<String, dynamic>{
          'event_kind': 'set_track_color',
          'track_id': trackName,
          'color_hex': colorHex,
        });
        syncStoreSlicesFromCurrentState();
      case StudioIntentSetTrackSendLevel(
        :final trackId,
        :final sendIndex,
        :final levelDb,
      ):
        final strips = arrangementTrackStrips;
        final idx = trackId.value - 1;
        final trackName =
            (idx >= 0 && idx < strips.length)
                ? strips[idx].trackId
                : (idx >= 0 && idx < _lens.instruments.length
                    ? _lens.instruments[idx].instrumentId
                    : 'track_${trackId.value}');
        setTrackSend(trackName, sendIndex, levelDb.value);
        final mixSlice = store.tracksMixerSlice;
        if (mixSlice != null) {
          final updated = <TrackMixerEntry>[
            for (final t in mixSlice.tracks)
              if (t.id == trackId)
                TrackMixerEntry(
                  id: t.id,
                  name: t.name,
                  trackType: t.trackType,
                  volume: t.volume,
                  pan: t.pan,
                  muted: t.muted,
                  soloed: t.soloed,
                  armed: t.armed,
                  sends: <Db>[
                    for (
                      int i = 0;
                      i < math.max(t.sends.length, sendIndex + 1);
                      i++
                    )
                      if (i == sendIndex)
                        levelDb
                      else
                        (i < t.sends.length ? t.sends[i] : const Db(-60.0)),
                  ],
                  colorHex: t.colorHex,
                )
              else
                t,
          ];
          store.tracksMixerSliceNotifier.value = TracksMixerSlice(
            sliceVersion: SliceVersion(mixSlice.sliceVersion.value + 1),
            tracks: updated,
          );
        }
      case StudioIntentAddModulator(
        :final trackId,
        :final modulatorType,
        :final targetDeviceId,
        :final targetParamId,
      ):
        final trackName = _resolveTrackNameForIntent(trackId);
        final currentSlice = store.devicesSlice;
        final existingMods =
            currentSlice?.trackDevices
                .where((e) => e.trackId == trackId)
                .firstOrNull
                ?.modulators ??
            const <ModulatorEntry>[];
        final int newModId =
            existingMods.isEmpty
                ? 1
                : (existingMods.map((m) => m.id).reduce(math.max) + 1);
        final newModEntry = ModulatorEntry(
          id: newModId,
          modulatorType: modulatorType,
          targetDeviceId: targetDeviceId,
          targetParamId: targetParamId,
          depth: 0.5,
        );
        final hasTrack =
            currentSlice?.trackDevices.any((e) => e.trackId == trackId) ??
            false;
        final updatedTracks = <TrackDevicesEntry>[
          if (currentSlice != null)
            for (final entry in currentSlice.trackDevices)
              if (entry.trackId == trackId)
                TrackDevicesEntry(
                  trackId: entry.trackId,
                  devices: entry.devices,
                  modulators: <ModulatorEntry>[
                    ...entry.modulators,
                    newModEntry,
                  ],
                  automationLanes: entry.automationLanes,
                )
              else
                entry,
          if (!hasTrack)
            TrackDevicesEntry(
              trackId: trackId,
              devices: const <DeviceEntry>[],
              modulators: <ModulatorEntry>[newModEntry],
              automationLanes: const <AutomationLaneEntry>[],
            ),
        ];
        store.devicesSliceNotifier.value = DevicesSlice(
          sliceVersion: SliceVersion(
            (currentSlice?.sliceVersion.value ?? 0) + 1,
          ),
          trackDevices: updatedTracks,
        );
        final paramName = _resolveDeviceParamName(
          trackId,
          targetDeviceId,
          targetParamId,
        );
        dispatchStudioEvent(<String, dynamic>{
          'event_kind': 'assign_modulator',
          'track_id': trackName,
          'param_name': paramName,
          'modulator_id': newModId,
          'modulator_type': modulatorType,
          'target_device_id': targetDeviceId.value,
          'target_param_id': targetParamId.value,
          'depth': 0.5,
        });
      case StudioIntentSetModulationDepth(
        :final trackId,
        :final modulatorId,
        :final depth,
      ):
        final trackName = _resolveTrackNameForIntent(trackId);
        var paramName = 'cutoff';
        var targetDevId = const DeviceId(0);
        var targetParamId = const ParamId(1);
        final currentSlice = store.devicesSlice;
        if (currentSlice != null) {
          for (final entry in currentSlice.trackDevices) {
            if (entry.trackId == trackId) {
              for (final m in entry.modulators) {
                if (m.id == modulatorId) {
                  targetDevId = m.targetDeviceId;
                  targetParamId = m.targetParamId;
                  paramName = _resolveDeviceParamName(
                    trackId,
                    targetDevId,
                    targetParamId,
                  );
                  break;
                }
              }
            }
          }
          final updatedTracks = <TrackDevicesEntry>[
            for (final entry in currentSlice.trackDevices)
              if (entry.trackId == trackId)
                TrackDevicesEntry(
                  trackId: entry.trackId,
                  devices: entry.devices,
                  modulators: <ModulatorEntry>[
                    for (final m in entry.modulators)
                      if (m.id == modulatorId)
                        ModulatorEntry(
                          id: m.id,
                          modulatorType: m.modulatorType,
                          targetDeviceId: m.targetDeviceId,
                          targetParamId: m.targetParamId,
                          depth: depth,
                        )
                      else
                        m,
                  ],
                  automationLanes: entry.automationLanes,
                )
              else
                entry,
          ];
          store.devicesSliceNotifier.value = DevicesSlice(
            sliceVersion: SliceVersion(currentSlice.sliceVersion.value + 1),
            trackDevices: updatedTracks,
          );
        }
        dispatchStudioEvent(<String, dynamic>{
          'event_kind': 'set_mod_depth',
          'track_id': trackName,
          'param_name': paramName,
          'modulator_id': modulatorId,
          'target_device_id': targetDevId.value,
          'target_param_id': targetParamId.value,
          'depth': depth,
        });
      default:
        _applyMixAndArrangerIntentLocally(intent);
    }
    notifyStudioChanged();
  }

  /// Extracts a substring from [source] using exact UTF-8 byte offsets `[startByte, endByte)`.
  static String? extractUtf8ByteSpan(
    String source,
    int startByte,
    int endByte,
  ) {
    if (startByte < 0 || startByte > endByte) return null;
    final bytes = utf8.encode(source);
    if (endByte > bytes.length) return null;
    try {
      return utf8.decode(bytes.sublist(startByte, endByte));
    } on FormatException {
      return null;
    }
  }

  void _executeSurgicalBridgeCommand(Map<String, dynamic> request) =>
      _dispatchCommand(request);

  /// Surgically applies canonical [presetArgs] (`key: value, ...`) to a base instrument
  /// (`slotIndex == 0`) or chained effect (`slotIndex > 0`) on [trackId] via Rust SSOT (`SPEC.md` §19.1).
  bool applyDevicePreset({
    required TrackId trackId,
    required DeviceId deviceId,
    required int slotIndex,
    required String deviceType,
    required String presetArgs,
  }) {
    final strips = arrangementTrackStrips;
    final stripTrackId =
        (trackId.value >= 1 && trackId.value <= strips.length)
            ? strips[trackId.value - 1].trackId
            : null;
    InstrumentRoutingLens? inst =
        stripTrackId != null
            ? _lens.instruments
                .where((i) => i.instrumentId == stripTrackId)
                .firstOrNull
            : null;
    if (inst == null &&
        trackId.value >= 1 &&
        trackId.value <= _lens.instruments.length) {
      inst = _lens.instruments[trackId.value - 1];
    }
    inst ??=
        (selectedInstrumentId != null
            ? _lens.instruments
                .where((i) => i.instrumentId == selectedInstrumentId)
                .firstOrNull
            : null) ??
        _lens.instruments.firstOrNull;
    final targetTrackName =
        inst?.instrumentId ?? stripTrackId ?? selectedInstrumentId;
    if (targetTrackName == null || targetTrackName.trim().isEmpty) {
      return false;
    }
    _executeSurgicalBridgeCommand(<String, dynamic>{
      'cmd': 'apply_device_preset',
      'track_name': targetTrackName,
      'instrument_id': targetTrackName,
      'slot_index': slotIndex,
      'device_type': deviceType,
      'preset_args': presetArgs,
    });
    return true;
  }
}
