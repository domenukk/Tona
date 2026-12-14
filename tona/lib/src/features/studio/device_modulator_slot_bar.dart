import 'package:flutter/material.dart';

import '../../core/constants/app_constants.dart';
import '../../core/icons/tona_icons.dart';
import '../../core/protocol/studio_protocol.g.dart';
import '../midi/midi.dart';
import '../preferences/theme_manager.dart';

import 'package:tona/src/core/widgets/tona_zero_latency_tap.dart';

bool _isModulatorThemeLight(StudioThemeData t) =>
    t.mode == StudioThemeMode.abletonLight ||
    t.background.computeLuminance() > 0.45;

StudioThemeData _resolveModulatorTheme(BuildContext context) {
  final scope = StudioThemeScope.maybeOf(context);
  final scoped = scope?.theme;
  final mgrTheme = scope?.themeManager?.theme;
  if (mgrTheme != null && _isModulatorThemeLight(mgrTheme)) {
    return mgrTheme;
  }
  if (scoped != null &&
      _isModulatorThemeLight(scoped) &&
      (mgrTheme == null || !_isModulatorThemeLight(mgrTheme))) {
    return scoped;
  }
  return mgrTheme ?? scoped ?? StudioThemeData.nordicObsidian;
}

/// Centralized layout and styling constants for [DeviceModulatorSlotBar].
abstract final class ModulatorSlotBarConstants {
  static const double defaultBarHeight = 24.0;
  static const double defaultChipHeight = 20.0;
  static const double defaultSliderWidth = 50.0;
  static const double defaultBorderRadius = 5.0;
  static const double horizontalSpacing = 8.0;
  static const double paddingHorizontal = 4.0;
  static const double paddingVertical = 2.0;

  static const double minDepth = -1.0;
  static const double maxDepth = 1.0;
  static const double defaultDepth = 0.5;
  static const double maxFreqDepthHz = 2400.0;

  static const List<String> lfoRateOptions = <String>[
    '2hz',
    '4hz',
    '0.5hz',
    '1/4',
    '1/8',
    '1/16',
  ];
  static const List<String> lfoShapeOptions = <String>[
    '#sine',
    '#tri',
    '#saw',
    '#square',
    '#sh',
  ];

  static const String lfoType = 'Lfo';
  static const String envFollowType = 'EnvFollow';
  static const String addLfoLabel = '+ LFO';
  static const String addEnvFollowLabel = '+ EnvFollow';

  static const Color darkBarBackground = Color(0xFF12141A);
  static const Color chipBackground = Color(0xFF1E212A);
  static const Color chipBorderColor = Color(0xFF2C3240);
  static const Color chipSelectedBorder = Color(0xFF00E5FF);
  static const Color lfoAccent = Color(0xFF00E5FF);
  static const Color envFollowAccent = Color(0xFFFFB300);
  static const Color defaultTextLight = Color(0xFFECEFF4);
  static const Color defaultMutedText = Color(0xFF8A93A4);

  static const Key btnAddLfoKey = Key('btn_add_lfo');
  static const Key btnAddEnvFollowKey = Key('btn_add_env_follow');
}

/// Horizontal bar rendering modulator chips and `+ LFO` / `+ EnvFollow` actions
/// for an active audio device card (`SPEC.md` §11, `ML.14`, `M4.7`).
class DeviceModulatorSlotBar extends StatefulWidget {
  const DeviceModulatorSlotBar({
    required this.trackId,
    required this.deviceId,
    required this.targetParamId,
    required this.modulators,
    required this.onDispatchIntent,
    this.availableParamIds = const <ParamId>[
      ParamId(1),
      ParamId(2),
      ParamId(3),
      ParamId(4),
    ],
    this.paramNamesById = const <int, String>{},
    this.availableSidechainSources = const <String>[],
    this.onDispatchStudioEvent,
    this.selectedModulatorId,
    this.onSelectModulator,
    this.height = ModulatorSlotBarConstants.defaultBarHeight,
    super.key,
  });

  /// Associated track identifier.
  final TrackId trackId;

  /// Active audio device card identifier.
  final DeviceId deviceId;

  /// Default parameter ID to receive modulation when adding new modulators.
  final ParamId targetParamId;

  /// Available parameter IDs on the target device for wrapping route cycling.
  final List<ParamId> availableParamIds;

  /// Optional mapping from parameter ID value to display name (e.g. `1 -> 'cutoff'`).
  final Map<int, String> paramNamesById;

