import 'dart:math' as math;

import 'package:collection/collection.dart';
import 'package:flutter/foundation.dart' show kIsWeb;
import 'package:flutter/gestures.dart' show kPrimaryMouseButton;
import 'package:flutter/material.dart';

import '../../core/bridge/tona_studio_controller.dart';
import '../../core/constants/app_constants.dart';
import '../../core/models/studio_models.dart';
import '../../core/models/studio_preferences_models.dart';
import '../../core/protocol/studio_protocol.g.dart';
import '../../core/widgets/tactile_rotary_knob.dart';
import '../../core/widgets/tona_zero_latency_tap.dart';

import 'package:flutter/services.dart' show KeyDownEvent, LogicalKeyboardKey;

import '../browser/left_collapsible_browser.dart' show LeftCollapsibleBrowser;
import '../midi/midi.dart';
import '../preferences/theme_manager.dart';
import 'hardware_device_rack_strip.dart';
import 'track_header_column.dart';

export '../../core/bridge/tona_studio_deeplink_jj_part.dart';

part 'device_rack_controls_peer_knob_part.dart';
part 'device_rack_controls_pills_part.dart';
part 'device_rack_controls_specs_part.dart';

bool _isRackControlsLightTheme(StudioThemeData t) =>
    t.mode == StudioThemeMode.abletonLight ||
    t.background.computeLuminance() > 0.45;

StudioThemeData _resolveRackControlsTheme(
  BuildContext context, [
  StudioThemeData? explicit,
]) {
  final scope = StudioThemeScope.maybeOf(context);
  final scoped = scope?.theme;
  final mgrTheme = scope?.themeManager?.theme;
  if (mgrTheme != null && _isRackControlsLightTheme(mgrTheme)) {
    return mgrTheme;
  }
  if (scoped != null &&
      _isRackControlsLightTheme(scoped) &&
      (mgrTheme == null || !_isRackControlsLightTheme(mgrTheme))) {
    return scoped;
  }
  if (explicit != null && _isRackControlsLightTheme(explicit)) {
    return explicit;
  }
  if (mgrTheme != null &&
      (explicit == null ||
          explicit == StudioThemeData.nordicObsidian ||
          explicit == StudioThemeData.abletonDark)) {
    return mgrTheme;
  }
  return explicit ?? mgrTheme ?? scoped ?? StudioThemeData.nordicObsidian;
}

const Set<String> _kNonInsertableRoutingOrDeckModules = <String>{
  'ambisonicsencode',
  'ambisonics_encode',
  'arranger',
  'arrangerclock',
  'arranger_clock',
  'atmos',
  'audioclip',
  'audio_clip',
  'audioin',
  'audio_in',
  'audiomodmatrix',
  'audio_mod_matrix',
  'audioout',
  'audio_out',
  'audiotomidi',
  'audio_to_midi',
  'bus',
  'chordifier',
  'clap',
  'trackbus',
  'track_bus',
  'layer',
  'cliplauncher',
  'clip_launcher',
  'comping',
  'correlationmeter',
  'correlation_meter',
  'cuemix',
  'cue_mix',
  'cvgate',
  'cv_gate',
  'cvout',
  'cv_out',
  'djdeck',
  'dj_deck',
  'djeramatch',
  'dj_era_match',
  'djmixer',
  'dj_mixer',
  'djremixdeck',
  'dj_remix_deck',
  'djstems',
  'dj_stems',
  'djstemsauto',
  'dj_stems_auto',
  'djtimecode',
  'dj_timecode',
  'dmxout',
  'dmx_out',
  'expressionmap',
  'expression_map',
  'filterselection',
  'filter_selection',
  'frozentrack',
  'frozen_track',
  'groove',
  'hardwareping',
  'hardware_ping',
  'highpass',
  'high_pass',
  'livelooper',
  'live_looper',
  'logicgate',
  'logic_gate',
  'looper',
  'lowpass',
  'low_pass',
  'lufsmeter',
  'lufs_meter',
  'macrorack',
  'macro_rack',
  'markovsequencer',
  'markov_sequencer',
  'masterbus',
  'master_bus',
  'midicc',
  'midi_cc',
  'midiin',
  'midi_in',
  'midiout',
  'midi_out',
  'midioutput',
  'midi_output',
  'mixer',
  'modmap',
  'mod_map',
  'mult',
  'netdsp',
  'net_dsp',
  'notetofrequency',
  'note_to_frequency',
  'oscin',
  'osc_in',
  'oscout',
  'osc_out',
  'samplingrecorder',
  'sampling_recorder',
  'sequencer',
  'shmout',
  'shm_out',
  'spectrumanalyzer',
  'spectrum_analyzer',
  'timeline',
  'truepeakmeter',
  'true_peak_meter',
  'tuning',
  'turingmachine',
  'turing_machine',
  'videoout',
  'video_out',
  'visualizer',
  'voicecombiner',
  'voice_combiner',
  'vumeter',
  'vu_meter',
};