  /// Candidate audio tracks for EnvFollow sidechain source routing.
  final List<String> availableSidechainSources;

  /// Optional studio event sink for LFO rate/shape and EnvFollow source updates.
  final ValueChanged<Map<String, Object?>>? onDispatchStudioEvent;

  /// All active modulator entries for the track.
  final List<ModulatorEntry> modulators;

  /// Callback to dispatch studio intents to the collaboration and engine bus.
  final ValueChanged<StudioIntent> onDispatchIntent;

  /// Optional active modulator selected for depth ring highlight on device knobs.
  final int? selectedModulatorId;

  /// Optional selection callback.
  final ValueChanged<int>? onSelectModulator;

  /// Bar height constraint.
  final double height;

  @override
  State<DeviceModulatorSlotBar> createState() => _DeviceModulatorSlotBarState();
}

class _DeviceModulatorSlotBarState extends State<DeviceModulatorSlotBar> {
  final Map<int, double> _localDepths = <int, double>{};
  final Map<int, String> _lfoRates = <int, String>{};
  final Map<int, String> _lfoShapes = <int, String>{};
  final Map<int, String> _envSources = <int, String>{};
  final Map<(int, int), double> _pendingDepthByRoute = <(int, int), double>{};

  static bool _isFrequencyParam(String label) {
    final lower = label.toLowerCase();
    return lower.contains('cutoff') || lower.contains('freq');
  }

  static String _cleanDisplayModType(String raw) {
    final pipeIdx = raw.indexOf('|');
    return pipeIdx > 0 ? raw.substring(0, pipeIdx) : raw;
  }

  String _resolvedEnvSource(ModulatorEntry mod) {
    final pool = widget.availableSidechainSources;
    final stored = _envSources[mod.id];
    if (stored != null && (pool.isEmpty || pool.contains(stored))) {
      return stored;
    }
    return pool.isNotEmpty ? pool.first : '';
  }

  void _emitModulatorConfigUpdate(
    ModulatorEntry mod, {
    required String targetLabel,
    required double currentDepth,
    String? rateExpr,
    String? shapeTag,
    String? sidechainSource,
  }) {
    final isLfo = mod.modulatorType.toLowerCase().contains('lfo');
    final rate = rateExpr ?? _lfoRates[mod.id] ?? '2hz';
    final shape = shapeTag ?? _lfoShapes[mod.id] ?? '#sine';
    final src = sidechainSource ?? _resolvedEnvSource(mod);
    if (widget.onDispatchStudioEvent != null) {
      widget.onDispatchStudioEvent!(<String, Object?>{
        'event_kind': 'assign_modulator',
        'track_id': '${widget.trackId.value}',
        'param_name': targetLabel,
        'modulator_id': mod.id,
        'modulator_type': isLfo ? 'Lfo' : 'EnvFollow',
        if (isLfo) 'rate_expr': rate,
        if (isLfo) 'shape': shape,
        if (!isLfo && src.isNotEmpty) 'sidechain_source': src,
        'depth': currentDepth,
      });
      return;
    }
    final encodedType =
        isLfo
            ? 'Lfo|rate=$rate|shape=$shape'
            : (src.isNotEmpty ? 'EnvFollow|src=$src' : 'EnvFollow');
    if ((currentDepth - ModulatorSlotBarConstants.defaultDepth).abs() > 1e-4) {
      _pendingDepthByRoute[(widget.deviceId.value, mod.targetParamId.value)] =
          currentDepth;
    }
    widget.onDispatchIntent(
      StudioIntentRemoveModulator(trackId: widget.trackId, modulatorId: mod.id),
    );
    widget.onDispatchIntent(
      StudioIntentAddModulator(
        trackId: widget.trackId,
        modulatorType: encodedType,
        targetDeviceId: widget.deviceId,
        targetParamId: mod.targetParamId,
      ),
    );
  }

  @override
  void didUpdateWidget(covariant DeviceModulatorSlotBar oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (oldWidget.trackId != widget.trackId ||
        oldWidget.deviceId != widget.deviceId) {
      _localDepths.clear();
      _pendingDepthByRoute.clear();
      return;
    }
    _localDepths.removeWhere(
      (int id, _) => !widget.modulators.any((ModulatorEntry m) => m.id == id),
    );
    for (final ModulatorEntry m in widget.modulators) {
      final ModulatorEntry? oldMod =
          oldWidget.modulators
              .where((ModulatorEntry om) => om.id == m.id)
              .firstOrNull;
      if (oldMod == null) {
        final routeKey = (m.targetDeviceId.value, m.targetParamId.value);
        final pendingDepth = _pendingDepthByRoute.remove(routeKey);
        if (pendingDepth != null && (m.depth - pendingDepth).abs() > 1e-4) {
          _localDepths[m.id] = pendingDepth;
          widget.onDispatchIntent(
            StudioIntentSetModulationDepth(
              trackId: widget.trackId,
              modulatorId: m.id,
              depth: pendingDepth,
            ),
          );
          continue;
        }
      }
      if (_localDepths.containsKey(m.id)) {
        if (oldMod == null ||
            (oldMod.targetParamId == m.targetParamId &&
                (oldMod.depth - m.depth).abs() > 1e-4)) {
          _localDepths.remove(m.id);
        }
      }
    }
  }

  @override
  Widget build(BuildContext context) {
    final listenable =
        StudioThemeScope.maybeOf(context)?.themeManager ??
        Listenable.merge(const <Listenable?>[]);
    return ListenableBuilder(
      listenable: listenable,
      builder: (BuildContext context, _) {
        final attached =
            widget.modulators
                .where(
                  (ModulatorEntry m) => m.targetDeviceId == widget.deviceId,
                )
                .toList();

        // If none match specifically but entries were passed for this slot bar, show all
        final displayedMods =
            attached.isEmpty && widget.modulators.isNotEmpty
                ? widget.modulators
                : attached;

        return Container(
          key: Key('device_modulator_slot_bar_${widget.deviceId.value}'),
          height: widget.height,
          padding: const EdgeInsets.symmetric(
            horizontal: ModulatorSlotBarConstants.paddingHorizontal,
            vertical: ModulatorSlotBarConstants.paddingVertical,
          ),
          decoration: BoxDecoration(
            color: Colors.transparent,
            borderRadius: BorderRadius.circular(
              ModulatorSlotBarConstants.defaultBorderRadius,
            ),
            border: Border.all(color: Colors.transparent, width: 0.8),
          ),
          child: SingleChildScrollView(
            scrollDirection: Axis.horizontal,
            child: Row(
              mainAxisSize: MainAxisSize.min,
              crossAxisAlignment: CrossAxisAlignment.center,
              children: <Widget>[
                // Modulator chips
                for (int i = 0; i < displayedMods.length; i++) ...<Widget>[
                  _buildModulatorChip(
                    displayedMods[i],
                    isFirstSelected: i == 0,
                  ),
                  const SizedBox(
                    width: ModulatorSlotBarConstants.horizontalSpacing,
                  ),
                ],

                // Add buttons
                _buildAddButton(
                  key: ModulatorSlotBarConstants.btnAddLfoKey,
                  label: ModulatorSlotBarConstants.addLfoLabel,
                  color: ModulatorSlotBarConstants.lfoAccent,
                  onPressed:
                      () => _handleAddModulator(
                        ModulatorSlotBarConstants.lfoType,
                      ),
                ),
                const SizedBox(
                  width: ModulatorSlotBarConstants.horizontalSpacing,
                ),
                _buildAddButton(
                  key: ModulatorSlotBarConstants.btnAddEnvFollowKey,
                  label: ModulatorSlotBarConstants.addEnvFollowLabel,
                  color: ModulatorSlotBarConstants.envFollowAccent,
                  onPressed:
                      () => _handleAddModulator(
                        ModulatorSlotBarConstants.envFollowType,
                      ),
                ),
              ],
            ),
          ),
        );
      },
    );
  }

  void _resetModulatorDepthToDefault(ModulatorEntry mod) {
    setState(() {
      _localDepths[mod.id] = ModulatorSlotBarConstants.defaultDepth;
    });
    widget.onDispatchIntent(
      StudioIntentSetModulationDepth(
        trackId: widget.trackId,
        modulatorId: mod.id,
        depth: ModulatorSlotBarConstants.defaultDepth,
      ),
    );
    MidiLearnManager.instance.sendFeedbackForTarget(
      'track_${widget.trackId.value}.mod_${mod.id}_depth',
      ModulatorSlotBarConstants.defaultDepth,
    );
  }