const Set<String> _kNativeOnlyExternalPluginModules = <String>{
  'vst3',
  'vst3_host',
  'vst3host',
  'sandboxedvst3',
  'sandboxed_vst3',
  'clap',
  'clap_host',
  'claphost',
};

/// Derives insertable DSP effect choices dynamically from [catalog] (`ModuleRegistry`),
/// gating native-only VST3/CLAP plugin hosts cleanly when running on Web (`kIsWeb`).
List<String> deriveInsertEffectChoices(
  List<ModuleCatalogEntry> catalog, {
  bool isWebPlatform = kIsWeb,
}) {
  const promotedShortAliases = <String>[
    'lpf',
    'hpf',
    'eq',
    'delay',
    'reverb',
    'chorus',
    'flanger',
    'distortion',
    'compressor',
  ];
  final choices = <String>[];
  for (final alias in promotedShortAliases) {
    final existsInCatalog =
        catalog.isEmpty ||
        catalog.any(
          (m) =>
              m.canonicalName.toLowerCase() == alias ||
              m.aliases.any((a) => a.toLowerCase() == alias),
        );
    if (existsInCatalog) {
      final label =
          alias.length <= 3
              ? alias.toUpperCase()
              : '${alias[0].toUpperCase()}${alias.substring(1)}';
      choices.add(label);
    }
  }
  for (final mod in catalog) {
    final cat = mod.category.toLowerCase();
    final canonLow = mod.canonicalName.toLowerCase();
    if (isWebPlatform &&
        (_kNativeOnlyExternalPluginModules.contains(canonLow) ||
            canonLow.contains('vst3') ||
            canonLow == 'clap')) {
      continue;
    }
    if (cat == 'utility' ||
        _kNonInsertableRoutingOrDeckModules.contains(canonLow)) {
      continue;
    }
    if (cat == 'effect' ||
        cat == 'filter' ||
        cat == 'dynamics' ||
        cat == 'mastering') {
      if (!choices.any((c) => c.toLowerCase() == canonLow)) {
        choices.add(mod.canonicalName);
      }
    }
  }
  return choices;
}

/// Stabilizes existing [DeviceEntry.id] values when a new device is inserted at [slotIndex].
DevicesSlice? stabilizeInsertedDeviceIds({
  required List<DeviceEntry>? prevDevices,
  required DevicesSlice? afterSlice,
  required TrackId trackId,
  required int slotIndex,
}) {
  if (prevDevices == null || afterSlice == null) return null;
  TrackDevicesEntry? td;
  for (final entry in afterSlice.trackDevices) {
    if (entry.trackId == trackId) {
      td = entry;
      break;
    }
  }
  if (td == null ||
      td.devices.length != prevDevices.length + 1 ||
      slotIndex <= 0 ||
      slotIndex >= td.devices.length) {
    return null;
  }
  final newId = DeviceId(trackId.value * 100 + prevDevices.length + 1);
  final stabilized = <DeviceEntry>[
    for (int i = 0; i < td.devices.length; i++)
      DeviceEntry(
        id:
            i < slotIndex
                ? prevDevices[i].id
                : (i == slotIndex ? newId : prevDevices[i - 1].id),
        deviceType: td.devices[i].deviceType,
        slotIndex: i,
        bypassed: td.devices[i].bypassed,
        params: td.devices[i].params,
      ),
  ];
  return DevicesSlice(
    sliceVersion: SliceVersion(afterSlice.sliceVersion.value + 1),
    trackDevices: <TrackDevicesEntry>[
      for (final entry in afterSlice.trackDevices)
        if (entry.trackId == trackId)
          TrackDevicesEntry(
            trackId: entry.trackId,
            devices: stabilized,
            modulators: entry.modulators,
            automationLanes: entry.automationLanes,
          )
        else
          entry,
    ],
  );
}