  Widget _buildModulatorChip(
    ModulatorEntry mod, {
    bool isFirstSelected = false,
  }) {
    final studioTheme = _resolveModulatorTheme(context);
    final isLightMode = _isModulatorThemeLight(studioTheme);
    final isSelected = widget.selectedModulatorId == mod.id;
    final isLfo = mod.modulatorType.toLowerCase().contains('lfo');
    final accentColor =
        isLfo
            ? ModulatorSlotBarConstants.lfoAccent
            : ModulatorSlotBarConstants.envFollowAccent;
    final textAccentColor =
        isLightMode
            ? (isLfo ? const Color(0xFF0369A1) : const Color(0xFF92400E))
            : accentColor;
    final badgeTextColor =
        isSelected
            ? textAccentColor
            : (isLightMode
                ? studioTheme.primaryText
                : ModulatorSlotBarConstants.defaultTextLight);
    final routeFillColor =
        isLightMode
            ? studioTheme.card
            : ModulatorSlotBarConstants.chipBorderColor;
    final removeFillColor =
        isLightMode
            ? studioTheme.card
            : ModulatorSlotBarConstants.chipBackground;
    final removeBorderColor =
        isLightMode
            ? studioTheme.divider
            : ModulatorSlotBarConstants.chipBorderColor;
    final mutedTextColor =
        isLightMode
            ? studioTheme.secondaryText
            : ModulatorSlotBarConstants.defaultMutedText;

    final currentDepth = _localDepths[mod.id] ?? mod.depth;
    final targetLabel =
        widget.paramNamesById[mod.targetParamId.value] ??
        'P${mod.targetParamId.value}';
    final chipWidget = Container(
      key: Key('mod_chip_${mod.id}'),
      height: ModulatorSlotBarConstants.defaultChipHeight,
      padding: const EdgeInsets.symmetric(horizontal: 4.0),
      decoration: BoxDecoration(
        color: Colors.transparent,
        borderRadius: BorderRadius.circular(5.0),
        border: Border.all(color: Colors.transparent, width: 0.8),
      ),
      child: Center(
        widthFactor: 1.0,
        child: Row(
          mainAxisSize: MainAxisSize.min,
          children: <Widget>[
            // Type badge and id
            TonaZeroLatencyTap(
              behavior: HitTestBehavior.opaque,
              onTap: () {
                widget.onSelectModulator?.call(mod.id);
                MidiLearnManager.instance.sendFeedbackForTarget(
                  'track_${widget.trackId.value}.selected_modulator_id',
                  (mod.id % 128) / 127.0,
                );
              },
              onDoubleTap: () => _resetModulatorDepthToDefault(mod),
              child: Container(
                key: Key('mod_type_badge_${mod.id}'),
                height: 16.0,
                padding: const EdgeInsets.symmetric(horizontal: 4.5),
                decoration: BoxDecoration(
                  color: Colors.transparent,
                  borderRadius: BorderRadius.circular(5.0),
                  border: Border.all(color: Colors.transparent, width: 0.8),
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
                          color: textAccentColor,
                          shape: BoxShape.circle,
                        ),
                      ),
                      const SizedBox(width: 3.5),
                      Text(
                        '${_cleanDisplayModType(mod.modulatorType)} ${mod.id}',
                        style: TextStyle(
                          fontFamily: AppConstants.monoFontFamily,
                          color: badgeTextColor,
                          fontSize: 10.0,
                          height: 1.0,
                          fontWeight:
                              isSelected ? FontWeight.w800 : FontWeight.w600,
                          fontFeatures: const <FontFeature>[
                            FontFeature.tabularFigures(),
                          ],
                        ),
                      ),
                    ],
                  ),
                ),
              ),
            ),
            const SizedBox(width: 4.0),

            // Route target picker
            TonaZeroLatencyTap(
              gestureKey: Key('mod_route_picker_${mod.id}'),
              behavior: HitTestBehavior.opaque,
              onTap: () {
                final pool =
                    widget.availableParamIds.isNotEmpty
                        ? widget.availableParamIds
                        : const <ParamId>[
                          ParamId(1),
                          ParamId(2),
                          ParamId(3),
                          ParamId(4),
                        ];
                final curIdx = pool.indexOf(mod.targetParamId);
                final nextParamId =
                    curIdx >= 0 ? pool[(curIdx + 1) % pool.length] : pool.first;
                setState(() {
                  _localDepths[mod.id] = currentDepth;
                });
                if ((currentDepth - ModulatorSlotBarConstants.defaultDepth)
                        .abs() >
                    1e-4) {
                  _pendingDepthByRoute[(
                        widget.deviceId.value,
                        nextParamId.value,
                      )] =
                      currentDepth;
                }
                widget.onDispatchIntent(
                  StudioIntentRemoveModulator(
                    trackId: widget.trackId,
                    modulatorId: mod.id,
                  ),
                );
                widget.onDispatchIntent(
                  StudioIntentAddModulator(
                    trackId: widget.trackId,
                    modulatorType: mod.modulatorType,
                    targetDeviceId: widget.deviceId,
                    targetParamId: nextParamId,
                  ),
                );
              },
              onDoubleTap: () {
                if (mod.targetParamId == widget.targetParamId) return;
                setState(() {
                  _localDepths[mod.id] = currentDepth;
                });
                if ((currentDepth - ModulatorSlotBarConstants.defaultDepth)
                        .abs() >
                    1e-4) {
                  _pendingDepthByRoute[(
                        widget.deviceId.value,
                        widget.targetParamId.value,
                      )] =
                      currentDepth;
                }
                widget.onDispatchIntent(
                  StudioIntentRemoveModulator(
                    trackId: widget.trackId,
                    modulatorId: mod.id,
                  ),
                );
                widget.onDispatchIntent(
                  StudioIntentAddModulator(
                    trackId: widget.trackId,
                    modulatorType: mod.modulatorType,
                    targetDeviceId: widget.deviceId,
                    targetParamId: widget.targetParamId,
                  ),
                );
              },
              child: Container(
                key: Key('mod_route_badge_${mod.id}'),
                height: 16.0,
                padding: const EdgeInsets.symmetric(horizontal: 4.0),
                margin: const EdgeInsets.only(right: 3.0),
                decoration: BoxDecoration(
                  color: routeFillColor,
                  borderRadius: BorderRadius.circular(
                    ModulatorSlotBarConstants.defaultBorderRadius,
                  ),
                  border: Border.all(
                    color: textAccentColor.withValues(alpha: 0.45),
                    width: 0.8,
                  ),
                ),
                child: Center(
                  widthFactor: 1.0,
                  child: Row(
                    mainAxisSize: MainAxisSize.min,
                    children: <Widget>[
                      TonaSvgIcon(
                        TonaIcon.chevronRight,
                        size: 9.5,
                        color: mutedTextColor,
                      ),
                      const SizedBox(width: 2.0),
                      Text(
                        targetLabel,
                        style: TextStyle(
                          fontFamily: AppConstants.monoFontFamily,
                          fontSize: 10.0,
                          height: 1.0,
                          fontWeight: FontWeight.w600,
                          fontFeatures: const <FontFeature>[
                            FontFeature.tabularFigures(),
                          ],
                          color: mutedTextColor,
                        ),
                      ),
                    ],
                  ),
                ),
              ),
            ),

            if (isLfo) ...<Widget>[
              _buildModOptionPill(
                key: Key('mod_lfo_rate_${mod.id}'),
                label: _lfoRates[mod.id] ?? '2hz',
                tooltip: 'LFO Rate (Hz or tempo-synced 1/4, 1/8)',
                fillColor: routeFillColor,
                accentColor: textAccentColor,
                textColor: mutedTextColor,
                onTap: () {
                  const opts = ModulatorSlotBarConstants.lfoRateOptions;
                  final cur = _lfoRates[mod.id] ?? opts.first;
                  final next = opts[(opts.indexOf(cur) + 1) % opts.length];
                  setState(() => _lfoRates[mod.id] = next);
                  _emitModulatorConfigUpdate(
                    mod,
                    targetLabel: targetLabel,
                    currentDepth: currentDepth,
                    rateExpr: next,
                  );
                },
              ),
              _buildModOptionPill(
                key: Key('mod_lfo_shape_${mod.id}'),
                label: (_lfoShapes[mod.id] ?? '#sine').replaceFirst('#', ''),
                tooltip: 'LFO Waveform (#sine/#tri/#saw/#square/#sh)',
                fillColor: routeFillColor,
                accentColor: textAccentColor,
                textColor: mutedTextColor,
                onTap: () {
                  const opts = ModulatorSlotBarConstants.lfoShapeOptions;
                  final cur = _lfoShapes[mod.id] ?? opts.first;
                  final next = opts[(opts.indexOf(cur) + 1) % opts.length];
                  setState(() => _lfoShapes[mod.id] = next);
                  _emitModulatorConfigUpdate(
                    mod,
                    targetLabel: targetLabel,
                    currentDepth: currentDepth,
                    shapeTag: next,
                  );
                },
              ),
            ] else ...<Widget>[
              _buildModOptionPill(
                key: Key('mod_env_source_${mod.id}'),
                label: () {
                  final envSrc = _resolvedEnvSource(mod);
                  return envSrc.isNotEmpty ? 'src:$envSrc' : 'src:none';
                }(),
                tooltip: 'EnvelopeFollower Sidechain Source Track',
                fillColor: routeFillColor,
                accentColor: textAccentColor,
                textColor: mutedTextColor,
                onTap: () {
                  final pool = widget.availableSidechainSources;
                  if (pool.isEmpty) return;
                  final cur = _resolvedEnvSource(mod);
                  final curIdx = pool.indexOf(cur);
                  final next = pool[(curIdx + 1) % pool.length];
                  setState(() => _envSources[mod.id] = next);
                  _emitModulatorConfigUpdate(
                    mod,
                    targetLabel: targetLabel,
                    currentDepth: currentDepth,
                    sidechainSource: next,
                  );
                },
              ),
            ],

            // Depth slider scrubber (bipolar -1..+1, coalesced onto onChangeEnd)
            SizedBox(
              width: ModulatorSlotBarConstants.defaultSliderWidth,
              child: SliderTheme(
                data: SliderThemeData(
                  trackHeight: 2.0,
                  thumbShape: const RoundSliderThumbShape(
                    enabledThumbRadius: 3.0,
                  ),
                  overlayShape: SliderComponentShape.noOverlay,
                  activeTrackColor: textAccentColor,
                  inactiveTrackColor:
                      isLightMode
                          ? studioTheme.divider
                          : ModulatorSlotBarConstants.chipBorderColor,
                  thumbColor: textAccentColor,
                ),
                child: KeyedSubtree(
                  key:
                      isFirstSelected
                          ? const Key('mod_route_depth_slider')
                          : null,
                  child: Slider(
                    key: Key('mod_route_depth_slider_${mod.id}'),
                    value: currentDepth.clamp(
                      ModulatorSlotBarConstants.minDepth,
                      ModulatorSlotBarConstants.maxDepth,
                    ),
                    min: ModulatorSlotBarConstants.minDepth,
                    max: ModulatorSlotBarConstants.maxDepth,
                    onChanged: (double val) {
                      setState(() {
                        _localDepths[mod.id] = val;
                      });
                    },
                    onChangeEnd: (double val) {
                      setState(() {
                        _localDepths[mod.id] = val;
                      });
                      widget.onDispatchIntent(
                        StudioIntentSetModulationDepth(
                          trackId: widget.trackId,
                          modulatorId: mod.id,
                          depth: val,
                        ),
                      );
                    },
                  ),
                ),
              ),
            ),
            const SizedBox(width: 3.0),
            KeyedSubtree(
              key: Key('mod_depth_label_${mod.id}'),
              child: GestureDetector(
                behavior: HitTestBehavior.opaque,
                onDoubleTap: () => _resetModulatorDepthToDefault(mod),
                child: Container(
                  key: Key('mod_depth_badge_${mod.id}'),
                  height: 16.0,
                  padding: const EdgeInsets.symmetric(horizontal: 4.0),
                  margin: const EdgeInsets.only(right: 3.0),
                  decoration: BoxDecoration(
                    color: Colors.transparent,
                    borderRadius: BorderRadius.circular(5.0),
                    border: Border.all(color: Colors.transparent, width: 0.8),
                  ),
                  child: Center(
                    widthFactor: 1.0,
                    child: Text(
                      _formatDepthLabel(currentDepth, targetLabel),
                      style: TextStyle(
                        fontFamily: AppConstants.monoFontFamily,
                        fontSize: 10.0,
                        height: 1.0,
                        fontWeight: FontWeight.w700,
                        fontFeatures: const <FontFeature>[
                          FontFeature.tabularFigures(),
                        ],
                        color: textAccentColor,
                      ),
                    ),
                  ),
                ),
              ),
            ),

            // Remove button
            const SizedBox(width: 5.0),
            GestureDetector(
              key: Key('btn_remove_mod_${mod.id}'),
              behavior: HitTestBehavior.opaque,
              onTap: () {
                widget.onDispatchIntent(
                  StudioIntentRemoveModulator(
                    trackId: widget.trackId,
                    modulatorId: mod.id,
                  ),
                );
              },
              child: Container(
                key: Key('mod_remove_${mod.id}'),
                width: 16.0,
                height: 16.0,
                alignment: Alignment.center,
                decoration: BoxDecoration(
                  color: removeFillColor,
                  borderRadius: BorderRadius.circular(
                    ModulatorSlotBarConstants.defaultBorderRadius,
                  ),
                  border: Border.all(color: removeBorderColor, width: 0.8),
                ),
                child: TonaSvgIcon(
                  TonaIcon.close,
                  size: 9.5,
                  color: mutedTextColor,
                ),
              ),
            ),
          ],
        ),
      ),
    );

    return Draggable<ModulatorEntry>(
      data: mod,
      feedback: Material(
        color: Colors.transparent,
        child: Opacity(opacity: 0.85, child: chipWidget),
      ),
      childWhenDragging: Opacity(opacity: 0.35, child: chipWidget),
      child: chipWidget,
    );
  }

  Widget _buildAddButton({
    required Key key,
    required String label,
    required Color color,
    required VoidCallback onPressed,
  }) {
    final studioTheme = _resolveModulatorTheme(context);
    final isLightMode = _isModulatorThemeLight(studioTheme);
    final textColor =
        (isLightMode && color.computeLuminance() > 0.22)
            ? Color.lerp(color, const Color(0xFF0F172A), 0.58)!
            : color;
    return TonaZeroLatencyTap(
      gestureKey: key,
      behavior: HitTestBehavior.opaque,
      onTap: onPressed,
      onDoubleTap: onPressed,
      child: Container(
        key: Key(
          'mod_add_badge_${label.toLowerCase().replaceAll(" ", "_").replaceAll("+", "plus")}',
        ),
        height: ModulatorSlotBarConstants.defaultChipHeight,
        padding: const EdgeInsets.symmetric(horizontal: 5.0),
        decoration: BoxDecoration(
          color: studioTheme.interactiveSurface,
          borderRadius: BorderRadius.circular(
            ModulatorSlotBarConstants.defaultBorderRadius,
          ),
          border: Border.all(
            color: textColor.withValues(alpha: 0.45),
            width: 0.8,
          ),
        ),
        child: Center(
          widthFactor: 1.0,
          child: Text(
            label,
            style: TextStyle(
              fontFamily: AppConstants.monoFontFamily,
              color: textColor,
              fontSize: 10.0,
              height: 1.0,
              fontWeight: FontWeight.w600,
              fontFeatures: const <FontFeature>[FontFeature.tabularFigures()],
              letterSpacing: 0.2,
            ),
          ),
        ),
      ),
    );
  }

  static String _formatDepthLabel(double depth, String targetLabel) {
    if (_isFrequencyParam(targetLabel)) {
      final hz = (depth * ModulatorSlotBarConstants.maxFreqDepthHz).round();
      final sign = hz > 0 ? '+' : '';
      if (hz.abs() >= 1000) {
        return '$sign${(hz / 1000.0).toStringAsFixed(1)}kHz';
      }
      return '$sign${hz}Hz';
    }
    final pct = (depth * 100.0).round();
    final sign = pct > 0 ? '+' : '';
    return '$sign$pct%';
  }

  Widget _buildModOptionPill({
    required Key key,
    required String label,
    required String tooltip,
    required Color fillColor,
    required Color accentColor,
    required Color textColor,
    required VoidCallback onTap,
  }) => Tooltip(
    message: tooltip,
    child: TonaZeroLatencyTap(
      gestureKey: key,
      behavior: HitTestBehavior.opaque,
      onTap: onTap,
      child: Container(
        height: 16.0,
        padding: const EdgeInsets.symmetric(horizontal: 4.0),
        margin: const EdgeInsets.only(right: 3.0),
        decoration: BoxDecoration(
          color: fillColor,
          borderRadius: BorderRadius.circular(
            ModulatorSlotBarConstants.defaultBorderRadius,
          ),
          border: Border.all(
            color: accentColor.withValues(alpha: 0.35),
            width: 0.8,
          ),
        ),
        child: Center(
          widthFactor: 1.0,
          child: Text(
            label,
            style: TextStyle(
              fontFamily: AppConstants.monoFontFamily,
              fontSize: 10.0,
              height: 1.0,
              fontWeight: FontWeight.w600,
              fontFeatures: const <FontFeature>[FontFeature.tabularFigures()],
              color: textColor,
            ),
          ),
        ),
      ),
    ),
  );

  void _handleAddModulator(String type) {
    widget.onDispatchIntent(
      StudioIntentAddModulator(
        trackId: widget.trackId,
        modulatorType: type,
        targetDeviceId: widget.deviceId,
        targetParamId: widget.targetParamId,
      ),
    );
  }
}