/// Insert button widget rendered between device cards or at chain edges.
///
/// Tapping opens a popup menu / popover with common audio effects and
/// dispatches [StudioIntentInsertDevice] on selection.
class DeviceRackInsertButton extends StatelessWidget {
  const DeviceRackInsertButton({
    required this.trackId,
    required this.slotIndex,
    required this.studioTheme,
    required this.onInsert,
    required this.effectChoices,
    super.key,
  });

  final TrackId trackId;
  final int slotIndex;
  final StudioThemeData studioTheme;
  final void Function(TrackId trackId, String deviceType, int slotIndex)
  onInsert;
  final List<String> effectChoices;

  @override
  Widget build(BuildContext context) {
    final listenable =
        StudioThemeScope.maybeOf(context)?.themeManager ??
        Listenable.merge(const <Listenable?>[]);
    return ListenableBuilder(
      listenable: listenable,
      builder: (BuildContext context, _) {
        final effTheme = _resolveRackControlsTheme(context, studioTheme);
        final isLightMode = _isRackControlsLightTheme(effTheme);
        final activeCyan =
            isLightMode ? const Color(0xFF0369A1) : effTheme.accentCyan;
        return Center(
          child: Container(
            width: 22.0,
            height: 22.0,
            alignment: Alignment.center,
            margin: const EdgeInsets.symmetric(horizontal: 2.0),
            decoration: BoxDecoration(
              color: effTheme.interactiveSurface.withValues(alpha: 0.65),
              borderRadius: BorderRadius.circular(5.0),
            ),
            child: PopupMenuButton<String>(
              key: Key('btn_insert_device_$slotIndex'),
              tooltip: 'Insert Device',
              color: effTheme.surface,
              shape: RoundedRectangleBorder(
                borderRadius: BorderRadius.circular(5.0),
                side: BorderSide(color: effTheme.divider, width: 0.8),
              ),
              padding: EdgeInsets.zero,
              style: IconButton.styleFrom(
                minimumSize: const Size(22.0, 22.0),
                fixedSize: const Size(22.0, 22.0),
                padding: EdgeInsets.zero,
                tapTargetSize: MaterialTapTargetSize.shrinkWrap,
              ),
              constraints: const BoxConstraints(
                maxHeight: 340.0,
                minWidth: 168.0,
              ),
              iconSize: 14.0,
              icon: TonaSvgIcon(TonaIcon.add, size: 14.0, color: activeCyan),
              onSelected: (String fx) => onInsert(trackId, fx, slotIndex),
              itemBuilder:
                  (BuildContext context) => <PopupMenuEntry<String>>[
                    for (final fx in effectChoices)
                      PopupMenuItem<String>(
                        key: Key('effect_choice_$fx'),
                        value: fx,
                        height: 28.0,
                        child: Container(
                          key: Key('effect_choice_badge_$fx'),
                          height: 20.0,
                          padding: const EdgeInsets.symmetric(horizontal: 6.0),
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
                              LeftCollapsibleBrowser.formatModuleDisplayName(
                                fx,
                              ),
                              style: TextStyle(
                                fontSize: 10.5,
                                height: 1.0,
                                fontWeight: FontWeight.w600,
                                fontFamily: AppConstants.monoFontFamily,
                                color: effTheme.primaryText,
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
        );
      },
    );
  }
}

/// Header action controls for a single device card in the rack.
class DeviceCardHeaderActions extends StatelessWidget {
  const DeviceCardHeaderActions({
    required this.trackId,
    required this.deviceId,
    required this.cardIndex,
    required this.totalCards,
    required this.accentColor,
    required this.onRemove,
    required this.onReorder,
    this.onOpenPresets,
    this.compact = false,
    this.ultraCompact = false,
    this.isLockedGeneratorSlot = false,
    this.minReorderSlot = 0,
    this.dragHandleWrapper,
    super.key,
  });

  final TrackId trackId;
  final DeviceId deviceId;
  final int cardIndex;
  final int totalCards;
  final Color accentColor;
  final VoidCallback onRemove;
  final void Function(int newSlotIndex) onReorder;
  final VoidCallback? onOpenPresets;
  final bool compact;
  final bool ultraCompact;
  final bool isLockedGeneratorSlot;
  final int minReorderSlot;
  final Widget Function(Widget dragHandle)? dragHandleWrapper;

  @override
  Widget build(BuildContext context) {
    final listenable =
        StudioThemeScope.maybeOf(context)?.themeManager ??
        Listenable.merge(const <Listenable?>[]);
    return ListenableBuilder(
      listenable: listenable,
      builder: (BuildContext context, _) {
        final studioTheme = _resolveRackControlsTheme(context);
        final isLightMode = _isRackControlsLightTheme(studioTheme);
        final effectiveAccent =
            (isLightMode && accentColor.computeLuminance() > 0.22)
                ? Color.lerp(accentColor, const Color(0xFF0F172A), 0.58)!
                : accentColor;
        final btnSize = ultraCompact ? 14.0 : (compact ? 15.0 : 18.0);
        final gapSize = ultraCompact ? 1.5 : 2.0;
        final smallIconSize = ultraCompact ? 9.0 : (compact ? 9.5 : 11.0);
        final chevronIconSize = ultraCompact ? 10.5 : (compact ? 11.0 : 13.0);
        return Row(
          mainAxisSize: MainAxisSize.min,
          children: <Widget>[
            if (onOpenPresets != null) ...<Widget>[
              Tooltip(
                message: 'Device Presets',
                child: InkWell(
                  key: Key('btn_device_presets_${deviceId.value}'),
                  onTap: onOpenPresets,
                  borderRadius: BorderRadius.circular(5.0),
                  child: Container(
                    key: Key('device_card_presets_${deviceId.value}'),
                    width: btnSize,
                    height: btnSize,
                    alignment: Alignment.center,
                    decoration: BoxDecoration(
                      color: studioTheme.interactiveSurface,
                      borderRadius: BorderRadius.circular(5.0),
                    ),
                    child: TonaSvgIcon(
                      TonaIcon.folderPresets,
                      size: smallIconSize,
                      color: studioTheme.secondaryText,
                    ),
                  ),
                ),
              ),
            ],
            if (!isLockedGeneratorSlot) ...<Widget>[
              if (onOpenPresets != null) SizedBox(width: gapSize),
              InkWell(
                key: Key('btn_move_device_left_${deviceId.value}'),
                onTap:
                    (!isLockedGeneratorSlot && cardIndex > 0)
                        ? () => onReorder(cardIndex - 1)
                        : null,
                borderRadius: BorderRadius.circular(5.0),
                child: Container(
                  key: Key('device_card_move_left_${deviceId.value}'),
                  width: btnSize,
                  height: btnSize,
                  alignment: Alignment.center,
                  decoration: BoxDecoration(
                    color: studioTheme.interactiveSurface,
                    borderRadius: BorderRadius.circular(5.0),
                  ),
                  child: TonaSvgIcon(
                    TonaIcon.chevronLeft,
                    size: chevronIconSize,
                    color:
                        (!isLockedGeneratorSlot && cardIndex > minReorderSlot)
                            ? effectiveAccent
                            : studioTheme.secondaryText,
                  ),
                ),
              ),
              SizedBox(width: gapSize),
              Builder(
                builder: (_) {
                  final handleBox = GestureDetector(
                    behavior: HitTestBehavior.opaque,
                    onDoubleTap:
                        (!isLockedGeneratorSlot && cardIndex > minReorderSlot)
                            ? () => onReorder(minReorderSlot)
                            : null,
                    child: Container(
                      key: Key('btn_move_device_drag_${deviceId.value}'),
                      width: btnSize,
                      height: btnSize,
                      alignment: Alignment.center,
                      decoration: BoxDecoration(
                        color: studioTheme.interactiveSurface,
                        borderRadius: BorderRadius.circular(5.0),
                      ),
                      child: TonaSvgIcon(
                        TonaIcon.dragHandle,
                        key: Key('device_card_drag_${deviceId.value}'),
                        size: smallIconSize,
                        color: studioTheme.secondaryText,
                      ),
                    ),
                  );
                  return dragHandleWrapper != null
                      ? dragHandleWrapper!(handleBox)
                      : handleBox;
                },
              ),
              SizedBox(width: gapSize),
              InkWell(
                key: Key('btn_move_device_right_${deviceId.value}'),
                onTap:
                    (!isLockedGeneratorSlot && cardIndex < totalCards - 1)
                        ? () => onReorder(cardIndex + 1)
                        : null,
                borderRadius: BorderRadius.circular(5.0),
                child: Container(
                  key: Key('device_card_move_right_${deviceId.value}'),
                  width: btnSize,
                  height: btnSize,
                  alignment: Alignment.center,
                  decoration: BoxDecoration(
                    color: studioTheme.interactiveSurface,
                    borderRadius: BorderRadius.circular(5.0),
                  ),
                  child: TonaSvgIcon(
                    TonaIcon.chevronRight,
                    size: chevronIconSize,
                    color:
                        (!isLockedGeneratorSlot && cardIndex < totalCards - 1)
                            ? effectiveAccent
                            : studioTheme.secondaryText,
                  ),
                ),
              ),
              SizedBox(width: gapSize),
              InkWell(
                key: Key('btn_remove_device_${deviceId.value}'),
                onTap: isLockedGeneratorSlot ? null : onRemove,
                borderRadius: BorderRadius.circular(5.0),
                child: Container(
                  key: Key('device_card_remove_${deviceId.value}'),
                  width: btnSize,
                  height: btnSize,
                  alignment: Alignment.center,
                  decoration: BoxDecoration(
                    color: studioTheme.interactiveSurface,
                    borderRadius: BorderRadius.circular(5.0),
                  ),
                  child: TonaSvgIcon(
                    TonaIcon.close,
                    size: smallIconSize,
                    color: studioTheme.secondaryText,
                  ),
                ),
              ),
            ],
          ],
        );
      },
    );
  }
}

final Map<int, DateTime> _lastBypassTapByDeviceId = <int, DateTime>{};

/// Bypass / Power toggle button widget for a device card.
class DeviceCardBypassButton extends StatelessWidget {
  const DeviceCardBypassButton({
    required this.deviceId,
    required this.isBypassed,
    required this.accentColor,
    required this.onTap,
    this.onDoubleTap,
    super.key,
  });

  final DeviceId deviceId;
  final bool isBypassed;
  final Color accentColor;
  final VoidCallback onTap;
  final VoidCallback? onDoubleTap;

  @override
  Widget build(BuildContext context) {
    final listenable =
        StudioThemeScope.maybeOf(context)?.themeManager ??
        Listenable.merge(const <Listenable?>[]);
    return ListenableBuilder(
      listenable: listenable,
      builder: (BuildContext context, _) {
        final studioTheme = _resolveRackControlsTheme(context);
        final isLightMode = _isRackControlsLightTheme(studioTheme);
        final effectiveAccent =
            (isLightMode && accentColor.computeLuminance() > 0.22)
                ? Color.lerp(accentColor, const Color(0xFF0F172A), 0.58)!
                : accentColor;
        return InkWell(
          key: Key('btn_bypass_device_${deviceId.value}'),
          onTap: () {
            final now = DateTime.now();
            final prev = _lastBypassTapByDeviceId[deviceId.value];
            if (onDoubleTap != null &&
                prev != null &&
                now.difference(prev) <= const Duration(milliseconds: 350)) {
              _lastBypassTapByDeviceId.remove(deviceId.value);
              onDoubleTap!();
            } else {
              _lastBypassTapByDeviceId[deviceId.value] = now;
              onTap();
            }
          },
          borderRadius: BorderRadius.circular(5.0),
          child: KeyedSubtree(
            key: Key('device_card_bypass_${deviceId.value}'),
            child: Container(
              width: 18.0,
              height: 18.0,
              alignment: Alignment.center,
              decoration: BoxDecoration(
                color:
                    isBypassed
                        ? studioTheme.interactiveSurface
                        : effectiveAccent.withValues(
                          alpha: isLightMode ? 0.16 : 0.20,
                        ),
                borderRadius: BorderRadius.circular(5.0),
                border:
                    isBypassed
                        ? null
                        : Border.all(color: effectiveAccent, width: 0.8),
              ),
              child: TonaSvgIcon(
                TonaIcon.power,
                size: 10.0,
                color: isBypassed ? studioTheme.secondaryText : effectiveAccent,
              ),
            ),
          ),
        );
      },
    );
  }
}