/// Renders a clean modulation range arc and subtle 4px indicator dot around a
/// modulated knob, surfacing the modulation source via [Tooltip] (`SPEC.md` §11, `M40.8g`).
class ModulatedKnobRing extends StatelessWidget {
  const ModulatedKnobRing({
    required this.paramName,
    required this.modDepth,
    required this.child,
    this.modulatorType,
    this.tooltipMessage,
    this.accentColor = ModulatorSlotBarConstants.lfoAccent,
    this.onResetModulation,
    super.key,
  });

  final String paramName;
  final double modDepth;
  final Widget child;
  final String? modulatorType;
  final String? tooltipMessage;
  final Color accentColor;
  final VoidCallback? onResetModulation;

  @override
  Widget build(BuildContext context) {
    final listenable =
        StudioThemeScope.maybeOf(context)?.themeManager ??
        Listenable.merge(const <Listenable?>[]);
    return ListenableBuilder(
      listenable: listenable,
      builder: (BuildContext context, _) {
        final hasMod = modDepth.abs() > 0.001;
        final rawType = (modulatorType ?? 'MOD').trim();
        final resolvedTooltip =
            (tooltipMessage != null && tooltipMessage!.trim().isNotEmpty)
                ? tooltipMessage!.trim()
                : '$rawType → $paramName';
        final studioTheme = _resolveModulatorTheme(context);
        final isLightMode = _isModulatorThemeLight(studioTheme);
        final indicatorColor =
            (isLightMode && accentColor.computeLuminance() > 0.22)
                ? Color.lerp(accentColor, const Color(0xFF0F172A), 0.58)!
                : accentColor;
        final stack = Stack(
          clipBehavior: Clip.none,
          alignment: Alignment.center,
          children: <Widget>[
            child,
            if (hasMod)
              Positioned.fill(
                child: IgnorePointer(
                  child: CustomPaint(
                    key: const Key('modulator_depth_ring'),
                    painter: _ModulationRingPainter(
                      depth: modDepth,
                      color: indicatorColor,
                      isLightMode: isLightMode,
                    ),
                  ),
                ),
              ),
            if (hasMod)
              Positioned(
                top: 1.0,
                right: 3.0,
                child: IgnorePointer(
                  child: Container(
                    key: Key('mod_badge_$paramName'),
                    width: 4.0,
                    height: 4.0,
                    decoration: BoxDecoration(
                      color: indicatorColor,
                      shape: BoxShape.circle,
                    ),
                  ),
                ),
              ),
          ],
        );
        if (!hasMod) return stack;
        return Tooltip(
          key: Key('mod_tooltip_$paramName'),
          message: resolvedTooltip,
          waitDuration: const Duration(milliseconds: 250),
          child: stack,
        );
      },
    );
  }
}

typedef ModulatedKnobWrapper = ModulatedKnobRing;

class ModulationRingPainter extends CustomPainter {
  const ModulationRingPainter({
    required this.depth,
    required this.color,
    this.isLightMode = false,
  });
  final double depth;
  final Color color;
  final bool isLightMode;

  Color get effectiveRingColor =>
      (isLightMode && color.computeLuminance() > 0.35)
          ? Color.lerp(color, const Color(0xFF0F172A), 0.38)!
          : color;

  @override
  void paint(Canvas canvas, Size size) {
    final ringColor = effectiveRingColor;
    final dialSize = size.width < 32.0 ? size.width : 32.0;
    final dialRadius = dialSize / 2.0;
    final center = Offset(size.width / 2.0, dialRadius);
    final radius = dialRadius + 1.5;
    final paint =
        Paint()
          ..color = ringColor.withValues(alpha: 0.65)
          ..style = PaintingStyle.stroke
          ..strokeWidth = 2.5
          ..strokeCap = StrokeCap.round;

    final sweep = depth.clamp(-1.0, 1.0) * 3.14159 * 1.5;
    canvas.drawArc(
      Rect.fromCircle(center: center, radius: radius),
      -3.14159 * 0.75,
      sweep,
      false,
      paint,
    );
  }

  @override
  bool shouldRepaint(covariant ModulationRingPainter oldDelegate) =>
      oldDelegate.depth != depth ||
      oldDelegate.color != color ||
      oldDelegate.isLightMode != isLightMode;
}

typedef _ModulationRingPainter = ModulationRingPainter;
